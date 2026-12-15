use super::*;
use voice::Event;

pub(super) fn contents(buf: &gtk::TextBuffer) -> String {
    let (a, b) = buf.bounds();
    buf.text(&a, &b, true).to_string()
}

fn replace(buf: &gtk::TextBuffer, text: &str) {
    let (mut start, mut end) = buf.bounds();
    buf.begin_user_action();
    buf.delete(&mut start, &mut end);
    buf.insert_at_cursor(text);
    buf.end_user_action();
}

fn mode(ui: &Ui, editor: &gtk::TextView) -> adw::ToggleGroup {
    let modes = adw::ToggleGroup::new();
    modes.add_css_class("modes");
    modes.set_halign(Align::Start);
    for (name, title) in [("double", "小鹤双拼"), ("full", "全拼")] {
        modes.add(adw::Toggle::builder().name(name).label(title).build());
    }
    ui.observe(glib::clone!(
        #[weak]
        modes,
        move |p| modes.set_active_name(Some(&p.mode))
    ));
    modes.connect_active_name_notify(glib::clone!(
        #[weak]
        ui,
        #[weak]
        editor,
        move |modes| {
            if let Some(mode) = modes.active_name()
                && ui.save(|p| {
                    p.mode = mode.into();
                    Ok(())
                })
            {
                editor.grab_focus();
            }
        }
    ));
    let file = gio::File::for_path(crate::config::prefs());
    if let Some(parent) = file.parent() {
        let _ = parent.make_directory_with_parents(gio::Cancellable::NONE);
    }
    if let Ok(watch) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
        watch.connect_changed(glib::clone!(
            #[weak]
            ui,
            #[weak]
            modes,
            move |_, _, _, event| {
                if event == gio::FileMonitorEvent::ChangesDoneHint
                    && modes.active_name().as_deref() != Some(Settings::load().mode.as_str())
                {
                    ui.refresh();
                }
            }
        ));
        modes.connect_destroy(move |_| {
            watch.cancel();
        });
    }
    modes
}

