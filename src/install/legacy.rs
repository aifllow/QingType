//! Only for explicitly confirmed migration from a pre-1.8 engine. The old
//! factory has no version or retirement method. Never signal a name or raw PID.
use super::{Result, update};
use gio::prelude::*;
use std::{
    fs,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

const REFUSE: &str = "无法确认旧版轻言已空闲，请保存工作后重新登录";

fn old_path(installed: &Path, old: &Path) -> bool {
    let Some(old) = old.to_str().and_then(|s| s.strip_suffix(" (deleted)")) else {
        return false;
    };
    let old = Path::new(old);
    if installed == Path::new("/usr/lib/qingtype/qingyan") {
        return old == installed;
    }
    // A user update moves app/ into a temporary backup under the data directory.
    old.ends_with("old/qingyan")
        && old.parent().and_then(Path::parent).is_some_and(|backup| {
            backup.parent() == installed.parent().and_then(Path::parent)
                && backup
                    .file_name()
                    .is_some_and(|n| n.as_bytes().starts_with(b".tmp"))
        })
}

fn children(pid: i32) -> Result<Vec<i32>> {
    let mut children = vec![];
    for thread in fs::read_dir(format!("/proc/{pid}/task"))? {
        for word in fs::read_to_string(thread?.path().join("children"))?.split_whitespace() {
            children.push(word.parse()?);
        }
    }
    Ok(children)
}

pub(super) struct Legacy {
    daemon: i32,
    pid: i32,
    fd: OwnedFd,
}

impl Legacy {
    fn identify(daemon: i32) -> Result<i32> {
        let installed = update::location().ok_or(REFUSE)?;
        if daemon < 2
            || fs::read_link(format!("/proc/{daemon}/exe"))? != Path::new("/usr/bin/ibus-daemon")
        {
            return Err(REFUSE.into());
        }
        let mut args = installed.as_os_str().as_bytes().to_vec();
        args.extend_from_slice(b"\0engine\0");
        let mut found = None;
        for pid in children(daemon)? {
            let dir = PathBuf::from(format!("/proc/{pid}"));
            if fs::read(dir.join("cmdline"))? != args {
                continue;
            }
            if found.is_some()
                || fs::metadata(&dir)?.uid() != unsafe { libc::getuid() }
                || !old_path(&installed, &fs::read_link(dir.join("exe"))?)
            {
                return Err(REFUSE.into());
            }
            found = Some(pid);
        }
        found.ok_or_else(|| REFUSE.into())
    }

    pub(super) fn find(bus: &gio::DBusConnection) -> Result<Self> {
        // Bind the check to this IBus connection, including on multi-seat systems.
        let socket = bus
            .stream()
            .downcast::<gio::SocketConnection>()
            .map_err(|_| REFUSE)?
            .socket();
        let peer = socket.credentials()?;
        if peer.unix_user()? != unsafe { libc::getuid() } {
            return Err(REFUSE.into());
        }
        let daemon = peer.unix_pid()?;
        let pid = Self::identify(daemon)?;
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if fd < 0 {
            return Err(REFUSE.into());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        if pid != Self::identify(daemon)? {
            return Err(REFUSE.into());
        }
        Ok(Self { daemon, pid, fd })
    }

    pub(super) fn idle(&self, before_switch: bool) -> Result<()> {
        // Even a resident speech-worker disqualifies the old process. We
        // cannot tell whether it is processing the last recording.
        if Self::identify(self.daemon)? != self.pid {
            return Err(REFUSE.into());
        }
        for child in children(self.pid)? {
            // A hidden candidate HUD can persist until the source is switched.
            // It must disappear naturally before the old process may retire.
            if !before_switch
                || fs::read(format!("/proc/{child}/cmdline"))? != b"/proc/self/exe\0hud\0"
                || fs::read_link(format!("/proc/{child}/exe"))?
                    != fs::read_link(format!("/proc/{}/exe", self.pid))?
            {
                return Err(REFUSE.into());
            }
        }
        Ok(())
    }

    pub(super) fn retire(&self) -> Result<()> {
        self.idle(false)?;
        if unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.fd.as_raw_fd(),
                libc::SIGTERM,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        } != 0
        {
            return Err(REFUSE.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_deleted_executables_from_the_matching_installation() {
        let user = Path::new("/home/test/data/app/qingyan");
        let system = Path::new("/usr/lib/qingtype/qingyan");
        let old = Path::new("/home/test/data/.tmpA8rt/old/qingyan (deleted)");
        assert!(old_path(user, old));
        assert!(!old_path(system, old));
        assert!(old_path(
            system,
            Path::new("/usr/lib/qingtype/qingyan (deleted)")
        ));
        for path in [
            "/home/test/data/.tmpA8rt/old/qingyan",
            "/home/other/data/.tmpA8rt/old/qingyan (deleted)",
            "/home/test/data/.tmpA8rt/old/qingyan-worker (deleted)",
            "/home/test/data/old/qingyan (deleted)",
            "/home/test/data/app/qingyan (deleted)",
        ] {
            assert!(!old_path(user, Path::new(path)));
        }
    }
}
