use serde::Deserialize;
use std::{
    env, fs,
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const LATEST: &str = "https://api.github.com/repos/aifllow/QingType/releases/latest";
const DOWNLOAD: &str = "https://github.com/aifllow/QingType/releases/download";
const SYSTEM: &str = "/usr/lib/qingtype/qingyan";
const NETWORK: &str = "无法从 GitHub 获取更新，请检查网络或稍后再试";
const INVALID: &str = "更新包校验失败，已停止安装";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.');
    let mut values = [0; 3];
    for value in &mut values {
        let part = parts.next()?;
        *value = part.parse().ok()?;
        if value.to_string() != part {
            return None;
        }
    }
    parts.next().is_none().then_some(values)
}

pub fn newer(version: &str) -> bool {
    numbers(version)
        .zip(numbers(env!("CARGO_PKG_VERSION")))
        .is_some_and(|(available, current)| available > current)
}

fn parse(bytes: &[u8]) -> Result<Option<(String, Asset)>, String> {
    let release: Release = serde_json::from_slice(bytes).map_err(|_| "无法读取发布信息")?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let version = release.tag_name.strip_prefix('v').ok_or("发布版本号无效")?;
    numbers(version).ok_or("发布版本号无效")?;
    if !newer(version) {
        return Ok(None);
    }
    let name = format!("qingtype_{version}_amd64.deb");
    let mut packages = release.assets.into_iter().filter(|a| a.name == name);
    let asset = packages.next().ok_or("新版尚未提供 amd64 安装包")?;
    let hash = asset
        .digest
        .as_deref()
        .and_then(|v| v.strip_prefix("sha256:"));
    if packages.next().is_some()
        || asset.browser_download_url != format!("{DOWNLOAD}/v{version}/{name}")
        || !(1..=64 * 1024 * 1024).contains(&asset.size)
        || !hash.is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(INVALID.into());
    }
    Ok(Some((version.into(), asset)))
}

fn command(path: &str) -> Command {
    let mut cmd = Command::new(path);
    if unsafe { libc::geteuid() } == 0 {
        cmd.env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .current_dir("/");
    }
    cmd
}

fn wget(seconds: &str) -> Command {
    let mut cmd = command("/usr/bin/timeout");
    cmd.stdin(Stdio::null());
    cmd.args([
        "-k",
        "2",
        seconds,
        "/usr/bin/wget",
        "--no-config",
        "--no-netrc",
        "--no-hsts",
        "--max-redirect=0",
        "--tries=1",
        "--timeout=15",
        "-q",
    ]);
    cmd
}

pub(super) fn bounded(input: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = vec![];
    input
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NETWORK)?;
    if bytes.len() as u64 > limit {
        return Err(INVALID.into());
    }
    Ok(bytes)
}

pub(super) fn fetch(url: &str, limit: u64, seconds: &str) -> Result<Vec<u8>, String> {
    let mut child = wget(seconds)
        .args(["-O", "-", url])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| NETWORK)?;
    let bytes = bounded(child.stdout.take().unwrap(), limit);
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err(NETWORK.into());
    }
    bytes
}

fn redirect(headers: &str) -> Option<&str> {
    headers
        .lines()
        .filter_map(|line| line.trim().split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
        .map(|(_, value)| value.trim())
        .filter(|url| url.starts_with("https://release-assets.githubusercontent.com/"))
}

fn download(asset: &Asset) -> Result<Vec<u8>, String> {
    // wget 的 --https-only 仅适用于递归下载，单独检查 GitHub 的跳转。
    let response = wget("15")
        .args(["--spider", "-S", &asset.browser_download_url])
        .output()
        .map_err(|_| NETWORK)?;
    let headers = String::from_utf8_lossy(&response.stderr);
    let url = if response.status.success() {
        &asset.browser_download_url
    } else {
        redirect(&headers).ok_or(NETWORK)?
    };
    fetch(url, asset.size, "180")
}

fn latest() -> Result<Option<(String, Asset)>, String> {
    parse(&fetch(LATEST, 1024 * 1024, "15")?)
}

pub fn check() -> Result<Option<String>, String> {
    Ok(latest()?.map(|(version, _)| version))
}

fn expected(version: &str) -> Result<Asset, String> {
    let release = latest()?;
    if unsafe { libc::geteuid() } != 0 {
        super::reminder::remember(release.as_ref().map(|(v, _)| v.as_str()));
    }
    release
        .filter(|(v, _)| v == version)
        .map(|(_, a)| a)
        .ok_or_else(|| "发布版本已变化，请重新检查更新".into())
}

fn verify(dir: &Path, bytes: &[u8], version: &str, asset: &Asset) -> Result<PathBuf, String> {
    let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, bytes).ok_or(INVALID)?;
    if bytes.len() as u64 != asset.size
        || asset.digest.as_deref() != Some(&format!("sha256:{hash}"))
    {
        return Err(INVALID.into());
    }
    let deb = dir.join("qingtype.deb");
    fs::write(&deb, bytes).map_err(|_| "无法保存更新包，请检查磁盘空间")?;
    let fields = super::output(
        command("/usr/bin/dpkg-deb")
            .args([
                "--show",
                "--showformat=${Package} ${Version} ${Architecture}",
            ])
            .arg(&deb),
    )
    .map_err(|_| INVALID)?;
    if fields != format!("qingtype {version} amd64") {
        return Err(INVALID.into());
    }
    Ok(deb)
}

