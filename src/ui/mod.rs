mod art;
mod dictate;
mod hud;
mod industry;
mod lab;
mod pad;
mod preferences;
mod setup;
mod trials;
mod updates;
mod words;

use crate::{config::Settings, hotkeys, keyboard, samples, text, voice};
use adw::prelude::*;
use gtk::{
    Align,
    Orientation::{Horizontal, Vertical},
    gdk,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

pub use hud::hud;

fn column(spacing: i32) -> gtk::Box {
    gtk::Box::new(Vertical, spacing)
}
fn line(spacing: i32) -> gtk::Box {
    gtk::Box::new(Horizontal, spacing)
}
fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .build();
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}
fn button(text: &str, class: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(text)
        .valign(Align::Center)
        .build();
    if !class.is_empty() {
        b.add_css_class(class);
    }
    b
}
fn row(title: &str, subtitle: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .build()
}
fn group(page: &gtk::Box, title: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(title).build();
    page.append(&g);
    g
}
fn sections<const N: usize>(page: &gtk::Box, title: &str, names: [&str; N]) -> [gtk::Box; N] {
    let header = line(12);
    let heading = label(title, "page-title");
    heading.set_hexpand(true);
    header.append(&heading);
    let tabs = adw::ToggleGroup::new();
    tabs.add_css_class("sections");
    header.append(&tabs);
    page.append(&header);
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::SlideLeftRight)
        .transition_duration(240)
        .vhomogeneous(false)
        .interpolate_size(true)
        .build();
    page.append(&stack);
    let panes = names.map(|name| {
        tabs.add(adw::Toggle::builder().name(name).label(name).build());
        let pane = column(18);
        stack.add_named(&pane, Some(name));
        pane
    });
    tabs.connect_active_name_notify(move |tab| {
        if let Some(name) = tab.active_name() {
            stack.set_visible_child_name(&name);
        }
    });
    panes
}
fn style(css: &str) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(css);
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
fn key_label(key: &str) -> String {
    key.replace("Space", "空格")
        .replace("Menu", "菜单键")
        .replace("AudioRecord", "录音键")
        .replace('+', " + ")
}

type Cancel = Rc<dyn Fn(bool) -> bool>;
type Observer = Box<dyn Fn(&Settings)>;
#[derive(Default)]
struct Context {
    overlay: adw::ToastOverlay,
    updating: Cell<bool>,
    observers: RefCell<Vec<Observer>>,
}
type Ui = Rc<Context>;

impl Context {
    fn observe(&self, f: impl Fn(&Settings) + 'static) {
        self.observers.borrow_mut().push(Box::new(f));
    }
    fn refresh(&self) {
        if self.updating.replace(true) {
            return;
        }
        let prefs = Settings::load();
        for f in self.observers.borrow().iter() {
            f(&prefs);
        }
        self.updating.set(false);
    }
    fn toast(&self, text: &str) {
        self.overlay.add_toast(
            adw::Toast::builder()
                .title(text)
                .use_markup(false)
                .timeout(2)
                .build(),
        );
    }
    fn save(&self, edit: impl FnOnce(&mut Settings) -> Result<(), String>) -> bool {
        if self.updating.get() {
            return false;
        }
        let mut prefs = Settings::load();
        let result = edit(&mut prefs).and_then(|()| {
            prefs.voice_hold = prefs.voice_gesture == "hold";
            prefs.save()
        });
        self.finish(result)
    }
    fn finish(&self, result: Result<(), String>) -> bool {
        self.refresh();
        if let Err(err) = result {
            self.toast(&err);
            false
        } else {
            true
        }
    }
    fn confirm(&self, title: &str, detail: &str, clear: impl Fn() + 'static) {
        let dialog = adw::AlertDialog::builder()
            .heading(title)
            .body(detail)
            .build();
        dialog.add_responses(&[("keep", "取消"), ("remove", "清除")]);
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("keep");
        dialog.set_default_response(Some("keep"));
        dialog.connect_response(Some("remove"), move |_, _| clear());
        dialog.present(Some(&self.overlay));
    }
}

fn icon_button(icon: &str, title: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(title)
        .css_classes(["flat", "circular"])
        .valign(Align::Center)
        .build()
}

fn navigation(body: &gtk::Box, brand: &gtk::MenuButton) -> adw::ToggleGroup {
    let header = adw::HeaderBar::new();
    header.add_css_class("topbar");
    header.pack_start(brand);
    let tabs = adw::ToggleGroup::new();
    tabs.set_homogeneous(true);
    tabs.set_valign(Align::Center);
    tabs.add_css_class("navigation");
    header.set_title_widget(Some(&tabs));
    body.append(&header);
    tabs
}

