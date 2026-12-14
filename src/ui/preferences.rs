use super::*;
use crate::config::Theme;
use glib::translate::IntoGlib;

fn swatch(theme: Theme) -> gtk::DrawingArea {
    use gtk::cairo::{LineCap, LinearGradient};
    use std::f64::consts::PI;

    let preview = gtk::DrawingArea::builder()
        .content_width(64)
        .content_height(46)
        .can_target(false)
        .build();
    preview.set_draw_func(move |_, cr, w, h| {
        let half = (f64::from(w) / 2. - 4.).clamp(23., 58.);
        cr.translate(f64::from(w) / 2., f64::from(h) / 2.);
        cr.arc(half - 18., 0., 18., -PI / 2., PI / 2.);
        cr.arc(18. - half, 0., 18., PI / 2., 1.5 * PI);
        cr.close_path();
        let (bg, rim, ink) = match theme {
            Theme::Prism => (0xffffff, [0x24cf96, 0xffc239, 0xff675d, 0x567bff], 0x326bff),
            Theme::Pulse => (0x151214, [0x393435, 0xff7748, 0xffb49c, 0x393435], 0xff9167),
            Theme::Orbit => (0x504486, [0x7961ca, 0xc3acff, 0xa697fc, 0x7160bc], 0xe7dfff),
        };
        use super::art::rgb;
        let [r, g, b] = rgb(bg);
        cr.set_source_rgb(r, g, b);
        let _ = cr.fill_preserve();
        let gradient = LinearGradient::new(-half, 10., half, -10.);
        for (i, color) in rim.into_iter().enumerate() {
            let [r, g, b] = rgb(color);
            gradient.add_color_stop_rgb(i as f64 / 3., r, g, b);
        }
        let _ = cr.set_source(gradient);
        cr.set_line_width(2.);
        let _ = cr.stroke();
        let [r, g, b] = rgb(ink);
        cr.set_source_rgb(r, g, b);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_width(3.);
        for (i, height) in [2., 5., 10., 6., 3., 7., 2.].into_iter().enumerate() {
            let x = (i as f64 - 3.) * 6.;
            cr.move_to(x, -height);
            cr.line_to(x, height);
        }
        let _ = cr.stroke();
    });
    preview
}

fn themes(page: &gtk::Box, ui: &Ui) {
    let choices = line(10);
    choices.add_css_class("theme-picker");
    choices.set_homogeneous(true);
    let mut first = None;
    for (theme, name) in Theme::ALL.into_iter().zip(["流光", "声场", "日常"]) {
        let tile = column(4);
        tile.append(&swatch(theme));
        let caption = line(4);
        caption.set_halign(Align::Center);
        caption.append(&label(name, "heading"));
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        caption.append(&check);
        tile.append(&caption);
        let control = gtk::ToggleButton::builder()
            .child(&tile)
            .css_classes(["theme-choice"])
            .build();
        control.update_property(&[gtk::accessible::Property::Label(name)]);
        if let Some(anchor) = &first {
            control.set_group(Some(anchor));
        } else {
            first = Some(control.clone());
        }
        control.connect_toggled(glib::clone!(
            #[weak]
            ui,
            move |button| {
                if button.is_active() {
                    ui.save(|p| {
                        p.select_theme(theme);
                        Ok(())
                    });
                }
            }
        ));
        choices.append(&control);
        ui.observe(move |p| {
            check.set_visible(p.theme == theme);
            if p.theme == theme {
                control.set_active(true);
            }
        });
    }
    page.append(&choices);

    let preview = gtk::Overlay::builder()
        .css_classes(["stage"])
        .overflow(gtk::Overflow::Hidden)
        .height_request(145)
        .build();
    let halo = art::Halo::new();
    preview.set_child(Some(&halo.area));
    let entry = gtk::Entry::builder()
        .placeholder_text("在这里试试…")
        .css_classes(["pad", "preview"])
        .has_frame(false)
        .valign(Align::Center)
        .build();
    entry.connect_changed(glib::clone!(
        #[strong]
        halo,
        move |_| halo.strike()
    ));
    ui.observe(move |p| halo.appearance(p.theme));
    preview.add_overlay(&entry);
    page.append(&preview);
}

