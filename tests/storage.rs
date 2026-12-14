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
fn settings_transactions() {
    if !isolated("settings_transactions") {
        return;
    }
    use config::Settings;
    use std::sync::mpsc;

    let (ready, start) = mpsc::channel();
    let (done, wait) = mpsc::channel();
    let editor = std::thread::spawn(move || {
        Settings::update(|p| {
            p.learn = false;
            p.phrases.insert("shfg".into(), "稍后发给你".into());
            ready.send(()).unwrap();
            let _ = wait.recv_timeout(Duration::from_millis(100));
            Ok(())
        })
    });
    start.recv().unwrap();
    Settings::update(|p| {
        p.mode = "full".into();
        Ok(())
    })
    .unwrap();
    let _ = done.send(());
    editor.join().unwrap().unwrap();
    let p = Settings::load();
    assert_eq!(p.mode, "full");
    assert!(!p.learn);
    assert_eq!(p.phrases["shfg"], "稍后发给你");

    let file = config::data().join("settings.json");
    let before = fs::read(&file).unwrap();
    assert!(
        Settings::update(|p| {
            p.phrases.clear();
            Err("取消".into())
        })
        .is_err()
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    fs::write(&file, "{").unwrap();
    assert!(Settings::update(|_| Ok(())).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "{");
}

fn flush(learner: &mut text::Learner, expected: bool) {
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
fn learned_spelling() {
    if !isolated("learned_spelling") {
        return;
    }
    let proof = |left: &str| {
        let mut field = text::Field::default();
        let i = left.chars().count();
        let s = format!("{left} Pythn");
        field.update(left, i, i);
        field.submit(" Pythn", None);
        field.update(&s, i + 6, i + 6);
        field.update(&s, i, i + 6);
        field.submit(" Python", None);
        field
            .update(&format!("{left} Python"), i + 7, i + 7)
            .unwrap()
    };
    let mut prefs = config::Settings {
        learn: false,
        ..Default::default()
    };
    let mut learner = text::Learner::default();
    learner.observe(proof("请安装"), &prefs);
    prefs.learn = true;
    for left in ["密码，安装", "会议", "请安装"] {
        learner.observe(proof(left), &prefs);
        assert!(!learner.pending());
    }
    let mut field = text::Field::default();
    field.update("", 0, 0);
    field.submit("运行 Python", Some("运行Pythn".into()));
    let corrected = field.update("运行 Python", 9, 9).unwrap();
    learner.observe(corrected, &prefs);
    assert!(learner.pending());
    learner.observe(proof("安装"), &prefs);
    learner.observe(proof("使用"), &prefs);
    flush(&mut learner, true);
    let path = config::data().join("word-habits.json");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved, json!({"rows":[["Pythn", "Python", "tool", 4]]}));
    let suggest = |left: &str, prefs: &config::Settings| text::suggest("Pythn", prefs, left, "");
    assert_eq!(suggest("安装", &prefs).as_deref(), Some("Python"));
    assert_eq!(suggest("会议", &prefs), None);
    assert_eq!(suggest("密码，安装", &prefs), None);
    let mut keyboard = qingyan::keyboard::Composer::new(prefs.clone()).unwrap();
    for word in ["Pythn", "pythn"] {
        compose(&mut keyboard, "安装", word);
        assert_eq!(keyboard.choices[0].text, "Python");
        assert_eq!(keyboard.choices[1].text, word);
        compose(&mut keyboard, "会议", word);
        assert_ne!(keyboard.choices[0].text, "Python");
    }
    prefs.shared_learning = false;
    assert_eq!(suggest("安装", &prefs), None);
    prefs.shared_learning = true;
    prefs.glossary.insert(
        "py".into(),
        config::Entry {
            name: "PYTHON".into(),
            ..Default::default()
        },
    );
    assert_eq!(suggest("安装", &prefs), None);
    prefs.glossary.clear();
    let version = text::lexicon::current().version + 1;
    let pack = json!({"version":version, "groups":[{"names":["Pythn"],"cues":["安装"]}]});
    assert!(text::lexicon::install(pack.to_string().as_bytes(), version).unwrap());
    assert_eq!(suggest("安装", &prefs), None);
    text::forget_habit("Pythn", "Python").unwrap();
    assert!(text::habits().is_empty());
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

#[test]
fn lexicon_update() {
    if !isolated("lexicon_update") {
        return;
    }
    use qingyan::{keyboard::Composer, text::lexicon};
    let prefs = config::Settings {
        spacing: false,
        learn: false,
        semantic: false,
        ..Default::default()
    };
    let mut composer = Composer::new(prefs.clone()).unwrap();
    let mut first = |code: &str| {
        composer.clear();
        for key in code.as_bytes() {
            composer.edit(&(*key as char).to_string());
        }
        composer.choices.first().unwrap().text.clone()
    };
    let original = lexicon::current().version;
    let version = original + 1;
    let pack = json!({
        "version": version,
        "groups": [{"names":["LumaDesk", "LumaTask"], "cues":["工作台"], "aliases":{"lum disk":"LumaDesk"}}],
        "phrases":{"xingyunban":"星云板"}
    });
    assert_ne!(first("lumadesk"), "LumaDesk");
    let bytes = pack.to_string();
    assert!(lexicon::install(bytes.as_bytes(), version).unwrap());
    assert_eq!(first("lumadesk"), "LumaDesk");
    assert_eq!(first("xingyunban"), "星云板");
    assert_eq!(first("xkyybj"), "星云板");
    let smart = |s| text::smart(s, &prefs, "", "");
    assert_eq!(smart("打开 LumDesk 工作台"), "打开 LumaDesk 工作台");
    assert_eq!(smart("打开 lum disk 工作台"), "打开 LumaDesk 工作台");
    assert_eq!(smart("打开 lum disk"), "打开 lum disk");
    assert_eq!(smart("打开 LumaDask 工作台"), "打开 LumaDask 工作台");
    assert!(!lexicon::install(bytes.as_bytes(), version).unwrap());
    assert!(!lexicon::install(include_bytes!("../lexicon/1.json"), 1).unwrap());
    assert!(lexicon::install(bytes.as_bytes(), version + 1).is_err());
    for bad in [
        json!({"names":["LumaDesk", "lumadesk"],"cues":["工作台"]}),
        json!({"names":["LumaDesk"],"cues":[]}),
        json!({"names":["LumaDesk"],"cues":["工作台"], "aliases":{"lum disk":"UNKNOWN"}}),
        json!({"names":["Bad/name"],"cues":["工作台"]}),
    ] {
        let invalid = json!({"version":version+1,"groups":[bad]});
        assert!(lexicon::install(invalid.to_string().as_bytes(), version + 1).is_err());
    }
    let path = config::data().join("lexicon-v2.json");
    assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    fs::write(&path, b"{").unwrap();
    for _ in 0..150 {
        if lexicon::current().version != version {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(lexicon::current().version, original);
    assert_ne!(first("lumadesk"), "LumaDesk");
}

fn compose(c: &mut qingyan::keyboard::Composer, left: &str, code: &str) {
    c.clear();
    c.break_context();
    c.begin_context(left, "");
    for key in code.chars() {
        c.edit(&key.to_string());
    }
}

#[test]
fn daily_corrections() {
    if !isolated("daily_corrections")
        || !std::path::Path::new("/usr/share/ibus-table/data/pinyin_table.txt.bz2").exists()
    {
        return;
    }
    let prefs = config::Settings {
        spacing: false,
        semantic: false,
        correct: false,
        ..Default::default()
    };
    let mut keyboard = qingyan::keyboard::Composer::new(prefs.clone()).unwrap();
    let mut learner = text::Learner::default();
    let path = config::data().join("word-habits.json");
    for stage in 0..2 {
        for left in ["我在背", "他在背"] {
            compose(&mut keyboard, left, "gushi");
            let pick = keyboard
                .choices
                .iter()
                .position(|c| c.text == "古诗")
                .unwrap();
            if stage == 0 {
                assert!(pick > 1);
            } else {
                assert_eq!(pick, 1);
            }
            let first = keyboard.choices[0].text.clone();
            assert_eq!(first, "故事");
            let chosen = keyboard.select(pick).unwrap();
            let mut field = text::Field::default();
            field.update(left, 3, 3);
            field.submit(&chosen, Some(first));
            let proof = field.update(&format!("{left}{chosen}"), 5, 5).unwrap();
            learner.observe(proof, &prefs);
        }
        assert!(learner.pending());
        learner.flush();
        for _ in 0..100 {
            if fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .is_some_and(|v| v["rows"][0][3] == 2 * (stage + 1))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("在背"));
    for left in ["我们在听", "密码补充，在背", "变量名为在背", "老师在背"] {
        compose(&mut keyboard, left, "gushi");
        assert_eq!(keyboard.choices[0].text, "故事");
    }
    for code in ["gushi", "guui"] {
        compose(&mut keyboard, "我在背", code);
        assert_eq!(keyboard.choices[0].text, "古诗");
        assert_eq!(keyboard.choices[1].text, "故事");
    }
    keyboard.prefs.shared_learning = false;
    compose(&mut keyboard, "我在背", "gushi");
    assert_eq!(keyboard.choices[0].text, "故事");
    keyboard.prefs.shared_learning = true;
    compose(&mut keyboard, "我在背", "gushi");
    assert!(keyboard.forget());
    assert!(text::habits().is_empty());
    assert!(!path.exists());
    assert_eq!(keyboard.choices[0].text, "故事");
}
