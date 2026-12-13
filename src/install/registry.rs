use super::{Result, Transaction, output};
use crate::config::{data, xdg};
use gio::prelude::*;
use std::{collections::BTreeSet, env, fs, path::Path, process::Command};

const UNIT: &str = "org.freedesktop.IBus.session.GNOME.service";
type Sources = Vec<(String, String)>;
type Engines = BTreeSet<String>;
fn entry() -> (String, String) {
    ("ibus".into(), "qingyan".into())
}
fn input_sources() -> Option<gio::Settings> {
    let schema =
        gio::SettingsSchemaSource::default()?.lookup("org.gnome.desktop.input-sources", true)?;
    Some(gio::Settings::new_full(
        &schema,
        gio::SettingsBackend::NONE,
        None,
    ))
}

pub fn enabled() -> bool {
    input_sources().is_some_and(|s| s.get::<Sources>("sources").contains(&entry()))
}

fn desktop() -> std::result::Result<(), String> {
    if !env::var("XDG_CURRENT_DESKTOP").is_ok_and(|value| {
        value
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("gnome"))
    }) {
        return Err("请在 GNOME 桌面中启用轻言".into());
    }
    if ["GTK_IM_MODULE", "XMODIFIERS"]
        .iter()
        .any(|key| env::var(key).is_ok_and(|value| value.to_ascii_lowercase().contains("fcitx")))
    {
        return Err("当前使用 Fcitx，请先在系统中选择 IBus".into());
    }
    if data().join("component/qingyan.xml").exists()
        && Path::new("/usr/share/ibus/component/qingyan.xml").exists()
    {
        return Err("同时检测到用户版和系统版，请先按迁移说明保留一种".into());
    }
    Ok(())
}

pub fn enable() -> std::result::Result<(), String> {
    desktop()?;
    if !data().join("component/qingyan.xml").is_file()
        && !Path::new("/usr/share/ibus/component/qingyan.xml").is_file()
    {
        return Err("请先用 APT 或 ./install 安装轻言".into());
    }
    let settings = input_sources().ok_or("请在 GNOME 中添加轻言输入源")?;
    if !data().join("spelling.json").is_file() {
        crate::keyboard::prepare()?;
    }
    let mut sources = settings.get::<Sources>("sources");
    if !sources.contains(&entry()) {
        sources.push(entry());
        settings
            .set("sources", &sources)
            .map_err(|_| "无法添加，请在系统设置中选择轻言")?;
        gio::Settings::sync();
        if !settings.get::<Sources>("sources").contains(&entry()) {
            return Err("输入源设置未生效，请检查 GNOME 键盘设置".into());
        }
    }
    Ok(())
}