fn desktop_keys() -> Vec<String> {
    let Some(source) = gio::SettingsSchemaSource::default() else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for name in [
        "org.gnome.desktop.wm.keybindings",
        "org.gnome.shell.keybindings",
        "org.gnome.mutter.keybindings",
        "org.gnome.settings-daemon.plugins.media-keys",
    ] {
        let Some(schema) = source.lookup(name, true) else {
            continue;
        };
        let settings = gio::Settings::new(name);
        for key in schema.list_keys() {
            if key == "custom-keybindings" {
                continue;
            }
            if let Some(list) = settings.value(&key).get::<Vec<String>>() {
                for shortcut in list {
                    if let Some((key, state)) = gtk::accelerator_parse(&shortcut)
                        && let Ok(Some(chord)) = hotkeys::capture(key.into_glib(), state.bits())
                    {
                        keys.push(chord);
                    }
                }
            }
        }
    }
    keys
}

fn shortcut(ui: &Ui) {
    let dialog = adw::AlertDialog::builder()
        .heading("听写快捷键")
        .body("按一个功能键，或用 Ctrl、Alt 搭配字母、数字或空格。")
        .build();
    dialog.add_responses(&[("cancel", "取消"), ("reset", "恢复 F8"), ("save", "使用")]);
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("save", false);
    let body = column(8);
    let hint = label("等待按键…", "title-2");
    let note = label("", "dim-label");
    for text in [&hint, &note] {
        text.set_xalign(0.5);
        body.append(text);
    }
    dialog.set_extra_child(Some(&body));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let reserved = desktop_keys();
    let candidate = Rc::new(RefCell::new(None::<String>));
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        candidate,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, state| {
            use gdk::Key;
            if matches!(
                key,
                Key::Escape | Key::Tab | Key::ISO_Left_Tab | Key::Return | Key::KP_Enter
            ) {
                return glib::Propagation::Proceed;
            }
            match hotkeys::capture(key.into_glib(), state.bits()) {
                Ok(None) => {}
                Err(err) => {
                    hint.set_label("请换一个快捷键");
                    note.set_label(&err);
                    candidate.take();
                    dialog.set_response_enabled("save", false);
                }
                Ok(Some(value)) => {
                    let test = hotkeys::test_key(&value);
                    let warn = if reserved.contains(&value) || reserved.contains(&test) {
                        "（与桌面快捷键冲突）"
                    } else if matches!(
                        value.as_str(),
                        "Ctrl+C" | "Ctrl+V" | "Ctrl+X" | "Ctrl+Z" | "Ctrl+A" | "Ctrl+S" | "Ctrl+F"
                    ) {
                        "（会覆盖编辑快捷键）"
                    } else {
                        ""
                    };
                    hint.set_label(&key_label(&value));
                    note.set_label(&format!("联测使用 {}{warn}", key_label(&test)));
                    candidate.replace(Some(value));
                    dialog.set_response_enabled("save", true);
                    dialog.set_default_response(Some("save"));
                }
            }
            glib::Propagation::Stop
        }
    ));
    dialog.add_controller(keys);
    dialog.connect_response(
        None,
        glib::clone!(
            #[weak]
            ui,
            move |_, id| {
                let key = match id {
                    "reset" => Some("F8".into()),
                    "save" => candidate.take(),
                    _ => None,
                };
                if let Some(key) = key {
                    ui.save(|p| {
                        p.voice_key = key;
                        Ok(())
                    });
                }
            }
        ),
    );
    dialog.present(Some(&ui.overlay));
}

