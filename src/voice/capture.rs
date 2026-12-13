use super::{Message, RATE, Session, Settings};
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Cursor, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const SECOND: usize = RATE * 2;
const STALL: Duration = Duration::from_secs(12);

pub(super) struct Process(pub Child);

impl Process {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        let parent = std::process::id();
        // Only async-signal-safe operations between fork and exec.
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                    || libc::getppid() as u32 != parent
                {
                    return Err(io::Error::from_raw_os_error(libc::ECHILD));
                }
                Ok(())
            });
        }
        command.stderr(Stdio::null()).spawn().map(Self)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(super) enum Input {
    Mic(Process, UnixStream),
    Wav(Cursor<Vec<u8>>),
}

impl Input {
    pub fn open(seconds: u32) -> io::Result<Self> {
        let (rx, tx) = UnixStream::pair()?;
        rx.set_nonblocking(true)?;
        let mic = Process::spawn(
            Command::new("pw-record")
                .args([
                    "--raw",
                    "--rate",
                    "16000",
                    "--channels",
                    "1",
                    "--format",
                    "s16",
                    "--media-role",
                    "Communication",
                    "--sample-count",
                    &(seconds * RATE as u32).to_string(),
                    "-",
                ])
                .stdin(Stdio::null())
                .stdout(OwnedFd::from(tx)),
        )?;
        Ok(Self::Mic(mic, rx))
    }

    pub fn wav(file: &Path) -> io::Result<Self> {
        if file.metadata()?.len() > (610 * SECOND) as u64 {
            return Err(io::Error::other("录音超过十分钟"));
        }
        let wave = file
            .to_str()
            .and_then(sherpa_onnx::Wave::read)
            .filter(|w| w.sample_rate() == RATE as i32 && !w.samples().is_empty())
            .ok_or_else(|| io::Error::other("需要 16 kHz 单声道 WAV"))?;
        Ok(Self::Wav(Cursor::new(
            wave.samples()
                .iter()
                .flat_map(|s| ((*s * 32768.) as i16).to_le_bytes())
                .collect(),
        )))
    }

    fn stop(&mut self) {
        if let Self::Mic(process, _) = self {
            let _ = process.0.kill();
        }
    }
}

#[derive(Default)]
struct Window {
    pending: VecDeque<u8>,
    sent: usize,
    confirmed: usize,
}

impl Window {
    fn rewind(&mut self) {
        self.sent = 0;
        self.confirmed = 0;
    }
    fn confirm(&mut self, samples: usize) -> io::Result<()> {
        let n = (samples * 2)
            .checked_sub(self.confirmed)
            .filter(|&n| n <= self.sent)
            .ok_or_else(|| io::Error::other("无效的录音进度"))?;
        self.pending.drain(..n);
        self.sent -= n;
        self.confirmed += n;
        Ok(())
    }
    fn next(&self) -> &[u8] {
        let (a, b) = self.pending.as_slices();
        if self.sent < a.len() {
            &a[self.sent..]
        } else {
            &b[self.sent - a.len()..]
        }
    }
}

struct Capture {
    input: Input,
    window: Window,
    start: Instant,
    last_read: Instant,
    eof: bool,
}

pub(super) fn record(input: Input, session: &mut Session) -> io::Result<String> {
    let start = Instant::now();
    let mut recorder = Capture {
        input,
        window: Window::default(),
        start,
        last_read: start,
        eof: false,
    };
    for retry in [false, true] {
        let result = recorder.pump(session, retry);
        if session.cancelled() || session.checking || retry || result.is_ok() {
            return result;
        }
        session.shed_load();
        recorder.window.rewind();
    }
    unreachable!()
}

fn correction(prefs: &Settings, retry: bool) -> Option<&str> {
    if prefs.voice_direct || prefs.style != "smart" {
        None
    } else if retry {
        Some("sense")
    } else {
        Some(&prefs.asr)
    }
}

fn connect(session: &Session, retry: bool) -> io::Result<(Process, UnixStream)> {
    let prefs = &session.prefs;
    let (mut client, child) = UnixStream::pair()?;
    let worker = Process::spawn(
        Command::new("/proc/self/exe")
            .arg("speech-worker")
            .env("OMP_NUM_THREADS", "2")
            .env("OPENBLAS_NUM_THREADS", "1")
            .stdin(OwnedFd::from(child.try_clone()?))
            .stdout(OwnedFd::from(child)),
    )?;
    let model = correction(prefs, retry);
    let mut hints = String::new();
    if model.is_some_and(|name| name != "sense") {
        for word in prefs.glossary.values().take(8) {
            if hints.len() + word.name.len() >= 128 || word.name.contains('\0') {
                continue;
            }
            if !hints.is_empty() {
                hints.push(',');
            }
            hints.push_str(&word.name);
        }
        if prefs.use_context {
            let context = format!(
                "{} {}",
                crate::text::tail(&session.before, 48),
                crate::text::head(&session.after, 48)
            );
            if !crate::text::sensitive(&context) {
                crate::text::lexicon::current().hotwords(&mut hints, &context);
            }
        }
    }
    writeln!(client, "{}", serde_json::json!([model, hints]))?;
    client.set_nonblocking(true)?;
    Ok((worker, client))
}