pub(super) fn location() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    (exe == Path::new(SYSTEM) || exe == super::data().canonicalize().ok()?.join("app/qingyan"))
        .then_some(exe)
}

pub fn installed() -> bool {
    location().is_some()
}

fn temporary(parent: &Path) -> Result<tempfile::TempDir, String> {
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .map_err(|_| "无法创建更新目录".into())
}

fn dependencies(deb: &Path) -> Result<(), String> {
    let deps = super::output(
        command("/usr/bin/dpkg-deb")
            .arg("-f")
            .arg(deb)
            .arg("Depends"),
    )
    .map_err(|_| INVALID)?;
    let run = |mode| {
        command("/bin/sh")
            .args([
                "-c",
                include_str!("../../packaging/dependencies"),
                "qingyan",
                mode,
                &deps,
            ])
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .output()
            .map_err(|_| "无法检查系统依赖")
    };
    let result = run("update")?;
    match result.status.code() {
        Some(0) if run("check")?.status.success() => Ok(()),
        Some(126) => Err("已取消安装依赖，保留原版".into()),
        _ => {
            let detail = String::from_utf8_lossy(&result.stderr);
            let missing = detail.lines().next().unwrap_or("请检查 APT");
            let action = detail
                .lines()
                .nth(1)
                .filter(|line| line.starts_with("请在可授权的终端"))
                .unwrap_or("请授权安装依赖后重试。");
            Err(format!("未更新，{missing}。{action}"))
        }
    }
}

pub fn install_version(version: &str) -> Result<String, String> {
    let system = location().ok_or("请从已安装的轻言中更新")? == Path::new(SYSTEM);
    let asset = expected(version)?;
    let parent = if system {
        PathBuf::from("/var/tmp")
    } else {
        super::data()
    };
    let dir = temporary(&parent)?;
    let deb = verify(dir.path(), &download(&asset)?, version, &asset)?;
    if system {
        let result = Command::new("/usr/bin/pkexec")
            .args(["--disable-internal-agent", SYSTEM, "apply-update", version])
            .stdin(fs::File::open(deb).map_err(|_| INVALID)?)
            .output()
            .map_err(|_| "无法启动系统授权，请通过 APT 更新")?;
        match result.status.code() {
            Some(0) => (),
            Some(126) => return Err("已取消更新".into()),
            Some(127) => return Err("未获得系统授权，请通过 APT 更新".into()),
            _ => return Err("系统更新失败，请重新检查更新或通过 APT 安装".into()),
        }
    } else {
        dependencies(&deb)?;
        super::output(
            Command::new("/usr/bin/dpkg-deb")
                .arg("-x")
                .arg(deb)
                .arg(dir.path()),
        )
        .map_err(|_| "无法解压更新包")?;
        let app = dir.path().join(&SYSTEM[1..]);
        if !app.is_file()
            || app.is_symlink()
            || super::output(Command::new(&app).arg("--version"))
                .map_err(|_| INVALID)?
                .trim()
                != format!("轻言 {version}")
        {
            return Err(INVALID.into());
        }
        super::output(Command::new(app).args(["install", "--app-only"]))
            .map_err(|_| "轻言更新失败，请检查安装目录和磁盘空间")?;
    }
    super::reminder::remember(None);
    let _ = super::session::INSTALLED.set(version.to_owned());
    Ok(version.to_owned())
}

