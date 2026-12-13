use super::*;
use crate::config::Theme;
use gtk::cairo::{Context as Canvas, LinearGradient, RadialGradient};
use std::{f64::consts::TAU, time::Instant};

#[derive(Default)]
struct Motion {
    theme: Cell<Theme>,
    start: Cell<Option<Instant>>,
    phase: Cell<f64>,
    impulse: Cell<f64>,
    level: Cell<f64>,
}

#[derive(Clone)]
pub(super) struct Halo {
    pub area: gtk::DrawingArea,
    motion: Rc<Motion>,
}

impl Halo {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::builder().can_target(false).build();
        area.add_css_class("halo");
        let motion = Rc::new(Motion::default());
        area.set_draw_func(glib::clone!(
            #[strong]
            motion,
            move |_, cr, w, h| paint(cr, w as f64, h as f64, &motion)
        ));
        let halo = Self { area, motion };
        let state = halo.motion.clone();
        halo.area.connect_map(move |area| state.pulse(area, 1.0));
        halo
    }

    pub fn appearance(&self, theme: Theme) {
        if self.motion.theme.replace(theme) != theme {
            self.motion.pulse(&self.area, 1.);
        }
    }

    pub fn strike(&self) {
        self.motion.pulse(&self.area, 0.74);
    }

    pub fn level(&self, value: u8) {
        let level = f64::from(value.min(5)) / 5.;
        if self.motion.level.replace(level) != level || level > 0. {
            self.motion.pulse(&self.area, level);
        }
    }
}

