use super::*;
use serde_json::{Value, json};
use std::{sync::mpsc::TryRecvError, time::Instant};
use voice::{Event, Recording};

struct Session {
    recording: Recording,
    start: Instant,
    stop: Option<Instant>,
    first: Option<f64>,
    preview: Option<Instant>,
}

struct Sample {
    pcm: Vec<u8>,
    raw: String,
    text: String,
    metrics: Value,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Listening(Session),
    Review(Sample),
}

pub(super) struct Lab {
    ui: Ui,
    stage: RefCell<Stage>,
    timer: RefCell<Option<glib::SourceId>>,
    choice: gtk::DropDown,
    meter: art::Meter,
    action: gtk::Button,
    abort: gtk::Button,
    status: gtk::Label,
    score: gtk::Label,
    text: gtk::Label,
    raw: gtk::Label,
    feedback: adw::PreferencesGroup,
}

impl Lab {
    pub fn build(page: &gtk::Box, ui: &Ui) -> Rc<Self> {
        let header = line(12);
        let title = label("跟读测试", "page-title");
        title.set_hexpand(true);
        header.append(&title);
        let names = trials::READINGS.iter().map(|r| r.0).collect::<Vec<_>>();
        let choice = gtk::DropDown::from_strings(&names);
        choice.set_tooltip_text(Some("更换试读稿"));
        header.append(&choice);
        page.append(&header);
        let script = column(14);
        script.add_css_class("tile");
        script.add_css_class("sheet");
        let reading = label("", "reading");
        script.append(&reading);
        let tip = label("", "reading-tip");
        script.append(&tip);
        page.append(&script);
        let action = button("开始录音", "suggested-action");
        let abort = button("取消", "flat");
        let status = label("", "caption");
        status.set_hexpand(true);
        let meter = art::Meter::new();
        let actions = line(12);
        actions.append(&action);
        actions.append(&abort);
        actions.append(&status);
        actions.append(&meter.area);
        script.append(&actions);
        let score = label("", "heading");
        let raw = label("", "dim-label");
        let text = label("", "reading");
        for l in [&score, &text, &raw] {
            l.set_visible(false);
            l.set_selectable(true);
            page.append(l);
        }
        let feedback = corrections(page, ui, &text, &raw);
        storage(page, ui);

        let lab = Rc::new(Self {
            ui: ui.clone(),
            stage: RefCell::default(),
            timer: RefCell::default(),
            choice,
            meter,
            action,
            abort,
            status,
            score,
            text,
            raw,
            feedback,
        });
        let pick = glib::clone!(
            #[weak]
            lab,
            move |choice: &gtk::DropDown| {
                let (_, script, note) = trials::READINGS[choice.selected() as usize];
                reading.set_label(script);
                reading.set_visible(!script.is_empty());
                tip.set_label(note);
                lab.clear();
                lab.idle("确认前不保存录音");
            }
        );
        pick(&lab.choice);
        lab.choice.connect_selected_notify(pick);
        lab.action.connect_clicked(glib::clone!(
            #[weak]
            lab,
            move |_| lab.press()
        ));
        lab.abort.connect_clicked(glib::clone!(
            #[weak]
            lab,
            move |_| {
                lab.cancel();
            }
        ));
        ui.observe(glib::clone!(
            #[weak]
            lab,
            move |_| {
                if matches!(*lab.stage.borrow(), Stage::Idle) {
                    let ready = voice::available("sense");
                    if ready != lab.action.is_sensitive() {
                        lab.idle("确认前不保存录音");
                    }
                }
            }
        ));
        lab
    }
    fn clear(&self) {
        for l in [&self.score, &self.raw, &self.text] {
            l.set_label("");
            l.set_visible(false);
        }
    }
    fn idle(&self, msg: &str) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        self.stage.take();
        self.meter.level(0);
        self.action.set_label("开始录音");
        self.abort.set_visible(false);
        self.feedback.set_sensitive(true);
        self.choice.set_sensitive(true);
        let ready = voice::available("sense");
        self.action.set_sensitive(ready);
        self.status.set_label(if ready {
            msg
        } else {
            "请先安装听写模型"
        });
    }
    pub fn cancel(&self) -> bool {
        if matches!(*self.stage.borrow(), Stage::Idle) {
            return false;
        }
        self.clear();
        self.idle("已取消，未保存");
        true
    }
    fn press(self: &Rc<Self>) {
        let mut stage = self.stage.borrow_mut();
        match &mut *stage {
            Stage::Idle => {
                let mut p = Settings::load();
                p.style = "smart".into();
                let recording = match voice::start(&p, true, "", "") {
                    Ok(r) => r,
                    Err(e) => {
                        self.ui.toast(&e.to_string());
                        return;
                    }
                };
                self.clear();
                self.choice.set_sensitive(false);
                self.feedback.set_sensitive(false);
                self.abort.set_visible(true);
                self.action.set_label("停止并对照");
                self.status.set_label("正在录音…");
                *stage = Stage::Listening(Session {
                    recording,
                    start: Instant::now(),
                    stop: None,
                    first: None,
                    preview: None,
                });
                let timer = glib::timeout_add_local(
                    Duration::from_millis(50),
                    glib::clone!(
                        #[weak(rename_to=lab)]
                        self,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            match lab.poll() {
                                Ok(None) => return glib::ControlFlow::Continue,
                                Ok(Some(sample)) => {
                                    lab.stage.replace(Stage::Review(sample));
                                    lab.timer.replace(Some(glib::timeout_add_local_once(
                                        Duration::from_secs(300),
                                        glib::clone!(
                                            #[weak]
                                            lab,
                                            move || {
                                                lab.timer.take();
                                                lab.cancel();
                                            }
                                        ),
                                    )));
                                }
                                Err(e) => {
                                    lab.timer.take();
                                    lab.clear();
                                    lab.idle(&e);
                                }
                            }
                            glib::ControlFlow::Break
                        }
                    ),
                );
                self.timer.replace(Some(timer));
            }
            Stage::Listening(s) => {
                if s.stop.is_none() {
                    s.recording.stop();
                    s.stop = Some(Instant::now());
                    self.meter.level(0);
                    self.status.set_label("校正中…");
                    self.action.set_sensitive(false);
                }
            }
            Stage::Review(sample) => {
                match samples::save(
                    &sample.pcm,
                    &sample.raw,
                    &sample.text,
                    &sample.text,
                    sample.metrics.clone(),
                ) {
                    Ok(id) => {
                        drop(stage);
                        self.idle(&format!(
                            "已保存  ·  {}",
                            id.rsplit('-').next().unwrap_or(&id)
                        ));
                        self.ui.refresh();
                    }
                    Err(e) => self.ui.toast(&format!("未能保存，{e}")),
                }
            }
        }
    }
    fn poll(&self) -> Result<Option<Sample>, String> {
        let mut stage = self.stage.borrow_mut();
        let Stage::Listening(s) = &mut *stage else {
            return Err("录音已结束".into());
        };
        loop {
            match s.recording.events.try_recv() {
                Ok(Event::Level(volume, _)) if s.stop.is_none() => {
                    let t = s.start.elapsed().as_secs();
                    self.meter.level(volume);
                    self.status
                        .set_label(&format!("录音中   {:02}:{:02}", t / 60, t % 60));
                }
                Ok(Event::Level(..)) => {}
                Ok(Event::Partial(text) | Event::Commit(text)) => {
                    if !text.is_empty() {
                        s.first.get_or_insert(s.start.elapsed().as_secs_f64());
                    }
                    self.text.set_label(crate::text::tail(&text, 120));
                    self.text.set_visible(true);
                }
                Ok(Event::Preview { text, .. }) => {
                    self.meter.level(0);
                    s.preview.get_or_insert_with(Instant::now);
                    self.action.set_sensitive(false);
                    self.status.set_label("整理中…");
                    self.text.set_label(&text);
                    self.text.set_visible(true);
                }
                Ok(Event::Finished {
                    raw,
                    text,
                    pcm,
                    notice,
                    ..
                }) => {
                    self.meter.level(0);
                    let pcm = pcm.ok_or("未能保留录音")?;
                    let (mut metrics, summary) =
                        trials::grade(self.choice.selected() as usize, &raw, &text);
                    metrics["first_text_seconds"] = json!(s.first);
                    if let Some(t) = s.preview {
                        metrics["seconds"] = json!(t.elapsed().as_secs_f64());
                        metrics["preview_delay_seconds"] =
                            json!(s.stop.map(|v| t.duration_since(v).as_secs_f64()));
                    }
                    self.score.set_label(&summary);
                    self.text.set_label(&format!("整理稿\n{text}"));
                    self.raw.set_label(&format!("识别原稿\n{raw}"));
                    for l in [&self.score, &self.text, &self.raw] {
                        l.set_visible(true);
                    }
                    self.action.set_label("保存样本");
                    self.action.set_sensitive(true);
                    self.status.set_label("未保存，5 分钟后释放录音");
                    if !notice.is_empty() {
                        self.ui.toast(&notice);
                    }
                    return Ok(Some(Sample {
                        pcm,
                        raw,
                        text,
                        metrics,
                    }));
                }
                Ok(Event::Error(msg)) => return Err(msg),
                Err(TryRecvError::Disconnected) => return Err("录音中断".into()),
                Err(TryRecvError::Empty) => return Ok(None),
            }
        }
    }
}

