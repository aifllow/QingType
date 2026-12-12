use super::{Result, Transaction, lock, output};
use crate::config::{data, runtime};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::LazyLock};

type Group = BTreeMap<String, (String, String)>;
static FILES: LazyLock<BTreeMap<String, Group>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../assets/models.json")).unwrap());

pub struct Pack {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub mib: u64,
    pub links: &'static [(&'static str, &'static str)],
    pub local: bool,
}

const LLAMA: (&str, &str) = (
    "llama.cpp · MIT",
    "https://github.com/ggml-org/llama.cpp/blob/b13171/LICENSE",
);

pub const PACKS: &[Pack] = &[
    Pack {
        id: "context",
        title: "语境选词",
        detail: "根据前文区分同音词。权重许可未标明",
        mib: 34,
        local: true,
        links: &[(
            "UER · 原始文件",
            "https://huggingface.co/uer/chinese_roberta_L-4_H-256/tree/68d674689f3c9d425e5436149c8acece077187f1",
        )],
    },
    Pack {
        id: "voice",
        title: "离线听写",
        detail: "边说边看，停下后自动校正",
        mib: 419,
        local: false,
        links: &[
            (
                "Zipformer · Apache 2.0",
                "https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-bilingual-zh-en-2023-02-20",
            ),
            (
                "SenseVoice · 阿里巴巴",
                "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
            ),
            (
                "FunASR 模型许可",
                "https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE",
            ),
            (
                "Silero VAD · MIT",
                "https://github.com/snakers4/silero-vad/blob/master/LICENSE",
            ),
        ],
    },
    Pack {
        id: "llm",
        title: "文字整理",
        detail: "去掉重复和口头语，补全标点",
        mib: 1089,
        local: false,
        links: &[
            (
                "Qwen2.5 1.5B · Apache 2.0",
                "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF",
            ),
            LLAMA,
        ],
    },
    Pack {
        id: "enhanced",
        title: "长文整理",
        detail: "适合会议记录和多段口述，建议 16 GB 内存",
        mib: 2417,
        local: false,
        links: &[
            (
                "Qwen3 4B · Apache 2.0",
                "https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF",
            ),
            LLAMA,
        ],
    },
    Pack {
        id: "asr-06",
        title: "轻量复听",
        detail: "复核听写分歧。此版本未标明权重许可",
        mib: 942,
        local: true,
        links: &[(
            "Qwen3-ASR 0.6B · 转换版",
            "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/tree/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a",
        )],
    },
    Pack {
        id: "asr-17",
        title: "精细复听",
        detail: "复核中英文混说、数字和专名",
        mib: 2293,
        local: false,
        links: &[(
            "Qwen3-ASR 1.7B · Apache 2.0",
            "https://huggingface.co/thieunv-asilla/sherpa-onnx-qwen3-asr-1.7B-int8",
        )],
    },
];

impl Pack {
    pub fn requires(&self) -> Option<&'static str> {
        match self.id {
            "asr-06" | "asr-17" => Some("voice"),
            "enhanced" => Some("llm"),
            _ => None,
        }
    }

    fn files(&self) -> impl Iterator<Item = (&'static String, &'static (String, String))> {
        let ids = if self.id == "voice" {
            &["stream", "sense"][..]
        } else {
            std::slice::from_ref(&self.id)
        };
        ids.iter().flat_map(|id| &FILES[*id])
    }

    pub fn installed(&self) -> bool {
        let dir = runtime();
        self.files().all(|(name, _)| dir.join(name).is_file())
            && match self.id {
                "llm" => dir.join("llama-b13171/llama-completion").is_file(),
                "enhanced" => dir.join("vulkan/llama-b13171/llama-completion").is_file(),
                _ => true,
            }
    }
}

fn verified(path: &Path, hash: &str) -> bool {
    path.is_file()
        && output(Command::new("sha256sum").arg(path))
            .is_ok_and(|s| s.split_whitespace().next() == Some(hash))
}

fn fetch(
    out: &Path,
    source: &Path,
    cached: Option<&Path>,
    url: &str,
    hash: &str,
    online: bool,
) -> Result<()> {
    fs::create_dir_all(out.parent().unwrap())?;
    if !source.is_symlink() && verified(source, hash) {
        if fs::hard_link(source, out).is_err() {
            fs::copy(source, out)?;
        }
    } else if let Some(file) = cached.filter(|p| p.is_file()) {
        fs::copy(file, out)?;
    } else if online {
        let status = Command::new("wget")
            .args([
                "--no-config",
                "--https-only",
                "--no-hsts",
                "-q",
                "--timeout=60",
                "--tries=2",
                "-O",
            ])
            .arg(out)
            .arg(url)
            .status()?;
        if !status.success() {
            return Err("下载中断，请检查网络和磁盘空间".into());
        }
    } else {
        return Err(format!("缺少文件 {}", out.file_name().unwrap().to_string_lossy()).into());
    }
    if !verified(out, hash) {
        return Err(format!("校验失败 {}", out.file_name().unwrap().to_string_lossy()).into());
    }
    if url.ends_with(".tar.gz") {
        let dir = out
            .parent()
            .unwrap()
            .join(if url.contains("vulkan") { "vulkan" } else { "" });
        fs::create_dir_all(&dir)?;
        output(
            Command::new("tar")
                .args(["--no-same-owner", "-xzf"])
                .arg(out)
                .arg("-C")
                .arg(dir),
        )?;
    }
    Ok(())
}

