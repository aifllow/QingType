use super::*;
use crate::install::{lexicon, reminder, session, update};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

// Once the user leaves the update panel, returning to it must not revive a
// pending automatic switch. The download and installation may still finish.
fn watch_foreground(button: gtk::Button) -> Option<(Arc<AtomicBool>, impl FnOnce())> {
    let window = button.root().and_downcast::<gtk::Window>()?;
    if !window.is_active() || !button.is_mapped() {
        return None;
    }
    let visible = Arc::new(AtomicBool::new(true));
    let active = visible.clone();
    let focus = window.connect_is_active_notify(move |w| {
        if !w.is_active() {
            active.store(false, Ordering::Release);
        }
    });
    let mapped = visible.clone();
    let unmap = button.connect_unmap(move |_| mapped.store(false, Ordering::Release));
    Some((visible, move || {
        window.disconnect(focus);
        button.disconnect(unmap);
    }))
}

struct Updates {
    next: RefCell<Option<String>>,
    message: gtk::Label,
    dot: gtk::Box,
}

impl Updates {
    fn show(&self, button: &gtk::Button, next: Option<String>, message: &str) {
        self.dot.set_visible(next.is_some());
        button.set_label(
            &next
                .as_ref()
                .map_or_else(|| "检查更新".into(), |v| format!("更新到 {v}")),
        );
        button.set_sensitive(true);
        self.message.set_label(message);
        self.next.replace(next);
    }

    fn run(self: &Rc<Self>, button: &gtk::Button, install: bool) {
        if !button.is_sensitive() {
            return;
        }
        let selected = self.next.borrow().clone().filter(|_| install);
        let updating = selected.is_some();
        let foreground = if updating {
            watch_foreground(button.clone())
        } else {
            None
        };
        button.set_sensitive(false);
        button.set_label(if updating {
            "正在更新…"
        } else {
            "正在检查…"
        });
        self.message.set_label(if updating {
            "下载并校验安装包"
        } else {
            "连接 GitHub"
        });
        let view = self.clone();
        let button = button.clone();
        glib::spawn_future_local(async move {
            let _hold = gio::Application::default().map(|app| app.hold());
            let result = gio::spawn_blocking(move || match selected {
                Some(v) => update::install_version(&v).map(|s| (None, s)),
                None => reminder::check().map(|next| {
                    let text = if next.is_some() {
                        "有新版本"
                    } else {
                        "已是最新版本"
                    };
                    (next, text.to_owned())
                }),
            })
            .await
            .unwrap_or_else(|_| Err("操作中断，请重试".into()));
            match result {
                Ok((next, note)) => {
                    if updating {
                        let version = note;
                        button.set_label("正在加载…");
                        let visible = foreground.as_ref().map(|(flag, _)| flag.clone());
                        let state = gio::spawn_blocking(move || {
                            if let Some(flag) = visible
                                && flag.load(Ordering::Acquire)
                                && crate::install::enabled()
                            {
                                session::refresh(
                                    session::target(),
                                    session::Request::Automatic(&flag),
                                )
                            } else {
                                session::status(session::target())
                            }
                        })
                        .await
                        .unwrap_or(session::State::Unknown);
                        view.show(
                            &button,
                            None,
                            &format!(
                                "已安装 {version}。{}重新打开设置窗口可使用新版界面。",
                                state.hint()
                            ),
                        );
                        button.set_label("已安装");
                        button.set_sensitive(false);
                    } else {
                        view.show(&button, next, &note);
                    }
                }
                Err(err) => view.show(&button, None, &err),
            }
            if let Some((_, disconnect)) = foreground {
                disconnect();
            }
        });
    }
}

fn dictionary(popover: &gtk::Popover) -> gtk::Box {
    let row = line(8);
    row.append(&label("公共词库", ""));
    let version = label("", "version-id");
    version.set_valign(Align::Center);
    row.append(&version);
    let status = label("", "dim-label");
    status.set_hexpand(true);
    status.set_xalign(1.);
    row.append(&status);
    let refresh = icon_button("view-refresh-symbolic", "更新词库");
    row.append(&refresh);
    let show_version = move || version.set_label(&text::lexicon::current().version.to_string());
    popover.connect_show(glib::clone!(
        #[strong]
        show_version,
        move |_| show_version()
    ));
    let run = move |button: &gtk::Button, automatic| {
        button.set_sensitive(false);
        status.set_label("更新中…");
        status.set_tooltip_text(None);
        let button = button.clone();
        let status = status.clone();
        let show_version = show_version.clone();
        glib::spawn_future_local(async move {
            let _hold = gio::Application::default().map(|app| app.hold());
            let result = gio::spawn_blocking(move || lexicon::sync(automatic))
                .await
                .unwrap_or_else(|_| Err("操作中断，请重试".into()));
            show_version();
            status.set_label(match result {
                Ok(true) => "已更新",
                Ok(false) => "已是最新",
                Err(err) => {
                    status.set_tooltip_text(Some(&err));
                    "更新失败"
                }
            });
            button.set_sensitive(true);
        });
    };
    crate::install::industry::schedule();
    if lexicon::due() {
        run(&refresh, true);
    }
    refresh.connect_clicked(move |b| run(b, false));
    row
}