fn corrections(
    page: &gtk::Box,
    ui: &Ui,
    edited: &gtk::Label,
    raw: &gtk::Label,
) -> adw::PreferencesGroup {
    let group = group(page, "听写纠错");
    let form = adw::ExpanderRow::builder()
        .title("添加纠错词")
        .subtitle("从已保存的联测中取词")
        .build();
    let old = adw::EntryRow::builder().title("误听词").build();
    let new = adw::EntryRow::builder().title("正确写法").build();
    let pick = button("取选词", "flat");
    let save = button("记住", "suggested-action");
    old.add_suffix(&pick);
    new.add_suffix(&save);
    form.add_row(&old);
    form.add_row(&new);
    group.add(&form);
    pick.connect_clicked(glib::clone!(
        #[weak]
        edited,
        #[weak]
        raw,
        #[weak]
        ui,
        #[weak]
        old,
        #[weak]
        new,
        move |_| {
            for l in [edited, raw] {
                if l.is_visible()
                    && let Some((a, b)) = l.selection_bounds()
                {
                    let word = l
                        .text()
                        .chars()
                        .skip(a as usize)
                        .take((b - a) as usize)
                        .collect::<String>();
                    if (2..=12).contains(&word.trim().chars().count()) {
                        old.set_text(word.trim());
                        new.grab_focus();
                        return;
                    }
                }
            }
            ui.toast("请在稿中选取 2–12 个字");
        }
    ));
    new.connect_entry_activated(glib::clone!(
        #[weak]
        save,
        move |_| save.emit_clicked()
    ));
    let saved = adw::ExpanderRow::new();
    group.add(&saved);
    save.connect_clicked(glib::clone!(
        #[weak]
        ui,
        #[weak]
        old,
        #[weak]
        new,
        #[weak]
        saved,
        move |_| {
            if ui.finish(text::remember(old.text().trim(), new.text().trim())) {
                old.set_text("");
                new.set_text("");
                saved.set_expanded(true);
            }
        }
    ));
    let rows = RefCell::new(Vec::<adw::ActionRow>::new());
    ui.observe(glib::clone!(
        #[weak]
        ui,
        move |_| {
            for r in rows.take() {
                saved.remove(&r);
            }
            let pairs = text::corrections();
            saved.set_title(&format!("已学纠正  ·  {}", pairs.len()));
            saved.set_visible(!pairs.is_empty());
            for (heard, wanted) in pairs {
                let r = row(&format!("{heard}  →  {wanted}"), "");
                let drop = button("忘记", "flat");
                drop.connect_clicked(glib::clone!(
                    #[weak]
                    ui,
                    move |_| {
                        ui.finish(text::forget(&heard));
                    }
                ));
                r.add_suffix(&drop);
                saved.add_row(&r);
                rows.borrow_mut().push(r);
            }
        }
    ));
    group
}