struct Workspace {
    window: adw::ApplicationWindow,
    stack: gtk::Stack,
    editor: gtk::TextView,
    brand: gtk::MenuButton,
    ui: Ui,
}
impl Workspace {
    fn new(app: &adw::Application) -> Self {
        let ui = Ui::default();
        style(include_str!("style.css"));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("轻言 · QingType")
            .default_width(820)
            .default_height(680)
            .width_request(420)
            .height_request(430)
            .content(&ui.overlay)
            .css_classes(["workspace"])
            .build();
        ui.observe(glib::clone!(
            #[weak]
            window,
            move |p| {
                for theme in crate::config::Theme::ALL {
                    if theme == p.theme {
                        window.add_css_class(theme.class());
                    } else {
                        window.remove_css_class(theme.class());
                    }
                }
                let manager = adw::StyleManager::default();
                if p.light {
                    window.remove_css_class("night");
                    manager.set_color_scheme(adw::ColorScheme::ForceLight);
                } else {
                    window.add_css_class("night");
                    manager.set_color_scheme(adw::ColorScheme::ForceDark);
                }
            }
        ));
        ui.refresh();
        let body = column(0);
        ui.overlay.set_child(Some(&body));
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::SlideLeftRight)
            .transition_duration(290)
            .vexpand(true)
            .build();
        let compact =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 702px").unwrap());
        compact.add_setter(&body, "css-classes", Some(&["compact"].to_value()));
        let brand = updates::build(&ui, &compact);
        let tabs = navigation(&body, &brand);
        body.append(&stack);
        let page = |name: &str, title: &str, icon: &str| {
            let page = column(20);
            page.add_css_class("page");
            page.add_css_class(name);
            let clamp = adw::Clamp::builder()
                .maximum_size(920)
                .tightening_threshold(840)
                .child(&page)
                .build();
            let scroll = gtk::ScrolledWindow::builder()
                .child(&clamp)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build();
            stack.add_named(&scroll, Some(name));
            let item = line(8);
            item.set_halign(Align::Center);
            item.append(&gtk::Image::from_icon_name(icon));
            let text = label(title, "");
            text.set_wrap(false);
            compact.add_setter(&text, "visible", Some(&false.to_value()));
            item.append(&text);
            tabs.add(
                adw::Toggle::builder()
                    .name(name)
                    .label(title)
                    .tooltip(title)
                    .child(&item)
                    .build(),
            );
            page
        };
        let main = page("settings", "试打", "input-keyboard-symbolic");
        let lexicon = page("phrases", "词库", "user-bookmarks-symbolic");
        let trials = page("lab", "联测", "audio-input-microphone-symbolic");
        let options = page("preferences", "偏好", "preferences-system-symbolic");
        let components = page("setup", "组件", "folder-download-symbolic");
        let (editor, cancel_pad) = pad::build(&main, &ui, &compact);
        window.add_breakpoint(compact);
        tabs.connect_active_name_notify(glib::clone!(
            #[weak]
            stack,
            move |tabs| {
                if let Some(name) = tabs.active_name() {
                    stack.set_visible_child_name(&name)
                }
            }
        ));
        let lab = Rc::new(std::cell::OnceCell::<Rc<lab::Lab>>::new());
        let cancel = {
            let lab = lab.clone();
            move |discard| cancel_pad(discard) | lab.get().is_some_and(|l| l.cancel())
        };
        stack.connect_visible_child_name_notify(glib::clone!(
            #[weak]
            ui,
            #[strong]
            cancel,
            #[weak]
            editor,
            move |s| {
                cancel(false);
                tabs.set_active_name(s.visible_child_name().as_deref());
                match s.visible_child_name().as_deref() {
                    Some("settings") => {
                        editor.grab_focus();
                    }
                    Some("setup") if components.first_child().is_none() => {
                        setup::build(&components, &ui)
                    }
                    Some("preferences") if options.first_child().is_none() => {
                        preferences::build(&options, &ui)
                    }
                    Some("phrases") if lexicon.first_child().is_none() => {
                        words::build(&lexicon, &ui)
                    }
                    Some("lab") => {
                        lab.get_or_init(|| lab::Lab::build(&trials, &ui));
                    }
                    _ => {}
                }
                ui.refresh();
            }
        ));
        window.connect_is_active_notify(glib::clone!(
            #[weak]
            ui,
            #[strong]
            cancel,
            move |w| {
                if w.is_active() {
                    ui.refresh()
                } else {
                    cancel(false);
                }
            }
        ));
        window.connect_close_request(glib::clone!(
            #[strong]
            ui,
            #[strong]
            cancel,
            move |_| {
                cancel(true);
                ui.observers.borrow_mut().clear();
                glib::Propagation::Proceed
            }
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak]
            stack,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| (key == gdk::Key::Escape
                && cancel(stack.visible_child_name().as_deref() == Some("settings")))
            .into()
        ));
        window.add_controller(keys);
        Self {
            window,
            stack,
            editor,
            brand,
            ui,
        }
    }
    fn show(&self, name: &str) {
        if name != "updates" {
            self.stack.set_visible_child_name(name);
        }
        self.ui.refresh();
        self.window.present();
        if name == "updates" {
            let menu = self.brand.clone();
            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                if menu.is_mapped() {
                    menu.popup()
                }
            });
        } else if name == "settings" {
            self.editor.grab_focus();
        }
    }
}

pub fn run(page: &str) {
    glib::set_application_name("轻言 · QingType");
    let app = adw::Application::builder()
        .application_id("io.github.qingyan.Input")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let state = std::cell::OnceCell::new();
    app.connect_command_line(move |app, args| {
        let args = args.arguments();
        let page = args.get(1).and_then(|s| s.to_str()).unwrap_or("settings");
        state.get_or_init(|| Workspace::new(app)).show(page);
        glib::ExitCode::SUCCESS
    });
    app.run_with_args(&["qingyan", page]);
}