pub(super) fn build(ui: &Ui, compact: &adw::Breakpoint) -> gtk::MenuButton {
    let brand = line(8);
    let logo = gtk::gdk_pixbuf::PixbufLoader::with_type("svg").unwrap();
    logo.set_size(36, 36);
    logo.write(include_bytes!("../../assets/icon.svg")).unwrap();
    logo.close().unwrap();
    let mark = gtk::Image::from_paintable(Some(&gdk::Texture::for_pixbuf(&logo.pixbuf().unwrap())));
    mark.set_pixel_size(36);
    let emblem = gtk::Overlay::new();
    emblem.set_child(Some(&mark));
    let dot = column(0);
    dot.add_css_class("update-dot");
    dot.set_halign(Align::End);
    dot.set_valign(Align::Start);
    emblem.add_overlay(&dot);
    brand.append(&emblem);
    let name = column(0);
    name.set_valign(Align::Center);
    let wordmark = label("轻言", "wordmark");
    wordmark.set_wrap(false);
    name.append(&wordmark);
    let version = label(&format!("v{VERSION}"), "version");
    version.set_wrap(false);
    name.append(&version);
    brand.append(&name);
    compact.add_setter(&wordmark, "visible", Some(&false.to_value()));

    let body = column(12);
    let popover = gtk::Popover::builder().child(&body).build();
    body.add_css_class("release-card");
    let title = line(12);
    let product = label("轻言 · QingType", "title-4");
    product.set_hexpand(true);
    title.append(&product);
    title.append(&label(VERSION, "version-id"));
    body.append(&title);
    let message = label("", "dim-label");
    message.set_max_width_chars(25);
    body.append(&message);
    let button = button("检查更新", "suggested-action");
    button.add_css_class("pill");
    body.append(&button);
    body.append(&dictionary(&popover));

    let auto = gtk::Switch::builder()
        .valign(Align::Center)
        .tooltip_text("自动检查轻言版本并更新公共词库")
        .build();
    let schedule = line(8);
    let caption = label("每天检查新版并更新词库", "");
    caption.set_hexpand(true);
    schedule.append(&caption);
    schedule.append(&auto);
    auto.set_active(Settings::load().check_updates);
    auto.connect_active_notify(glib::clone!(
        #[weak]
        ui,
        move |switch| {
            let active = switch.is_active();
            if active != Settings::load().check_updates
                && !ui.save(|p| {
                    p.check_updates = active;
                    Ok(())
                })
            {
                switch.set_active(!active);
            }
        }
    ));
    body.append(&schedule);
    body.append(&gtk::Separator::new(Horizontal));
    let links = line(4);
    links.set_halign(Align::Center);
    for (name, url) in [
        ("aifllow", "https://github.com/aifllow"),
        (
            "发布记录",
            concat!(env!("CARGO_PKG_REPOSITORY"), "/releases"),
        ),
        (
            "GPLv3+",
            concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/LICENSE"),
        ),
    ] {
        let link = gtk::LinkButton::with_label(url, name);
        if name == "aifllow" {
            link.set_tooltip_text(Some("开发者 · GitHub"));
        }
        links.append(&link);
    }
    body.append(&links);
    let menu = gtk::MenuButton::builder()
        .child(&brand)
        .popover(&popover)
        .tooltip_text(format!("轻言 {VERSION} · 版本与更新"))
        .css_classes(["flat", "brand"])
        .build();
    let view = Rc::new(Updates {
        next: RefCell::default(),
        message,
        dot,
    });
    if update::installed() && crate::install::enabled() {
        let context = ui.clone();
        glib::spawn_future_local(async move {
            let state = gio::spawn_blocking(|| session::status(session::target())).await;
            if matches!(state, Ok(session::State::Legacy | session::State::Switch)) {
                context.overlay.add_toast(
                    adw::Toast::builder()
                        .title("旧版轻言仍在运行，请到「组件」加载新版")
                        .timeout(8)
                        .build(),
                );
            }
        });
    }
    let latest = reminder::latest();
    view.show(
        &button,
        latest.clone(),
        if latest.is_some() {
            "有新版本"
        } else {
            "从 GitHub 获取正式版"
        },
    );
    if reminder::due() {
        view.run(&button, false);
    }
    popover.connect_show(glib::clone!(
        #[weak]
        button,
        #[weak]
        view,
        move |_| {
            if button.is_sensitive()
                && let Some(version) = reminder::latest()
                && view.next.borrow().as_ref() != Some(&version)
            {
                view.show(&button, Some(version), "有新版本");
            }
        }
    ));
    button.connect_clicked(move |b| view.run(b, true));
    menu
}