pub fn apply(version: Option<&str>) -> Result<(), String> {
    if unsafe { libc::geteuid() } != 0 || !env::current_exe().is_ok_and(|p| p == Path::new(SYSTEM))
    {
        return Err("请通过轻言的系统更新入口安装".into());
    }
    // 不信任调用方提供的文件路径或摘要，授权后重新获取并校验独立副本。
    let version = version.ok_or("缺少版本号")?;
    let asset = expected(version)?;
    let dir = temporary(Path::new("/var/tmp"))?;
    let deb = verify(
        dir.path(),
        &bounded(io::stdin(), asset.size)?,
        version,
        &asset,
    )?;
    super::output(
        command("/usr/bin/apt-get")
            .args([
                "-y",
                "--no-remove",
                "--no-install-recommends",
                "--only-upgrade",
                "install",
            ])
            .arg(deb),
    )
    .map_err(|_| "APT 安装失败")?;
    let status = super::output(command("/usr/bin/dpkg-query").args([
        "-W",
        "-f=${db:Status-Status} ${Version}",
        "qingtype:amd64",
    ]))
    .map_err(|_| "无法确认系统安装状态")?;
    if status != format!("installed {version}") {
        return Err("APT 未完成更新".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stable_versions() {
        assert!(numbers("1.10.0") > numbers("1.9.9"));
        assert!(!newer(env!("CARGO_PKG_VERSION")));
        assert!(!newer("0.0.0"));
        for version in ["9.2", "9.02.0", "+9.2.0", "9.2.0.0", "9.2.0-rc1", "9.2.0/"] {
            assert!(numbers(version).is_none());
        }
    }

    #[test]
    fn dependency_probe_handles_versions_and_rejects_apt_actions() {
        let root = tempfile::tempdir().unwrap();
        let query = root.path().join("dpkg-query");
        fs::write(
            &query,
            r#"#!/bin/sh
case "$3" in
    absent) exit 1 ;;
    partial) echo 'unpacked 2.0' ;;
    *) echo 'installed 2.0' ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(query, fs::Permissions::from_mode(0o700)).unwrap();
        let check = |spec: &str| {
            Command::new("/bin/sh")
                .args([
                    "-c",
                    include_str!("../../packaging/dependencies"),
                    "probe",
                    "check",
                    spec,
                ])
                .env("PATH", format!("{}:/usr/bin:/bin", root.path().display()))
                .output()
                .unwrap()
        };
        assert!(
            check("liba1 (>= 1.4),\n libstdc++6 (>= 2), libb")
                .status
                .success()
        );
        let result = check("liba, absent, libb (>= 3), partial");
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("absent libb partial"));
        for invalid in [
            "",
            "--force",
            "/tmp/test.deb",
            "foo-",
            "foo+",
            "foo | bar",
            "foo;echo",
        ] {
            assert!(!check(invalid).status.success(), "{invalid}");
        }
    }

    #[test]
    fn official_package_only() {
        let name = "qingtype_99.0.0_amd64.deb";
        let mut release = json!({
            "tag_name":"v99.0.0", "draft":false, "prerelease":false,
            "assets":[{"name":name, "size":123, "digest":format!("sha256:{}", "a".repeat(64)),
                "browser_download_url":format!("{DOWNLOAD}/v99.0.0/{name}")}]
        });
        let read = |v: &serde_json::Value| parse(v.to_string().as_bytes());
        assert_eq!(read(&release).unwrap().unwrap().0, "99.0.0");
        for field in ["draft", "prerelease"] {
            release[field] = json!(true);
            assert!(read(&release).unwrap().is_none());
            release[field] = json!(false);
        }
        for (key, value) in [
            ("name", json!("other.deb")),
            ("size", json!(u64::MAX)),
            ("digest", json!(null)),
            ("digest", json!("sha256:bad")),
            (
                "browser_download_url",
                json!("https://example.org/update.deb"),
            ),
        ] {
            let mut bad = release.clone();
            bad["assets"][0][key] = value;
            assert!(read(&bad).is_err());
        }
        assert!(redirect("  Location: https://release-assets.githubusercontent.com/pkg").is_some());
        assert!(redirect("Location: http://release-assets.githubusercontent.com/pkg").is_none());
        assert!(
            redirect("Location: https://release-assets.githubusercontent.com.example/pkg")
                .is_none()
        );
        assert!(bounded(io::repeat(0), 8).is_err());
    }

    #[test]
    fn package_integrity() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::create_dir_all(dir.join("src/DEBIAN")).unwrap();
        fs::write(dir.join("src/DEBIAN/control"),
            "Package: qingtype\nVersion: 2.0.0\nArchitecture: amd64\nMaintainer: Test <t@example.org>\nDescription: test\n"
        ).unwrap();
        super::super::output(
            Command::new("/usr/bin/dpkg-deb")
                .current_dir(dir)
                .args(["-b", "src", "test.deb"]),
        )
        .unwrap();
        let mut bytes = fs::read(dir.join("test.deb")).unwrap();
        let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &bytes).unwrap();
        let asset = Asset {
            name: String::new(),
            browser_download_url: String::new(),
            size: bytes.len() as u64,
            digest: Some(format!("sha256:{hash}")),
        };
        assert!(verify(dir, &bytes, "2.0.0", &asset).is_ok());
        assert!(verify(dir, &bytes, "3.0.0", &asset).is_err());
        bytes[0] ^= 1;
        assert!(verify(dir, &bytes, "2.0.0", &asset).is_err());
    }

    #[test]
    #[ignore = "访问 GitHub 正式版接口"]
    fn check_live() {
        assert!(check().unwrap().is_none_or(|v| newer(&v)));
    }
}