pub(super) fn build(
    page: &gtk::Box,
    ui: &Ui,
    compact: &adw::Breakpoint,
) -> (gtk::TextView, Cancel) {
    let stage = gtk::Overlay::new();
    stage.add_css_class("stage");
    stage.set_overflow(gtk::Overflow::Hidden);
    stage.set_vexpand(true);
    let halo = art::Halo::new();
    stage.set_child(Some(&halo.area));
    let surface = column(24);
    surface.add_css_class("surface");
    stage.add_overlay(&surface);
    stage.set_measure_overlay(&surface, true);
    page.append(&stage);
    let editor = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .accepts_tab(false)
        .css_classes(["pad"])
        .build();
    let modes = mode(ui, &editor);
    surface.append(&modes);
    let status = label("", "voice-status");
    status.set_halign(Align::Start);
    surface.append(&status);
    let focus = glib::clone!(
        #[weak]
        editor,
        move |_: &adw::Breakpoint| {
            glib::idle_add_local_once(move || {
                if editor.is_mapped() && editor.is_editable() {
                    editor.grab_focus();
                }
            });
        }
    );
    compact.connect_apply(focus.clone());
    compact.connect_unapply(focus);
    let scroll = gtk::ScrolledWindow::builder()
        .min_content_height(136)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&editor)
        .build();
    let field = gtk::Overlay::new();
    field.set_child(Some(&scroll));
    let hint = label("写点什么…", "placeholder");
    hint.set_valign(Align::Start);
    hint.set_can_target(false);
    field.add_overlay(&hint);
    surface.append(&field);
    let actions = line(10);
    actions.add_css_class("actions");
    surface.append(&actions);
    let review = line(10);
    review.add_css_class("actions");
    surface.append(&review);
    let start = gtk::Button::builder().css_classes(["listen"]).build();
    let mic = line(8);
    mic.append(&gtk::Image::from_icon_name(
        "audio-input-microphone-symbolic",
    ));
    mic.append(&label("听写", ""));
    let hotkey = label("", "hotkey");
    hotkey.set_ellipsize(gtk::pango::EllipsizeMode::End);
    hotkey.set_max_width_chars(18);
    mic.append(&hotkey);
    start.set_child(Some(&mic));
    let improve = button("✦   整理", "polish");
    let restore = icon_button("edit-undo-symbolic", "撤销  Ctrl + Z");
    let copy = icon_button("edit-copy-symbolic", "复制");
    let clear = icon_button("user-trash-symbolic", "清空");
    let count = label("0 字", "counter");
    count.set_hexpand(true);
    count.set_xalign(1.);
    actions.append(&start);
    actions.append(&improve);
    actions.append(&count);
    actions.append(&restore);
    actions.append(&copy);
    actions.append(&clear);
    compact.add_setter(&hotkey, "visible", Some(&false.to_value()));
    compact.add_setter(&actions, "spacing", Some(&4i32.to_value()));
    let buf = editor.buffer();
    let cancel_voice = dictate::bind(
        ui,
        &editor,
        &start,
        &actions,
        &review,
        &status,
        glib::clone!(
            #[strong]
            halo,
            move |value| halo.level(value)
        ),
    );
    ui.observe(glib::clone!(
        #[weak]
        start,
        #[weak]
        hotkey,
        #[weak]
        improve,
        #[strong]
        halo,
        move |p| {
            halo.appearance(p.theme);
            let key = key_label(&p.voice_key);
            hotkey.set_label(&key);
            let ready = voice::available("sense");
            start.set_tooltip_text(Some(if ready {
                "点按听写，确认后插入"
            } else {
                "请先安装听写模型"
            }));
            start.set_sensitive(ready && improve.is_sensitive());
        }
    ));
    halo.area.connect_resize(glib::clone!(
        #[weak]
        editor,
        move |area, width, _| {
            if !area.has_css_class("subdued") {
                editor.set_right_margin(width / 3);
            }
        }
    ));
    let composing = Rc::new(Cell::new(false));
    let update = glib::clone!(
        #[weak]
        buf,
        #[weak]
        editor,
        #[weak]
        hint,
        #[weak]
        review,
        #[weak]
        modes,
        #[weak]
        status,
        #[weak]
        clear,
        #[weak]
        copy,
        #[strong]
        halo,
        #[strong]
        composing,
        move || {
            let empty = buf.char_count() == 0;
            let dictating = review.is_visible();
            let quiet = empty && !dictating && !composing.get();
            hint.set_visible(quiet);
            clear.set_sensitive(!empty);
            copy.set_sensitive(!empty);
            modes.set_visible(!dictating);
            status.set_visible(dictating);
            let wide = !dictating && buf.char_count() > 40;
            if wide != halo.area.has_css_class("subdued") {
                if wide {
                    halo.area.add_css_class("subdued");
                    editor.set_right_margin(0);
                } else {
                    halo.area.remove_css_class("subdued");
                    editor.set_right_margin(halo.area.width() / 3);
                }
            }
        }
    );
    update();
    review.connect_visible_notify(glib::clone!(
        #[strong]
        update,
        move |_| update()
    ));
    editor.connect_preedit_changed(glib::clone!(
        #[strong]
        update,
        #[strong]
        halo,
        move |_, text| {
            composing.set(!text.is_empty());
            update();
            halo.strike();
        }
    ));
    buf.connect_changed(move |_| {
        update();
        halo.strike();
    });
    let revision = Rc::new(Cell::new(0_u64));
    buf.connect_changed(glib::clone!(
        #[strong]
        revision,
        move |buf| {
            revision.set(revision.get() + 1);
            count.set_label(&format!("{} 字", buf.char_count()));
        }
    ));
    buf.bind_property("can-undo", &restore, "visible")
        .sync_create()
        .build();
    restore.connect_clicked(glib::clone!(
        #[weak]
        editor,
        move |_| {
            editor.buffer().undo();
            editor.grab_focus();
        }
    ));
    clear.connect_clicked(glib::clone!(
        #[weak]
        editor,
        move |_| {
            replace(&editor.buffer(), "");
            editor.grab_focus();
        }
    ));
    copy.connect_clicked(glib::clone!(
        #[weak]
        editor,
        #[weak]
        ui,
        move |_| {
            let text = contents(&editor.buffer());
            if !text.is_empty() {
                editor.clipboard().set_text(&text);
                ui.toast("已复制");
            }
        }
    ));
    let timer = Rc::new(Cell::new(None::<glib::SourceId>));
    let reset = glib::clone!(
        #[weak]
        start,
        #[weak]
        improve,
        move || {
            improve.set_sensitive(true);
            start.set_sensitive(voice::available("sense"));
            improve.set_label("✦   整理");
        }
    );
    let cancel: Cancel = Rc::new(glib::clone!(
        #[strong]
        timer,
        #[strong]
        reset,
        move |discard| {
            if let Some(source) = timer.take() {
                source.remove();
                reset();
                return true;
            }
            cancel_voice(discard)
        }
    ));
    improve.connect_clicked(glib::clone!(
        #[weak(rename_to=mic_button)]
        start,
        #[weak]
        editor,
        #[weak]
        ui,
        move |button| {
            let buf = editor.buffer();
            let raw = contents(&buf);
            if raw.trim().is_empty() {
                ui.toast("请先输入要整理的文字");
                editor.grab_focus();
                return;
            }
            if buf.char_count() > 6000 {
                ui.toast("一次最多整理 6,000 字");
                return;
            }
            let mut prefs = Settings::load();
            prefs.style = "smart".into();
            let job = voice::edit(&raw, &prefs, "");
            let start = revision.get();
            mic_button.set_sensitive(false);
            button.set_sensitive(false);
            button.set_label("整理中…");
            let source = glib::timeout_add_local(
                Duration::from_millis(50),
                glib::clone!(
                    #[weak]
                    ui,
                    #[strong]
                    timer,
                    #[strong]
                    reset,
                    #[strong]
                    revision,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        if start != revision.get() {
                            ui.toast("内容有变，已停止整理");
                        } else {
                            match job.events.try_recv() {
                                Ok(Event::Finished { text, .. })
                                    if !text.is_empty() && text != raw =>
                                {
                                    replace(&buf, &text);
                                }
                                Ok(Event::Error(err)) => ui.toast(&err),
                                Ok(Event::Finished { .. }) => ui.toast("已保留原文"),
                                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                    ui.toast("整理中断")
                                }
                                _ => return glib::ControlFlow::Continue,
                            }
                        }
                        timer.take();
                        reset();
                        glib::ControlFlow::Break
                    }
                ),
            );
            timer.set(Some(source));
        }
    ));

    let deck = line(18);
    deck.set_homogeneous(true);
    compact.add_setter(&deck, "orientation", Some(&Vertical.to_value()));
    deck.append(&practice(&editor, ui));
    deck.append(&shortcuts(ui));
    page.append(&deck);
    (editor, cancel)
}

