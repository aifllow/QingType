use super::*;
use serde_json::json;
use std::{env, process::Command, thread::sleep, time::Duration};

fn pack(id: &str, version: u32, word: &str, weight: u8) -> (Item, Vec<u8>) {
    let bytes = serde_json::to_vec(&json!({
        "version":version, "supplement":{"shijian":[word,weight]},
        "sources":[{"name":"test","url":"https://example.org/","license":"MIT","sha256":"b".repeat(64)}]
    })).unwrap();
    let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha256, &bytes).unwrap();
    (
        Item {
            id: id.into(),
            name: "测试".into(),
            version,
            count: 1,
            size: bytes.len(),
            sha256: hash.to_string(),
        },
        bytes,
    )
}

#[test]
fn industry() {
    let Some(root) = env::var_os("QINGYAN_INDUSTRY_TEST") else {
        let temp = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("XDG_DATA_HOME", temp.path())
            .env("XDG_CACHE_HOME", temp.path())
            .env("QINGYAN_INDUSTRY_TEST", temp.path())
            .args(["--exact", "install::industry::tests::industry"])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    };
    let dir = Path::new(&root);
    assert_eq!(config::data().parent(), Some(dir));
    assert!(!config::data().exists());
    assert_eq!(sync().unwrap(), 0);
    assert!(lookup("shijian").is_empty());
    assert!(list().unwrap().is_empty());
    let (info, bytes) = pack("task", 1, "事件", 50);
    fs::create_dir(dir.join("task")).unwrap();
    fs::write(dir.join(info.remote()), &bytes).unwrap();
    fs::write(dir.join(CATALOG), serde_json::to_vec(&[&info]).unwrap()).unwrap();
    install(dir, "task").unwrap();
    assert_eq!(lookup("shijian"), [("事件".into(), 50)]);
    configure("task", Some(false)).unwrap();
    assert!(lookup("shijian").is_empty());
    assert_eq!(sync().unwrap(), 0);
    let (next, next_bytes) = pack("task", 2, "实践", 60);
    assert!(!store(next.clone(), &next_bytes, true).unwrap());
    configure("task", Some(true)).unwrap();
    assert!(store(next.clone(), &bytes, false).is_err());
    assert_eq!(lookup("shijian"), [("事件".into(), 50)]);
    store(next, &next_bytes, true).unwrap();
    assert!(!info.path().exists());
    assert!(store(info, &bytes, false).is_err());
    assert_eq!(lookup("shijian"), [("实践".into(), 60)]);
    for (id, name, score) in [
        ("time", "时间", 90),
        ("food", "食间", 30),
        ("math", "时间", 96),
        ("event", "事件", 80),
    ] {
        let (item, bytes) = pack(id, 1, name, score);
        store(item, &bytes, false).unwrap();
    }
    assert_eq!(
        lookup("shijian"),
        [
            ("时间".into(), 96),
            ("事件".into(), 80),
            ("实践".into(), 60)
        ]
    );
    let mut other = installed().unwrap();
    other.get_mut("math").unwrap().enabled = false;
    config::write(&state(), &other).unwrap();
    sleep(Duration::from_millis(800));
    assert_eq!(lookup("shijian")[0].1, 90);
    other.get_mut("math").unwrap().enabled = true;
    config::write(&state(), &other).unwrap();
    let start = Instant::now();
    while lookup("shijian")[0].1 != 96 {
        assert!(start.elapsed() < Duration::from_secs(4));
        sleep(Duration::from_millis(20));
    }
    for p in other.values() {
        configure(&p.info.id, None).unwrap();
        assert!(!p.info.path().exists());
    }
    assert!(lookup("shijian").is_empty());
}

#[test]
fn rejects_bad_catalogs() {
    let (mut bad, _) = pack("../bad", 1, "时间", 80);
    assert!(parse(&serde_json::to_vec(&[&bad]).unwrap()).is_err());
    bad.id = "good".into();
    assert!(parse(&serde_json::to_vec(&[&bad, &bad]).unwrap()).is_err());
    bad.size = MAX_BYTES + 1;
    assert!(parse(&serde_json::to_vec(&[&bad]).unwrap()).is_err());
    let (bad, bytes) = pack("test", 1, "x", 10);
    assert!(bad.decode(&bytes).is_err());
}

#[test]
fn prefer_the_longest_unambiguous_term() {
    fn pack(code: &str, word: &str) -> Table {
        let mut table = Table::default();
        table.push(code, word, 50);
        table.index();
        table
    }
    let hint = "yuan zi li you hong ping guo shu ma";
    let mut packs = Packs::new();
    assert_eq!(find_term(&packs, hint, 9), None);
    packs.insert("a".into(), pack("pingguoshu", "苹果树"));
    assert_eq!(find_term(&packs, hint, 9), Some((5, "苹果树".into())));
    assert_eq!(find_term(&packs, hint, 8), None);
    assert_eq!(find_term(&packs, "ping guo shu he ping guo shu", 7), None);
    packs.insert("b".into(), pack("pingguoshu", "苹果书"));
    assert_eq!(find_term(&packs, hint, 9), None);
    packs.insert("c".into(), pack("hongpingguoshu", "红苹果树"));
    assert_eq!(find_term(&packs, hint, 9), Some((4, "红苹果树".into())));
}