fn summary(data: &Value) -> String {
    let n = |k: &str| data[k].as_u64().unwrap_or_default() as f64;
    let mut fields = vec![format!(
        "{} 条  ·  {:.1} 秒",
        n("samples"),
        n("audio_ms") / 1000.
    )];
    if n("chars") > 0. {
        fields.push(format!("字错率 {:.1}%", 100. * n("errors") / n("chars")));
    }
    let marks = n("expected") + n("proposed");
    if marks > 0. {
        fields.push(format!("标点 F1 {:.1}%", 200. * n("matched") / marks));
    }
    for (k, title) in [("first", "首字"), ("preview", "预览"), ("edit", "整理")] {
        let count = n(&format!("{k}s"));
        if count > 0. {
            fields.push(format!("{title} {:.0} ms", n(&format!("{k}_ms")) / count));
        }
    }
    for (k, title) in [("timeouts", "超时"), ("shed", "跳过整理")] {
        if n(k) > 0. {
            fields.push(format!("{title} {} 次", n(k)));
        }
    }
    fields.join("  ·  ")
}

fn storage(page: &gtk::Box, ui: &Ui) {
    let store = group(page, "本机样本");
    store.set_description(Some("录音和识别稿最多保留 5 条，24 小时后清理。"));
    let refresh = gtk::Button::builder()
        .icon_name("view-refresh-symbolic")
        .tooltip_text("刷新")
        .css_classes(["flat"])
        .build();
    refresh.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| ui.refresh()
    ));
    store.set_header_suffix(Some(&refresh));
    let latest = row("", "");
    let open = button("打开文件夹", "flat");
    open.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| {
            if let Ok(dir) = samples::directory()
                && gio::AppInfo::launch_default_for_uri(
                    &gio::File::for_path(dir).uri(),
                    None::<&gio::AppLaunchContext>,
                )
                .is_ok()
            {
                return;
            }
            ui.toast("无法打开样本文件夹");
        }
    ));
    latest.add_suffix(&open);
    let wipe = button("清除", "flat");
    wipe.add_css_class("error");
    wipe.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| {
            ui.confirm(
                "清除所有样本？",
                "永久删除保存的录音和识别稿。",
                glib::clone!(
                    #[weak]
                    ui,
                    move || {
                        samples::prune(true);
                        ui.refresh();
                        if !samples::entries().is_empty() {
                            ui.toast("部分样本清除失败");
                        }
                    }
                ),
            );
        }
    ));
    latest.add_suffix(&wipe);
    store.add(&latest);
    let stats = adw::ExpanderRow::builder()
        .title("联测统计")
        .subtitle("按版本汇总，不含文字和录音")
        .build();
    store.add(&stats);
    let rows = RefCell::new(Vec::<adw::ActionRow>::new());
    let test = label("", "dim-label");
    page.append(&test);
    ui.observe(glib::clone!(
        #[weak]
        ui,
        move |p| {
            test.set_label(&format!(
                "在其他输入框按 {} 开始联测，{} 停止，空格确认并保存。",
                key_label(&hotkeys::test_key(&p.voice_key)),
                key_label(&p.voice_key)
            ));
            samples::prune(false);
            let entries = samples::entries();
            wipe.set_sensitive(!entries.is_empty());
            latest.set_title(&format!("已保存 {} 条", entries.len()));
            let info = entries
                .first()
                .map(|path| {
                    let id = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .and_then(|n| n.rsplit('-').next())
                        .unwrap_or("");
                    let seconds = path
                        .join("audio.wav")
                        .symlink_metadata()
                        .map(|m| m.len().saturating_sub(44) as f64 / 32000.)
                        .unwrap_or_default();
                    format!("最新 {id}  ·  {seconds:.1} 秒")
                })
                .unwrap_or_default();
            latest.set_subtitle(&info);
            for r in rows.take() {
                stats.remove(&r);
            }
            let totals = samples::totals();
            let data = totals.as_object().filter(|all| !all.is_empty());
            stats.set_sensitive(data.is_some());
            if let Some(all) = data {
                for (v, data) in all.iter().rev() {
                    let r = row(&format!("轻言 {v}"), &summary(data));
                    stats.add_row(&r);
                    rows.borrow_mut().push(r);
                }
                let r = row("保留样本和纠错词", "");
                let clear = button("清除统计", "flat");
                clear.add_css_class("error");
                clear.connect_clicked(glib::clone!(
                    #[weak]
                    ui,
                    move |_| {
                        ui.confirm(
                            "清除联测统计？",
                            "所有版本的统计将被永久删除。",
                            glib::clone!(
                                #[weak]
                                ui,
                                move || {
                                    ui.finish(samples::clear_totals());
                                }
                            ),
                        );
                    }
                ));
                r.add_suffix(&clear);
                stats.add_row(&r);
                rows.borrow_mut().push(r);
            }
        }
    ));
}
