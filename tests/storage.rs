use qingyan::{config, samples, text};
use serde_json::json;
use std::{
    env, fs,
    process::Command,
    time::{Duration, SystemTime},
};

fn isolated(name: &str) -> bool {
    if env::var_os("QINGYAN_STORAGE_TEST").is_none() {
        let root = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .env("XDG_DATA_HOME", root.path())
            .env("XDG_CONFIG_HOME", root.path())
            .env("QINGYAN_STORAGE_TEST", root.path())
            .args(["--exact", name])
            .status()
            .unwrap();
        assert!(status.success());
        return false;
    }
    assert_eq!(
        config::data().parent().unwrap(),
        std::path::Path::new(&env::var_os("QINGYAN_STORAGE_TEST").unwrap())
    );
    assert!(!config::data().exists());
    true
}

#[test]
fn shared_learning() {
    if !isolated("shared_learning")
        || !std::path::Path::new("/usr/share/ibus-table/data/pinyin_table.txt.bz2").exists()
    {
        return;
    }
    let prefs = config::Settings::default();
    let mut learner = text::Learner::default();
    let proof = |old: &str, new: &str| {
        let mut field = text::Field::default();
        field.update("请处理", 3, 3);
        field.submit(new, Some(old.to_owned()));
        field.update(&format!("请处理{new}"), 5, 5).unwrap()
    };
    let flush = |learner: &mut text::Learner, expected: bool| {
        let path = config::data().join("word-habits.json");
        assert!(learner.pending());
        assert_ne!(path.exists(), expected);
        learner.flush();
        for _ in 0..100 {
            if path.exists() == expected {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("共享词未按预期更新")
    };
    learner.observe(proof("时间", "事件"), &prefs);
    assert!(!learner.pending());
    text::clear_habits().unwrap();
    learner.observe(proof("时间", "事件"), &prefs);
    assert!(!learner.pending());
    learner.observe(proof("时间", "事件"), &prefs);
    assert!(learner.pending());
    text::clear_habits().unwrap();
    learner.sync();
    assert!(!learner.pending());
    learner.observe(proof("时间", "事件"), &prefs);
    learner.observe(proof("时间", "事件"), &prefs);
    flush(&mut learner, true);
    assert_eq!(
        text::suggest("时间", &prefs, "请处理", "").as_deref(),
        Some("事件")
    );
    assert_eq!(text::suggest("时间", &prefs, "会议", ""), None);
    learner.observe(proof("事件", "时间"), &prefs);
    flush(&mut learner, false);
}

#[test]
fn retention() {
    if !isolated("retention") {
        return;
    }
    let dir = samples::directory().unwrap();
    let save = || {
        samples::save(
            &[0; 640],
            "试试青年输入法",
            "试试青年输入法",
            "试试轻言输入法",
            json!({}),
        )
        .unwrap()
    };
    let first = dir.join(save());
    assert_eq!(samples::entries(), std::slice::from_ref(&first));
    let wav = first.join("audio.wav");
    assert_eq!(fs::metadata(&wav).unwrap().len(), 684);
    text::remember("青年", "轻言").unwrap();
    assert_eq!(text::corrections()["青年"], "轻言");
    fs::File::open(wav)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(86401))
        .unwrap();
    fs::write(first.join("note"), "保留").unwrap();
    samples::prune(false);
    assert!(samples::entries().is_empty());
    assert!(first.join("note").is_file());
    for _ in 0..6 {
        save();
    }
    assert_eq!(samples::entries().len(), 5);
    assert_eq!(samples::totals()[env!("CARGO_PKG_VERSION")]["samples"], 7);
    samples::prune(true);
    assert!(samples::entries().is_empty());
}
