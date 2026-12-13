use super::*;
use crate::install::{
    self, PACKS, Pack,
    session::{self, State},
};
use std::sync::mpsc;

fn size(mib: u64) -> String {
    if mib < 1024 {
        format!("{mib} MiB")
    } else {
        format!("{:.1} GiB", mib as f64 / 1024.)
    }
}

fn free_space() -> Option<u64> {
    let path = crate::config::data();
    path.ancestors().find_map(|dir| {
        let info = gio::File::for_path(dir)
            .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
            .ok()?;
        Some(info.attribute_uint64("filesystem::free") >> 20)
    })
}

fn keyboard(page: &gtk::Box, ui: &Ui) {
    let banner = line(14);
    banner.set_css_classes(&["stage", "setup-banner", "actions"]);
    let text = column(4);
    text.set_hexpand(true);
    text.append(&label("轻言 · QingType", "setup-title"));
    let note = label("双拼、全拼，离线可用", "setup-note");
    text.append(&note);
    let enable = button("启用轻言", "listen");
    banner.append(&text);
    banner.append(&enable);
    let state = Rc::new(Cell::new(None));
    let run = glib::clone!(
        #[weak]
        ui,
        move |b: &gtk::Button, clicked: bool| {
            let prior = state.get();
            let state = state.clone();
            let note = note.clone();
            let button = b.clone();
            button.set_sensitive(false);
            glib::spawn_future_local(async move {
                let _hold = gio::Application::default().map(|app| app.hold());
                let legacy = prior == Some(State::Legacy);
                if clicked && legacy {
                    let dialog = adw::AlertDialog::builder()
                        .heading("已完成输入和听写？")
                        .body("旧版无法检测待选拼音。确认后会临时切到普通键盘，仅退出旧版轻言，再切回新版。请先完成输入并停止听写。")
                        .close_response("cancel")
                        .default_response("cancel")
                        .build();
                    dialog.add_responses(&[("cancel", "稍后"), ("start", "已完成，加载新版")]);
                    if dialog.choose_future(Some(&ui.overlay)).await != "start" {
                        button.set_sensitive(true);
                        return;
                    }
                }
                button.set_label("正在检查");
                let result = gio::spawn_blocking(move || {
                    if !install::enabled() && clicked {
                        install::enable()?;
                    }
                    let target = session::target();
                    Ok(
                        if clicked && matches!(prior, Some(State::Legacy | State::Switch)) {
                            session::refresh(
                                target,
                                session::Request::Manual {
                                    confirmed_legacy: legacy,
                                },
                            )
                        } else {
                            session::status(target)
                        },
                    )
                })
                .await
                .unwrap_or_else(|_| Err(String::from("检查中断，请重试")));
                state.set(result.as_ref().ok().copied());
                let caption = match result {
                    Ok(current) => {
                        note.set_label(current.hint());
                        match current {
                            State::Ready | State::Running => "已启用",
                            State::Switch | State::Legacy => "加载新版",
                            State::Login | State::Unknown => "重新检查",
                        }
                    }
                    Err(msg) => {
                        note.set_label(&msg);
                        "重试"
                    }
                };
                button.set_label(caption);
                button.set_sensitive(!matches!(state.get(), Some(State::Ready | State::Running)));
            });
        }
    );
    enable.connect_map(glib::clone!(
        #[strong]
        run,
        move |b| {
            if install::enabled() {
                run(b, false);
            }
        }
    ));
    enable.connect_clicked(move |b| run(b, true));
    page.append(&banner);
}

enum Control {
    Download(gtk::CheckButton),
    Import(gtk::Button),
}

struct Choice {
    pack: &'static Pack,
    control: Control,
    amount: gtk::Label,
}

