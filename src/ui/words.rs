use super::*;
use crate::config::Entry;

fn add(p: &mut Settings, code: String, name: String, alias: Option<String>) -> Result<(), String> {
    if p.glossary.contains_key(&code) {
        return Err("简码已用于共享专名".into());
    }
    if let Some(alias) = alias {
        text::validate(&code, &name, &alias)?;
        if p.phrases.contains_key(&code) {
            return Err("简码已用于个人短语".into());
        }
        if p.glossary.len() >= 64 {
            return Err("最多共享 64 个专名".into());
        }
        let duplicate = |s: &str| {
            !s.is_empty() && (s.eq_ignore_ascii_case(&name) || s.eq_ignore_ascii_case(&alias))
        };
        if p.glossary
            .values()
            .any(|v| duplicate(&v.name) || duplicate(&v.alias))
        {
            return Err("专名或误认与已有条目重复".into());
        }
        p.glossary.insert(code, Entry { name, alias });
    } else {
        if !(1..=32).contains(&code.len())
            || !code.bytes().all(|b| b.is_ascii_lowercase())
            || !(1..=200).contains(&name.chars().count())
        {
            return Err("简码用 1–32 个字母，短语限 1–200 个字".into());
        }
        p.phrases.insert(code, name);
    }
    Ok(())
}

fn preview(entry: &adw::EntryRow, sample: &'static str, class: &str) -> gtk::Label {
    let value = label(sample, class);
    value.set_ellipsize(gtk::pango::EllipsizeMode::End);
    value.set_wrap(false);
    entry.connect_changed(glib::clone!(
        #[weak]
        value,
        move |e| {
            let s = e.text();
            value.set_label(if s.trim().is_empty() {
                sample
            } else {
                s.trim()
            });
        }
    ));
    value
}

pub(super) fn build(page: &gtk::Box, ui: &Ui) {
    let [phrases, names, industry] = sections(page, "词库", ["个人短语", "共享专名", "行业词库"]);
    super::industry::build(&industry, ui);
    for (page, shared, example, phrase) in [
        (phrases, false, "shfg", "稍后发给你"),
        (names, true, "nd", "NeoDesk"),
    ] {
        let code = adw::EntryRow::builder()
            .title("简码 · 英文字母")
            .input_purpose(gtk::InputPurpose::Alpha)
            .build();
        let name = adw::EntryRow::builder()
            .title(if shared { "专名" } else { "展开内容" })
            .build();
        let alias = adw::EntryRow::builder().title("常见误认（可选）").build();
        let sample = column(15);
        sample.add_css_class("tile");
        sample.add_css_class(if shared { "guide" } else { "exercise" });
        let hint = if shared {
            "键盘与听写共用"
        } else {
            "输入简码，按空格展开"
        };
        sample.append(&label(hint, "tile-title"));
        let demo = line(15);
        let shortcut = preview(&code, example, "sample-code");
        shortcut.set_max_width_chars(9);
        demo.append(&shortcut);
        demo.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        demo.append(&preview(&name, phrase, "example"));
        sample.append(&demo);
        page.append(&sample);
        let form = group(&page, "");
        form.add(&code);
        form.add(&name);
        if shared {
            form.add(&alias);
        }
        let save = button(
            if shared {
                "添加专名"
            } else {
                "保存短语"
            },
            "suggested-action",
        );
        save.set_halign(Align::End);
        page.append(&save);
        code.connect_entry_activated(glib::clone!(
            #[weak]
            name,
            move |_| {
                name.grab_focus();
            }
        ));
        let last = if shared { &alias } else { &name };
        last.connect_entry_activated(glib::clone!(
            #[weak]
            save,
            move |_| save.emit_clicked()
        ));
        save.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| {
                let key = code.text().trim().to_ascii_lowercase();
                let value = name.text().trim().to_owned();
                let heard = shared.then(|| alias.text().trim().to_owned());
                if ui.save(|p| add(p, key, value, heard)) {
                    for input in [&code, &name, &alias] {
                        input.set_text("");
                    }
                    code.grab_focus();
                    ui.toast("已保存");
                }
            }
        ));

        let saved = group(&page, if shared { "已共享" } else { "已保存" });
        let rows = RefCell::new(Vec::<adw::ActionRow>::new());
        ui.observe(glib::clone!(
            #[weak]
            ui,
            move |p| {
                for r in rows.take() {
                    saved.remove(&r);
                }
                let append = |key: &String, title: &str, desc: &str| {
                    let item = row(title, desc);
                    let remove = icon_button("user-trash-symbolic", "移除");
                    let key = key.clone();
                    remove.connect_clicked(glib::clone!(
                        #[weak]
                        ui,
                        move |_| {
                            ui.save(|p| {
                                if shared {
                                    p.glossary.remove(&key);
                                } else {
                                    p.phrases.remove(&key);
                                }
                                Ok(())
                            });
                        }
                    ));
                    item.add_suffix(&remove);
                    saved.add(&item);
                    rows.borrow_mut().push(item);
                };
                if shared {
                    for (code, entry) in &p.glossary {
                        let subtitle = if entry.alias.is_empty() {
                            code.clone()
                        } else {
                            format!("{code}   ·   误认「{}」", entry.alias)
                        };
                        append(code, &entry.name, &subtitle);
                    }
                } else {
                    for (code, phrase) in &p.phrases {
                        append(code, phrase, code);
                    }
                }
                saved.set_visible(!rows.borrow().is_empty());
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinct_shortcuts() {
        let mut p = Settings::default();
        add(
            &mut p,
            "nd".into(),
            "NeoDesk".into(),
            Some("尼欧桌面".into()),
        )
        .unwrap();
        assert!(add(&mut p, "nd".into(), "短语".into(), None).is_err());
        assert!(add(&mut p, "ne".into(), "neodesk".into(), Some("".into())).is_err());
        assert!(add(&mut p, "5b".into(), "短语".into(), None).is_err());
    }
}