pub(super) fn engines() -> Result<Engines> {
    let list = output(Command::new("ibus").args(["list-engine", "--name-only"]))?;
    Ok(list.split_whitespace().map(str::to_string).collect())
}
fn systemctl(args: &[&str]) -> Result<()> {
    output(Command::new("systemctl").arg("--user").args(args))?;
    Ok(())
}
fn directories() -> Vec<String> {
    let mut dirs = vec![];
    if let Ok(xml) = output(Command::new("ibus").arg("read-cache"))
        && let Ok(doc) = roxmltree::Document::parse(&xml)
    {
        for node in doc
            .descendants()
            .filter(|n| n.has_tag_name("path") && n.attribute("type") == Some("dir"))
        {
            if let Some(dir) = node.attribute("path") {
                dirs.push(dir.to_owned())
            }
        }
    }
    if dirs.is_empty()
        && let Ok(paths) = std::env::var("IBUS_COMPONENT_PATH")
    {
        dirs.extend(paths.split(':').map(str::to_owned))
    }
    dirs.retain(|s| !s.is_empty() && Path::new(s) != data().join("component"));
    if dirs.is_empty() {
        dirs.push("/usr/share/ibus/component".into())
    }
    dirs
}
pub struct Registry {
    settings: gio::Settings,
    original: Sources,
    last: Sources,
    dirs: Vec<String>,
    engines: Engines,
    pub touched: bool,
}
impl Registry {
    pub fn open(remove: bool) -> Result<Self> {
        if !remove {
            desktop()?;
        }
        let settings = input_sources().ok_or("未找到 GNOME 输入源设置")?;
        let original = settings.get::<Sources>("sources");
        let engines = if systemctl(&["is-active", UNIT]).is_ok() {
            engines()?
        } else {
            // A newly installed IBus service may only start at the next login.
            let unit = output(Command::new("systemctl").args([
                "--user",
                "show",
                "-p",
                "LoadState",
                "--value",
                UNIT,
            ]))?;
            if unit.trim() != "loaded" {
                return Err("未找到 GNOME 的 IBus 用户服务".into());
            }
            original
                .iter()
                .filter(|(kind, _)| kind == "ibus")
                .map(|(_, name)| name.clone())
                .collect()
        };
        Ok(Self {
            last: original.clone(),
            settings,
            original,
            dirs: directories(),
            engines,
            touched: false,
        })
    }
    fn sources(&mut self, sources: Sources) -> Result<()> {
        if self.settings.get::<Sources>("sources") != self.last {
            return Err("输入源已在其他窗口更改".into());
        }
        if sources != self.last {
            self.settings.set("sources", &sources)?;
            gio::Settings::sync();
            self.last = sources;
            if self.settings.get::<Sources>("sources") != self.last {
                return Err("输入源设置未生效".into());
            }
        }
        Ok(())
    }
    fn valid(&self, names: &Engines, adding: bool) -> bool {
        names.contains("qingyan") == adding
            && self.engines.difference(names).all(|s| s == "qingyan")
    }
    pub fn restore(&mut self) -> Result<()> {
        let reload = systemctl(&["daemon-reload"]);
        self.sources(self.original.clone())?;
        reload
    }
    pub fn activate(&mut self, tx: &mut Transaction, adding: bool) -> Result<()> {
        let mut dirs = self.dirs.clone();
        if adding {
            dirs.push(data().join("component").to_string_lossy().into_owned())
        }
        let paths = dirs.join(":");
        if paths.contains(['"', '\n', '%', '\\']) {
            return Err("输入法路径包含特殊字符".into());
        }
        let temp = tempfile::tempdir()?;
        let cache = temp.path().join("registry");
        let file = format!("--file={}", cache.display());
        output(
            Command::new("ibus")
                .env("IBUS_COMPONENT_PATH", &paths)
                .args(["write-cache", &file]),
        )?;
        let xml = output(Command::new("ibus").args(["read-cache", &file]))?;
        let doc = roxmltree::Document::parse(&xml)?;
        let names = doc
            .descendants()
            .filter(|n| {
                n.has_tag_name("name") && n.parent().is_some_and(|p| p.has_tag_name("engine"))
            })
            .filter_map(|n| n.text().map(str::to_owned))
            .collect();
        if !self.valid(&names, adding) {
            return Err("IBus 预检未通过，保留原输入源".into());
        }
        let drop = xdg("XDG_CONFIG_HOME", ".config")
            .join(format!("systemd/user/{UNIT}.d/80-qingyan.conf"));
        let conf = format!("[Service]\nEnvironment=\"IBUS_COMPONENT_PATH={paths}\"\n");
        tx.file(drop, adding.then_some(conf.as_bytes()))?;
        tx.file(
            xdg("XDG_CACHE_HOME", ".cache").join("ibus/bus/registry"),
            Some(&fs::read(cache)?),
        )?;
        self.touched = true;
        // Register the component path for the next start without tearing down
        // active input contexts belonging to this or any other input method.
        systemctl(&["daemon-reload"])?;
        let mut sources = self.original.clone();
        if !adding {
            sources.retain(|source| *source != entry());
            if sources.is_empty() {
                sources.push(("xkb".into(), "us".into()))
            }
        } else if !sources.contains(&entry()) {
            sources.push(entry())
        }
        self.sources(sources)
    }
}
