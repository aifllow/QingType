use super::Engine;
use crate::{
    samples, text,
    voice::{self, Event, Recording},
};
use serde_json::json;
use std::time::{Duration, Instant};

#[derive(PartialEq)]
enum Phase {
    Recording,
    Stopping,
    Preview,
}
pub(super) struct Job {
    stream: Recording,
    phase: Phase,
    start: Instant,
    first: Option<f64>,
    stopped: Option<Instant>,
    preview: Option<Instant>,
    busy: bool,
    test: bool,
    direct: bool,
    editing: bool,
    original: bool,
    raw: String,
    draft: String,
    pcm: Option<Vec<u8>>,
    notice: String,
    volume: u8,
    idle: u32,
    drawn: Option<Instant>,
}
impl Job {
    pub(super) fn needs_poll(&self) -> bool {
        self.phase != Phase::Preview || self.busy || self.test
    }
    fn new(stream: Recording, test: bool, direct: bool) -> Self {
        Self {
            stream,
            test,
            direct,
            editing: false,
            phase: Phase::Recording,
            start: Instant::now(),
            first: None,
            stopped: None,
            preview: None,
            busy: false,
            original: false,
            raw: String::new(),
            draft: String::new(),
            pcm: None,
            notice: String::new(),
            volume: 0,
            idle: 0,
            drawn: None,
        }
    }
    fn value(&self) -> &str {
        if self.original {
            &self.raw
        } else {
            &self.draft
        }
    }
    fn stage(&mut self, raw: String, text: String, busy: bool) {
        self.phase = Phase::Preview;
        self.raw = raw;
        self.draft = text;
        self.busy = busy;
        self.preview.get_or_insert_with(Instant::now);
    }
}
impl Engine {
    pub(super) fn start(&mut self, test: bool) {
        let sensitive =
            text::sensitive(text::tail(&self.field.left, 96)) || text::sensitive(&self.field.right);
        if test && (self.composer.transient || sensitive) {
            self.tracker.disarm();
            self.notice("此处不留样");
            return;
        }
        self.composer.break_context();
        let mut prefs = self.composer.prefs.clone();
        let mut edges = ("", "");
        if self.context() && !self.field.selected && prefs.style == "smart" {
            edges = (&self.field.left, &self.field.right);
        }
        if !self.composer.prose || sensitive || text::literal_context(edges.0, edges.1) {
            edges = ("", "");
            prefs.use_context = false;
            prefs.spacing = false;
            prefs.semantic = false;
            prefs.glossary.clear();
            if prefs.style == "smart" {
                prefs.style = "clean".into()
            }
        }
        match voice::start(&prefs, test, edges.0, edges.1) {
            Ok(r) => {
                self.job = Some(Job::new(r, test, prefs.voice_direct && !test));
                self.hide_notice();
                self.record_status();
            }
            Err(e) => {
                self.tracker.disarm();
                self.notice(&e.to_string())
            }
        }
    }
    pub(super) fn edit_sentence(&mut self) {
        let c = &mut self.composer;
        let sentence = c.presentation(&c.choices[0]);
        let mut job = Job::new(voice::edit(&sentence, &c.prefs, ""), false, false);
        job.editing = true;
        job.stage(sentence.clone(), sentence, true);
        c.clear();
        self.job = Some(job);
        self.panel.hide();
        self.review();
    }
    pub(super) fn stop(&mut self) {
        self.tracker.disarm();
        if let Some(job) = &mut self.job
            && job.phase == Phase::Recording
        {
            job.phase = Phase::Stopping;
            job.stopped = Some(Instant::now());
            job.stream.stop();
            self.indicate("校正", "校正最后一句");
            self.strip.show(
                &self.composer.prefs.strip,
                "working",
                "校正最后一句",
                "",
                &[("Esc", "取消")],
                None,
            )
        }
    }
    fn record_status(&mut self) {
        let Some(job) = self.job.as_mut() else { return };
        if job
            .drawn
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            return;
        }
        job.drawn = Some(Instant::now());
        let prefs = &self.composer.prefs;
        let seconds = job.start.elapsed().as_secs();
        let remaining = (prefs.voice_seconds as u64).saturating_sub(seconds);
        let (symbol, title) = if job.test {
            ("试录", "测试录音")
        } else if job.direct {
            ("逐句", "逐句上屏")
        } else {
            ("录音", "录音中")
        };
        let detail = if remaining <= 10 {
            format!("还剩 {remaining} 秒")
        } else if job.idle >= 20 {
            format!("静音 · {} 秒后停止", 30u32.saturating_sub(job.idle))
        } else {
            String::new()
        };
        let key = &prefs.voice_key;
        let action = if self.tracker.holding() {
            (key.as_str(), "松开停止")
        } else {
            ("空格", "停止")
        };
        self.strip.show(
            &prefs.strip,
            "record",
            title,
            &detail,
            &[action, ("Esc", "取消")],
            Some((job.volume, seconds)),
        );
        self.indicate(symbol, title)
    }
    pub(super) fn previewing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.phase == Phase::Preview)
    }
    fn display(&self, s: &str, live: bool) {
        let text = s.replace("\n\n", "　↵　").replace('\n', " ↵ ");
        let text = if self.caps & 1 == 0 {
            text::tail(&text, 18)
        } else {
            &text
        };
        self.panel.preedit(text, None, live.then_some(0))
    }
    pub(super) fn poll(&mut self) {
        while let Some(job) = &mut self.job {
            if let Some(t) = job.preview
                && job.test
                && t.elapsed().as_secs() >= 300
            {
                job.pcm = None;
                job.stream.cancel();
                drop(job.stream.take_pcm());
                job.test = false;
                job.busy = false;
                job.notice = "录音已释放".into();
                self.review();
                return;
            }
            if job.phase == Phase::Preview && !job.busy {
                return;
            }
            let event = match job.stream.events.try_recv() {
                Ok(e) => e,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if job.phase == Phase::Recording {
                        self.record_status()
                    }
                    return;
                }
                Err(_) => Event::Error("识别进程已退出".into()),
            };
            match event {
                Event::Level(volume, idle) => {
                    job.volume = volume;
                    job.idle = idle
                }
                Event::Partial(value) => {
                    if !value.is_empty() {
                        job.first
                            .get_or_insert_with(|| job.start.elapsed().as_secs_f64());
                    }
                    job.draft = value;
                    let job = self.job.as_ref().unwrap();
                    self.display(&job.draft, true);
                }
                Event::Commit(value) => {
                    job.draft.clear();
                    self.panel.preedit("", None, None);
                    self.panel.commit(&value)
                }
                Event::Preview { raw, text, busy } => {
                    job.stage(raw, text, busy);
                    self.review()
                }
                Event::Finished {
                    raw,
                    text,
                    pcm,
                    notice,
                    ..
                } => {
                    if job.direct || text.is_empty() {
                        self.reset();
                        if !notice.is_empty() {
                            self.notice(&notice)
                        }
                    } else {
                        job.pcm = pcm;
                        job.notice = notice;
                        job.stage(raw, text, false);
                        self.review()
                    }
                    return;
                }
                Event::Error(err) => {
                    if job.draft.is_empty() {
                        self.reset();
                        self.notice(&err)
                    } else {
                        job.test = false;
                        job.notice = "中断 · 仅保留文字".into();
                        if job.raw.is_empty() {
                            job.raw.clone_from(&job.draft)
                        }
                        job.busy = false;
                        job.phase = Phase::Preview;
                        self.review()
                    }
                    return;
                }
            }
        }
    }
    fn review(&mut self) {
        let j = self.job.as_ref().unwrap();
        let (symbol, title) = if j.busy {
            ("整理", "整理中")
        } else if j.original {
            ("原文", "原文")
        } else if j.raw == j.draft {
            ("确认", "待确认")
        } else {
            ("确认", "整理稿")
        };
        let symbol = if j.test {
            if j.busy { "待存" } else { "留样" }
        } else {
            symbol
        };
        let action = if j.test {
            "确认并留样"
        } else if j.busy {
            "用当前稿"
        } else {
            "确认"
        };
        self.display(j.value(), false);
        self.strip.show(
            &self.composer.prefs.strip,
            if j.busy { "working" } else { "ready" },
            title,
            &j.notice,
            &[("Tab", "对照"), ("空格", action), ("Esc", "取消")],
            None,
        );
        self.indicate(symbol, action);
    }
    pub(super) fn compare(&mut self) {
        let j = self.job.as_mut().unwrap();
        j.original = !j.original;
        self.review();
    }
    pub(super) fn accept(&mut self) {
        let mut j = self.job.take().unwrap();
        let value = j.value().to_owned();
        self.commit(value.clone(), !j.editing, None);
        if j.test {
            let ms = j
                .preview
                .zip(j.stopped)
                .map(|(p, s)| p.saturating_duration_since(s).as_secs_f64());
            let meta =
                json!({"first_text_seconds":j.first,"preview_delay_seconds":ms,"pending":j.busy});
            let pcm = j
                .pcm
                .take()
                .or_else(|| j.stream.take_pcm())
                .unwrap_or_default();
            let (send, recv) = std::sync::mpsc::channel();
            self.saving = Some(recv);
            let guard = crate::install::session::SaveGuard::start();
            let _ = std::thread::Builder::new().spawn(move || {
                let _saving = guard;
                let ok = samples::save(&pcm, &j.raw, &j.draft, &value, meta).is_ok();
                let _ = send.send(ok);
            });
        }
    }
}
