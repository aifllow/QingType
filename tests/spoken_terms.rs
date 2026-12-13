use qingyan::{
    config::{Entry, Settings},
    text,
};
use std::{env, process::Command};

#[test]
fn spoken_terms() {
    if env::var_os("QINGYAN_TERMS_TEST").is_none() {
        let root = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .env("XDG_DATA_HOME", root.path())
            .env("XDG_CONFIG_HOME", root.path())
            .env("QINGYAN_TERMS_TEST", root.path())
            .args(["--exact", "spoken_terms"])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    assert!(!qingyan::config::data().exists());
    let mut p = Settings {
        learn: false,
        use_context: true,
        semantic: false,
        spacing: false,
        ..Settings::default()
    };
    for (heard, expected) in [
        ("我在用 github。", "我在用 GitHub。"),
        ("用 git hub 发布。", "用 GitHub 发布。"),
        ("github 识别得怎么样？", "GitHub 识别得怎么样？"),
        ("今天看 youtube。", "今天看 YouTube。"),
        ("别提交到 ktHub。", "别提交到 GitHub。"),
        ("查看 ktHub 的仓库。", "查看 GitHub 的仓库。"),
        ("查看 gtLab 的分支。", "查看 GitLab 的分支。"),
        ("打开 Git Hub 仓库。", "打开 GitHub 仓库。"),
        ("把 `src` 推送到 ktHub 仓库", "把 `src` 推送到 GitHub 仓库"),
        ("克隆 Git Hup 的仓库", "克隆 GitHub 的仓库"),
        ("推送到 itHub 的分支", "推送到 GitHub 的分支"),
        ("使用 Pyython 来开发", "使用 Python 来开发"),
        ("下载 github 上的源码。", "下载 GitHub 上的源码。"),
        ("kt Hub 的仓库", "GitHub 的仓库"),
        (
            "托管在 ktHub，变量名为 ktHub。",
            "托管在 GitHub，变量名为 ktHub。",
        ),
        ("Pythn 脚本", "Python 脚本"),
        ("Doker 镜像", "Docker 镜像"),
        ("Ubntu 系统", "Ubuntu 系统"),
    ] {
        assert_eq!(text::smart(heard, &p, "", ""), expected);
        assert_eq!(text::smart(expected, &p, "", ""), expected);
        assert_eq!(text::suggest(heard, &p, "", ""), None);
    }
    for keep in [
        "我希望保留 ge 和 GE。",
        "账号是 github。",
        "打开 https://github.com 和 /tmp/github。",
        "别把 git 识别成 github。",
        "用户输入了 `github` 和「github」。",
        "仓库名为 ktHub 的项目",
        "推送到 ktHub.dev 或 https://ktHub.org",
        "提交到 ktHub_test，打开 /srv/ktHub 仓库",
        "这里用的是 `ktHub` 的代码。",
        "What is ktHub?",
        "请检查 ktHub。",
        "仓库里有 ktHub_client 和 ktHub2。",
        "我说的是 GitHub，不是 ktHub。",
        "保留原文 `let name = long_variable_name; 推送到 ktHub 的仓库`。",
        "The power point is broken.",
        "GitHub 仓库叫 ktHub。",
        "我们的代码在 Docker Hub 上。",
        "请把「ktHub」改成「GitHub」。",
        "分支命名为 ktHub，邮箱 a@ktHub.org。",
        "试试 Doker 系统。",
    ] {
        assert_eq!(text::smart(keep, &p, "", ""), keep);
    }
    assert_eq!(text::smart("ktHub", &p, "提交到 ", ""), "GitHub");
    assert_eq!(
        text::smart("get upub", &p, "在 ", " 上编辑 readme"),
        "GitHub"
    );
    for (left, right) in [
        ("仓库名为 ", ""),
        ("仓库“", "”"),
        ("仓库 abc", "xyz"),
        ("仓库。", ""),
    ] {
        assert_eq!(text::smart("ktHub", &p, left, right), "ktHub");
    }
    p.use_context = false;
    assert_eq!(text::smart("ktHub", &p, "提交到 ", ""), "ktHub");
    p.use_context = true;
    let custom = Entry {
        name: "KTHub".into(),
        alias: "凯特站".into(),
    };
    p.glossary.insert("kt".into(), custom);
    for heard in ["ktHub的仓库", "凯特站的仓库"] {
        assert_eq!(text::smart(heard, &p, "", ""), "KTHub的仓库");
    }
    p.glossary.get_mut("kt").unwrap().name = "My ktHub".into();
    assert_eq!(
        text::smart("My ktHub 的仓库", &p, "", ""),
        "My ktHub 的仓库"
    );
    p.glossary.insert(
        "kt".into(),
        Entry {
            name: "KiteHub".into(),
            alias: "ktHub".into(),
        },
    );
    assert_eq!(text::smart("ktHub 的仓库", &p, "", ""), "KiteHub 的仓库");
    p.glossary.get_mut("kt").unwrap().name = "轻言ktHub".into();
    p.glossary.get_mut("kt").unwrap().alias.clear();
    let mixed = "我在项目里用轻言ktHub";
    assert_eq!(text::smart(mixed, &p, "", ""), mixed);
    let result = qingyan::voice::edit("提交到 gtLab 的分支。", &p, "");
    let event = result.events.recv().unwrap();
    assert!(
        matches!(event, qingyan::voice::Event::Finished {raw,text,..}
        if raw=="提交到 gtLab 的分支。" && text=="提交到 GitLab 的分支。")
    );
}
