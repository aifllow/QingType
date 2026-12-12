use super::{Result, Transaction, output};
use crate::config::{data, xdg};
use gio::prelude::*;
use std::{collections::BTreeSet, fs, path::Path, process::Command, thread::sleep, time::Duration};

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

pub fn enable() -> std::result::Result<(), String> {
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
    }
    Ok(())
}

fn engines() -> Result<Engines> {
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
    pub fn open() -> Result<Self> {
        systemctl(&["is-active", UNIT])?;
        let settings = gio::Settings::new("org.gnome.desktop.input-sources");
        let original = settings.get::<Sources>("sources");
        Ok(Self {
            last: original.clone(),
            settings,
            original,
            dirs: directories(),
            engines: engines()?,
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
    fn restart(&self, adding: bool) -> Result<()> {
        systemctl(&["daemon-reload"])?;
        systemctl(&["restart", UNIT])?;
        for _ in 0..50 {
            sleep(Duration::from_millis(160));
            if let Ok(current) = engines()
                && self.valid(&current, adding)
            {
                return Ok(());
            }
        }
        Err("IBus 未加载预期引擎".into())
    }
    fn valid(&self, names: &Engines, adding: bool) -> bool {
        names.contains("qingyan") == adding
            && self.engines.difference(names).all(|s| s == "qingyan")
    }
    pub fn restore(&mut self) -> Result<()> {
        let restart = self.restart(self.engines.contains("qingyan"));
        self.sources(self.original.clone())?;
        restart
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
        let mut sources = self.original.clone();
        if !adding {
            sources.retain(|source| *source != entry());
            if sources.is_empty() {
                sources.push(("xkb".into(), "us".into()))
            }
            self.sources(sources)?;
            sleep(Duration::from_millis(500));
        }
        self.restart(adding)?;
        if adding {
            let mut sources = self.original.clone();
            if !sources.contains(&entry()) {
                sources.push(entry())
            }
            self.sources(sources)?;
        }
        Ok(())
    }
}
