use super::*;
use std::fs;
use tempfile::TempDir;

fn sandbox(correct: bool) -> (TempDir, Composer) {
    let dir = tempfile::tempdir().unwrap();
    let prefs = Settings {
        correct,
        semantic: false,
        use_context: false,
        ..Settings::default()
    };
    let c = Composer::open(prefs, dir.path()).unwrap();
    (dir, c)
}

fn stored(dir: &TempDir) -> Vec<u8> {
    let mut bytes = fs::read(dir.path().join("choices.json.sqlite3")).unwrap();
    let log = dir.path().join("choices.json.sqlite3-wal");
    if log.exists() {
        bytes.extend(fs::read(log).unwrap());
    }
    bytes
}

fn type_keys(c: &mut Composer, keys: &str) {
    for key in keys.as_bytes().chunks(1) {
        c.edit(std::str::from_utf8(key).unwrap());
    }
    assert_eq!(c.raw(), keys);
}

#[test]
fn mixed_names_and_boundaries() {
    let (_dir, mut c) = sandbox(false);
    for (keys, word) in [
        ("woysRustxpddma", "我用 Rust 写代码"),
        ("woyongRustxiedaima", "我用 Rust 写代码"),
        ("woyongpython3xiedaima", "我用 Python3 写代码"),
        ("mafanbangwobashujufageiwo", "麻烦帮我把数据发给我"),
        ("wozenmequbashizhan", "我怎么去巴士站"),
        ("woyongbashjiaoben", "我用 Bash 脚本"),
        ("yongBashxiejiaoben", "用 Bash 写脚本"),
        ("woyongGitHubDesktop", "我用 GitHubDesktop"),
    ] {
        c.break_context();
        type_keys(&mut c, keys);
        assert_eq!(c.select(0).as_deref(), Some(word), "{keys}");
    }
    c.prefs.use_context = true;
    c.begin_context("我用", "写代码");
    type_keys(&mut c, "Python");
    assert_eq!(c.view(true).text, " Python ");
    assert_eq!(c.view(true).start, 1);
    assert_eq!(c.select(0).unwrap(), " Python ");
    c.begin_context("/tmp/中文", "文件");
    type_keys(&mut c, "Python");
    assert_eq!(c.select(0).unwrap(), "Python");
}

#[test]
fn periods_preserve_chinese_and_addresses() {
    let (_dir, mut c) = sandbox(true);
    for raw in ["han", "dan", "sun", "long", "nihao", "www", "http"] {
        type_keys(&mut c, raw);
        assert_eq!(
            c.starts_literal('.'),
            matches!(raw, "www" | "http"),
            "{raw}"
        );
        assert_eq!(c.starts_literal(':'), raw == "http", "{raw}");
        c.clear();
    }
    if std::path::Path::new("/usr/share/dict/american-english").exists() {
        type_keys(&mut c, "abc");
        assert!(c.starts_literal('1'));
        c.clear();
        type_keys(&mut c, "jane");
        assert!(c.starts_literal('.'));
    }
}

