use serde_json::{Value, json};
use std::{
    env,
    io::{self, Write},
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    time::Instant,
};

#[derive(Default)]
pub struct Strip {
    child: Option<Child>,
    cursor: Option<[i32; 4]>,
    pub device: bool,
    state: Value,
    last: Option<Instant>,
}
impl Strip {
    pub fn move_to(&mut self, coords: Option<[i32; 4]>) {
        if self.cursor != coords {
            self.cursor = coords;
            if !self.state.is_null() {
                self.send()
            }
        }
    }
    pub fn hide(&mut self) {
        if !self.state.is_null() {
            self.state = Value::Null;
            self.send()
        }
    }
    pub fn show(
        &mut self,
        mode: &str,
        phase: &str,
        title: &str,
        detail: &str,
        keys: &[(&str, &str)],
        meter: Option<(u8, u64)>,
    ) {
        if mode == "off" {
            self.hide();
            return;
        }
        let time = meter
            .map(|(_, s)| format!("{:02}:{:02}", s / 60, s % 60))
            .unwrap_or_default();
        let state = json!({"mode":mode,"phase":phase,"title":title,"keys":keys,"detail":detail,"timer":time,"level":meter.map_or(0,|(v,_)|v)});
        if state != self.state || self.child.is_none() {
            self.state = state;
            self.send()
        }
    }
    fn send(&mut self) {
        if env::var_os("DISPLAY").is_none()
            || env::var_os("QINGYAN_ISOLATED_TEST").is_some()
                && env::var_os("QINGYAN_TEST_HUD").is_none()
        {
            return;
        }
        if self.child.is_none() {
            if self.state.is_null() || self.last.is_some_and(|t| t.elapsed().as_secs() < 4) {
                return;
            }
            self.last = Some(Instant::now());
            self.child = Self::spawn().ok();
        }
        let Some(pipe) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) else {
            return;
        };
        let msg = if self.state.is_null() {
            json!({})
        } else {
            let mut msg = self.state.clone();
            msg["cursor"] = json!(self.cursor);
            msg["units"] = json!(if self.device { "device" } else { "logical" });
            msg
        };
        if pipe.write_all(format!("{msg}\n").as_bytes()).is_err() {
            self.close()
        }
    }
    fn spawn() -> io::Result<Child> {
        let child = Command::new(env::current_exe()?)
            .arg("hud")
            .env("GDK_BACKEND", "x11")
            .env("GTK_IM_MODULE", "gtk-im-context-simple")
            .env("GTK_A11Y", "none")
            .stdin(Stdio::piped())
            .spawn()?;
        let fd = child.stdin.as_ref().unwrap().as_raw_fd();
        unsafe {
            libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
        }
        Ok(child)
    }
    fn close(&mut self) {
        if let Some(mut c) = self.child.take() {
            drop(c.stdin.take());
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        self.close()
    }
}