fn tile(title: &str, icon: &str, class: &str) -> (gtk::Box, gtk::Box) {
    let tile = column(13);
    tile.add_css_class("tile");
    tile.add_css_class(class);
    let heading = line(9);
    let mark = gtk::Image::from_icon_name(icon);
    mark.add_css_class("badge");
    heading.append(&mark);
    let name = label(title, "tile-title");
    name.set_hexpand(true);
    heading.append(&name);
    tile.append(&heading);
    (tile, heading)
}

fn practice(editor: &gtk::TextView, ui: &Ui) -> gtk::Box {
    let (tile, heading) = tile("连打练习", "input-keyboard-symbolic", "exercise");
    let next = icon_button("view-refresh-symbolic", "换一句");
    heading.append(&next);
    let cases = [
        ("你好世界", "nihcuijp", "nihaoshijie"),
        ("我用 Rust 写代码", "woysRustxpddma", "woyongRustxiedaima"),
        ("今天下午有空吗", "jbtmxxwuyzksma", "jintianxiawuyoukongma"),
        ("会议纪要", "hvyijiyc", "huiyijiyao"),
    ];
    let deck = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::SlideLeft)
        .transition_duration(280)
        .vexpand(true)
        .build();
    tile.append(&deck);
    let index = Rc::new(Cell::new(0usize));
    let dots = line(5);
    let mut pages = vec![];
    for (title, short, long) in cases {
        let item = column(7);
        item.set_valign(Align::Center);
        let example = label(title, "example");
        item.append(&example);
        let code = label(short, "code");
        ui.observe(glib::clone!(
            #[weak]
            code,
            #[weak]
            example,
            move |p| {
                let (goal, short, long) = match (title, p.mixed, p.spacing) {
                    ("我用 Rust 写代码", false, _) => {
                        ("请把文件发给我", "qkbawfjmfagwwo", "qingbawenjianfageiwo")
                    }
                    ("我用 Rust 写代码", _, false) => ("我用Rust写代码", short, long),
                    _ => (title, short, long),
                };
                example.set_label(goal);
                code.set_label(if p.mode == "full" { long } else { short });
            }
        ));
        item.append(&code);
        deck.add_child(&item);
        let dot = line(0);
        dot.add_css_class("dot");
        dots.append(&dot);
        pages.push((item, dot, example));
    }
    let footer = line(8);
    dots.set_valign(Align::Center);
    footer.append(&dots);
    let result = label("空格确认", "caption");
    result.set_hexpand(true);
    result.set_xalign(1.);
    footer.append(&result);
    tile.append(&footer);
    let show = glib::clone!(
        #[weak]
        deck,
        #[weak]
        editor,
        #[strong]
        index,
        move || {
            let i = index.get();
            deck.set_visible_child(&pages[i].0);
            for (j, (_, dot, ..)) in pages.iter().enumerate() {
                if i == j {
                    dot.add_css_class("current")
                } else {
                    dot.remove_css_class("current")
                }
            }
            let buf = editor.buffer();
            let mut start = buf.end_iter();
            start.backward_chars(32);
            let matched = buf
                .text(&start, &buf.end_iter(), false)
                .ends_with(pages[i].2.text().as_str());
            result.set_label(if matched {
                "✓  已完成"
            } else {
                "空格确认"
            });
        }
    );
    ui.observe(glib::clone!(
        #[strong]
        show,
        move |_| show()
    ));
    next.connect_clicked(glib::clone!(
        #[weak]
        editor,
        #[strong]
        show,
        move |_| {
            index.set((index.get() + 1) % cases.len());
            show();
            editor.grab_focus();
        }
    ));
    editor.buffer().connect_changed(move |_| show());
    tile
}

