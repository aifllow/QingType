use super::{Result, Value, json};
use std::{fs, path::Path, process::Command};

const THU: &str = "thunlp/THUOCL";
const WAN: &str = "amzxyz/rime-wanxiang-data";

pub fn digest(data: &[u8]) -> String {
    glib::compute_checksum_for_data(glib::ChecksumType::Sha256, data)
        .unwrap()
        .to_string()
}

fn url(lock: &Value, key: &str) -> String {
    let (repo, rev, path) = match key {
        "thuocl" => (THU, "thuocl", "LICENSE".into()),
        "wanxiang" => (WAN, "wanxiang", "LICENSE".into()),
        "scope" => (WAN, "wanxiang", "LICENSE-SCOPE.md".into()),
        _ if key.starts_with("THUOCL_") => (THU, "thuocl", format!("data/{key}")),
        _ => (WAN, "wanxiang", format!("dicts/{key}")),
    };
    let id = lock[rev].as_str().unwrap();
    format!("https://raw.githubusercontent.com/{repo}/{id}/{path}")
}

pub fn source(lock: &Value, key: &str) -> Value {
    let (owner, license) = if key.starts_with("THUOCL_") {
        ("THUNLP", "MIT")
    } else {
        ("amzxyz · 万象", "CC-BY-4.0")
    };
    json!({"name":format!("{owner} · {key}"),"license":license,"url":url(lock,key),"sha256":lock["sha256"][key]})
}

fn upstream(repo: &str) -> Result<String> {
    let result = Command::new("git")
        .args([
            "ls-remote",
            &format!("https://github.com/{repo}.git"),
            "HEAD",
        ])
        .output()?;
    let line = String::from_utf8(result.stdout)?;
    let sha = line.split_whitespace().next().ok_or("上游没有返回版本")?;
    if !result.status.success() || sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("无法确定上游版本 · {repo}").into());
    }
    Ok(sha.into())
}

pub fn collect(dir: &Path, refresh: bool) -> Result<Value> {
    let mut lock: Value = serde_json::from_str(include_str!("sources.json"))?;
    if refresh {
        lock["thuocl"] = upstream(THU)?.into();
        lock["wanxiang"] = upstream(WAN)?.into();
    }
    if refresh && dir.exists() && fs::read_dir(dir)?.next().is_some() {
        return Err("检查新来源请使用空的缓存目录".into());
    }
    fs::create_dir_all(dir)?;
    let keys: Vec<_> = lock["sha256"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let mut allowed = vec![
        "thuocl".to_owned(),
        "wanxiang".into(),
        "scope".into(),
        "zi.dict.yaml".into(),
        "jichu.dict.yaml".into(),
        "duoyin.dict.yaml".into(),
    ];
    for &(_, _, thu, wan) in super::DOMAINS {
        if !thu.is_empty() {
            allowed.push(format!("THUOCL_{thu}.txt"))
        }
        if !wan.is_empty() {
            allowed.push(format!("{wan}.dict.yaml"))
        }
    }
    if allowed.len() != keys.len() || allowed.iter().any(|k| !keys.contains(k)) {
        return Err("来源清单与行业配置不符".into());
    }
    for key in allowed {
        let file = dir.join(&key);
        let fetch = refresh || !file.exists();
        let data = if fetch {
            let result = Command::new("wget")
                .args([
                    "--no-config",
                    "--no-netrc",
                    "--https-only",
                    "--no-hsts",
                    "--max-redirect=0",
                    "--tries=3",
                    "--timeout=45",
                    "-qO-",
                    &url(&lock, &key),
                ])
                .output()?;
            if !result.status.success() || result.stdout.is_empty() {
                return Err(format!("下载失败 · {key}").into());
            }
            result.stdout
        } else {
            fs::read(&file)?
        };
        if key == "thuocl" && data != include_bytes!("../../docs/licenses/THUOCL.txt") {
            return Err("清华词库随附许可与上游不一致".into());
        }
        let sum = digest(&data);
        if refresh && key.contains('.') {
            lock["sha256"][&key] = sum.into();
        } else if lock["sha256"][&key] != sum {
            return Err(format!("来源或许可变动，请人工核对 · {key}").into());
        }
        if fetch {
            fs::write(file, data)?;
        }
    }
    Ok(lock)
}