fn plan(ids: &[String], local: bool) -> Result<Vec<&'static Pack>> {
    if ids.is_empty() {
        return Err("请选择组件".into());
    }
    let mut selected = vec![];
    for id in ids {
        let pack = PACKS
            .iter()
            .find(|p| p.id == id && p.local == local)
            .ok_or("组件或安装方式无效")?;
        if let Some(dep) = pack.requires()
            && !ids.iter().any(|id| id == dep)
            && let Some(missing) = PACKS.iter().find(|p| p.id == dep && !p.installed())
        {
            return Err(format!("请先安装{}", missing.title).into());
        }
        selected.push(pack);
    }
    Ok(selected)
}

fn apply(ids: &[String], folder: Option<&Path>, mut progress: impl FnMut(String)) -> Result<()> {
    let _guard = lock()?;
    let temp = tempfile::tempdir_in(data())?;
    let packs = plan(ids, folder.is_some())?;
    let files = packs
        .iter()
        .flat_map(|p| p.files())
        .collect::<BTreeMap<_, _>>();
    let count = files.len();
    for (i, (name, (url, hash))) in files.into_iter().enumerate() {
        progress(format!("{}/{}  ·  {}", i + 1, count, name));
        let file =
            folder.map(|dir| dir.join(name.split_once('/').map_or(name.as_str(), |(_, f)| f)));
        fetch(
            &temp.path().join(name),
            &runtime().join(name),
            file.as_deref(),
            url,
            hash,
            folder.is_none(),
        )?;
    }
    let mut tx = Transaction::default();
    for entry in fs::read_dir(temp.path())? {
        let entry = entry?;
        tx.replace(runtime().join(entry.file_name()), Some(&entry.path()))?;
    }
    tx.0.clear();
    Ok(())
}

pub fn download(ids: &[String], progress: impl FnMut(String)) -> std::result::Result<(), String> {
    apply(ids, None, progress).map_err(|e| e.to_string())
}

pub fn import(id: &str, folder: &Path) -> std::result::Result<(), String> {
    apply(&[id.to_owned()], Some(folder), |_| {}).map_err(|e| e.to_string())
}

pub(super) fn stage(dir: &Path, args: &[String]) -> Result<()> {
    let has = |flag: &str| args.iter().any(|s| s == flag);
    let option = |flag: &str| {
        args.windows(2)
            .find(|v| v[0] == flag)
            .map(|v| v[1].as_str())
    };
    let cache = option("--cache").map(Path::new);
    let asr = option("--asr");
    if asr.is_some() && !matches!(asr, Some("qwen06" | "qwen17" | "both")) {
        return Err("请指定 qwen06、qwen17 或 both".into());
    }
    let base = !has("--keyboard-only") && !has("--context-only");
    let existing = runtime();
    fs::create_dir_all(dir)?;
    for pack in PACKS {
        let selected = match pack.id {
            "context" => {
                has("--context-only") || base && cache.is_some_and(|c| c.join("context").is_dir())
            }
            "voice" => base,
            "llm" => base && !has("--no-llm") && (asr.is_none() || has("--enhanced")),
            "enhanced" => has("--enhanced"),
            "asr-06" => matches!(asr, Some("qwen06" | "both")),
            "asr-17" => matches!(asr, Some("qwen17" | "both")),
            _ => false,
        };
        for (name, (url, hash)) in pack.files() {
            let source = existing.join(name);
            if !selected && !source.is_file() {
                continue;
            }
            let cached = cache.map(|p| p.join(name));
            println!("校验 {name}");
            fetch(
                &dir.join(name),
                &source,
                cached.as_deref(),
                url,
                hash,
                selected && !pack.local,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue() {
        let mut all = std::collections::HashSet::new();
        for pack in PACKS {
            assert!(!pack.links.is_empty());
            for (file, (url, sha)) in pack.files() {
                assert!(all.insert(file));
                assert!(url.starts_with("https://"));
                assert!(sha.len() == 64 && sha.bytes().all(|v| v.is_ascii_hexdigit()));
                assert!(
                    Path::new(file)
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_)))
                );
            }
            assert!(plan(&[pack.id.to_string()], !pack.local).is_err());
        }
        assert_eq!(all.len(), FILES.values().map(|g| g.len()).sum::<usize>());
    }

    #[test]
    fn reject_invalid_import() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bad");
        fs::write(&file, b"invalid").unwrap();
        let out = dir.path().join("stage/foo");
        assert!(fetch(&out, Path::new(""), Some(&file), "", "abc", false).is_err());
        assert!(fetch(&out, Path::new(""), None, "", "abc", false).is_err());
    }
}