impl Motion {
    fn pulse(self: &Rc<Self>, area: &gtk::DrawingArea, intensity: f64) {
        if !area.settings().is_gtk_enable_animations() {
            area.queue_draw();
            return;
        }
        let active = self.start.replace(Some(Instant::now())).is_some();
        self.impulse.set(self.impulse.get().max(intensity));
        if active {
            return;
        }
        let state = self.clone();
        let last = Cell::new(Instant::now());
        area.add_tick_callback(move |area, _| {
            let now = Instant::now();
            let dt = (now - last.replace(now)).as_secs_f64().min(0.05);
            let age = state.start.get().unwrap().elapsed().as_secs_f64();
            let impulse = state.impulse.get() * (-3.1 * dt).exp();
            state.impulse.set(impulse);
            state
                .phase
                .set((state.phase.get() + dt * 5. * (impulse + 0.06)) % TAU);
            area.queue_draw();
            if age >= 1.25 || !area.settings().is_gtk_enable_animations() {
                state.start.set(None);
                state.impulse.set(0.);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }
}

fn paint(cr: &Canvas, width: f64, height: f64, motion: &Motion) {
    let t = motion.phase.get();
    let beat = motion.impulse.get();
    let radius = (width * 0.136).min(height * 0.295);
    if radius < 1. {
        return;
    }
    cr.translate(width - radius * 1.5, height * 0.44);
    cr.scale(radius, radius);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    let theme = motion.theme.get();
    let (r, g, b) = match theme {
        Theme::Pulse => (1., 0.31, 0.12),
        Theme::Prism => (0.32, 0.63, 1.),
        Theme::Orbit => (0.66, 0.46, 1.),
    };
    let glow = RadialGradient::new(0., 0., 0.27, 0., 0., 1.47);
    glow.add_color_stop_rgba(0., r, g, b, 0.44 + 0.24 * beat);
    glow.add_color_stop_rgba(1., r, g, b, 0.);
    let _ = cr.set_source(glow);
    let _ = cr.paint();
    let pulse = 1. + beat * 0.065;
    cr.scale(pulse, pulse);
    match theme {
        Theme::Pulse => {
            for i in -28..=28 {
                let x = f64::from(i) / 22.;
                let envelope = (x * 1.22).cos().max(0.);
                let h = envelope * (0.18 + (0.18 + 0.28 * beat) * (x * 9. - t * 3.).sin().abs());
                cr.set_source_rgba(1., 0.47 + 0.24 * envelope, 0.32, 0.18 + envelope);
                cr.set_line_width(0.018);
                cr.move_to(x, -h);
                cr.line_to(x, h);
                let _ = cr.stroke();
            }
            lens(cr, 0.78, [0x643a32, 0x1e1216, 0x100d0e, 0x874432], t);
            lens(cr, 0.60, [0xffd5a5, 0xff7846, 0xef4217, 0xff8456], t);
            cr.set_source_rgb(1., 1., 1.);
            cr.set_line_width(0.041);
            cr.arc(0., -0.18, 0.104, TAU / 2., TAU);
            cr.arc(0., -0.006, 0.104, 0., TAU / 2.);
            cr.close_path();
            cr.move_to(0.20, -0.01);
            cr.arc(0., -0.01, 0.20, 0., TAU / 2.);
            cr.move_to(0., 0.19);
            cr.line_to(0., 0.29);
            cr.move_to(-0.09, 0.29);
            cr.line_to(0.09, 0.29);
            let _ = cr.stroke();
            return;
        }
        Theme::Prism => {
            lens(cr, 0.92, [0xffffff, 0xdefaff, 0x83a6ff, 0xe5bdff], t);
            let ribbon = LinearGradient::new(-1.09, 0., 1.09, 0.);
            ribbon.add_color_stop_rgba(0., 0., 0.78, 1., 0.);
            for (i, color) in [0x00b8a9, 0x29edb8, 0xffce46, 0xff7654, 0xe15dff, 0x4371ff]
                .into_iter()
                .enumerate()
            {
                let [r, g, b] = rgb(color);
                ribbon.add_color_stop_rgba(0.10 + i as f64 * 0.16, r, g, b, 0.70);
            }
            ribbon.add_color_stop_rgba(1., 0.3, 0.4, 1., 0.);
            let _ = cr.set_source(ribbon);
            cr.set_line_width(0.011);
            for i in 0..18 {
                let row = f64::from(i) / 17.;
                let dy = 0.21 * (t + row).sin();
                cr.move_to(-1.11, -0.27 + row * 0.20);
                cr.curve_to(
                    -0.54,
                    0.78 + dy,
                    0.33,
                    1.02 - dy - row * 0.50,
                    1.11,
                    -0.31 + row * 0.24,
                );
                let _ = cr.stroke();
            }
            lens(cr, 0.46, [0xffffff, 0xf5faff, 0xd3e0ff, 0xffffff], t);
            cr.set_source_rgb(0.13, 0.29, 0.82);
        }
        Theme::Orbit => {
            lens(cr, 0.69, [0xb7acff, 0x5942a1, 0x291e52, 0xcfa0ff], t);
            let ink = LinearGradient::new(-0.35, -1., 0.27, 1.);
            ink.add_color_stop_rgb(0., 0.54, 0.83, 1.);
            ink.add_color_stop_rgb(0.29, 0.68, 0.61, 1.);
            ink.add_color_stop_rgb(0.52, 1., 0.86, 0.99);
            ink.add_color_stop_rgb(0.82, 1., 0.67, 0.58);
            ink.add_color_stop_rgb(1., 1., 0.84, 0.69);
            let _ = cr.set_source(&ink);
            cr.set_line_width(0.009);
            for n in 0..32 {
                let u = f64::from(n) * TAU / 32.;
                for k in 0..=96 {
                    let a = f64::from(k) * TAU / 96.;
                    let r = 0.88
                        + (a * 3. + t + u).sin() * (0.092 + beat * 0.038)
                        + 0.116 * (u - a * 2. + t * 2.).cos()
                        + 0.052 * (a * 4. - t).cos();
                    cr.line_to(
                        r * a.cos() + 0.09 * (u + a + t).sin(),
                        r * a.sin() + 0.08 * (u - a).cos(),
                    );
                }
                cr.close_path();
                let _ = cr.stroke();
            }
            for (a, r) in [(t, 0.044), (t + 2.7, 0.065), (t + 4.4, 0.025)] {
                cr.arc(1.13 * a.cos(), 1.09 * a.sin(), r, 0., TAU);
                let _ = cr.fill();
            }
            cr.set_source_rgb(1., 1., 1.);
        }
    }
    cr.set_line_width(0.058);
    for (n, base) in [0.025, 0.12, 0.20, 0.09, 0.033].into_iter().enumerate() {
        let x = (n as f64 - 2.) * 0.10;
        let wave = 0.5 + 0.5 * (t * 6. + 2.3 * n as f64).sin();
        let h = base + 0.09 * wave * beat + 0.065 * motion.level.get();
        cr.move_to(x, -h);
        cr.line_to(x, h);
    }
    let _ = cr.stroke();
}

pub(super) fn rgb(hex: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((hex >> shift) & 255u32) / 255.)
}

fn lens(cr: &Canvas, radius: f64, colors: [u32; 4], t: f64) {
    let _ = cr.save();
    cr.scale(radius, radius);
    let offset = 0.18 * t.sin();
    let glass = RadialGradient::new(-0.36 + offset, -0.65, 0., 0., 0., 1.);
    for (pos, c) in [0., 0.47, 0.86, 1.].into_iter().zip(colors) {
        let [r, g, b] = rgb(c);
        glass.add_color_stop_rgba(pos, r, g, b, 0.95);
    }
    let _ = cr.set_source(glass);
    cr.arc(0., 0., 1., 0., TAU);
    let _ = cr.fill_preserve();
    let rim = LinearGradient::new(-0.66 + offset, -0.8, 0.66, 0.84);
    for (p, a) in [
        (0., 1.),
        (0.24, 0.16),
        (0.52, 0.48),
        (0.75, 0.08),
        (1., 0.97),
    ] {
        rim.add_color_stop_rgba(p, 1., 1., 1., a);
    }
    let _ = cr.set_source(rim);
    cr.set_line_width(0.024);
    let _ = cr.stroke();
    cr.rotate(offset - 0.36);
    cr.scale(0.76, 0.26);
    cr.arc(0., -2.37, 1., 0., TAU);
    let shine = LinearGradient::new(0., -3.4, 0., -1.6);
    shine.add_color_stop_rgba(0., 1., 1., 1., 0.5);
    shine.add_color_stop_rgba(1., 1., 1., 1., 0.);
    let _ = cr.set_source(shine);
    let _ = cr.fill();
    let _ = cr.restore();
}

#[derive(Default)]
struct Wave {
    target: Cell<f64>,
    amplitude: Cell<f64>,
    running: Cell<bool>,
}

pub(super) struct Meter {
    pub area: gtk::DrawingArea,
    wave: Rc<Wave>,
}

impl Meter {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::builder()
            .content_width(83)
            .content_height(26)
            .valign(Align::Center)
            .build();
        let wave = Rc::new(Wave::default());
        area.set_draw_func(glib::clone!(
            #[strong]
            wave,
            move |area, cr, w, h| {
                let color = area.color();
                cr.set_source_rgba(
                    color.red().into(),
                    color.green().into(),
                    color.blue().into(),
                    color.alpha().into(),
                );
                let t = if area.settings().is_gtk_enable_animations() {
                    glib::monotonic_time() as f64 * 0.000009
                } else {
                    0.
                };
                cr.set_line_width(2.4);
                cr.set_line_cap(gtk::cairo::LineCap::Round);
                let y = h as f64 / 2.;
                for i in -10..=10 {
                    let x = i as f64;
                    let envelope = (x * 0.14).cos() * wave.amplitude.get();
                    let shape = (x * 0.55 + t).sin() + 0.62 * (x * 0.81 - t * 0.61).sin();
                    let extent = (0.25 + 0.46 * shape.abs()) * envelope * 11.;
                    let x = w as f64 / 2. + x * 4.;
                    cr.move_to(x, y - extent);
                    cr.line_to(x, y + extent);
                }
                let _ = cr.stroke();
            }
        ));
        Self { area, wave }
    }

    pub fn level(&self, volume: u8) {
        let Self { area, wave } = self;
        let target = f64::from(volume.min(5)) / 5.;
        if wave.target.replace(target) == target || wave.running.get() {
            return;
        }
        if !area.settings().is_gtk_enable_animations() {
            wave.amplitude.set(target);
            area.queue_draw();
            return;
        }
        wave.running.set(true);
        let wave = wave.clone();
        let last = Cell::new(glib::monotonic_time());
        area.add_tick_callback(move |widget, clock| {
            let now = clock.frame_time();
            let dt = (now - last.replace(now)).max(0) as f64;
            let (level, target) = (wave.amplitude.get(), wave.target.get());
            let decay = if level < target { 40_000. } else { 85_000. };
            let next = target + (level - target) * (-dt / decay).exp();
            let animate =
                (next > 0.01 || target > 0.) && widget.settings().is_gtk_enable_animations();
            wave.amplitude.set(if animate { next } else { target });
            wave.running.set(animate);
            widget.queue_draw();
            animate.into()
        });
    }
}
