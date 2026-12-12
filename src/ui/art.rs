use super::*;
use gtk::cairo::{Context as Canvas, LinearGradient, RadialGradient};
use std::{f64::consts::TAU, time::Instant};

#[derive(Default)]
struct Motion {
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
    let radius = (width * 0.136).min(height * 0.300);
    cr.translate(width - radius * 1.5, height * 0.44);
    cr.scale(radius, radius);
    let glow = RadialGradient::new(0., 0., 0., 0., 0., 1.52);
    glow.add_color_stop_rgba(0., 0.10, 0.07, 0.21, 0.64);
    glow.add_color_stop_rgba(0.38, 0.35, 0.25, 0.61, 0.42);
    glow.add_color_stop_rgba(0.56, 0.97, 0.61, 0.68, 0.27 + beat * 0.12);
    glow.add_color_stop_rgba(1., 0.5, 0.51, 1., 0.);
    let _ = cr.set_source(&glow);
    let _ = cr.paint();
    let _ = cr.save();
    cr.rotate(0.12 * t.sin());
    cr.set_line_width(1.05 / radius);
    let ink = LinearGradient::new(-0.35, -1., 0.27, 1.);
    ink.add_color_stop_rgb(0., 0.54, 0.83, 1.);
    ink.add_color_stop_rgb(0.29, 0.68, 0.61, 1.);
    ink.add_color_stop_rgb(0.52, 1., 0.80, 0.99);
    ink.add_color_stop_rgb(0.76, 1., 0.55, 0.36);
    ink.add_color_stop_rgb(1., 1., 0.84, 0.59);
    let _ = cr.set_source(&ink);
    for n in 0..54 {
        let u = n as f64 * TAU / 54.;
        for k in 0..=128 {
            let a = k as f64 * TAU / 128.;
            let ripple = (a * 3. + t + u).sin() * (0.082 + beat * 0.034);
            let r = 0.825
                + ripple
                + 0.108 * (u - a * 2. + t * 2.).cos()
                + 0.057 * (a * 4. - t).cos()
                + 0.05 * beat;
            let x = r * a.cos() + 0.091 * (u + a + t).sin();
            let y = r * a.sin() + 0.096 * (u - a).cos();
            if k == 0 {
                cr.move_to(x, y)
            } else {
                cr.line_to(x, y)
            }
        }
        cr.close_path();
        let _ = cr.stroke();
    }
    let _ = cr.restore();
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.set_line_width(0.054);
    cr.set_source_rgba(1., 1., 1., 0.97);
    for (n, base) in [0.025, 0.12, 0.227, 0.09, 0.033].into_iter().enumerate() {
        let x = (n as f64 - 2.) * 0.098;
        let wave = 0.5 + 0.5 * (t * 6. + 2.3 * n as f64).sin();
        let h = base + 0.13 * wave * beat + 0.11 * motion.level.get();
        cr.move_to(x, -h);
        cr.line_to(x, h);
    }
    let _ = cr.stroke();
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
                let gradient = gtk::cairo::LinearGradient::new(0., 0., w as f64, 0.);
                gradient.add_color_stop_rgb(0., 1., 0.52, 0.32);
                gradient.add_color_stop_rgb(0.47, 1., 0.74, 0.70);
                gradient.add_color_stop_rgb(1., 0.69, 0.63, 1.);
                let _ = cr.set_source(gradient);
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
