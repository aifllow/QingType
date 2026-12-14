use crate::{
    config::{Settings, runtime},
    text,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

macro_rules! fancy {
    ($pattern:literal) => {{
        static PATTERN: std::sync::LazyLock<fancy_regex::Regex> =
            std::sync::LazyLock::new(|| fancy_regex::Regex::new($pattern).unwrap());
        &*PATTERN
    }};
}

mod capture;
pub mod corpus;
mod decode;
mod draft;
mod evidence;
mod guard;
mod overlap;
mod punctuation;
mod timeline;

pub use decode::{transcribe, worker};
pub use evidence::uncertain_spelling;
pub use punctuation::repair;

const RATE: usize = 16_000;
const SMALL: &str = "qwen2.5-1.5b-instruct-q4_k_m.gguf";
const LARGE: &str = "Qwen3-4B-Instruct-2507-Q4_K_M.gguf";

pub fn available(name: &str) -> bool {
    let root = runtime();
    match name {
        "fast" => root.join(SMALL).is_file(),
        "quality" => root.join(LARGE).is_file(),
        "sense" => decode::STREAM
            .into_iter()
            .chain(["tokens.txt", "model.int8.onnx"])
            .all(|p| root.join(p).is_file()),
        "qwen06" | "qwen17" => {
            let base = root.join(format!("asr-{}", &name[4..]));
            [
                "conv_frontend.onnx",
                "encoder.int8.onnx",
                "decoder.int8.onnx",
                "tokenizer/merges.txt",
                "tokenizer/vocab.json",
                "tokenizer/tokenizer_config.json",
            ]
            .iter()
            .all(|p| base.join(p).is_file())
        }
        _ => false,
    }
}

fn reservation(mib: usize) -> Option<File> {
    let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let available = mem.lines().find_map(|s| {
        s.strip_prefix("MemAvailable:")?
            .split_whitespace()
            .next()?
            .parse::<usize>()
            .ok()
    });
    if available.is_some_and(|n| n < mib * 1024) {
        return None;
    }
    for (kind, limit) in [("memory", 1.), ("cpu", 30.)] {
        let psi = fs::read_to_string(format!("/proc/pressure/{kind}")).unwrap_or_default();
        if psi
            .strip_prefix("some avg10=")
            .and_then(|s| s.split_whitespace().next()?.parse::<f32>().ok())
            .is_some_and(|v| v >= limit)
        {
            return None;
        }
    }
    File::open(runtime()).ok()
}

fn slot(mib: usize) -> Option<File> {
    let lock = reservation(mib)?;
    if lock.try_lock().is_err() {
        thread::sleep(Duration::from_millis(75));
        lock.try_lock().ok()?;
    }
    Some(lock)
}

#[derive(Default, Serialize, Deserialize)]
struct Segment {
    raw: String,
    prepared: String,
    alternate: String,
    local: String,
    live: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    timeline: Vec<timeline::Track>,
    forced: bool,
}

#[derive(Serialize, Deserialize)]
enum Message {
    Level { keep: usize, volume: u8, idle: u32 },
    Partial(String),
    Segment { end: usize, part: Segment },
    Checking,
    Done(bool, Vec<(usize, String)>),
}

impl Message {
    fn parse(bytes: &[u8]) -> serde_json::Result<Self> {
        let mut message: Self = serde_json::from_slice(bytes)?;
        // The local crop may cover the entire utterance. Its cached transcript
        // is then the same observation as the padded alternate. Collapse equal
        // SenseVoice readings before vocabulary checks, voting and ranking.
        // The streaming recognizer is a different model and keeps its vote.
        if let Self::Segment { part, .. } = &mut message
            && part.local.eq_ignore_ascii_case(&part.alternate)
        {
            part.local.clear();
        }
        Ok(message)
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Timing {
    pub received: usize,
    pub accepted: usize,
    pub final_ms: u64,
}

#[derive(Debug)]
pub enum Event {
    Level(u8, u32),
    Partial(String),
    Commit(String),
    Preview {
        raw: String,
        text: String,
        busy: bool,
    },
    Finished {
        raw: String,
        text: String,
        pcm: Option<Vec<u8>>,
        notice: String,
        timing: Timing,
    },
    Error(String),
}

#[derive(Default)]
struct Control {
    state: AtomicU8,
    sample: Mutex<Option<Vec<u8>>>,
}

impl Control {
    fn cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == 2
    }
}

pub struct Recording {
    pub events: Receiver<Event>,
    control: Arc<Control>,
}

impl Recording {
    fn run(f: impl FnOnce(Arc<Control>, Sender<Event>) + Send + 'static) -> Self {
        let (tx, events) = mpsc::channel();
        let control = Arc::new(Control::default());
        let job = control.clone();
        let sender = tx.clone();
        let result = thread::Builder::new()
            .name("听写".into())
            .spawn(move || f(job, sender));
        if result.is_err() {
            let _ = tx.send(Event::Error("系统繁忙".into()));
        }
        Self { events, control }
    }

    pub fn stop(&self) {
        self.control.state.fetch_max(1, Ordering::Release);
    }
    pub fn cancel(&self) {
        self.control.state.store(2, Ordering::Release);
    }

    pub fn take_pcm(&self) -> Option<Vec<u8>> {
        if let Some(raw) = self.control.sample.lock().ok()?.take() {
            return Some(raw);
        }
        self.events.try_iter().find_map(|e| match e {
            Event::Finished { pcm, .. } => pcm,
            _ => None,
        })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn start(settings: &Settings, test: bool, before: &str, after: &str) -> io::Result<Recording> {
    if !available("sense") {
        return Err(io::Error::other("未安装听写模型"));
    }
    let input = capture::Input::open(settings.voice_seconds)?;
    Ok(listen(settings.clone(), input, test, before, after))
}

pub fn replay(settings: &Settings, file: &Path) -> io::Result<Recording> {
    if !available("sense") {
        return Err(io::Error::other("未安装听写模型"));
    }
    Ok(listen(
        settings.clone(),
        capture::Input::wav(file)?,
        false,
        "",
        "",
    ))
}

pub fn edit(text: &str, settings: &Settings, before: &str) -> Recording {
    let raw = text.to_owned();
    let previous = if settings.use_context {
        before.to_owned()
    } else {
        String::new()
    };
    let prefs = settings.clone();
    Recording::run(move |control, tx| {
        let basic = text::smart(&repair(&raw), &prefs, &previous, "");
        let (text, notice) =
            draft::refine(&basic, &previous, &prefs.voice_model, &control, false, None);
        if !control.cancelled() {
            let _ = tx.send(Event::Finished {
                raw,
                text,
                pcm: None,
                notice: notice.into(),
                timing: Timing::default(),
            });
        }
    })
}

fn listen(
    mut prefs: Settings,
    input: capture::Input,
    test: bool,
    before: &str,
    after: &str,
) -> Recording {
    if test {
        prefs.voice_direct = false;
    }
    let (before, after) = if prefs.use_context && !prefs.voice_direct {
        (before.to_owned(), after.to_owned())
    } else {
        Default::default()
    };
    Recording::run(move |control, tx| {
        // Load immutable spelling indexes while the microphone is streaming,
        // without blocking capture or touching any per-user corrections.
        if prefs.style == "smart" && !prefs.voice_direct {
            let _ = thread::Builder::new().name("听写词表".into()).spawn(|| {
                text::lexicon::current();
                std::sync::LazyLock::force(&text::terms::ENGLISH);
            });
        }
        let mut session = Session {
            prefs,
            before,
            after,
            tx,
            control,
            checking: false,
            timing: Timing::default(),
            stopped_at: None,
            constrained: false,
            pcm: test.then(Vec::new),
            parts: vec![],
            draft: None,
            warm: None,
            attempted: false,
            stable: String::new(),
            provisional: false,
            committed: false,
        };
        let result = capture::record(input, &mut session);
        if session.cancelled() {
            return;
        }
        match result {
            Err(e) if session.parts.is_empty() => session.send(Event::Error(e.to_string())),
            Err(_) => session.finish("识别中断，已保留前文".into()),
            Ok(notice) => session.finish(notice),
        }
    })
}

struct Session {
    prefs: Settings,
    before: String,
    after: String,
    tx: Sender<Event>,
    control: Arc<Control>,
    checking: bool,
    timing: Timing,
    stopped_at: Option<std::time::Instant>,
    constrained: bool,
    committed: bool,
    pcm: Option<Vec<u8>>,
    parts: Vec<Segment>,
    draft: Option<draft::Background>,
    warm: Option<draft::Warm>,
    attempted: bool,
    stable: String,
    provisional: bool,
}

fn join(mut a: String, b: &str) -> String {
    if a.ends_with(|c: char| c.is_ascii_alphanumeric())
        && b.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        a.push(' ');
    }
    a.push_str(b);
    a
}

impl Segment {
    fn assemble(parts: &[Self], continuing: bool) -> String {
        let mut text = String::new();
        for (i, part) in parts.iter().enumerate() {
            text = join(text, &part.prepared);
            if part.forced && (continuing || i + 1 < parts.len()) && text.ends_with('。') {
                text.pop();
            }
        }
        text
    }

    fn protected_edge(&self, before: &str, after: &str) -> bool {
        let guard = |s| text::terms::protected_edge(s, before, after);
        if guard(&self.prepared) {
            return true;
        }
        if self.timeline.is_empty() || before.is_empty() && after.is_empty() {
            return false;
        }
        // A missing brand can introduce the first English token in a quoted span.
        let mut probe = self.prepared.clone();
        timeline::restore(&mut probe, &self.timeline, &[]);
        probe != self.prepared && guard(&probe)
    }

    fn protected(&self, earlier: &[Segment], before: &str, after: &str) -> bool {
        self.protected_edge(before, after)
            || !earlier.is_empty() && self.protected_edge(&Self::assemble(earlier, true), after)
    }
}

impl Session {
    fn cancelled(&self) -> bool {
        self.control.cancelled()
    }
    fn stopped(&self) -> bool {
        self.control.state.load(Ordering::Acquire) != 0
    }
    fn send(&self, e: Event) {
        if !self.cancelled() {
            let _ = self.tx.send(e);
        }
    }
    fn shed_load(&mut self) {
        self.constrained = true;
        self.warm = None;
        self.draft = None;
    }
    fn space(&self, s: String) -> String {
        if self.prefs.spacing && self.prefs.style != "raw" {
            text::space(&s, "", "")
        } else {
            s
        }
    }
    fn raw(&self) -> String {
        self.parts
            .iter()
            .fold(String::new(), |a, p| join(a, &p.raw))
    }

    fn basic(&self) -> String {
        match self.prefs.style.as_str() {
            "smart" => text::smart(
                &repair(&Segment::assemble(&self.parts, false)),
                &self.prefs,
                &self.before,
                &self.after,
            ),
            "clean" => self.space(punctuation::clean(&self.raw())),
            _ => self.raw(),
        }
    }

    fn preview(&mut self) {
        if let Ok(mut sample) = self.control.sample.lock()
            && self.pcm.is_some()
        {
            *sample = self.pcm.take();
        }
        self.send(Event::Preview {
            raw: self.raw(),
            text: self.stable.clone(),
            busy: true,
        });
    }

    fn prefetch(&self) -> bool {
        self.prefs.live_edit
            && self.prefs.style == "smart"
            && self.prefs.asr == "sense"
            && !self.prefs.voice_direct
            && !self.constrained
            && !self.stopped()
    }

    fn handle(&mut self, msg: Message) {
        match msg {
            Message::Level { volume, idle, .. } => {
                self.send(Event::Level(volume, idle));
                if self.warm.as_mut().is_some_and(draft::Warm::finished) {
                    self.warm = None;
                }
                if !self.provisional
                    && let Some(job) = &mut self.draft
                    && let Some(early) = job.preview(&self.stable)
                {
                    self.send(Event::Partial(early));
                }
            }
            Message::Partial(s) => {
                self.provisional = !s.is_empty();
                let text = join(self.stable.clone(), &self.space(s));
                let warm = !self.attempted
                    && self.prefetch()
                    && self.prefs.voice_model != "fast"
                    && self.draft.is_none()
                    && (32..=340).contains(&text.chars().count());
                self.send(Event::Partial(text));
                if warm {
                    self.attempted = true;
                    self.warm = draft::Warm::start();
                }
            }
            Message::Segment { part, .. } if self.prefs.voice_direct => {
                let text = if self.prefs.style == "raw" {
                    part.raw
                } else {
                    self.space(punctuation::clean(&part.raw))
                };
                self.send(Event::Commit(text));
                self.committed = true;
            }
            Message::Segment { mut part, .. } => {
                self.draft = None;
                self.provisional = false;
                let forced = part.forced;
                if self.prefs.style == "smart"
                    && !part.protected(&self.parts, &self.before, &self.after)
                {
                    let nearby = [
                        text::tail(&self.stable, 160),
                        text::tail(&self.before, 160),
                        text::head(&self.after, 80),
                    ];
                    part.prepare(
                        &self.prefs,
                        if self.prefs.use_context { &nearby } else { &[] },
                    );
                }
                self.parts.push(part);
                self.stable = self.basic();
                let shown = if forced {
                    self.stable.trim_end_matches('。')
                } else {
                    &self.stable
                };
                self.send(Event::Partial(shown.to_owned()));
                if self.prefetch() && !forced {
                    self.draft = draft::Background::start(
                        &self.stable,
                        &self.before,
                        &self.prefs.voice_model,
                        self.warm.take(),
                    );
                }
            }
            Message::Checking => {
                self.checking = true;
                self.preview();
            }
            Message::Done(..) => unreachable!(),
        }
    }

    fn review(&mut self, edits: Vec<(usize, String)>) {
        self.timing.received += edits.len();
        if edits.is_empty() || self.prefs.style != "smart" {
            return;
        }
        text::with_reserved(&self.prefs, |reserved| {
            for (id, second) in edits {
                if let Some(part) = self.parts.get(id)
                    && !part.protected(&self.parts[..id], &self.before, &self.after)
                    && !text::sensitive(&part.prepared)
                    && let Some(edited) =
                        evidence::choose(&part.prepared, &part.live, &second, reserved)
                {
                    self.timing.accepted += 1;
                    self.parts[id].prepared = edited;
                }
            }
        });
        self.stable = self.basic();
    }

    fn finish(mut self, mut notice: String) {
        if self.parts.is_empty() && !self.committed {
            self.send(Event::Error(if notice.is_empty() {
                "没听清，请再说一次".into()
            } else {
                notice
            }));
            return;
        }
        let mut text = self.stable.clone();
        let preference = self.prefs.voice_model.clone();
        if self.prefs.style == "smart" && draft::needed(&text, &preference, !self.before.is_empty())
        {
            let (improved, reason) = if self.constrained {
                (text.clone(), draft::BUSY)
            } else {
                self.preview();
                let prepared = self
                    .draft
                    .take()
                    .filter(|job| job.matches(&text))
                    .map(|job| job.finish(&self.control));
                match prepared {
                    None | Some((_, draft::BUSY)) => draft::refine(
                        &text,
                        &self.before,
                        &preference,
                        &self.control,
                        true,
                        self.warm.take(),
                    ),
                    Some(result) => result,
                }
            };
            if !reason.is_empty() {
                if !notice.is_empty() {
                    notice.push_str(" · ");
                }
                notice.push_str(reason);
            }
            if improved != text {
                text = text::finish(improved, &self.prefs, &self.before, &self.after);
            }
        }
        if let Ok(mut sample) = self.control.sample.lock() {
            let pcm = self.pcm.take().or_else(|| sample.take());
            self.send(Event::Finished {
                raw: self.raw(),
                text,
                pcm,
                timing: Timing {
                    final_ms: self
                        .stopped_at
                        .map_or(0, |i| i.elapsed().as_millis() as u64),
                    ..self.timing
                },
                notice,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing_brand() -> Segment {
        let track = |tokens: &[&str], times: &[f32]| {
            let tokens: Vec<_> = tokens.iter().map(|t| t.to_string()).collect();
            timeline::Track::new(&tokens, times, 0.).unwrap()
        };
        Segment {
            raw: "在查".into(),
            prepared: "在查".into(),
            timeline: vec![
                track(&["在", "查"], &[0., 1.]),
                track(&["在", "git", "hub", "查"], &[0., 0.25, 0.58, 1.]),
                track(&["在", "GIT", "HUB", "查"], &[0.18, 0.53, 0.9, 1.18]),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn first_brand_respects_quotes_in_the_input_field() {
        let part = missing_brand();
        assert!(part.protected(&[], "请原样写「", ""));
        assert!(part.protected(&[], "请原样写“", "”"));
        assert!(!part.protected(&[], "我", ""));
        assert_eq!(part.prepared, part.raw);
    }

    #[test]
    fn corpus_counts_timeline_edits_against_the_unmodified_draft() {
        let input = [
            Message::Segment {
                end: 1,
                part: missing_brand(),
            },
            Message::Done(false, vec![]),
        ]
        .map(|m| serde_json::to_string(&m).unwrap())
        .join("\n");
        let prefs = Settings::default();
        let sample = corpus::Sample::read(&mut input.as_bytes(), &prefs).unwrap();
        assert!(!sample.result(None, &prefs).contains("GitHub"));
        assert!(sample.draft.contains("GitHub"));
    }

    #[test]
    fn split_quotes_block_brand_insertion_in_live_and_batch_decoding() {
        let first = Segment {
            prepared: "请原样写「。".into(),
            forced: true,
            ..Default::default()
        };
        let part = missing_brand();
        assert!(part.protected(std::slice::from_ref(&first), "", ""));
        let mut input = vec![];
        for msg in [
            Message::Segment {
                end: 1,
                part: first,
            },
            Message::Segment { end: 2, part },
            Message::Done(false, vec![]),
        ] {
            serde_json::to_writer(&mut input, &msg).unwrap();
            input.push(b'\n');
        }
        let prefs = Settings::default();
        let sample = corpus::Sample::read(&mut input.as_slice(), &prefs).unwrap();
        assert_eq!(sample.draft, "请原样写「在查");
        assert!(!sample.result(None, &prefs).contains("GitHub"));
    }
}
