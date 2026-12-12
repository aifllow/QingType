use qingyan::text::{lexicon, rank};
use serde_json::{Value, json};
use std::{env, fs, io::Write, path::Path};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn write(path: &Path, bytes: &[u8]) -> Result {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}

fn compile(seed: &Path, version: u32, data: &str, model: Option<&str>) -> Result<Vec<u8>> {
    let mut pack: Value = serde_json::from_slice(&fs::read(seed)?)?;
    let mut source: Value = serde_json::from_slice(&fs::read(data)?)?;
    let mut added: Value = serde_json::from_str(include_str!("words/entries.json"))?;
    pack["phrases"]
        .as_object_mut()
        .unwrap()
        .append(added["phrases"].as_object_mut().ok_or("缺少短语")?);
    pack["groups"]
        .as_array_mut()
        .unwrap()
        .append(added["groups"].as_array_mut().ok_or("缺少专名组")?);
    pack["version"] = json!(version);
    for field in ["collocations", "supplement", "sources"] {
        pack[field] = source[field].take();
    }
    pack["groups"].as_array_mut().unwrap().extend(
        source["groups"]
            .as_array()
            .ok_or("缺少领域词")?
            .iter()
            .cloned(),
    );
    let mut dict = rank::Dictionary::new();
    for (word, weight) in source["words"].as_object().ok_or("缺少英文表")? {
        dict.entry(rank::key(word))
            .or_default()
            .push((word.clone(), serde_json::from_value(weight.clone())?));
    }
    pack["dictionary"] = json!(dict);
    if let Some(file) = model {
        let values: Value = serde_json::from_slice(&fs::read(file)?)?;
        pack["model"] = values["model"].clone();
        pack["sources"]
            .as_array_mut()
            .unwrap()
            .push(values["source"].clone());
    }
    Ok(serde_json::to_vec(&pack)?)
}

fn main() -> Result {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("lexicon/v2");
    let args: Vec<_> = env::args().skip(1).collect();
    let version: u32 = args.first().ok_or("请指定词库版本号")?.parse()?;
    let output = dir.join(format!("{version}.json"));
    let bytes = match args.len() {
        1 => fs::read(&output)?,
        2 | 3 => compile(
            &dir.join("../1.json"),
            version,
            &args[1],
            args.get(2).map(String::as_str),
        )?,
        _ => return Err("用法　lexicon 版本 [词表.json [排序模型.json]]".into()),
    };
    let pack = lexicon::parse(&bytes, version)?;
    let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &bytes)
        .ok_or("无法计算词库摘要")?;
    let manifest = json!({"version":version,"size":bytes.len(),"sha256":hash.as_str()});
    if args.len() > 1 {
        write(&output, &bytes)?;
    }
    write(
        &dir.join("latest.json"),
        format!("{manifest:#}\n").as_bytes(),
    )?;
    println!(
        "词库 {version} · {} 字节 · {} 个补充词",
        bytes.len(),
        pack.supplement.len()
    );
    Ok(())
}
