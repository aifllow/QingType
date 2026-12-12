use qingyan::text::lexicon;
use std::{env, fs, io::Write, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("lexicon");
    let version: u32 = env::args().nth(1).ok_or("请指定词库版本号")?.parse()?;
    let bytes = fs::read(dir.join(format!("{version}.json")))?;
    lexicon::parse(&bytes, version)?;
    let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &bytes)
        .ok_or("无法计算词库摘要")?;
    let manifest = serde_json::json!({
        "version": version, "size": bytes.len(), "sha256": hash.as_str()
    });
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    writeln!(file, "{manifest:#}")?;
    file.persist(dir.join("latest.json"))?;
    println!(
        "已生成 lexicon/latest.json · 词库 {version} · {} 字节",
        bytes.len()
    );
    Ok(())
}
