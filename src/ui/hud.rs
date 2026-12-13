use super::*;
use gdk4_x11::{X11Monitor, X11Surface};
use std::os::fd::AsFd;
use x11rb::{
    connection::Connection,
    protocol::{
        shape::{self, ConnectionExt as _},
        xproto::*,
    },
    rust_connection::RustConnection,
};

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Status {
    phase: String,
    mode: String,
    title: String,
    keys: Vec<(String, String)>,
    level: u8,
    timer: String,
    detail: String,
    cursor: Option<[i32; 4]>,
    units: String,
}

type Rect = [i32; 4];

fn cursor([x, y, w, h]: Rect, scale: i32, [left, top, width, height]: Rect) -> Option<Rect> {
    if h <= 0 || w < 0 || (x == 0 && y == 0 && w <= 1) || w / scale > width || h / scale > height {
        return None;
    }
    let (x, y, h) = (x.div_euclid(scale), y.div_euclid(scale), (h / scale).max(1));
    ((left..left + width).contains(&x) && (top..top + height).contains(&y.saturating_add(h / 2)))
        .then_some([x, y, (w / scale).max(1), h])
}

#[derive(Default)]
struct Placement {
    area: Rect,
    band: Option<(i32, i32)>,
    last: Option<Rect>,
}

impl Placement {
    fn place(
        &mut self,
        area: Rect,
        (w, h): (i32, i32),
        caret: Option<Rect>,
        edge: bool,
        pointer: Option<i32>,
    ) -> Option<Rect> {
        if self.area != area {
            *self = Self {
                area,
                ..Self::default()
            };
        }
        let [x, y, aw, ah] = area;
        let (left, right, top, bottom) = (x + 12, x + aw - w - 12, y + 12, y + ah - h - 12);
        if right < left || top > bottom {
            return None;
        }
        let [cx, cy, _, ch] = caret.unwrap_or_default();
        let near_bottom = cy + ch > y + ah * 78 / 100;
        let gap = (ch * 4).clamp(80, 150);
        let above = if near_bottom {
            gap.max((ch * 9).min(245).min(ah / 4))
        } else {
            gap
        };
        if caret.is_some() {
            let (lo, hi) = self.band.unwrap_or((cy, cy + ch));
            self.band = Some((lo.min(cy), hi.max(cy + ch)));
        }
        let (low, high) = self
            .band
            .map_or((bottom, top), |(lo, hi)| (lo - h - above, hi + gap));
        let safe = |y: &i32| (top..=bottom).contains(y) && (*y <= low || *y >= high);
        let (px, py) = if edge || caret.is_none() {
            let options = if pointer.is_some_and(|p| (p - top).abs() < h + 90) {
                [bottom, top]
            } else {
                [top, bottom]
            };
            ((left + right) / 2, options.into_iter().find(safe)?)
        } else {
            let mut px = (cx - w / 3).clamp(left, right);
            let mut py = if near_bottom {
                [low, high]
            } else {
                [high, low]
            }
            .into_iter()
            .find(safe);
            if let Some([a, b, old_w, _]) = self.last {
                if old_w == w && (a - px).abs() <= 76 {
                    px = a;
                }
                if safe(&b) {
                    py = Some(b);
                }
            }
            (px, py?)
        };
        self.last = Some([px, py, w, h]);
        self.last
    }
}

