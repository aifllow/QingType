use super::{reminder, update};
use crate::{
    config::{self, Settings},
    text::lexicon::{self, MAX_BYTES},
};
use serde::Deserialize;
use std::{fs::File, path::Path};

pub(super) const ROOT: &str =
    "https://raw.githubusercontent.com/aifllow/QingType/lexicon-stable/lexicon/v2";
const STAMP: &str = "lexicon-v2-check.json";
const INVALID: &str = "词库校验失败，保留原版";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    size: usize,
    sha256: String,
}

fn download(
    current: u32,
    get: impl Fn(&str, usize) -> Result<Vec<u8>, String>,
) -> Result<Option<(u32, Vec<u8>)>, String> {
    let metadata = get("latest.json", 4096)?;
    let info: Manifest = serde_json::from_slice(&metadata).map_err(|_| INVALID)?;
    if info.version == 0
        || !(1..=MAX_BYTES).contains(&info.size)
        || info.sha256.len() != 64
        || !info.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(INVALID.into());
    }
    if info.version <= current {
        return Ok(None);
    }
    let bytes = get(&format!("{}.json", info.version), info.size)?;
    let digest =
        glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &bytes).ok_or(INVALID)?;
    if bytes.len() != info.size || !digest.eq_ignore_ascii_case(&info.sha256) {
        return Err(INVALID.into());
    }
    Ok(Some((info.version, bytes)))
}

pub fn local(dir: &Path) -> Result<(u32, Vec<u8>), String> {
    download(0, |name, limit| {
        let file = File::open(dir.join(name)).map_err(|e| format!("{name} · {e}"))?;
        update::bounded(file, limit as u64).map_err(|_| INVALID.to_owned())
    })?
    .ok_or_else(|| INVALID.into())
}

pub(crate) fn due() -> bool {
    reminder::stale(STAMP)
}

pub fn sync(automatic: bool) -> Result<bool, String> {
    let consent = || {
        if automatic && !Settings::load().check_updates {
            return Err("已关闭自动更新");
        }
        Ok(())
    };
    let next = download(lexicon::current().version, |file, limit| {
        consent()?;
        update::fetch(&format!("{ROOT}/{file}"), limit as u64, "30")
    })?;
    let changed = match next {
        Some((version, bytes)) => {
            consent()?;
            lexicon::install(&bytes, version)?
        }
        None => false,
    };
    if automatic {
        let _ = super::industry::sync();
    }
    let _ = config::write(&reminder::cache(STAMP), &lexicon::current().version);
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_lexicon() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("lexicon/v2");
        let (version, bytes) = local(&root).unwrap();
        let latest = root
            .read_dir()
            .unwrap()
            .filter_map(|entry| {
                let name = entry.unwrap().file_name();
                name.to_str()?.strip_suffix(".json")?.parse::<u32>().ok()
            })
            .max();
        assert_eq!(latest, Some(version), "请重新生成 lexicon/latest.json");
        assert_eq!(lexicon::parse(&bytes, version).unwrap().version, version);
    }

    #[test]
    fn only_newer_verified_data() {
        let pack = b"sample";
        let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, pack).unwrap();
        let check = |current, size, bytes: &[u8]| {
            download(current, |name, limit| {
                if name == "latest.json" {
                    let meta =
                        serde_json::json!({"version": 5, "size": size, "sha256": hash.as_str()});
                    return Ok(meta.to_string().into_bytes());
                }
                assert_eq!(name, "5.json");
                assert_eq!(limit, pack.len());
                Ok(bytes.to_vec())
            })
        };
        for current in [5, 6] {
            assert!(check(current, pack.len(), b"").unwrap().is_none());
        }
        assert!(check(4, MAX_BYTES + 1, pack).is_err());
        assert!(check(4, pack.len(), b"tamper").is_err());
        assert!(check(4, pack.len(), b"").is_err());
        assert_eq!(check(4, pack.len(), pack).unwrap().unwrap().1, pack);
    }
}
