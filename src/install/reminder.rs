use super::{lexicon, update};
use crate::config::{self, Settings};
use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    time::{Duration, SystemTime},
};

const DAY: Duration = Duration::from_secs(86400);
const RELEASE: &str = "release.json";

pub(super) fn cache(file: &str) -> PathBuf {
    config::xdg("XDG_CACHE_HOME", ".cache")
        .join("qingyan")
        .join(file)
}

pub fn latest() -> Option<String> {
    config::read::<Option<String>>(&cache(RELEASE))
        .ok()
        .flatten()
        .filter(|v| update::newer(v))
}

pub fn due() -> bool {
    stale(RELEASE)
}

pub(super) fn stale(file: &str) -> bool {
    update::installed()
        && Settings::load().check_updates
        && fs::metadata(cache(file))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_none_or(|age| age >= DAY)
}

pub(super) fn remember(next: Option<&str>) {
    let _ = config::write(&cache(RELEASE), &next);
}

pub fn check() -> Result<Option<String>, String> {
    let next = update::check()?;
    remember(next.as_deref());
    Ok(next)
}

fn remind() {
    super::industry::schedule();
    if lexicon::due() {
        gio::spawn_blocking(|| lexicon::sync(true));
    }
    if !due() {
        return;
    }
    let old = latest();
    if let Ok(Some(next)) = check()
        && old.as_ref() != Some(&next)
        && Settings::load().check_updates
        && let Ok(exe) = env::current_exe()
        && let Ok(action) = Command::new("/usr/bin/notify-send")
            .args(["-a", "轻言", "-i"])
            .arg(exe.with_file_name("icon.svg"))
            .args(["--action=show=查看更新", "-t", "15000"])
            .arg(format!("轻言 {next} 已发布"))
            .output()
        && action.stdout.starts_with(b"show")
    {
        let _ = Command::new(exe).arg("updates").status();
    }
}

pub(crate) fn schedule() {
    if !update::installed() {
        return;
    }
    glib::timeout_add_seconds_local_once(60, || {
        gio::spawn_blocking(remind);
        glib::timeout_add_seconds_local(3600, || {
            gio::spawn_blocking(remind);
            glib::ControlFlow::Continue
        });
    });
}
