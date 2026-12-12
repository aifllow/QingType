use crate::config::{data, lock, read, write};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::PathBuf,
    time::SystemTime,
};

const FILES: [&str; 2] = ["audio.wav", "result.json"];
const METRICS: &str = "voice-metrics.json";
const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn directory() -> io::Result<PathBuf> {
    let root = data().join("voice-tests");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&root)?;
    let meta = root.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other("请检查联测目录权限"));
    }
    Ok(root)
}
fn list() -> Vec<(SystemTime, PathBuf)> {
    let Ok(dir) = directory().and_then(fs::read_dir) else {
        return vec![];
    };
    let pattern = regex::Regex::new(
        r"^test-[0-9]{8}-[0-9]{6}-[0-9a-f]{6}(?:[0-9a-f]{2}(-[0-9a-f]{4}){3}-[0-9a-f]{12})?$",
    )
    .unwrap();
    let mut rows = vec![];
    for entry in dir.flatten() {
        if !entry.file_type().is_ok_and(|ty| ty.is_dir())
            || !pattern.is_match(&entry.file_name().to_string_lossy())
        {
            continue;
        }
        let p = entry.path();
        if let Some(t) = FILES
            .iter()
            .filter_map(|file| p.join(file).symlink_metadata().ok()?.modified().ok())
            .min()
        {
            rows.push((t, p))
        }
    }
    rows.sort_unstable_by(|a, b| b.cmp(a));
    rows
}
pub fn entries() -> Vec<PathBuf> {
    list().into_iter().map(|(_, p)| p).collect()
}
pub fn prune(clear: bool) {
    let Ok(_lock) = lock() else { return };
    for (i, (time, p)) in list().into_iter().enumerate() {
        if clear || i >= 5 || time.elapsed().is_ok_and(|d| d.as_secs() >= 86400) {
            for file in FILES {
                let _ = fs::remove_file(p.join(file));
            }
            let _ = fs::remove_dir(p);
        }
    }
}
pub fn totals() -> Value {
    read(&data().join(METRICS)).unwrap_or_default()
}
pub fn clear_totals() -> Result<(), String> {
    let _lock = lock().map_err(|e| e.to_string())?;
    write(&data().join(METRICS), &json!({})).map_err(|e| e.to_string())
}
fn count(ms: u64, editing: &Value) -> io::Result<()> {
    let path = data().join(METRICS);
    let mut all: Value = read(&path)?;
    if all.is_null() {
        all = json!({})
    }
    if !all.is_object() || (!all[VERSION].is_null() && !all[VERSION].is_object()) {
        return Err(io::Error::other("统计文件格式错误"));
    }
    let row = &mut all[VERSION];
    let mut add =
        |key: &str, n: u64| row[key] = json!(row[key].as_u64().unwrap_or(0).saturating_add(n));
    add("samples", 1);
    add("audio_ms", ms);
    if let Some(score) = editing["score"].as_object() {
        add("graded", 1);
        for k in ["chars", "errors", "expected", "proposed", "matched"] {
            add(k, score.get(k).and_then(Value::as_u64).unwrap_or(0))
        }
    }
    for (timer, key) in [
        ("first_text_seconds", "first"),
        ("preview_delay_seconds", "preview"),
        ("seconds", "edit"),
    ] {
        if let Some(s) = editing[timer]
            .as_f64()
            .filter(|s| (0.0..=3600.).contains(s))
        {
            add(&format!("{key}s"), 1);
            add(&format!("{key}_ms"), (s * 1000.).round() as u64);
        }
    }
    write(&path, &all)
}
fn wave(out: &mut File, pcm: &[u8]) -> io::Result<()> {
    let n = pcm.len() as u32;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + n).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    for v in [16u32, 0x10001, 16000, 32000, 0x100002] {
        out.write_all(&v.to_le_bytes())?
    }
    out.write_all(b"data")?;
    out.write_all(&n.to_le_bytes())?;
    out.write_all(pcm)
}
pub fn save(
    pcm: &[u8],
    raw: &str,
    preview: &str,
    final_text: &str,
    editing: Value,
) -> Result<String, String> {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 32000 * 601 {
        return Err("录音无效".into());
    }
    let save_sample = || -> io::Result<String> {
        let _lock = lock()?;
        let dir = directory()?;
        let tmp = tempfile::tempdir_in(&dir)?;
        let stamp = glib::DateTime::now_local()
            .and_then(|t| t.format("%Y%m%d-%H%M%S"))
            .map_err(io::Error::other)?;
        let name = format!("test-{stamp}-{}", &glib::uuid_string_random()[..6]);
        let record = json!({
            "sample": name,
            "version": VERSION,
            "asr": raw,
            "preview": preview,
            "final": final_text,
            "seconds": pcm.len() as f64 / 32000.,
            "editing": editing,
        });
        wave(&mut File::create_new(tmp.path().join(FILES[0]))?, pcm)?;
        write(&tmp.path().join(FILES[1]), &record)?;
        fs::rename(tmp.path(), dir.join(&name))?;
        let _ = count(pcm.len() as u64 / 32, &editing);
        Ok(name)
    };
    let name = save_sample().map_err(|e| e.to_string())?;
    prune(false);
    Ok(name)
}