struct Popup {
    window: gtk::Window,
    xid: u32,
    conn: RustConnection,
    state: Status,
    current: Status,
    location: Placement,
    monitor: Option<(X11Monitor, Option<i32>)>,
    timer: gtk::Label,
    meter: Option<art::Meter>,
    delay: Option<glib::SourceId>,
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn rect(r: gdk::Rectangle) -> Rect {
    [r.x(), r.y(), r.width(), r.height()]
}

impl Popup {
    fn new() -> Result<Self> {
        gtk::init()?;
        style(include_str!("hud.css"));
        let window = gtk::Window::builder()
            .title("轻言悬浮条")
            .decorated(false)
            .resizable(false)
            .focusable(false)
            .can_focus(false)
            .can_target(false)
            .build();
        gtk::prelude::WidgetExt::realize(&window);
        let surface = window
            .surface()
            .and_downcast::<X11Surface>()
            .ok_or("需要 X11")?;
        surface.set_skip_pager_hint(true);
        surface.set_skip_taskbar_hint(true);
        surface.set_user_time(0);
        surface.set_input_region(&gtk::cairo::Region::create());
        surface.display().sync();
        let xid = surface.xid() as u32;
        let (conn, _) = x11rb::connect(None)?;
        conn.change_window_attributes(xid, &ChangeWindowAttributesAux::new().override_redirect(1))?
            .check()?;
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            xid,
            0,
            0,
            &[],
        )?
        .check()?;
        Ok(Self {
            window,
            xid,
            conn,
            state: Status::default(),
            current: Status::default(),
            location: Placement::default(),
            monitor: None,
            timer: label("", "timer"),
            meter: None,
            delay: None,
        })
    }
    fn layout(&mut self) {
        let state = &self.state;
        let row = line(12);
        let phase = &state.phase;
        row.add_css_class("strip");
        row.add_css_class(phase);
        let motion = self.window.settings().is_gtk_enable_animations();
        if motion && (!self.window.is_visible() || *phase != self.current.phase) {
            row.add_css_class("arrive");
        }
        let identity = line(8);
        let mark = line(0);
        mark.add_css_class("mark");
        mark.set_valign(Align::Center);
        if phase == "working" && motion {
            mark.append(&gtk::Spinner::builder().spinning(true).build());
        } else {
            mark.append(&gtk::Image::from_icon_name(match phase.as_str() {
                "record" => "audio-input-microphone-symbolic",
                "ready" => "object-select-symbolic",
                "working" => "alarm-symbolic",
                _ => "input-keyboard-symbolic",
            }));
        }
        identity.append(&mark);
        identity.append(&label(&state.title, "phase"));
        row.append(&identity);
        self.meter = None;
        if phase == "record" {
            let meter = art::Meter::new();
            meter.area.add_css_class("waveform");
            row.append(&meter.area);
            self.meter = Some(meter);
            self.timer = label("", "timer");
            row.append(&self.timer);
        }
        if !state.detail.is_empty() {
            row.append(&label(&state.detail, "detail"));
        }
        if !state.keys.is_empty() {
            row.append(&gtk::Separator::new(Vertical));
        }
        for (k, action) in &state.keys {
            let pair = line(6);
            let key = label(k, "key");
            key.set_valign(Align::Center);
            pair.append(&key);
            pair.append(&label(action, "action"));
            row.append(&pair);
        }
        self.window.set_child(Some(&row));
    }
    fn anchor(&mut self) -> Result<(Rect, Option<Rect>, Option<i32>, i32)> {
        let display = gtk::prelude::WidgetExt::display(&self.window);
        let models = display.monitors();
        let monitors = || {
            models
                .iter::<glib::Object>()
                .flatten()
                .filter_map(|m| m.downcast::<X11Monitor>().ok())
        };
        let mut caret = None;
        if let Some(raw) = self.state.cursor {
            for item in monitors() {
                let scale = if self.state.units == "device" {
                    item.scale_factor()
                } else {
                    1
                };
                caret = cursor(raw, scale, rect(item.geometry()));
                if caret.is_some() {
                    self.monitor = Some((item, None));
                    break;
                }
            }
        }
        if self.monitor.as_ref().is_none_or(|(m, _)| !m.is_valid()) {
            let p = self.conn.query_pointer(self.xid)?.reply()?;
            self.monitor = monitors().find_map(|m| {
                let scale = m.scale_factor();
                let x = i32::from(p.root_x) / scale;
                let y = i32::from(p.root_y) / scale;
                let [a, b, w, h] = rect(m.geometry());
                ((a..a + w).contains(&x) && (b..b + h).contains(&y)).then_some((m, Some(y)))
            });
        }
        let (m, p) = self.monitor.as_ref().ok_or("无有效显示器")?;
        Ok((rect(m.workarea()), caret, *p, m.scale_factor()))
    }
    fn show(&mut self) -> Result<()> {
        self.delay = None;
        let (a, b) = (&self.current, &self.state);
        if !self.window.is_visible()
            || (a.phase.as_str(), &a.title, &a.keys, &a.detail)
                != (b.phase.as_str(), &b.title, &b.keys, &b.detail)
        {
            self.layout();
        }
        if let Some(meter) = &self.meter {
            self.timer.set_label(&self.state.timer);
            meter.level(self.state.level);
        }
        let (area, caret, pointer, scale) = self.anchor()?;
        let edge = self.state.mode == "edge";
        self.current = std::mem::take(&mut self.state);
        let (_, size) = self.window.child().unwrap().preferred_size();
        let size = (size.width(), size.height());
        let Some([x, y, w, h]) = self.location.place(area, size, caret, edge, pointer) else {
            self.window.set_visible(false);
            return Ok(());
        };
        self.window.set_default_size(w, h);
        self.conn.configure_window(
            self.xid,
            &ConfigureWindowAux::new()
                .x(x * scale)
                .y(y * scale)
                .width((w * scale) as u32)
                .height((h * scale) as u32)
                .stack_mode(StackMode::ABOVE),
        )?;
        self.conn.flush()?;
        self.window.set_visible(true);
        Ok(())
    }
    fn update(popup: &Rc<RefCell<Self>>, state: Status) {
        let mut this = popup.borrow_mut();
        if state.phase.is_empty() || state.mode == "off" {
            if let Some(delay) = this.delay.take() {
                delay.remove();
            }
            this.window.set_visible(false);
            this.location = Placement::default();
            this.monitor = None;
            return;
        }
        let wait = state.phase == "typing" && !this.window.is_visible();
        this.state = state;
        if wait {
            if this.delay.is_none() {
                let popup = popup.clone();
                this.delay = Some(glib::timeout_add_local_once(
                    Duration::from_millis(210),
                    move || {
                        let mut this = popup.borrow_mut();
                        if this.show().is_err() {
                            this.window.set_visible(false);
                        }
                    },
                ));
            }
        } else {
            if let Some(delay) = this.delay.take() {
                delay.remove();
            }
            if this.show().is_err() {
                this.window.set_visible(false);
            }
        }
    }
}

