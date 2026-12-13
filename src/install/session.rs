//! The engine decides when to retire. Never restart IBus, log out, or change
//! the user's configured input sources to activate an upgrade.
use super::{Result, legacy::Legacy, output, registry, update};
use gio::{DBusCallFlags, DBusConnection, DBusConnectionFlags};
use glib::prelude::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread::sleep,
    time::Duration,
};

const NAME: &str = "org.freedesktop.IBus.Qingyan";
const OBJECT: &str = "/org/freedesktop/IBus/Qingyan";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TEMPORARY: &str = "xkb:us::eng";
const DBUS: &str = "org.freedesktop.DBus";
const IBUS: &str = "org.freedesktop.IBus";
pub(super) static INSTALLED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub(crate) fn target() -> &'static str {
    INSTALLED.get().map_or(VERSION, String::as_str)
}

pub(crate) type Idle = Box<dyn Fn() -> bool>;

// A recording or a batch of corrections can outlive the input context.
static SAVING: AtomicUsize = AtomicUsize::new(0);
pub(crate) struct SaveGuard(());
impl SaveGuard {
    pub(crate) fn start() -> Self {
        SAVING.fetch_add(1, Ordering::AcqRel);
        Self(())
    }
}
impl Drop for SaveGuard {
    fn drop(&mut self) {
        SAVING.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) struct Engine {
    path: PathBuf,
    instances: RefCell<HashMap<usize, Idle>>,
    main: glib::MainLoop,
}

fn replaced(path: &Path, running: &Path) -> bool {
    let (Ok(next), Ok(old)) = (fs::metadata(path), fs::metadata(running)) else {
        return false; // A transaction can briefly move the file out of the way.
    };
    next.is_file() && next.mode() & 0o111 != 0 && (next.dev(), next.ino()) != (old.dev(), old.ino())
}

impl Engine {
    pub(crate) fn watch(main: &glib::MainLoop, conn: &DBusConnection) -> Option<Rc<Self>> {
        let engine = Rc::new(Self {
            path: update::location()?,
            instances: RefCell::default(),
            main: main.clone(),
        });
        // Report readiness for an upgrade, never text or a remote quit method.
        let xml = format!(
            "<node><interface name='{NAME}'><method name='CheckUpdate'><arg type='s' direction='out'/><arg type='b' direction='out'/></method></interface></node>"
        );
        let interface = gio::DBusNodeInfo::for_xml(&xml)
            .ok()?
            .lookup_interface(NAME)?;
        let state = engine.clone();
        conn.register_object(OBJECT, &interface)
            .method_call(move |_, _, _, _, _, _, request| {
                let instances = state.instances.borrow();
                let ready =
                    state.stale() && !instances.is_empty() && instances.values().all(|idle| idle());
                request.return_value(Some(&(VERSION, ready).to_variant()))
            })
            .build()
            .ok()?;
        // Also detect replacement while another input source is active.
        let state = engine.clone();
        glib::timeout_add_seconds_local(2, move || {
            state.retire();
            glib::ControlFlow::Continue
        });
        Some(engine)
    }

    pub(crate) fn attach(self: &Rc<Self>, object: &glib::Object, idle: Idle) {
        let id = object.as_ptr() as usize;
        self.instances.borrow_mut().insert(id, idle);
        let state = self.clone();
        object.connect_local("destroy", false, move |_| {
            state.instances.borrow_mut().remove(&id);
            state.retire();
            None
        });
    }

    fn stale(&self) -> bool {
        SAVING.load(Ordering::Acquire) == 0 && replaced(&self.path, Path::new("/proc/self/exe"))
    }

    fn retire(&self) {
        if self.instances.borrow().is_empty() && self.stale() {
            self.main.quit();
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum State {
    Ready,
    Running,
    Switch,
    Legacy,
    Login,
    Unknown,
}

impl State {
    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Ready => "下次切换到轻言时会自动加载。",
            Self::Running => "当前已运行此版本。",
            Self::Switch => "完成输入和听写后，在「组件」点「加载新版」，或切到其他输入源再切回。",
            Self::Legacy => "旧版仍在运行。完成输入和听写后，在「组件」点「加载新版」。",
            Self::Login => "当前会话尚未加载轻言。请保存工作，方便时注销并重新登录。",
            Self::Unknown => {
                "无法确认运行版本。请检查 GNOME 和 IBus。若仍是旧版，保存工作后重新登录。"
            }
        }
    }
}

struct Bus(DBusConnection);
impl Bus {
    fn connect() -> Result<Self> {
        let address = output(Command::new("ibus").arg("address"))?;
        Ok(Self(DBusConnection::for_address_sync(
            address.trim(),
            DBusConnectionFlags::AUTHENTICATION_CLIENT
                | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )?))
    }

    fn call(
        &self,
        name: &str,
        method: &str,
        args: Option<&glib::Variant>,
    ) -> std::result::Result<glib::Variant, glib::Error> {
        let path = match name {
            DBUS => "/org/freedesktop/DBus",
            IBUS => "/org/freedesktop/IBus",
            _ => OBJECT,
        };
        self.0.call_sync(
            Some(name),
            path,
            name,
            method,
            args,
            None,
            DBusCallFlags::NO_AUTO_START,
            1500,
            gio::Cancellable::NONE,
        )
    }