impl Capture {
    fn pump(&mut self, session: &mut Session, retry: bool) -> io::Result<String> {
        let (worker, mut pipe) = connect(session, retry)?;
        let mut reader = BufReader::new(pipe.try_clone()?);
        let mut bytes = Vec::new();
        let mut writing = true;
        let mut last_message = Instant::now();
        let mut stopped = false;
        let mut unexpected_eof = false;
        let cap = Duration::from_secs(session.prefs.voice_seconds as u64);
        let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "录音或识别超时");
        while !session.cancelled() {
            let replay = matches!(self.input, Input::Wav(_));
            let limit = !replay && self.start.elapsed() >= cap;
            if !stopped && (limit || session.stopped()) {
                session.stopped_at.get_or_insert_with(Instant::now);
                stopped = true;
                self.input.stop();
            }
            if !self.eof && !replay && self.last_read.elapsed() > STALL
                || last_message.elapsed()
                    > if session.checking {
                        Duration::from_secs(22)
                    } else {
                        STALL
                    }
            {
                return Err(timed_out());
            }
            if last_message.elapsed() > Duration::from_secs(2) && !session.checking {
                session.shed_load();
            }
            if !self.eof && (!replay || self.window.next().len() < SECOND) {
                let mut chunk = [0; 8192];
                let n = match &mut self.input {
                    Input::Mic(_, rx) => rx.read(&mut chunk),
                    Input::Wav(data) => data.read(&mut chunk),
                };
                match n {
                    Ok(0) => {
                        session.stopped_at.get_or_insert_with(Instant::now);
                        self.eof = true;
                        unexpected_eof = !stopped && !session.checking && !replay;
                    }
                    Ok(n) => {
                        self.last_read = Instant::now();
                        if self.window.pending.len() + n > 60 * SECOND {
                            return Err(timed_out());
                        }
                        self.window.pending.extend(&chunk[..n]);
                        if let Some(pcm) = session.pcm.as_mut() {
                            pcm.extend(&chunk[..n]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(e) => return Err(e),
                }
            }
            if writing && !self.window.next().is_empty() {
                match pipe.write(self.window.next()) {
                    Ok(n) => self.window.sent += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(_) => writing = false,
                }
            }
            if self.eof && writing && self.window.next().is_empty() {
                let _ = pipe.shutdown(Shutdown::Write);
                writing = false;
            }
            loop {
                match reader.read_until(b'\n', &mut bytes) {
                    Ok(0) => return Err(io::Error::other("识别中断")),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(e),
                    Ok(_) => (),
                }
                let message = Message::parse(&bytes)?;
                bytes.clear();
                last_message = Instant::now();
                match message {
                    Message::Level { keep, .. } => self.window.confirm(keep)?,
                    Message::Segment { end, .. } => self.window.confirm(end)?,
                    Message::Checking => self.input.stop(),
                    Message::Done(quiet, edits) => {
                        // The worker has sent its final result. Its model teardown
                        // can overlap delivery of the completed text.
                        let _ = std::thread::Builder::new().spawn(move || drop(worker));
                        session.review(edits);
                        let device_failed = unexpected_eof
                            && match &mut self.input {
                                Input::Mic(process, _) => {
                                    self.last_read == self.start
                                        || process.0.try_wait()?.is_none_or(|s| !s.success())
                                }
                                Input::Wav(_) => false,
                            };
                        let notice = if device_failed {
                            "录音中断，请检查麦克风"
                        } else if quiet {
                            "持续静音，已停录"
                        } else if limit {
                            "已到录音上限"
                        } else if retry {
                            "识别已恢复"
                        } else {
                            ""
                        };
                        return Ok(notice.into());
                    }
                    _ => (),
                }
                session.handle(message);
            }
            if replay && !self.eof && self.window.next().len() < SECOND {
                continue;
            }
            let mic = match &self.input {
                Input::Mic(_, rx) if !self.eof => rx.as_raw_fd(),
                _ => -1,
            };
            let mut events = libc::POLLIN;
            if writing && !self.window.next().is_empty() {
                events |= libc::POLLOUT;
            }
            let mut fds = [
                libc::pollfd {
                    fd: pipe.as_raw_fd(),
                    events,
                    revents: 0,
                },
                libc::pollfd {
                    fd: mic,
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // Wake on either endpoint; a stop or a focus change waits at most 25 ms.
            unsafe {
                libc::poll(fds.as_mut_ptr(), fds.len() as _, 25);
            }
        }
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_smart_previews_use_correction() {
        let mut prefs = Settings {
            asr: "qwen06".into(),
            ..Default::default()
        };
        assert_eq!(correction(&prefs, false), Some("qwen06"));
        assert_eq!(correction(&prefs, true), Some("sense"));
        for (style, direct) in [("raw", false), ("clean", false), ("smart", true)] {
            prefs.style = style.into();
            prefs.voice_direct = direct;
            assert_eq!(correction(&prefs, false), None);
            assert_eq!(correction(&prefs, true), None);
        }
    }

    #[test]
    fn replay_starts_after_the_last_acknowledged_boundary() {
        let mut audio = Window {
            pending: (0..10).collect(),
            sent: 8,
            confirmed: 0,
        };
        audio.confirm(2).unwrap();
        assert!(audio.confirm(1).is_err());
        assert!(audio.confirm(5).is_err());
        audio.rewind();
        assert_eq!(audio.next(), [4, 5, 6, 7, 8, 9]);
        audio.sent = 6;
        audio.confirm(3).unwrap();
        assert!(audio.pending.is_empty());
    }
}
