mod bus;
mod dictation;
mod input;
mod strip;

use crate::{
    config::Settings,
    hotkeys::Tracker,
    keyboard::{Composer, Mode, PAGE, abbreviate, candidate_index},
    samples,
    text::{Field, Learner},
};
use bus::Panel;
use dictation::Job;
use glib::{ControlFlow, Object, Value, prelude::*};
use std::{
    cell::RefCell,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};
use strip::Strip;

pub fn run() -> Result<(), String> {
    crate::install::reminder::schedule();
    samples::prune(false);
    glib::timeout_add_seconds_local(3600, || {
        samples::prune(false);
        ControlFlow::Continue
    });
    bus::run(attach)
}

fn attach(object: &Object) -> Result<crate::install::session::Idle, String> {
    let engine = Rc::new(RefCell::new(Engine {
        panel: Panel(object.downgrade()),
        composer: Composer::new(Settings::load())?,
        field: Field::default(),
        learner: Learner::default(),
        idle: None,
        strip: Strip::default(),
        tracker: Tracker::default(),
        keys: input::Keys::default(),
        indicator: String::new(),
        job: None,
        caps: 1,
        purpose: 0,
        blocked: false,
        notice: None,
        polling: false,
        saving: None,
    }));
    for signal in [
        "process-key-event",
        "set-capabilities",
        "set-surrounding-text",
        "set-content-type",
        "set-cursor-location",
        "focus-in",
        "focus-in-id",
        "focus-out",
        "focus-out-id",
        "reset",
        "disable",
        "enable",
        "property-activate",
        "candidate-clicked",
        "cursor-down",
        "cursor-up",
        "page-up",
        "page-down",
        "destroy",
    ] {
        let state = engine.clone();
        object.connect_local(signal, false, move |args| {
            let mut e = state.borrow_mut();
            let result = e.dispatch(signal, args);
            if signal == "process-key-event"
                && let Some(timer) = e.idle.take()
            {
                timer.remove();
            }
            if e.idle.is_none() && e.learner.pending() && e.can_learn() {
                let weak = Rc::downgrade(&state);
                e.idle = Some(glib::timeout_add_local_once(
                    Duration::from_secs(3),
                    move || {
                        let Some(state) = weak.upgrade() else { return };
                        let mut e = state.borrow_mut();
                        e.idle = None;
                        if e.can_learn() && e.learner.pending() {
                            e.learner.flush()
                        }
                    },
                ));
            }
            if e.needs_poll() && !e.polling {
                e.polling = true;
                let weak = Rc::downgrade(&state);
                glib::timeout_add_local(Duration::from_millis(30), move || {
                    let Some(state) = weak.upgrade() else {
                        return ControlFlow::Break;
                    };
                    let mut e = state.borrow_mut();
                    if e.panel.0.upgrade().is_none() {
                        return ControlFlow::Break;
                    }
                    if e.notice.is_some_and(|t| Instant::now() >= t) {
                        e.hide_notice()
                    }
                    if let Some(rx) = &e.saving {
                        match rx.try_recv() {
                            Err(std::sync::mpsc::TryRecvError::Empty) => (),
                            result => {
                                e.saving = None;
                                if e.job.is_none() && e.composer.is_empty() && !e.blocked {
                                    e.notice(if matches!(result, Ok(true)) {
                                        "样本已保存"
                                    } else {
                                        "文字已输入，录音未保存"
                                    });
                                }
                            }
                        }
                    }
                    e.poll();
                    e.polling = e.needs_poll();
                    e.polling.into()
                });
            }
            result
        });
    }
    Ok(Box::new(move || {
        engine.try_borrow().is_ok_and(|e| {
            e.composer.is_empty()
                && e.job.is_none()
                && e.saving.is_none()
                && !(e.learner.pending() && e.can_learn())
        })
    }))
}
struct Engine {
    panel: Panel,
    composer: Composer,
    strip: Strip,
    field: Field,
    learner: Learner,
    idle: Option<glib::SourceId>,
    tracker: Tracker,
    keys: input::Keys,
    indicator: String,
    job: Option<Job>,
    caps: u32,
    purpose: u32,
    blocked: bool,
    notice: Option<Instant>,
    polling: bool,
    saving: Option<std::sync::mpsc::Receiver<bool>>,
}
impl Engine {
    fn can_learn(&self) -> bool {
        self.context()
            && self.composer.prefs.shared()
            && self.composer.is_empty()
            && self.job.is_none()
    }
    fn needs_poll(&self) -> bool {
        self.saving.is_some()
            || self.notice.is_some()
            || self.job.as_ref().is_some_and(Job::needs_poll)
    }
    fn plain(&self) -> bool {
        !self.blocked && self.purpose == 0 && self.composer.prefs.use_context
    }
    fn context(&self) -> bool {
        self.plain() && self.caps & 32 != 0
    }
    fn request(&self) {
        if self.context() {
            self.panel.request()
        }
    }
    fn dispatch(&mut self, signal: &str, args: &[Value]) -> Option<Value> {
        let u = |i: usize| args[i].get::<u32>().unwrap();
        let s = |i: usize| args[i].get::<&str>().unwrap_or_default();
        match signal {
            "process-key-event" => return Some(self.key(u(1), u(2), u(3)).to_value()),
            "set-capabilities" => {
                self.caps = u(1);
                if self.context() {
                    self.request()
                } else {
                    self.field = Field::default()
                }
            }
            "set-surrounding-text"
                if self.context() && self.composer.is_empty() && self.job.is_none() =>
            {
                if let Some(text) = Panel::surrounding(&args[1]) {
                    let (cursor, anchor) = (u(2) as usize, u(3) as usize);
                    if cursor.max(anchor) > text.chars().count() {
                        self.field = Field::default()
                    } else if let Some(proof) = self.field.update(&text, cursor, anchor)
                        && self.composer.prefs.shared()
                    {
                        self.learner.observe(proof, &self.composer.prefs)
                    }
                }
            }
            "set-content-type" => {
                let kind = u(1);
                let blocked = matches!(kind, 2..=4 | 6 | 8 | 9) || u(2) & (3 << 11) != 0;
                if blocked || self.blocked || self.purpose != kind {
                    self.purpose = kind;
                    self.blocked = blocked;
                    self.composer.transient = kind == 5;
                    self.composer.prose = kind == 0;
                    self.blur();
                    if !self.plain() {
                        self.learner = Learner::default()
                    }
                    self.request()
                }
            }
            "set-cursor-location" if !self.blocked => {
                let rect = std::array::from_fn(|i| args[i + 1].get::<i32>().unwrap());
                self.composer.caret_moved(rect[0], rect[1]);
                self.strip.move_to(Some(rect));
            }
            "focus-in" | "focus-in-id" => {
                if signal == "focus-in-id" {
                    self.strip.device = s(2) != "gnome-shell"
                }
                self.field = Field::default();
                self.composer.reload(Settings::load());
                if self.composer.prefs.shared() {
                    self.learner.sync()
                } else {
                    self.learner = Learner::default()
                }
                self.menu();
                self.request();
            }
            "enable" => {
                self.menu();
                self.request()
            }
            "reset" => self.reset(),
            "focus-out" | "focus-out-id" | "disable" => self.blur(),
            "destroy" => {
                // A manual source switch can beat the normal three-second timer.
                if self.learner.pending() && self.can_learn() {
                    self.learner.flush();
                }
                self.job = None;
                self.notice = None;
                self.strip.hide()
            }
            "property-activate" => match s(1) {
                "Mode" => self.switch_mode(),
                "InputMode" => self.switch_language(),
                "Prefs" => {
                    if let Ok(mut child) = Command::new("/proc/self/exe").arg("preferences").spawn()
                    {
                        std::thread::spawn(move || child.wait());
                    }
                }
                _ => (),
            },
            "candidate-clicked" if u(2) == 1 => {
                if let Some(pos) = candidate_index(self.composer.pos, u(1) as usize) {
                    self.pick(pos)
                }
            }
            "cursor-down" => self.advance(1),
            "cursor-up" => self.advance(-1),
            "page-up" => self.advance(-(PAGE as isize)),
            "page-down" => self.advance(PAGE as isize),
            _ => (),
        }
        None
    }
    fn reset(&mut self) {
        self.field = Field::default();
        self.composer.break_context();
        self.composer.clear();
        self.keys.reset();
        self.job = None;
        self.tracker.disarm();
        self.redraw();
    }
    fn blur(&mut self) {
        self.saving = None;
        self.tracker = Tracker::default();
        self.keys.blur();
        self.reset();
        self.strip.move_to(None)
    }
    fn switch_language(&mut self) {
        if self.job.is_some() {
            return;
        }
        if !self.composer.is_empty() {
            self.commit(self.composer.raw(), false, None)
        }
        self.composer.break_context();
        self.keys.latin = !self.keys.latin;
        self.keys.reset();
        self.menu();
        self.indicate("", "");
    }
    fn switch_mode(&mut self) {
        let Ok(p) = Settings::update(|p| {
            p.mode = Mode::from(p.mode.as_str()).other().as_str().into();
            Ok(())
        }) else {
            self.notice("设置未保存");
            return;
        };
        let next = Mode::from(p.mode.as_str());
        self.composer.prefs = p;
        self.menu();
        if self.composer.is_empty() {
            self.notice(self.mode())
        } else {
            self.composer.fixed = Some(next);
            self.composer.refresh();
            self.redraw()
        }
    }
    fn mode(&self) -> &'static str {
        if self.composer.prefs.mode == "full" {
            "全拼优先"
        } else {
            "小鹤双拼优先"
        }
    }
    fn symbol(&self) -> &'static str {
        if self.keys.latin { "英" } else { "轻" }
    }
    fn menu(&self) {
        self.panel
            .mode(self.keys.latin, self.symbol(), "", Some(self.mode()))
    }
    fn indicate(&mut self, symbol: &str, hint: &str) {
        let symbol = if symbol.is_empty() {
            self.symbol()
        } else {
            symbol
        };
        if self.indicator != symbol {
            self.indicator = symbol.into();
            self.panel.mode(self.keys.latin, symbol, hint, None);
        }
    }
    fn hide_notice(&mut self) {
        if self.notice.take().is_some() {
            self.panel.auxiliary("")
        }
    }
    fn notice(&mut self, s: &str) {
        self.panel.auxiliary(s);
        self.notice = Some(Instant::now() + Duration::from_millis(1700))
    }
    fn redraw(&mut self) {
        self.hide_notice();
        let c = &self.composer;
        let Some(current) = c.choices.get(c.pos) else {
            self.panel.preedit("", None, None);
            self.strip.hide();
            self.indicate("", "");
            self.panel.hide();
            return;
        };
        let view = c.view(self.caps & 1 != 0);
        self.panel
            .preedit(&view.text, Some(view.cursor), Some(view.start));
        let double = c.active == Mode::Double;
        let mixed = c.fixed.is_none() && c.choices[0].text.bytes().any(|b| b.is_ascii_alphabetic());
        let (title, symbol) = if !current.corrected.is_empty() {
            ("拼写建议", "纠")
        } else if !current.contextual.is_empty() {
            ("语境建议", "荐")
        } else if mixed {
            ("中英混输", "混")
        } else if double {
            ("小鹤双拼", "双")
        } else {
            ("全拼", "全")
        };
        if c.prefs.typing_hints {
            let mut detail = String::new();
            let keys: &[(&str, &str)] = if symbol == "纠" {
                detail = abbreviate(&current.corrected, 20);
                &[("空格", "采用"), ("回车", "原样")]
            } else if symbol == "荐" {
                detail = format!(
                    "{} → {}",
                    abbreviate(&current.contextual, 10),
                    abbreviate(&current.text, 10)
                );
                if c.pos == 0 {
                    &[("空格", "采用"), ("2", "原候选")]
                } else {
                    &[("空格", "采用"), ("1", "原候选")]
                }
            } else if c.personalized && c.pos == 0 {
                detail = "已学词".into();
                &[("Ctrl + Del", "忘记"), ("空格", "选词")]
            } else if view.preview {
                &[("←", "改拼音"), ("Ctrl + ↵", "整理"), ("空格", "确认")]
            } else if c.original_view && c.keys.len() >= 8 {
                &[("Ctrl + ← →", "按音节移动"), ("空格", "选词")]
            } else {
                &[
                    ("Tab", if double { "全拼" } else { "双拼" }),
                    ("空格", "选词"),
                    ("回车", "原样"),
                ]
            };
            self.strip
                .show(&c.prefs.strip, "typing", title, &detail, keys, None);
        } else {
            self.strip.hide()
        }
        let labels = if c.version_digits() {
            let raw = c.raw();
            c.choices
                .iter()
                .take(PAGE)
                .enumerate()
                .map(|(i, t)| {
                    if i == 0 {
                        "空格"
                    } else if t.text == raw {
                        "回车"
                    } else {
                        "·"
                    }
                })
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        self.panel.lookup(
            c.pos,
            c.choices
                .iter()
                .enumerate()
                .map(|(i, x)| abbreviate(&x.text, if i % PAGE == 0 { 32 } else { 14 })),
            &labels,
        );
        self.indicate(symbol, title);
    }
    fn commit(&mut self, text: String, keep: bool, alternative: Option<String>) {
        if keep && self.context() && self.composer.prefs.shared() && !self.composer.literal_context
        {
            self.field.submit(&text, alternative);
        } else {
            self.field = Field::default()
        }
        if !keep {
            self.composer.break_context()
        }
        self.composer.clear();
        self.job = None;
        self.tracker.disarm();
        self.redraw();
        self.panel.commit(&text);
    }
    fn pick(&mut self, pos: usize) {
        let c = &mut self.composer;
        if pos >= c.choices.len() {
            return;
        }
        let previous = (pos > 0
            && !c.has_prefix()
            && c.fixed.is_none()
            && !c.literal_context
            && c.choices[0].corrected.is_empty()
            && c.choices[pos].corrected.is_empty())
        .then(|| {
            if c.choices[pos].shared {
                c.choices[pos].contextual.clone()
            } else {
                c.choices[0].text.clone()
            }
        });
        if let Some(text) = c.select(pos) {
            self.commit(text, true, previous)
        } else {
            self.redraw()
        }
    }
    fn advance(&mut self, n: isize) {
        if !self.composer.keys.is_empty() {
            self.composer.move_by(n);
            self.redraw()
        }
    }
}