    fn owner(&self) -> Result<Option<String>> {
        let args = (NAME,).to_variant();
        let (present,) = self
            .call(DBUS, "NameHasOwner", Some(&args))?
            .get::<(bool,)>()
            .ok_or("未知引擎")?;
        if !present {
            return Ok(None);
        }
        let (owner,) = self
            .call(DBUS, "GetNameOwner", Some(&args))?
            .get::<(String,)>()
            .ok_or("未知引擎")?;
        Ok(Some(owner))
    }

    fn state(&self, expected: &str) -> Result<State> {
        if self.owner()?.is_none() {
            return Ok(State::Ready);
        }
        match self.call(NAME, "CheckUpdate", None) {
            Ok(v) => {
                let (version, _) = v.get::<(String, bool)>().ok_or("无法确认运行版本")?;
                Ok(if version == expected {
                    State::Running
                } else {
                    State::Switch
                })
            }
            Err(e) if e.matches(gio::DBusError::UnknownMethod) && Legacy::find(&self.0).is_ok() => {
                Ok(State::Legacy)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn select(&self, name: &str) -> Result<()> {
        self.call(IBUS, "SetGlobalEngine", Some(&(name,).to_variant()))?;
        Ok(())
    }

    fn restore(&self) -> Result<()> {
        // IBus can release the name before the previous factory connection
        // has drained. Retry only while our temporary layout is still active.
        for delay in [100, 200, 400, 800, 1200] {
            sleep(Duration::from_millis(delay));
            if active()? != TEMPORARY {
                return Ok(());
            }
            if self.select("qingyan").is_ok() && active()? == "qingyan" {
                return Ok(());
            }
        }
        Err("请从顶栏重新选择轻言".into())
    }
}

fn active() -> Result<String> {
    Ok(output(Command::new("ibus").arg("engine"))?
        .trim()
        .to_owned())
}

fn inspect(expected: &str) -> Result<State> {
    if !registry::engines()?.contains("qingyan") {
        return Ok(State::Login);
    }
    Bus::connect()?.state(expected)
}

pub(crate) fn status(version: &str) -> State {
    inspect(version).unwrap_or(State::Unknown)
}

pub(crate) enum Request<'a> {
    Automatic(&'a AtomicBool),
    Manual { confirmed_legacy: bool },
}

fn switch(expected: &str, request: Request<'_>) -> Result<State> {
    let _lock = super::lock()?;
    let bus = Bus::connect()?;
    let Some(owner) = bus.owner()? else {
        return inspect(expected);
    };
    let before = active()?;
    let legacy = match bus.state(expected)? {
        State::Legacy
            if matches!(
                request,
                Request::Manual {
                    confirmed_legacy: true
                }
            ) =>
        {
            let old = Legacy::find(&bus.0)?;
            old.idle(true)?;
            Some(old)
        }
        State::Switch => None,
        other => return Ok(other),
    };
    let switching = before == "qingyan";
    if switching && !registry::engines()?.contains(TEMPORARY) {
        return Ok(State::Unknown);
    }
    if !switching && (legacy.is_none() || !before.starts_with("xkb:")) {
        return bus.state(expected);
    }
    if active()? != before || bus.owner()?.as_ref() != Some(&owner) {
        return bus.state(expected);
    }
    if legacy.is_none() {
        let (version, ready) = bus
            .call(NAME, "CheckUpdate", None)?
            .get::<(String, bool)>()
            .ok_or("未知引擎")?;
        if version == expected {
            return Ok(State::Running);
        }
        if !ready || matches!(request, Request::Automatic(flag) if !flag.load(Ordering::Acquire)) {
            return Ok(State::Switch);
        }
    }
    // Once the temporary layout is selected we must always attempt to restore it.
    let switched = if switching {
        bus.select(TEMPORARY)
    } else {
        Ok(())
    };
    let retire = (|| -> Result<()> {
        switched?;
        if let Some(old) = legacy {
            sleep(Duration::from_millis(120));
            let keyboard = if switching { TEMPORARY } else { &before };
            if active()? != keyboard || bus.owner()?.as_ref() != Some(&owner) {
                return Ok(());
            }
            old.retire()?;
        }
        for _ in 0..20 {
            if bus.owner()?.as_ref() != Some(&owner) {
                break;
            }
            sleep(Duration::from_millis(75));
        }
        Ok(())
    })();
    if switching {
        bus.restore()?;
    }
    retire?;
    bus.state(expected)
}

pub(crate) fn refresh(expected: &str, request: Request<'_>) -> State {
    switch(expected, request).unwrap_or(State::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn retire_only_on_executable_replacement() {
        let root = tempfile::tempdir().unwrap();
        let running = root.path().join("old");
        let installed = root.path().join("new");
        fs::write(&running, b"first").unwrap();
        fs::set_permissions(&running, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!replaced(&installed, &running));
        fs::hard_link(&running, &installed).unwrap();
        assert!(!replaced(&installed, &running));
        fs::remove_file(&installed).unwrap();
        fs::write(&installed, b"second").unwrap();
        assert!(!replaced(&installed, &running));
        fs::set_permissions(&installed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(replaced(&installed, &running));
    }
}