fn watch_appearance(window: &gtk::Window) -> Option<gio::FileMonitor> {
    #[derive(Default, serde::Deserialize)]
    #[serde(default)]
    struct Appearance {
        theme: crate::config::Theme,
        light: bool,
    }

    let path = crate::config::prefs();
    let watch = gio::File::for_path(&path)
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        .ok();
    let window = window.clone();
    let apply = move || {
        if let Ok(p) = crate::config::read::<Appearance>(&path) {
            let mode = if p.light { "day" } else { "night" };
            window.set_css_classes(&[p.theme.class(), mode]);
        }
    };
    apply();
    if let Some(monitor) = &watch {
        monitor.connect_changed(move |_, _, _, event| {
            if matches!(
                event,
                gio::FileMonitorEvent::ChangesDoneHint
                    | gio::FileMonitorEvent::Created
                    | gio::FileMonitorEvent::MovedIn
                    | gio::FileMonitorEvent::MovedOut
                    | gio::FileMonitorEvent::Renamed
                    | gio::FileMonitorEvent::Deleted
            ) {
                apply();
            }
        });
    }
    watch
}

pub fn hud() {
    let Ok(popup) = Popup::new() else { return };
    let _appearance = watch_appearance(&popup.window);
    let Ok(fd) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return;
    };
    let input = gio::DataInputStream::new(&gio::UnixInputStream::take_fd(fd));
    let popup = Rc::new(RefCell::new(popup));
    glib::MainContext::default().block_on(async {
        while let Ok(Some(line)) = input.read_line_utf8_future(glib::Priority::DEFAULT).await {
            Popup::update(&popup, serde_json::from_str(&line).unwrap_or_default());
        }
    });
    Popup::update(&popup, Status::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avoid_composition() {
        let area = [0, 0, 1440, 900];
        let mut placement = Placement::default();
        let mut at = |x, y| placement.place(area, (390, 42), Some([x, y, 1, 20]), false, None);
        assert_eq!(at(416, 72), Some([286, 172, 390, 42]));
        assert_eq!(at(452, 72), Some([286, 172, 390, 42]));
        assert_eq!(at(1200, 838), None);
        assert_eq!(
            cursor([2500, 410, 1, 22], 2, area),
            Some([1250, 205, 1, 11])
        );
        assert_eq!(cursor([2500, 410, 1, 22], 1, area), None);
        assert_eq!(cursor([0, 0, 1, 1], 1, area), None);
        let mut p = Placement::default();
        assert!(p.place(area, (390, 42), None, true, Some(52)).unwrap()[1] > 800);
        assert!(
            p.place([0, 0, 320, 200], (390, 42), None, false, None)
                .is_none()
        );
    }
}