fn memory(group: &adw::PreferencesGroup, ui: &Ui) {
    let words = adw::ExpanderRow::new();
    let all = row("键盘学习", "保留手动添加的词条和纠错词");
    let clear = button("清除", "flat");
    clear.add_css_class("error");
    clear.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| {
            ui.confirm(
                "清除选词记录和共享词？",
                "清除后无法恢复。手动添加的词条和联测样本会保留。",
                glib::clone!(
                    #[weak]
                    ui,
                    move || {
                        ui.finish(keyboard::clear_learning().and(text::clear_habits()));
                    }
                ),
            );
        }
    ));
    all.add_suffix(&clear);
    group.add(&words);
    group.add(&all);
    let rows = RefCell::new(Vec::<adw::ActionRow>::new());
    ui.observe(glib::clone!(
        #[weak]
        ui,
        move |_| {
            for r in rows.take() {
                words.remove(&r);
            }
            let learned = text::habits();
            words.set_title(&format!("已学共享词  ·  {}", learned.len()));
            words.set_sensitive(!learned.is_empty());
            if learned.is_empty() {
                words.set_expanded(false);
            }
            let count = keyboard::learned_count();
            all.set_title(&format!("键盘学习  ·  {count} 条"));
            clear.set_sensitive(count > 0 || !learned.is_empty() || keyboard::pending_checkpoint());
            for (from, to) in learned {
                let r = row(&format!("{from}  →  {to}"), "");
                let remove = button("忘记", "flat");
                remove.connect_clicked(glib::clone!(
                    #[weak]
                    ui,
                    move |_| {
                        ui.finish(text::forget_habit(&from, &to));
                    }
                ));
                r.add_suffix(&remove);
                words.add_row(&r);
                rows.borrow_mut().push(r);
            }
        }
    ));
}

