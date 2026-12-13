pub mod industry;
mod legacy;
pub mod lexicon;
mod models;
mod registry;
pub mod reminder;
pub(crate) mod session;
pub mod update;
use crate::config::{data, runtime};
pub use models::{PACKS, Pack, download, import};
pub use registry::{enable, enabled};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd.output()?;
    if !result.status.success() {
        return Err(format!(
            "{cmd:?}　{}",
            String::from_utf8_lossy(&result.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(result.stdout)?)
}

#[derive(Default)]
struct Transaction(Vec<(PathBuf, TempDir)>);
impl Drop for Transaction {
    fn drop(&mut self) {
        self.rollback()
    }
}
impl Transaction {
    fn replace(&mut self, path: PathBuf, new: Option<&Path>) -> Result<()> {
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let backup = tempfile::tempdir_in(parent)?;
        if path.try_exists()? || path.is_symlink() {
            fs::rename(&path, backup.path().join("old"))?
        }
        self.0.push((path.clone(), backup));
        if let Some(new) = new {
            fs::rename(new, path)?
        }
        Ok(())
    }
    fn file(&mut self, path: PathBuf, contents: Option<&[u8]>) -> Result<()> {
        self.replace(path.clone(), None)?;
        if let Some(bytes) = contents {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            tmp.write_all(bytes)?;
            tmp.persist(path)?;
        }
        Ok(())
    }
    fn rollback(&mut self) {
        while let Some((path, backup)) = self.0.pop() {
            let old = backup.path().join("old");
            if (path.exists() && fs::rename(&path, backup.path().join("failed")).is_err())
                || ((old.exists() || old.is_symlink()) && fs::rename(&old, &path).is_err())
            {
                eprintln!("请从 {} 恢复 {}", backup.keep().display(), path.display())
            }
        }
    }
}
fn stage(root: &Path) -> Result<()> {
    let app = root.join("app");
    fs::create_dir_all(&app)?;
    fs::copy(env::current_exe()?, app.join("qingyan"))?;
    fs::write(
        app.join("icon.svg"),
        include_bytes!("../../assets/icon.svg"),
    )?;
    let path = data().join("app");
    let xml = include_str!("../../assets/component.xml.in")
        .replace("@ROOT@", &glib::markup_escape_text(&path.to_string_lossy()));
    fs::create_dir_all(root.join("component"))?;
    fs::write(root.join("component/qingyan.xml"), xml)?;
    output(
        Command::new(app.join("qingyan"))
            .env("XDG_DATA_HOME", root.parent().unwrap())
            .arg("prepare"),
    )?;
    Ok(())
}
fn desktop(tx: &mut Transaction, add: bool) -> Result<()> {
    let dir = data().parent().unwrap().join("applications");
    let app = data().join("app");
    let root = app.to_string_lossy();
    let common =
        format!("[Desktop Entry]\nType=Application\nIcon={root}/icon.svg\nTerminal=false\n");
    let icon = format!(
        "{common}Name=轻言 · QingType
GenericName=输入法设置与试打
Keywords=qingyan;shuangpin;pinyin;voice;双拼;语音;
Exec=\"{root}/qingyan\" settings
Categories=Settings;
Actions=Preferences;Lab;

[Desktop Action Preferences]
Name=偏好
Exec=\"{root}/qingyan\" preferences

[Desktop Action Lab]
Name=联测
Exec=\"{root}/qingyan\" lab
"
    );
    let setup = format!(
        "{common}Name=轻言输入法首选项\nExec=\"{root}/qingyan\" preferences\nNoDisplay=true\nStartupNotify=true\n"
    );
    tx.file(
        dir.join("io.github.qingyan.Input.desktop"),
        add.then_some(icon.as_bytes()),
    )?;
    tx.file(
        dir.join("ibus-setup-qingyan.desktop"),
        add.then_some(setup.as_bytes()),
    )
}
fn lock() -> Result<fs::File> {
    fs::create_dir_all(data())?;
    let guard = fs::File::options()
        .read(true)
        .create(true)
        .truncate(false)
        .write(true)
        .open(data().join(".install.lock"))?;
    guard.try_lock().map_err(|_| "另一个操作正在使用轻言目录")?;
    Ok(guard)
}

pub fn run(args: Vec<String>) -> Result<()> {
    if unsafe { libc::getuid() } == 0 {
        return Err("请以桌面用户运行".into());
    }
    if Path::new("/usr/share/ibus/component/qingyan.xml").exists() {
        return Err("已安装系统版，请使用轻言的组件页或 APT".into());
    }
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--cache" | "--asr" => {
                iter.next().ok_or("缺少参数")?;
            }
            "--keyboard-only" | "--models-only" | "--app-only" | "--no-llm" | "--enhanced"
            | "--context-only" | "--uninstall" | "--detach" | "--replace" | "--accept-terms" => (),
            _ => return Err(format!("未知参数 {arg}").into()),
        }
    }
    let has = |flag: &str| args.iter().any(|s| s == flag);
    let remove = has("--uninstall") || has("--detach");
    let app_only = has("--app-only");
    let models_only =
        has("--models-only") || has("--context-only") || has("--asr") && !has("--replace");
    if (remove || app_only) && args.len() != 1
        || has("--enhanced") && (has("--keyboard-only") || has("--no-llm"))
    {
        return Err("安装选项冲突".into());
    }
    let with_models =
        models_only || has("--enhanced") || has("--asr") || has("--cache") || has("--no-llm");
    if with_models && !has("--accept-terms") {
        return Err("请在组件页选择，或阅读 THIRD_PARTY.md 后用 --accept-terms 确认".into());
    }
    let _guard = lock()?;
    let staging = tempfile::tempdir_in(data())?;
    let root = staging.path().join("qingyan");
    if !remove {
        if !models_only {
            stage(&root)?
        }
        if with_models {
            models::stage(&root.join("runtime"), &args)?
        }
    }
    let mut tx = Transaction::default();
    let mut registry = if models_only || app_only {
        None
    } else {
        Some(registry::Registry::open(remove)?)
    };
    let result = (|| -> Result<()> {
        if remove && let Some(r) = &mut registry {
            r.activate(&mut tx, false)?;
            let _ = writeln!(std::io::stdout(), "旧引擎已卸载");
        }
        if has("--uninstall") || with_models {
            tx.replace(
                runtime(),
                (!remove).then_some(root.join("runtime").as_path()),
            )?
        }
        if !models_only {
            for item in ["app", "spelling.json", "component"] {
                tx.replace(
                    data().join(item),
                    (!remove).then_some(root.join(item).as_path()),
                )?
            }
            desktop(&mut tx, !remove)?;
        }
        if !remove && let Some(r) = &mut registry {
            r.activate(&mut tx, true)?
        }
        Ok(())
    })();
    if let Err(err) = result {
        tx.rollback();
        if let Some(mut r) = registry
            && r.touched
        {
            r.restore()?
        }
        return Err(err);
    }
    tx.0.clear();
    let _ = writeln!(
        std::io::stdout(),
        "{}",
        if remove {
            "轻言已卸载，个人数据已保留"
        } else if !models_only && !app_only {
            session::status(env!("CARGO_PKG_VERSION")).hint()
        } else {
            "轻言已就绪"
        }
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app");
        fs::write(&path, "old").unwrap();
        let mut tx = Transaction::default();
        tx.file(path.clone(), None).unwrap();
        tx.file(path.clone(), Some(b"next")).unwrap();
        tx.rollback();
        assert_eq!(fs::read_to_string(path).unwrap(), "old")
    }
}