impl Choice {
    fn new(group: &adw::PreferencesGroup, pack: &'static Pack) -> Self {
        let item = row(pack.title, pack.detail);
        let amount = label("", "pack-size");
        amount.set_wrap(false);
        item.add_suffix(&amount);
        let control = if pack.local {
            let open = button("导入…", "flat");
            item.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
            item.add_suffix(&open);
            Control::Import(open)
        } else {
            let check = gtk::CheckButton::new();
            item.add_prefix(&check);
            item.set_activatable_widget(Some(&check));
            Control::Download(check)
        };
        let links = column(2);
        for &(name, url) in pack.links {
            let link = gtk::LinkButton::with_label(url, name);
            link.set_halign(Align::Start);
            links.append(&link);
        }
        let details = gtk::MenuButton::builder()
            .icon_name("help-about-symbolic")
            .direction(gtk::ArrowType::Left)
            .tooltip_text("来源与许可")
            .css_classes(["flat", "circular"])
            .valign(Align::Center)
            .popover(&gtk::Popover::builder().child(&links).build())
            .build();
        item.add_suffix(&details);
        group.add(&item);
        Self {
            pack,
            control,
            amount,
        }
    }

    fn check(&self) -> Option<&gtk::CheckButton> {
        match &self.control {
            Control::Download(b) if b.is_sensitive() => Some(b),
            _ => None,
        }
    }
}

async fn choose(pack: &Pack, ui: &Ui) -> Option<std::path::PathBuf> {
    if let Some(dep) = PACKS
        .iter()
        .find(|p| Some(p.id) == pack.requires() && !p.installed())
    {
        ui.toast(&format!("请先安装{}", dep.title));
        return None;
    }
    if free_space().is_some_and(|n| n < pack.mib) {
        ui.toast("磁盘空间不足");
        return None;
    }
    let rights = gtk::CheckButton::with_label("我有权在本机使用该模型");
    let dialog = adw::AlertDialog::builder()
        .heading(format!("导入{}", pack.title))
        .body("选择本地模型文件夹。只导入通过校验的文件。")
        .extra_child(&rights)
        .close_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", "取消"), ("select", "选择文件夹")]);
    dialog.set_response_enabled("select", false);
    rights.connect_toggled(glib::clone!(
        #[weak]
        dialog,
        move |b| dialog.set_response_enabled("select", b.is_active())
    ));
    if dialog.choose_future(Some(&ui.overlay)).await != "select" {
        return None;
    }
    let parent = ui.overlay.root().and_downcast::<gtk::Window>()?;
    let chooser = gtk::FileDialog::builder()
        .title(pack.title)
        .modal(true)
        .build();
    let file = chooser.select_folder_future(Some(&parent)).await.ok()?;
    if !file.is_native() {
        ui.toast("请选择本地文件夹");
    }
    file.path()
}

struct Picker {
    list: adw::PreferencesGroup,
    choices: Vec<Choice>,
    consent: gtk::CheckButton,
    fetch: gtk::Button,
    hint: gtk::Label,
    pending: gtk::Spinner,
    disk: gtk::Label,
}