pub(super) fn build(page: &gtk::Box, ui: &Ui) {
    macro_rules! toggle {
        ($group:ident,$field:ident,$title:literal) => {{
            let ctrl = adw::SwitchRow::builder().title($title).build();
            ctrl.connect_active_notify(glib::clone!(
                #[weak]
                ui,
                move |r| {
                    ui.save(|p| {
                        p.$field = r.is_active();
                        Ok(())
                    });
                }
            ));
            ui.observe(glib::clone!(
                #[weak]
                ctrl,
                move |p| ctrl.set_active(p.$field)
            ));
            $group.add(&ctrl);
            ctrl
        }};
    }
    macro_rules! combo {
        ($group:ident,$field:ident,$title:literal,$($value:expr=>$text:expr),+ $(,)?) => {{
            let values=[$($value),+];
            let model=gtk::StringList::new(&[$($text),+]);
            let ctrl=adw::ComboRow::builder().title($title).model(&model).build();
            ctrl.connect_selected_notify(glib::clone!(#[weak]ui,move |r|{
                if let Some(&value)=values.get(r.selected() as usize) {ui.save(|p|{p.$field=value.into();Ok(())});}
            }));
            ui.observe(glib::clone!(#[weak]ctrl,move |p|{
                if let Some(i)=values.iter().position(|v|p.$field==*v){ctrl.set_selected(i as u32);}
            }));
            $group.add(&ctrl);
            ctrl
        }};
    }

    let [typing, voice_page, learning, appearance] =
        sections(page, "偏好", ["键盘", "听写", "学习", "外观"]);
    let keyboard = group(&typing, "");
    combo!(keyboard,mode,"默认拼音","double"=>"小鹤双拼","full"=>"全拼")
        .set_subtitle("Ctrl + 分号");
    toggle!(keyboard, shift, "轻按 Shift 切换中英文");
    toggle!(keyboard, mixed, "识别英文和技术名词");
    toggle!(keyboard, spacing, "中英文之间自动留空");
    toggle!(keyboard, correct, "拼写建议");
    let semantic = toggle!(keyboard, semantic, "按语境选择同音词");
    let review = toggle!(keyboard, long_review, "长句复核");
    review.set_subtitle("复核 10 至 16 个音节的同音字，按键可能稍慢");
    toggle!(keyboard, long_preview, "预览长句").set_subtitle("按方向键修改拼音");

    let local = group(&learning, "本机学习");
    toggle!(local, use_context, "参考上下文")
        .set_subtitle("键盘最多参考光标前 96 字、后 48 字。听写可参考 4,096 字前文。");
    toggle!(local, learn, "学习选词").set_subtitle("关闭后暂停使用和更新，保留现有记录");
    let shared = toggle!(local, shared_learning, "键盘与听写共享纠正习惯");
    memory(&local, ui);

    themes(&appearance, ui);
    let hints = group(&appearance, "");
    toggle!(hints, light, "浅色外观");
    combo!(hints,strip,"悬浮条位置","auto"=>"跟随光标","edge"=>"靠屏幕边缘","off"=>"仅桌面顶栏");
    toggle!(hints, typing_hints, "选词时显示悬浮条");

    let dictation = group(&voice_page, "本机听写");
    dictation.set_description(Some("普通听写不留录音，静音 30 秒后停止。"));
    let binding = row("听写快捷键", "");
    let key = button("", "key");
    key.connect_clicked(glib::clone!(
        #[weak]
        ui,
        move |_| shortcut(&ui)
    ));
    binding.add_suffix(&key);
    binding.set_activatable_widget(Some(&key));
    dictation.add(&binding);
    combo!(dictation,voice_gesture,"启动方式","hybrid"=>"点按或按住","toggle"=>"仅点按","hold"=>"仅按住");
    combo!(dictation,voice_seconds,"时长上限",60u32=>"1 分钟",180=>"3 分钟",300=>"5 分钟",600=>"10 分钟");
    toggle!(dictation, voice_direct, "逐句直接上屏")
        .set_subtitle("跳过整段整理和确认，Esc 仅取消未上屏的内容");
    let asr = combo!(dictation,asr,"识别方案","sense"=>"SenseVoice","qwen06"=>"Qwen3-ASR 0.6B","qwen17"=>"Qwen3-ASR 1.7B");
    let style =
        combo!(dictation,style,"整段预览","smart"=>"智能整理","clean"=>"只去口头语","raw"=>"原文");
    let model = combo!(dictation,voice_model,"整理模型","auto"=>"自动","fast"=>"轻量 · 1.5B","quality"=>"优先使用 4B");
    let live = toggle!(dictation, live_edit, "说话时预先整理");

    let installed = adw::ExpanderRow::builder().title("本机模型").build();
    let mut statuses = Vec::new();
    for (id, name) in [
        ("sense", "Zipformer 和 SenseVoice"),
        ("qwen06", "Qwen3-ASR 0.6B"),
        ("qwen17", "Qwen3-ASR 1.7B"),
        ("fast", "Qwen 2.5  ·  1.5B"),
        ("quality", "Qwen 3  ·  4B"),
    ] {
        let item = row(name, "");
        let status = label("", "dim-label");
        item.add_suffix(&status);
        statuses.push((id, status));
        installed.add_row(&item);
    }
    dictation.add(&installed);

    ui.observe(move |p| {
        let enabled = p.learn && p.use_context;
        shared.set_sensitive(enabled);
        shared.set_subtitle(if enabled {
            "10 分钟内重复纠正两次后核对读音，只记短词和使用场景"
        } else {
            "先开启上下文和选词学习"
        });
        key.set_label(&key_label(&p.voice_key));
        binding.set_subtitle(&format!(
            "联测  {}",
            key_label(&hotkeys::test_key(&p.voice_key))
        ));
        let smart = !p.voice_direct && p.style == "smart";
        live.set_sensitive(smart);
        style.set_sensitive(!p.voice_direct);
        model.set_sensitive(smart);
        model.set_subtitle(if !smart {
            ""
        } else if !voice::available("fast") && !voice::available("quality") {
            "未安装整理模型，仅用规则修正断句"
        } else if p.voice_model == "auto" {
            "长段和断句异常的短句会在停录后校对"
        } else if !voice::available(&p.voice_model) {
            "所选模型未安装，使用已有模型"
        } else {
            ""
        });
        asr.set_sensitive(!p.voice_direct);
        asr.set_subtitle(if p.voice_direct {
            "逐句模式使用 SenseVoice"
        } else if !voice::available("sense") {
            "请先安装听写模型"
        } else if !voice::available(&p.asr) {
            "所选模型未安装，暂用 SenseVoice"
        } else if p.asr == "sense" {
            "Zipformer 实时预览，SenseVoice 句末校正"
        } else {
            "仅在识别分歧大时重听"
        });
        let context = crate::config::runtime().join("context/flax_model.msgpack");
        review.set_sensitive(p.semantic && context.is_file());
        semantic.set_subtitle(if context.is_file() {
            "本机中文模型"
        } else {
            "语境模型未安装"
        });
        for (name, status) in &statuses {
            status.set_label(if voice::available(name) {
                "已安装"
            } else {
                "未安装"
            });
        }
    });
}
