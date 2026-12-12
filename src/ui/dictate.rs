use super::*;
use std::{sync::mpsc::TryRecvError, time::Instant};
use voice::{Event, Recording};

struct Session {
    original: gtk::TextBuffer,
    cursor: i32,
    anchor: i32,
    recording: Recording,
    timer: Option<glib::SourceId>,
    drafts: Option<(String, String)>,
}

struct Dictation {
    session: RefCell<Option<Session>>,
    editor: gtk::TextView,
    controls: gtk::Box,
    review: gtk::Box,
    status: gtk::Label,
    compare: gtk::ToggleButton,
    action: gtk::Button,
    level: Box<dyn Fn(u8)>,
}

pub(super) fn bind(
    ui: &Ui,
    editor: &gtk::TextView,
    start: &gtk::Button,
    controls: &gtk::Box,
    review: &gtk::Box,
    status: &gtk::Label,
    on_level: impl Fn(u8) + 'static,
) -> Cancel {
    let cancel = button("取消", "flat");
    let pad = Rc::new(Dictation {
        session: RefCell::default(),
        editor: editor.clone(),
        controls: controls.clone(),
        review: review.clone(),
        status: status.clone(),
        compare: gtk::ToggleButton::builder()
            .label("原文")
            .valign(Align::Center)
            .build(),
        action: button("停止", "listen"),
        level: Box::new(on_level),
    });
    pad.action.add_css_class("confirm");
    pad.compare.add_css_class("polish");
    review.set_visible(false);
    review.append(&pad.action);
    review.append(&pad.compare);
    review.append(&cancel);

    start.connect_clicked(glib::clone!(
        #[weak]
        pad,
        #[weak]
        ui,
        move |_| pad.begin(&ui)
    ));
    cancel.connect_clicked(glib::clone!(
        #[weak]
        pad,
        move |_| {
            pad.end(false);
        }
    ));
    pad.compare.connect_toggled(glib::clone!(
        #[weak]
        pad,
        move |_| pad.display()
    ));
    pad.action.connect_clicked(glib::clone!(
        #[weak]
        pad,
        move |b| {
            if let Some(job) = pad.session.borrow().as_ref()
                && job.drafts.is_none()
            {
                job.recording.stop();
                (pad.level)(0);
                b.set_sensitive(false);
                pad.status.remove_css_class("live");
                pad.status.set_label("识别中…");
                return;
            }
            pad.end(true);
        }
    ));
    Rc::new(move |discard| {
        if !discard
            && pad
                .session
                .borrow()
                .as_ref()
                .is_some_and(|s| s.drafts.is_some())
        {
            return false;
        }
        pad.end(false)
    })
}

impl Dictation {
    fn begin(self: &Rc<Self>, ui: &Ui) {
        if self.session.borrow().is_some() {
            return;
        }
        let prefs = Settings {
            voice_direct: false,
            ..Settings::load()
        };
        let recording = match voice::start(&prefs, false, "", "") {
            Ok(r) => r,
            Err(e) => return ui.toast(&e.to_string()),
        };
        let original = self.editor.buffer();
        let started = Instant::now();
        let timer = glib::timeout_add_local(
            Duration::from_millis(40),
            glib::clone!(
                #[weak(rename_to=pad)]
                self,
                #[weak]
                ui,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || pad.poll(&ui, started)
            ),
        );
        self.session.replace(Some(Session {
            cursor: original.cursor_position(),
            anchor: original.iter_at_mark(&original.selection_bound()).offset(),
            original,
            recording,
            timer: Some(timer),
            drafts: None,
        }));
        self.action.set_label("停止");
        self.action.set_sensitive(true);
        self.compare.set_visible(false);
        self.compare.set_active(false);
        self.status.add_css_class("live");
        self.status.set_label("●   录音中   00:00");
        self.controls.set_visible(false);
        self.review.set_visible(true);
        self.action.grab_focus();
        self.editor.set_editable(false);
        self.editor.set_cursor_visible(false);
        self.editor.set_buffer(Some(&gtk::TextBuffer::default()));
    }

    fn end(&self, accept: bool) -> bool {
        let Some(job) = self.session.take() else {
            return false;
        };
        if let Some(timer) = job.timer {
            timer.remove();
        }
        job.recording.cancel();
        (self.level)(0);
        let buf = job.original;
        self.editor.set_buffer(Some(&buf));
        buf.select_range(
            &buf.iter_at_offset(job.cursor),
            &buf.iter_at_offset(job.anchor),
        );
        if accept && let Some((raw, draft)) = job.drafts {
            let text = if self.compare.is_active() { raw } else { draft };
            if !text.trim().is_empty() {
                buf.begin_user_action();
                buf.delete_selection(false, true);
                buf.insert_at_cursor(&text);
                buf.end_user_action();
            }
        }
        self.editor.set_editable(true);
        self.editor.set_cursor_visible(true);
        self.editor.scroll_mark_onscreen(&buf.get_insert());
        self.review.set_visible(false);
        self.controls.set_visible(true);
        if self.editor.is_mapped() {
            self.editor.grab_focus();
        }
        true
    }

    fn display(&self) {
        if let Some((raw, draft)) = self
            .session
            .borrow()
            .as_ref()
            .and_then(|s| s.drafts.as_ref())
        {
            self.editor
                .buffer()
                .set_text(if self.compare.is_active() { raw } else { draft });
        }
    }

    fn poll(&self, ui: &Ui, started: Instant) -> glib::ControlFlow {
        let mut session = self.session.borrow_mut();
        let Some(job) = session.as_mut() else {
            return glib::ControlFlow::Break;
        };
        if self.action.is_sensitive() && job.drafts.is_none() {
            let s = started.elapsed().as_secs();
            self.status
                .set_label(&format!("●   录音中   {:02}:{:02}", s / 60, s % 60));
        }
        loop {
            let event = match job.recording.events.try_recv() {
                Ok(e) => e,
                Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(_) => Event::Error("听写中断".into()),
            };
            let (raw, text, busy) = match event {
                Event::Level(v, _) => {
                    if self.action.is_sensitive() {
                        (self.level)(v);
                    }
                    continue;
                }
                Event::Partial(s) | Event::Commit(s) => {
                    let buf = self.editor.buffer();
                    buf.set_text(&s);
                    self.editor.scroll_mark_onscreen(&buf.get_insert());
                    continue;
                }
                Event::Preview { raw, text, .. } => (raw, text, true),
                Event::Finished {
                    raw, text, notice, ..
                } => {
                    if !notice.is_empty() {
                        ui.toast(&notice);
                    }
                    (raw, text, false)
                }
                Event::Error(e) => {
                    let text = pad::contents(&self.editor.buffer());
                    if text.is_empty() {
                        ui.toast(&e);
                    } else {
                        ui.toast("听写中断，已保留文字");
                    }
                    let (raw, draft) = job.drafts.take().unwrap_or_else(|| (text.clone(), text));
                    (raw, draft, false)
                }
            };
            if text.trim().is_empty() {
                job.timer.take();
                drop(session);
                self.end(false);
                return glib::ControlFlow::Break;
            }
            (self.level)(0);
            self.status.remove_css_class("live");
            self.status
                .set_label(if busy { "整理中…" } else { "待确认" });
            self.compare.set_visible(raw != text);
            self.action
                .set_label(if busy { "用当前稿" } else { "插入" });
            self.action.set_sensitive(true);
            job.drafts = Some((raw, text));
            if !busy {
                job.timer.take();
            }
            drop(session);
            self.display();
            return busy.into();
        }
    }
}