impl Picker {
    fn selected(&self) -> impl Iterator<Item = &'static Pack> {
        self.choices
            .iter()
            .filter(|c| c.check().is_some_and(|b| b.is_active()))
            .map(|c| c.pack)
    }

    fn update(&self) {
        if self.pending.is_spinning() {
            return;
        }
        let space = free_space();
        self.disk.set_label(
            &space
                .map(|n| format!("可用 {}", size(n)))
                .unwrap_or_default(),
        );
        let total = self.selected().map(|p| p.mib).sum::<u64>();
        let enough = space.is_none_or(|free| free >= total + 1024);
        self.consent.set_sensitive(total > 0);
        self.fetch
            .set_sensitive(total > 0 && enough && self.consent.is_active());
        let hint = if total == 0 && PACKS.iter().all(Pack::installed) {
            "全部组件已安装".into()
        } else if total == 0 {
            "只打字可跳过下载。点 ⓘ 查看来源与许可。".into()
        } else if !enough {
            format!("空间不足，建议至少留出 {}", size(total + 1024))
        } else {
            format!("下载约 {} · 在本机运行", size(total))
        };
        self.hint.set_label(&hint);
    }

    fn refresh(&self) {
        if self.pending.is_spinning() {
            return;
        }
        for c in &self.choices {
            let installed = c.pack.installed();
            match &c.control {
                Control::Download(check) if installed == check.is_sensitive() => {
                    check.set_sensitive(!installed);
                    check.set_active(installed);
                }
                Control::Import(open) => open.set_visible(!installed),
                _ => {}
            }
            if installed {
                c.amount.set_label("已安装");
            } else {
                c.amount.set_label(&size(c.pack.mib));
            }
        }
        self.update();
    }

    async fn run(self: Rc<Self>, ui: Ui, local: Option<&'static Pack>) {
        if self.pending.is_spinning() {
            return;
        }
        let source = match local {
            Some(pack) => match choose(pack, &ui).await {
                Some(path) => Some((pack.id, path)),
                None => return,
            },
            None if self.fetch.is_sensitive() => None,
            None => return,
        };
        let ids: Vec<_> = self.selected().map(|p| p.id.to_owned()).collect();
        let _hold = gio::Application::default().map(|app| app.hold());
        self.pending.start();
        self.list.set_sensitive(false);
        self.fetch.set_sensitive(false);
        self.consent.set_sensitive(false);
        self.hint.set_label(if local.is_some() {
            "正在导入…"
        } else {
            "准备下载…"
        });
        let (send, recv) = mpsc::channel::<String>();
        let hint = self.hint.clone();
        let timer = glib::timeout_add_local(Duration::from_millis(120), move || {
            if let Some(msg) = recv.try_iter().last() {
                hint.set_label(&msg);
            }
            glib::ControlFlow::Continue
        });
        let result = gio::spawn_blocking(move || match source {
            Some((id, path)) => install::import(id, &path),
            None => install::download(&ids, |msg| {
                let _ = send.send(msg);
            }),
        })
        .await
        .unwrap_or_else(|_| Err("安装中断".into()));
        timer.remove();
        self.pending.stop();
        self.list.set_sensitive(true);
        if local.is_none() {
            self.fetch
                .set_label(if result.is_ok() { "下载" } else { "重试" });
        }
        ui.refresh();
        match result {
            Ok(()) => {
                self.consent.set_active(false);
                ui.toast("安装完成，请重新切换输入源");
            }
            Err(msg) => self.hint.set_label(&msg),
        }
    }
}

pub(super) fn build(page: &gtk::Box, ui: &Ui) {
    style(include_str!("setup.css"));
    page.set_spacing(14);
    keyboard(page, ui);
    let list = group(page, "可选组件");
    list.add_css_class("packs");
    let choices = PACKS.iter().map(|pack| Choice::new(&list, pack)).collect();
    let picker = Rc::new(Picker {
        choices,
        list,
        consent: gtk::CheckButton::with_label("我同意所选组件的许可条款"),
        fetch: button("下载", "suggested-action"),
        hint: label("", "setup-hint"),
        disk: label("", "dim-label"),
        pending: gtk::Spinner::new(),
    });
    picker.list.set_header_suffix(Some(&picker.disk));
    let action = line(8);
    picker.consent.set_hexpand(true);
    action.append(&picker.consent);
    action.append(&picker.pending);
    action.append(&picker.fetch);
    page.append(&action);
    page.append(&picker.hint);
    picker.hint.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    picker.refresh();
    let start = glib::clone!(
        #[weak]
        picker,
        #[weak]
        ui,
        move |local| {
            glib::spawn_future_local(picker.run(ui, local));
        }
    );
    for c in &picker.choices {
        let pack = c.pack;
        let check = match &c.control {
            Control::Import(open) => {
                let start = start.clone();
                open.connect_clicked(move |_| start(Some(pack)));
                continue;
            }
            Control::Download(check) => check,
        };
        check.connect_toggled(glib::clone!(
            #[weak]
            picker,
            move |b| {
                picker.consent.set_active(false);
                picker.fetch.set_label("下载");
                if b.is_sensitive() {
                    for other in &picker.choices {
                        let linked = if b.is_active() {
                            pack.requires() == Some(other.pack.id)
                        } else {
                            other.pack.requires() == Some(pack.id)
                        };
                        if linked && let Some(check) = other.check() {
                            check.set_active(b.is_active());
                        }
                    }
                }
                picker.update();
            }
        ));
    }
    picker.consent.connect_toggled(glib::clone!(
        #[weak]
        picker,
        move |_| picker.update()
    ));
    picker.fetch.connect_clicked(move |_| start(None));
    ui.observe(move |_| picker.refresh());
}
