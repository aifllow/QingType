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
    repair_and_update();
}

fn repair_and_update() {
    assert!(claim());
    assert!(!claim());
    let (a, bytes) = pack("task", 1, "事件", 50);
    let (b, old) = pack("time", 1, "实践", 30);
    let (next, new) = pack("time", 2, "时间", 90);
    store(a.clone(), &bytes, false).unwrap();
    store(b, &old, false).unwrap();
    let mut broken = bytes.clone();
    broken[0] ^= 1;
    fs::write(a.path(), &broken).unwrap();
    assert_eq!(list().unwrap().iter().filter(|r| r.broken).count(), 1);
    let serve = |repair: bool| {
        sync_from(|name, _| match name {
            CATALOG => Ok(serde_json::to_vec(&[&a, &next]).unwrap()),
            "task/1.json" if repair => Ok(bytes.clone()),
            "task/1.json" => Ok(broken.clone()),
            "time/2.json" => Ok(new.clone()),
            _ => panic!("意外请求 {name}"),
        })
    };
    assert!(serve(false).is_err());
    assert!(!reminder::cache(CHECK).exists());
    assert_eq!(installed().unwrap()["time"].info.version, 2);
    let (conflict, _) = pack("task", 1, "石碱", 50);
    assert!(
        sync_from(|name, _| {
            assert_eq!(name, CATALOG);
            Ok(serde_json::to_vec(&[&conflict, &next]).unwrap())
        })
        .is_err()
    );
    assert!(!reminder::cache(CHECK).exists());
    assert_eq!(serve(true).unwrap(), 1);
    assert!(reminder::cache(CHECK).exists());
    assert_eq!(fs::read(a.path()).unwrap(), bytes);
    assert!(list().unwrap().iter().all(|r| !r.broken));
    assert_eq!(serve(true).unwrap(), 0);
    configure("task", Some(false)).unwrap();
    fs::remove_file(a.path()).unwrap();
    assert_eq!(serve(true).unwrap(), 0);
    assert!(!a.path().exists());
    Settings::update(|p| {
        p.check_updates = false;
        Ok(())
    })
    .unwrap();
    assert_eq!(sync_from(|_, _| panic!("已关闭自动更新")).unwrap(), 0);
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
    let both = "ping guo shu he ping guo shu";
    assert!(loses(&packs, both, "苹果树和苹果书", "苹果书和苹果书"));
    assert!(loses(&packs, both, "苹果树和苹果书", "苹果树和苹果树"));
    assert!(!loses(&packs, both, "苹过树和苹果书", "苹果树和苹果书"));
    packs.insert("c".into(), pack("hongpingguoshu", "红苹果树"));
    packs.insert(
        "long".into(),
        pack("zhonghuarenmingongheguominfa", "中华人民共和国民法"),
    );
    assert!(loses(
        &packs,
        "zhong hua ren min gong he guo min fa",
        "中华人民共和国民法",
        "中华人民共和国民发"
    ));
    assert_eq!(find_term(&packs, hint, 9), Some((4, "红苹果树".into())));
}