fn shortcuts(ui: &Ui) -> gtk::Box {
    let (tile, heading) = tile(
        "常用按键",
        "preferences-desktop-keyboard-shortcuts-symbolic",
        "guide",
    );
    let pop = gtk::Popover::new();
    let keys = column(11);
    pop.set_child(Some(&keys));
    let more = gtk::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .tooltip_text("全部快捷键")
        .css_classes(["flat", "circular"])
        .popover(&pop)
        .build();
    heading.append(&more);
    for (i, (key, title)) in [
        ("Shift", "切换中英文"),
        ("Tab", "切换双拼和全拼"),
        ("回车", "原样输入"),
        ("Ctrl  ←  →", "按音节移动"),
        ("Ctrl  退格", "删除上个音节"),
        ("Ctrl  Del", "忘记已学词"),
        ("Alt  [  ]", "取词首字或尾字"),
        ("Ctrl  ↵", "整理首选句"),
        ("Esc", "取消输入"),
    ]
    .into_iter()
    .enumerate()
    {
        let item = line(30);
        let title = label(title, "");
        title.set_hexpand(true);
        item.append(&title);
        item.append(&label(key, "key"));
        if i == 0 {
            ui.observe(glib::clone!(
                #[weak]
                item,
                move |p| item.set_sensitive(p.shift)
            ));
        }
        if i < 3 {
            tile.append(&item);
        } else {
            keys.append(&item);
        }
    }
    tile
}
