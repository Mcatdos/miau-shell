use gtk4::cairo;
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const HISTORY_LEN: usize = 60;

pub type Color = (f64, f64, f64);
pub const CPU: Color = (0.22, 0.74, 0.97);
pub const MEMORY: Color = (0.75, 0.52, 0.99);
pub const GPU: Color = (0.20, 0.83, 0.60);
pub const DISK: Color = (0.98, 0.75, 0.14);
pub const NET: Color = (0.96, 0.45, 0.71);
pub const HEAT: Color = (0.98, 0.57, 0.24);

static LIGHT: AtomicBool = AtomicBool::new(false);

pub fn set_light(light: bool) {
    LIGHT.store(light, Relaxed);
}

/// White on dark colors, and almost black on light ones, where it has to be a bit stronger.
fn ink(cr: &cairo::Context, strength: f64) {
    let (c, k) = if LIGHT.load(Relaxed) { (0.08, 1.3) } else { (1.0, 1.0) };
    cr.set_source_rgba(c, c, c, strength * k);
}

/// The cat of Miaunitor. Its pulse is higher the busier the processor is; `phase` moves the dot.
pub fn draw_cat_emblem(cr: &cairo::Context, size: f64, cpu_pct: f64, phase: f64) {
    let s = size / 256.0;
    cr.save().ok();
    cr.scale(s, s);

    // Rounded squircle background
    rounded_rect(cr, 12.0, 12.0, 232.0, 232.0, 56.0);
    let bg = cairo::LinearGradient::new(30.0, 12.0, 226.0, 244.0);
    bg.add_color_stop_rgb(0.0, 0.08, 0.10, 0.20);
    bg.add_color_stop_rgb(0.55, 0.06, 0.075, 0.15);
    bg.add_color_stop_rgb(1.0, 0.12, 0.06, 0.19);
    let _ = cr.set_source(&bg);
    let _ = cr.fill_preserve();

    // Rim gradient border
    let rim = cairo::LinearGradient::new(12.0, 12.0, 244.0, 244.0);
    rim.add_color_stop_rgba(0.0, 0.49, 0.83, 0.99, 0.92);
    rim.add_color_stop_rgba(0.5, 0.75, 0.52, 0.99, 0.72);
    rim.add_color_stop_rgba(1.0, 0.96, 0.45, 0.71, 0.92);
    let _ = cr.set_source(&rim);
    cr.set_line_width(4.5);
    let _ = cr.stroke();

    // Subtle aurora glow behind cat
    let glow = cairo::RadialGradient::new(128.0, 128.0, 12.0, 128.0, 128.0, 108.0);
    glow.add_color_stop_rgba(0.0, 0.22, 0.74, 0.97, 0.30);
    glow.add_color_stop_rgba(0.6, 0.66, 0.33, 0.97, 0.14);
    glow.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
    let _ = cr.set_source(&glow);
    cr.arc(128.0, 128.0, 108.0, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Cat head silhouette
    cr.new_path();
    cr.move_to(64.0, 114.0);
    cr.line_to(54.0, 56.0);
    cr.curve_to(53.0, 47.0, 63.0, 42.0, 71.0, 48.0);
    cr.line_to(103.0, 74.0);
    cr.curve_to(118.0, 69.0, 138.0, 69.0, 153.0, 74.0);
    cr.line_to(185.0, 48.0);
    cr.curve_to(193.0, 42.0, 203.0, 47.0, 202.0, 56.0);
    cr.line_to(192.0, 114.0);
    cr.curve_to(201.0, 130.0, 202.0, 152.0, 193.0, 171.0);
    cr.curve_to(181.0, 196.0, 156.0, 210.0, 128.0, 210.0);
    cr.curve_to(100.0, 210.0, 75.0, 196.0, 63.0, 171.0);
    cr.curve_to(54.0, 152.0, 55.0, 130.0, 64.0, 114.0);
    cr.close_path();

    let body = cairo::LinearGradient::new(56.0, 46.0, 200.0, 210.0);
    body.add_color_stop_rgb(0.16, 0.21, 0.35, 0.56);
    body.add_color_stop_rgb(0.55, 0.10, 0.13, 0.22);
    body.add_color_stop_rgb(1.0, 0.07, 0.09, 0.16);
    let _ = cr.set_source(&body);
    let _ = cr.fill_preserve();
    let _ = cr.set_source(&rim);
    cr.set_line_width(4.5);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();

    // Inner sakura ears
    let ear = cairo::LinearGradient::new(64.0, 64.0, 192.0, 104.0);
    ear.add_color_stop_rgba(0.0, 1.0, 0.56, 0.78, 0.90);
    ear.add_color_stop_rgba(1.0, 0.75, 0.52, 0.99, 0.90);
    let _ = cr.set_source(&ear);
    cr.move_to(67.0, 65.0);
    cr.line_to(92.0, 84.0);
    cr.line_to(73.0, 102.0);
    cr.close_path();
    let _ = cr.fill();

    cr.move_to(189.0, 65.0);
    cr.line_to(164.0, 84.0);
    cr.line_to(183.0, 102.0);
    cr.close_path();
    let _ = cr.fill();

    // Tabby forehead telemetry bars
    cr.set_source_rgba(0.22, 0.74, 0.97, 0.88);
    rounded_rect(cr, 124.0, 80.0, 8.0, 17.0, 4.0);
    let _ = cr.fill();
    cr.set_source_rgba(0.66, 0.33, 0.97, 0.78);
    rounded_rect(cr, 111.0, 84.0, 6.0, 13.0, 3.0);
    let _ = cr.fill();
    rounded_rect(cr, 139.0, 84.0, 6.0, 13.0, 3.0);
    let _ = cr.fill();

    // Glowing eyes
    for ex in [97.0, 159.0] {
        cr.set_source_rgb(0.04, 0.06, 0.14);
        cr.arc(ex, 126.0, 13.5, 0.0, 2.0 * PI);
        let _ = cr.fill();

        let eg = cairo::RadialGradient::new(ex - 2.0, 124.0, 1.0, ex, 126.0, 10.0);
        if cpu_pct > 80.0 {
            eg.add_color_stop_rgb(0.0, 1.0, 0.90, 0.94);
            eg.add_color_stop_rgb(0.55, 1.0, 0.42, 0.62);
            eg.add_color_stop_rgb(1.0, 0.85, 0.15, 0.45);
        } else {
            eg.add_color_stop_rgb(0.0, 0.88, 0.97, 1.0);
            eg.add_color_stop_rgb(0.55, 0.22, 0.74, 0.97);
            eg.add_color_stop_rgb(1.0, 0.01, 0.52, 0.78);
        }
        let _ = cr.set_source(&eg);
        cr.arc(ex, 126.0, 8.5, 0.0, 2.0 * PI);
        let _ = cr.fill();

        // Slit pupil
        cr.set_source_rgb(0.04, 0.06, 0.14);
        cr.save().ok();
        cr.translate(ex, 126.0);
        cr.scale(0.38, 1.0);
        cr.arc(0.0, 0.0, 6.5, 0.0, 2.0 * PI);
        let _ = cr.fill();
        cr.restore().ok();

        // Catchlight
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.arc(ex - 3.5, 122.0, 2.4, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    // Cute pink nose
    cr.set_source_rgb(1.0, 0.49, 0.70);
    cr.move_to(121.0, 141.0);
    cr.line_to(135.0, 141.0);
    cr.line_to(128.0, 148.0);
    cr.close_path();
    let _ = cr.fill();

    // Live animated ECG heartbeat pulse across cheeks!
    let amp = 0.75 + (cpu_pct / 100.0).clamp(0.0, 1.0) * 0.75;
    let pulse = cairo::LinearGradient::new(34.0, 164.0, 222.0, 164.0);
    pulse.add_color_stop_rgb(0.0, 0.13, 0.83, 0.93);
    pulse.add_color_stop_rgb(0.5, 0.75, 0.52, 0.99);
    pulse.add_color_stop_rgb(1.0, 1.0, 0.49, 0.70);

    let pts = [
        (34.0, 164.0),
        (84.0, 164.0),
        (95.0, 164.0),
        (104.0, 164.0 - 18.0 * amp),
        (114.0, 164.0 + 21.0 * amp),
        (128.0, 164.0 - 15.0 * amp),
        (139.0, 164.0 + 11.0 * amp),
        (149.0, 164.0),
        (222.0, 164.0),
    ];

    // Soft glow under pulse
    cr.set_source_rgba(0.22, 0.74, 0.97, 0.32);
    cr.set_line_width(13.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    for (i, (x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(*x, *y);
        } else {
            cr.line_to(*x, *y);
        }
    }
    let _ = cr.stroke();

    // Sharp neon pulse stroke
    let _ = cr.set_source(&pulse);
    cr.set_line_width(5.8);
    for (i, (x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(*x, *y);
        } else {
            cr.line_to(*x, *y);
        }
    }
    let _ = cr.stroke();

    // Travelling pulse dot
    let dot_x = 34.0 + (phase % 1.0) * (222.0 - 34.0);
    let dot_y = sample_polyline(&pts, dot_x);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
    cr.arc(dot_x, dot_y, 5.5, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Top Liquid Glass specular sheen
    let sheen = cairo::LinearGradient::new(0.0, 14.0, 0.0, 108.0);
    sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.30);
    sheen.add_color_stop_rgba(0.55, 1.0, 1.0, 1.0, 0.05);
    sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
    rounded_rect(cr, 16.0, 16.0, 224.0, 88.0, 50.0);
    let _ = cr.set_source(&sheen);
    let _ = cr.fill();

    cr.restore().ok();
}

fn sample_polyline(pts: &[(f64, f64)], x: f64) -> f64 {
    for w in pts.windows(2) {
        if x >= w[0].0 && x <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(0.001);
            let t = (x - w[0].0) / span;
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    164.0
}

/// Values from the oldest to the newest, and their color.
pub type Series<'a> = (&'a VecDeque<f64>, Color);

/// Chart that fills its box, with a grid like the one of Windows. The newest value is on the right.
pub fn draw_chart(cr: &cairo::Context, w: f64, h: f64, series: &[Series], max: f64) {
    if w < 8.0 || h < 8.0 {
        return;
    }
    rounded_rect(cr, 0.5, 0.5, w - 1.0, h - 1.0, 8.0);
    ink(cr, 0.03);
    let _ = cr.fill_preserve();
    let _ = cr.save();
    cr.clip();
    cr.set_line_width(1.0);
    ink(cr, 0.055);
    for i in 1..4 {
        let y = (h * i as f64 / 4.0).floor() + 0.5;
        cr.move_to(0.0, y);
        cr.line_to(w, y);
    }
    for i in 1..6 {
        let x = (w * i as f64 / 6.0).floor() + 0.5;
        cr.move_to(x, 0.0);
        cr.line_to(x, h);
    }
    let _ = cr.stroke();
    for (i, series) in series.iter().enumerate().rev() {
        draw_series(cr, w, h, series, max, if i == 0 { 1.0 } else { 0.55 });
    }
    let _ = cr.restore();
    rounded_rect(cr, 0.5, 0.5, w - 1.0, h - 1.0, 8.0);
    let color = series.first().map_or((1.0, 1.0, 1.0), |s| s.1);
    cr.set_source_rgba(color.0, color.1, color.2, 0.32);
    let _ = cr.stroke();
}

fn draw_series(cr: &cairo::Context, w: f64, h: f64, (data, color): &Series, max: f64, strength: f64) {
    if data.len() < 2 {
        return;
    }
    let step = w / (HISTORY_LEN - 1) as f64;
    let start = w - step * (data.len() - 1) as f64;
    let line = |cr: &cairo::Context| {
        for (i, value) in data.iter().enumerate() {
            // Inside the border also when it is at the very top or bottom
            let y = h - 1.0 - (value / max.max(0.001)).clamp(0.0, 1.0) * (h - 3.0);
            cr.line_to(start + step * i as f64, y);
        }
    };
    line(cr);
    cr.line_to(w, h);
    cr.line_to(start, h);
    cr.close_path();
    let fill = cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
    fill.add_color_stop_rgba(0.0, color.0, color.1, color.2, 0.34 * strength);
    fill.add_color_stop_rgba(1.0, color.0, color.1, color.2, 0.06 * strength);
    let _ = cr.set_source(&fill);
    let _ = cr.fill();
    cr.new_path();
    line(cr);
    cr.set_source_rgba(color.0, color.1, color.2, 0.5 + 0.45 * strength);
    cr.set_line_width(1.6);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();
}

/// Memory by what it is used for, as one bar.
pub fn draw_parts(cr: &cairo::Context, w: f64, h: f64, parts: &[(f64, Color)]) {
    rounded_rect(cr, 0.0, 0.0, w, h, 6.0);
    ink(cr, 0.07);
    let _ = cr.fill_preserve();
    let _ = cr.save();
    cr.clip();
    let mut x = 0.0;
    for (fraction, color) in parts {
        let part = (fraction.clamp(0.0, 1.0) * w).min(w - x);
        cr.rectangle(x, 0.0, (part - 1.5).max(0.0), h);
        cr.set_source_rgba(color.0, color.1, color.2, 0.75);
        let _ = cr.fill();
        x += part;
    }
    let _ = cr.restore();
}

pub fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
