use super::*;
use crate::install::industry::{self, Item, Listing};

enum Action {
    Refresh,
    Download(Item),
    Select(String, Option<bool>),
}

impl Action {
    fn run(self) -> Result<(), String> {
        match self {
            Self::Refresh => industry::refresh().map(|_| ()),
            Self::Download(info) => industry::download(info),
            Self::Select(id, enabled) => industry::configure(&id, enabled),
        }
    }
}

pub(super) fn build(page: &gtk::Box, ui: &Ui) {
    page.connect_map(glib::clone!(
        #[weak]
        ui,
        move |page| show(page, &ui)
    ));
}

fn show(page: &gtk::Box, ui: &Ui) {
    if !page.is_sensitive() {
        return;
    }
    page.set_sensitive(false);
    let (page, ui) = (page.clone(), ui.clone());
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(industry::list)
            .await
            .unwrap_or_else(|_| Err("操作中断，请重试".into()));
        while let Some(child) = page.first_child() {
            page.remove(&child);
        }
        page.set_sensitive(true);
        match result {
            Ok(entries) => render(&page, &ui, entries),
            Err(err) => page.append(&label(&err, "dim-label")),
        }
    });
}

fn render(page: &gtk::Box, ui: &Ui, entries: Vec<Listing>) {
    let run = glib::clone!(
        #[weak]
        page,
        #[weak]
        ui,
        move |task: Action, trigger: Option<&gtk::Button>| {
            if !page.is_sensitive() {
                return;
            }
            page.set_sensitive(false);
            if let Some(button) = trigger {
                button.set_width_request(button.width());
                button.set_child(Some(&gtk::Spinner::builder().spinning(true).build()));
            }
            glib::spawn_future_local(async move {
                let _hold = gio::Application::default().map(|app| app.hold());
                let status = gio::spawn_blocking(move || task.run())
                    .await
                    .unwrap_or_else(|_| Err("操作中断，请重试".into()));
                page.set_sensitive(true);
                show(&page, &ui);
                if let Err(message) = status {
                    ui.toast(&message);
                }
            });
        }
    );
    if entries.is_empty() {
        let fetch = button("获取目录", "suggested-action");
        fetch.set_halign(Align::Center);
        fetch.add_css_class("pill");
        fetch.connect_clicked(move |b| run(Action::Refresh, Some(b)));
        let status = adw::StatusPage::builder()
            .icon_name("folder-download-symbolic")
            .title("按需添加行业词库")
            .description("从 GitHub 获取目录，只下载你选择的词库。")
            .child(&fetch)
            .build();
        page.append(&status);
        return;
    }
    let n = entries
        .iter()
        .filter(|row| !row.broken && row.saved.as_ref().is_some_and(|p| p.enabled))
        .count();
    let list = group(page, &format!("已启用 {n} 个词库"));
    let refresh = icon_button("view-refresh-symbolic", "刷新目录");
    refresh.connect_clicked(glib::clone!(
        #[strong]
        run,
        move |b| run(Action::Refresh, Some(b))
    ));
    list.set_header_suffix(Some(&refresh));
    for Listing {
        info,
        saved,
        broken,
    } in entries
    {
        let item = saved.as_ref().map_or(&info, |p| &p.info);
        let title = row(
            &item.name,
            &format!(
                "{} 词  ·  {} KiB  ·  v{}",
                item.count,
                item.size.div_ceil(1024),
                item.version
            ),
        );
        let offer = match &saved {
            None => Some(("下载", info)),
            Some(p) if p.info.version < info.version => Some(("更新", info)),
            Some(p) if broken => Some(("修复", p.info.clone())),
            _ => None,
        };
        if let Some((label, info)) = offer {
            let fetch = button(label, "flat");
            fetch.add_css_class("accent");
            fetch.connect_clicked(glib::clone!(
                #[strong]
                run,
                move |b| run(Action::Download(info.clone()), Some(b))
            ));
            title.add_suffix(&fetch);
        }
        if let Some(local) = saved {
            if broken {
                title.set_subtitle("文件缺失或损坏");
            }
            let id = local.info.id;
            let switch = gtk::Switch::builder()
                .valign(Align::Center)
                .active(local.enabled)
                .sensitive(!broken || local.enabled)
                .tooltip_text("启用词库")
                .build();
            switch.connect_active_notify(glib::clone!(
                #[strong]
                run,
                #[strong]
                id,
                move |s| run(Action::Select(id.clone(), Some(s.is_active())), None)
            ));
            title.add_suffix(&switch);
            let remove = icon_button("user-trash-symbolic", "移除词库");
            remove.connect_clicked(glib::clone!(
                #[strong]
                run,
                move |b| run(Action::Select(id.clone(), None), Some(b))
            ));
            title.add_suffix(&remove);
        }
        list.add(&title);
    }
}
