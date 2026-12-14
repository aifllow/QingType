use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| env::home_dir().expect("找不到主目录").join(fallback))
}
pub fn data() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("qingyan")
}
pub fn runtime() -> PathBuf {
    data().join("runtime")
}
pub(crate) fn prefs() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("qingyan/settings.json")
}

pub(crate) fn read<T: DeserializeOwned + Default>(path: &Path) -> io::Result<T> {
    match File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e),
    }
}
pub(crate) fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut tmp, value)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub(crate) fn lock() -> io::Result<File> {
    lock_dir(&data())
}
fn lock_dir(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    let file = File::open(dir)?;
    file.lock()?;
    Ok(file)
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(default)]
    pub alias: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Prism,
    Pulse,
    #[default]
    #[serde(other)]
    Orbit,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Prism, Self::Pulse, Self::Orbit];

    pub fn class(self) -> &'static str {
        match self {
            Self::Prism => "prism",
            Self::Pulse => "pulse",
            Self::Orbit => "orbit",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    pub light: bool,
    pub check_updates: bool,
    pub mode: String,
    pub mixed: bool,
    pub learn: bool,
    pub spacing: bool,
    pub style: String,
    pub phrases: BTreeMap<String, String>,
    pub glossary: BTreeMap<String, Entry>,
    pub semantic: bool,
    pub correct: bool,
    pub asr: String,
    pub shift: bool,
    pub voice_key: String,
    pub voice_hold: bool,
    pub voice_gesture: String,
    pub live_edit: bool,
    pub shared_learning: bool,
    pub strip: String,
    pub typing_hints: bool,
    pub long_preview: bool,
    pub voice_seconds: u32,
    pub voice_direct: bool,
    pub use_context: bool,
    pub voice_model: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            light: false,
            check_updates: true,
            mode: "double".into(),
            mixed: true,
            learn: true,
            spacing: true,
            style: "smart".into(),
            phrases: BTreeMap::new(),
            glossary: BTreeMap::new(),
            semantic: true,
            correct: true,
            asr: "sense".into(),
            shift: true,
            voice_key: "F8".into(),
            voice_hold: false,
            voice_gesture: "hybrid".into(),
            live_edit: true,
            shared_learning: true,
            strip: "auto".into(),
            typing_hints: true,
            long_preview: true,
            voice_seconds: 180,
            voice_direct: false,
            use_context: true,
            voice_model: "auto".into(),
        }
    }
}
impl Settings {
    pub fn select_theme(&mut self, theme: Theme) {
        self.theme = theme;
        self.light = theme == Theme::Prism;
    }

    fn parse(path: &Path) -> io::Result<Self> {
        let mut obj: serde_json::Map<String, serde_json::Value> = read(path)?;
        if !obj.contains_key("voice_gesture") && obj.get("voice_hold").is_some_and(|v| v == true) {
            obj.insert("voice_gesture".into(), "hold".into());
        }
        let mut p: Self = serde_json::from_value(obj.into())?;
        for (field, values) in [
            (&mut p.mode, &["double", "full"][..]),
            (&mut p.style, &["smart", "raw", "clean"]),
            (&mut p.voice_model, &["auto", "fast", "quality"]),
            (&mut p.voice_gesture, &["hybrid", "hold", "toggle"]),
            (&mut p.strip, &["auto", "edge", "off"]),
            (&mut p.asr, &["sense", "qwen06", "qwen17"]),
        ] {
            if !values.contains(&field.as_str()) {
                *field = values[0].into()
            }
        }
        p.voice_hold = p.voice_gesture == "hold";
        p.voice_key = crate::hotkeys::normalize(&p.voice_key).unwrap_or_else(|_| "F8".into());
        if !matches!(p.voice_seconds, 60 | 180 | 300 | 600) {
            p.voice_seconds = 180
        }
        p.glossary
            .retain(|k, v| crate::text::validate(k, &v.name, &v.alias).is_ok());
        while p.glossary.len() > 64 {
            p.glossary.pop_last();
        }
        Ok(p)
    }
    pub fn load() -> Self {
        Self::parse(&prefs()).unwrap_or_else(|_| Self {
            learn: false,
            check_updates: false,
            use_context: false,
            shared_learning: false,
            ..Self::default()
        })
    }
    pub fn update(edit: impl FnOnce(&mut Self) -> Result<(), String>) -> Result<Self, String> {
        let path = prefs();
        let _guard = lock_dir(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut next = Self::parse(&path).map_err(|_| "设置文件损坏，已保留原件")?;
        edit(&mut next)?;
        next.voice_hold = next.voice_gesture == "hold";
        write(&path, &next).map_err(|e| e.to_string())?;
        Ok(next)
    }
    pub fn shared(&self) -> bool {
        self.learn && self.shared_learning && self.use_context
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_review_flag_does_not_override_context_preference() {
        let file = NamedTempFile::new().unwrap();
        for semantic in [false, true] {
            for previous in [false, true] {
                let old = serde_json::json!({"semantic":semantic,"long_review":previous});
                write(file.path(), &old).unwrap();
                let p = Settings::parse(file.path()).unwrap();
                assert_eq!(p.semantic, semantic);
                assert!(
                    serde_json::to_value(p)
                        .unwrap()
                        .get("long_review")
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn legacy_light_preference_survives_migration() {
        let file = NamedTempFile::new().unwrap();
        for light in [true, false] {
            write(file.path(), &serde_json::json!({"light": light})).unwrap();
            let p = Settings::parse(file.path()).unwrap();
            assert_eq!(p.theme, Theme::Orbit);
            assert_eq!(p.light, light);
        }
    }

    #[test]
    fn theme_and_light_round_trip_independently() {
        let file = NamedTempFile::new().unwrap();
        let mut p = Settings::default();
        for theme in Theme::ALL {
            p.select_theme(theme);
            assert_eq!(p.light, theme == Theme::Prism);
            assert_eq!(serde_json::to_value(theme).unwrap(), theme.class());
            p.light = !p.light;
            write(file.path(), &p).unwrap();
            let saved = Settings::parse(file.path()).unwrap();
            assert_eq!((saved.theme, saved.light), (theme, p.light));
        }
    }

    #[test]
    fn migration() {
        let file = NamedTempFile::new().unwrap();
        fs::write(
            file.path(),
            r#"{"voice_hold":true,"learn":false,"voice_key":"alt+f4"}"#,
        )
        .unwrap();
        let p = Settings::parse(file.path()).unwrap();
        assert!(p.voice_hold && !p.learn);
        assert_eq!(p.voice_gesture, "hold");
        assert_eq!(p.voice_key, "F8");
        fs::write(file.path(), r#"{"learn":"true"}"#).unwrap();
        assert!(Settings::parse(file.path()).is_err());
    }
}