#[test]
fn edit_raw_even_when_previewed() {
    let (_dir, mut c) = sandbox(false);
    for (raw, left) in [
        ("nihaoPython3", "nihao"),
        ("woyongGitHubDesktop", "woyong"),
        ("woyongRustxiedaima", "woyongRustxiedai"),
        ("xi'an", "xi'"),
        ("nihaoshijie", "nihaoshi"),
        ("nihcuijp", "nihcui"),
        ("bashou", "ba"),
    ] {
        c.clear();
        type_keys(&mut c, raw);
        c.by_syllable("Left");
        assert_eq!(c.cursor, left.len(), "{raw}");
        c.by_syllable("Right");
        assert_eq!(c.cursor, raw.len(), "{raw}");
        c.by_syllable("BackSpace");
        assert_eq!(c.raw(), left);
    }
    c.clear();
    type_keys(&mut c, "shi");
    let first: Vec<_> = c.choices.iter().take(10).map(|c| c.text.clone()).collect();
    for _ in 0..5 {
        c.move_by(5);
    }
    assert!(c.pos >= 20);
    assert_eq!(
        first,
        c.choices
            .iter()
            .take(10)
            .map(|c| c.text.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(candidate_index(7, 2), Some(7));
    assert_eq!(candidate_index(7, 7), Some(7));
    assert_eq!(candidate_index(7, 10), None);
    assert_eq!(abbreviate("一二三四五六七八九十", 14), "一二三…八九十");
}

#[test]
fn long_windows_and_native_selection() {
    let (_dir, mut c) = sandbox(false);
    let keys = "nihcuijp".repeat(MAX_KEYS / 8);
    c.keys = keys.clone();
    c.cursor = keys.len();
    c.refresh();
    assert_eq!(c.view(true).text, "你好世界".repeat(MAX_KEYS / 8));
    c.edit("a");
    c.edit("Left");
    assert_eq!(c.view(true).text, keys);
    assert_eq!(c.cursor, MAX_KEYS - 1);
    c.clear();
    let sentence = "jbtmzcuhjkgogsyrdeuihzkjjmhfdorfzdpcbuhdyzjigehdzizdccdiuhfhfgvg";
    type_keys(&mut c, sentence);
    let expected = "今天早上经过公园的时候看见很多人在跑步还有几个孩子在草地上放风筝";
    assert_eq!(c.choices[0].text, expected);
    let pos = c
        .choices
        .iter()
        .position(|item| item.text == "今天")
        .unwrap();
    assert!(c.select(pos).is_none());
    assert_eq!(c.raw(), sentence);
    assert_eq!(c.prefix(), "今天");
    assert_eq!(c.select(0).unwrap(), expected);
}

#[test]
fn corrections_never_learn_or_change_raw_keys() {
    let (dir, mut c) = sandbox(true);
    for (raw, corrected, expected) in [
        ("mingtianxaiwu", "mingtianxiawu", "明天下午"),
        ("jintiam", "jintian", "今天"),
        ("xitongsezhi", "xitongshezhi", "系统设置"),
        ("nihaoo", "nihao", "你好"),
        ("nihcujip", "nihcuijp", "你好世界"),
        ("uurufz", "uurufa", "输入法"),
        ("uurfa", "uurufa", "输入法"),
        ("uurrufa", "uurufa", "输入法"),
        (
            "qingquerenhuiyishijina",
            "qingquerenhuiyishijian",
            "请确认会议时间",
        ),
    ] {
        type_keys(&mut c, raw);
        let idx = c
            .choices
            .iter()
            .take(PAGE)
            .position(|x| x.corrected == corrected)
            .unwrap_or_else(|| panic!("{raw}: {:?}", c.choices));
        assert_eq!(c.select(idx).unwrap(), expected);
    }
    for (raw, word) in [
        ("dcjxgeiwofaxiaoxi", "到家给我发消息"),
        ("zhoumoqunawj", "周末去哪玩"),
    ] {
        type_keys(&mut c, raw);
        let idx = c
            .choices
            .iter()
            .take(PAGE)
            .position(|x| x.text == word)
            .unwrap();
        assert!(idx > 0);
        assert!(c.choices[idx].corrected.contains('\''));
        assert_eq!(c.select(idx).unwrap(), word);
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn corrections_follow_context_and_can_be_forgotten() {
    let (dir, mut c) = sandbox(false);
    type_keys(&mut c, "womenchulishijian");
    assert_eq!(c.select(1).unwrap(), "我们处理事件");
    c.memory = Memory::new(dir.path());
    for (raw, word) in [
        ("womfiuliuijm", "我们处理事件"),
        ("mktmiuliuijm", "明天处理事件"),
        ("huiyishijian", "会议时间"),
        ("hvyiuijm", "会议时间"),
        ("uijm", "时间"),
        ("womfiuliuijm", "我们处理事件"),
    ] {
        c.clear();
        c.break_context();
        type_keys(&mut c, raw);
        assert_eq!(c.choices[0].text, word);
    }
    assert!(c.forget());
    assert_eq!(c.choices[0].text, "我们处理时间");
    c.clear();
    type_keys(&mut c, "mktmiuliuijm");
    assert_eq!(c.choices[0].text, "明天处理时间");
}

#[test]
fn alternate_split_is_learned_by_its_keys() {
    let (dir, mut c) = sandbox(false);
    let raw = "woxianganyige";
    type_keys(&mut c, raw);
    let selected = if c.learn_hint.starts_with("wo xiang") {
        "我先干一个"
    } else {
        "我想按一个"
    };
    let mut item = Choice::new(selected.into(), Mode::Full);
    item.alternate_split = true;
    c.choices.insert(1, item);
    assert_eq!(c.select(1).as_deref(), Some(selected));
    c.memory = Memory::new(dir.path());
    c.break_context();
    type_keys(&mut c, raw);
    assert!(c.personalized);
    assert_eq!(c.choices[0].text, selected);
    assert!(c.forget());
    assert!(!c.personalized);
}

#[test]
fn partial_and_private_choices_are_not_saved() {
    let (dir, mut c) = sandbox(false);
    type_keys(&mut c, "lishishijian");
    let pos = c
        .choices
        .iter()
        .position(|item| item.text == "历史")
        .unwrap();
    assert!(c.select(pos).is_none());
    c.clear();
    c.transient = true;
    type_keys(&mut c, "shijian");
    assert_eq!(c.select(1).unwrap(), "事件");
    let private = Part {
        keys: "mima".into(),
        text: "密码".into(),
        mode: Mode::Full,
    };
    assert!(!c.memory.record(&[private], true, "", "", ""));
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn linked_fragments_survive_reopen_without_storing_a_sentence() {
    let (dir, mut c) = sandbox(false);
    let word = "测试报告".repeat(4);
    let keys = "ceuibcgc".repeat(4);
    let full = "ceshibaogao".repeat(4);
    let hint = "ce shi bao gao ".repeat(4);
    let part = Part {
        keys: keys.clone(),
        text: word.clone(),
        mode: Mode::Double,
    };
    assert!(c.memory.record(&[part], true, "", &hint, ""));
    let data = stored(&dir);
    for private in [&keys, &word, &full] {
        assert!(!data.windows(private.len()).any(|b| b == private.as_bytes()));
    }
    let mut reopened = Memory::new(dir.path());
    assert_eq!(reopened.lookup(&full, "", &hint), [word.as_str()]);
    assert!(reopened.forget(&full, &word, "", &hint));
    assert!(Memory::new(dir.path()).lookup(&keys, "", &hint).is_empty());
}

#[test]
fn repeated_first_choice_stops_writing_at_the_daily_limit() {
    let (dir, mut c) = sandbox(false);
    let part = Part {
        keys: "shijian".into(),
        text: "事件".into(),
        mode: Mode::Full,
    };
    let parts = std::slice::from_ref(&part);
    for _ in 0..8 {
        assert!(c.memory.record(parts, true, "", "shi jian", ""));
    }
    let saved = stored(&dir);
    assert!(c.memory.record(parts, false, "", "shi jian", ""));
    assert_eq!(stored(&dir), saved);
    learning::clear_at(dir.path()).unwrap();
    assert!(!c.memory.record(parts, false, "", "shi jian", ""));
}

#[test]
fn clearing_an_open_dictionary_invalidates_other_readers() {
    let dir = tempfile::tempdir().unwrap();
    fs::File::create(dir.path().join("choices.json.sqlite3")).unwrap();
    learning::clear_at(dir.path()).unwrap();
    let mut writer = Memory::new(dir.path());
    let part = Part {
        keys: "shijian".into(),
        text: "事件".into(),
        mode: Mode::Full,
    };
    assert!(writer.record(std::slice::from_ref(&part), true, "", "shi jian", ""));
    let mut second = Memory::new(dir.path());
    assert_eq!(second.lookup("shijian", "", "shi jian"), ["事件"]);
    assert!(second.forget("shijian", "事件", "", "shi jian"));
    let clean = || {
        !stored(&dir)
            .windows("事件".len())
            .any(|s| s == "事件".as_bytes())
    };
    assert!(clean());
    assert!(writer.record(std::slice::from_ref(&part), true, "", "shi jian", ""));
    learning::clear_at(dir.path()).unwrap();
    assert!(clean());
    for memory in [&mut writer, &mut second] {
        memory.reload();
        assert!(memory.lookup("shijian", "", "shi jian").is_empty());
    }
}

#[test]
fn two_deliberate_changes_reverse_a_strong_choice() {
    let (_dir, mut c) = sandbox(false);
    let select = |c: &mut Composer, word: &str| {
        let item = Part {
            keys: "uijm".into(),
            text: word.into(),
            mode: Mode::Double,
        };
        assert!(c.memory.record(&[item], true, "", "shi jian", ""));
        c.memory.lookup("shijian", "", "shi jian")[0].clone()
    };
    for _ in 0..9 {
        assert_eq!(select(&mut c, "事件"), "事件");
    }
    assert_eq!(select(&mut c, "时间"), "事件");
    c.break_context();
    assert_eq!(select(&mut c, "时间"), "事件");
    assert_eq!(select(&mut c, "时间"), "时间");
}

#[test]
fn sensitive_neighbour_disables_recall_and_writes() {
    let (dir, mut c) = sandbox(false);
    type_keys(&mut c, "shijian");
    assert_eq!(c.select(1).unwrap(), "事件");
    let saved = stored(&dir);
    c.prefs.use_context = true;
    for (left, right) in [
        ("请输入密码：", ""),
        ("", " 是验证码"),
        ("", " password"),
        ("密钥", "内容"),
    ] {
        c.begin_context(left, right);
        assert!(c.literal_context);
        assert_eq!(c.preceding(), "");
        type_keys(&mut c, "shi");
        c.break_context();
        assert!(c.literal_context);
        for key in ["j", "i", "a", "n"] {
            c.edit(key);
        }
        assert_eq!(c.choices[0].text, "时间");
        assert!(!c.personalized && !c.forget());
        c.select(1).unwrap();
        assert_eq!(stored(&dir), saved);
    }
    c.prefs.use_context = false;
    assert!(!c.literal_context);
    type_keys(&mut c, "shijian");
    assert_eq!(c.choices[0].text, "事件");
}

#[test]
fn replacement_remains_private_until_commit() {
    let (dir, mut c) = sandbox(false);
    c.replacing = true;
    type_keys(&mut c, "shijian");
    c.break_context();
    assert!(c.replacing);
    assert_eq!(c.select(1).unwrap(), "事件");
    assert!(!c.replacing);
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn repeated_separators_remain_editable_without_a_native_search() {
    let (_dir, mut c) = sandbox(false);
    let raw = "n".to_owned() + &"'".repeat(128);
    type_keys(&mut c, &raw);
    assert!(c.hint.is_empty());
    assert_eq!(c.choices.len(), 1);
    assert_eq!(c.select(0), Some(raw));
    type_keys(&mut c, "xi''an");
    c.edit("Home");
    for _ in 0..2 {
        c.edit("Right");
    }
    c.edit("Delete");
    assert_eq!(c.raw(), "xi'an");
    assert_eq!(c.select(0).unwrap(), "西安");
}

#[test]
fn expanding_long_input_keeps_visible_candidates() {
    let (_dir, mut c) = sandbox(false);
    c.prefs.mixed = false;
    c.prefs.learn = false;
    type_keys(&mut c, "woxianquxiannikeyihewoyiqiquma");
    let mut first: Vec<_> = c.choices.iter().map(|c| c.text.clone()).collect();
    assert_eq!(first.pop().as_deref(), Some(c.raw().as_str()));
    for _ in 0..first.len().div_ceil(PAGE) {
        c.move_by(PAGE as isize);
    }
    assert!(c.choices.len() > first.len() + 1);
    assert!(
        c.choices
            .iter()
            .take(first.len())
            .map(|c| &c.text)
            .eq(&first)
    );
}

#[test]
fn spelling_evidence_can_only_promote_compatible_words() {
    for (a, b) in [
        ("今天五点", "今天五天"),
        ("明天开会", "后天开会"),
        ("不能去", "能不去"),
        ("三张车票", "四张车票"),
        ("请确认", "请不确认"),
        ("请勿开门", "清污开门"),
        ("严禁烟火", "眼镜烟火"),
    ] {
        assert!(!preserves_markers(a, b));
    }
    let fix = |text: &str| Choice {
        text: text.into(),
        corrected: "jintianwudian".into(),
        ..Choice::default()
    };
    let mut choices = vec![Choice::default(), fix("今天五天")];
    insert_fix(&mut choices, fix("今天五点"), true);
    assert_eq!(choices[0].text, "今天五点");
    let mut second = vec![Choice::default(), fix("今天五点见")];
    insert_fix(&mut second, fix("今天五点建"), true);
    assert_eq!(second[0].text, "今天五点见");
    let mut full = fix("今天五点见");
    full.mode = Mode::Full;
    let mut mixed = vec![Choice::default(), full];
    insert_fix(&mut mixed, fix("今天五点建"), true);
    assert_eq!(mixed[0].mode, Mode::Double);
    assert_eq!(mixed[0].text, "今天五点建");
    assert_eq!(mixed[2].mode, Mode::Full);
}

#[test]
fn initials_preserve_the_first_four_and_learn_only_the_keys() {
    let (dir, mut c) = sandbox(false);
    c.sentences = None;
    type_keys(&mut c, "srkl");
    let before: Vec<_> = c.choices.iter().map(|x| x.text.clone()).collect();
    c.sentences = sentence::Sentences::open(PAGE as u32, false);
    c.refresh();
    let mut after: Vec<_> = c.choices.iter().map(|x| x.text.clone()).collect();
    assert_eq!(after.remove(PAGE - 1), "生日快乐");
    assert_eq!(after, before);
    assert!(c.choices[PAGE - 1].alternate_split);
    assert_eq!(c.select(PAGE - 1).as_deref(), Some("生日快乐"));
    c.memory = Memory::new(dir.path());
    c.break_context();
    type_keys(&mut c, "srkl");
    assert!(c.personalized);
    assert_eq!(c.choices[0].text, "生日快乐");
    assert!(c.forget());
    assert!(!c.personalized);
    assert!(!c.choices.iter().any(|x| x.alternate_split));
}

#[test]
fn initials_respect_protected_candidates_and_user_intent() {
    let (_dir, mut c) = sandbox(false);
    c.sentences = sentence::Sentences::open(PAGE as u32, false);
    type_keys(&mut c, "srkl");
    let mut word = c.choices.remove(PAGE - 1);
    word.shared = true;
    c.choices.push(word);
    let n = c.choices.len();
    c.suggest_initials();
    assert_eq!(c.choices.len(), n);
    assert!(c.choices.pop().unwrap().shared);
    c.choices[PAGE - 1].corrected = "srk".into();
    c.suggest_initials();
    assert_eq!(c.choices[PAGE - 1].corrected, "srk");
    for i in 0..5 {
        c.original_view = i == 0;
        c.replacing = i == 1;
        c.literal_context = i == 2;
        c.transient = i == 3;
        if i == 4 {
            c.prefs.phrases.insert("srkl".into(), "私人口令".into());
        }
        c.refresh();
        assert!(!c.choices.iter().any(|x| x.alternate_split));
    }
}

#[test]
fn word_edges_use_only_a_complete_highlighted_word() {
    let (_dir, mut c) = sandbox(false);
    type_keys(&mut c, "yinhang");
    c.pos = c.choices.iter().position(|x| x.text == "银行").unwrap();
    assert_eq!(c.word_edge(false).as_deref(), Some("银"));
    assert_eq!(c.word_edge(true).as_deref(), Some("行"));
    assert_eq!(c.raw(), "yinhang");
    c.replacing = true;
    assert!(c.word_edge(false).is_none());
    c.replacing = false;
    c.choices[c.pos].span = Span::Parsed(3);
    assert!(c.word_edge(true).is_none());
    for text in ["行", "GitHub", "打个电话吧"] {
        c.choices[c.pos] = Choice::new(text.into(), Mode::Full);
        assert!(c.word_edge(false).is_none());
    }
}

#[test]
fn local_correction_keeps_other_sentence_choices() {
    let (_dir, mut c) = sandbox(false);
    type_keys(&mut c, "niweishenmemiaomiaojiao");
    let pick = |c: &mut Composer, target: &str| {
        let pos = c
            .choices
            .iter()
            .take(PAGE)
            .position(|x| x.text == target)
            .unwrap();
        assert_eq!(c.select(pos).as_deref(), Some(target));
        c.break_context();
    };
    pick(&mut c, "你为甚么喵喵叫");
    let raw = "niweishenmebuzhijiechaoleta";
    type_keys(&mut c, raw);
    assert!(c.choices[0].text.starts_with("你为甚么"));
    pick(&mut c, "你为什么不直接炒了他");
    type_keys(&mut c, raw);
    assert_eq!(c.choices[0].text, "你为什么不直接炒了他");
}
