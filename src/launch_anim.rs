use crate::apps::DesktopApp;
use crate::liquid_glass::{AnimCurve, AnimationConfig, LaunchColorMode, LaunchStyle};
use crate::state::SharedState;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::f64::consts::PI;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

struct ActiveAnim {
    started: Instant,
    origin_x: f64,
    origin_y: f64,
    origin_size: f64,
    color_rgb: [f64; 3],
    icon_texture: Option<gdk::Texture>,
    cfg: AnimationConfig,
    launched: bool,
    on_launch: Option<Box<dyn FnOnce()>>,
}

/// Fullscreen click-through Wayland overlay that renders customizable app-launch animations
/// (curves, spring physics, and soft color diffusion / bloom) when opening any app.
#[derive(Clone)]
pub struct LaunchAnimator {
    win: gtk4::Window,
    area: gtk4::DrawingArea,
    state: SharedState,
    active: Rc<RefCell<Option<ActiveAnim>>>,
}

impl LaunchAnimator {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Launch Animation")
            .decorated(false)
            .resizable(false)
            .build();
        win.add_css_class("transparent-window");

        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            if let Some(m) = monitor {
                win.set_monitor(Some(m));
            }
            win.set_namespace(Some("miau-shell-anim"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Top, true);
            win.set_anchor(Edge::Bottom, true);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Right, true);
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::None);
        }

        let active: Rc<RefCell<Option<ActiveAnim>>> = Rc::new(RefCell::new(None));
        let area = gtk4::DrawingArea::new();
        area.set_hexpand(true);
        area.set_vexpand(true);

        {
            let active_d = active.clone();
            area.set_draw_func(move |_a, cr, width, height| {
                let borrow = active_d.borrow();
                let Some(anim) = borrow.as_ref() else {
                    return;
                };
                let w = width as f64;
                let h = height as f64;
                let dur_s = (anim.cfg.duration_ms.max(80) as f64) / 1000.0;
                let elapsed = anim.started.elapsed().as_secs_f64();
                let raw_t = (elapsed / dur_s).clamp(0.0, 1.0);

                // Curve evaluation for expansion (0 -> ~1, may overshoot slightly for spring/back)
                let p = evaluate_curve(&anim.cfg, raw_t);
                let p_clamped = p.clamp(0.0, 1.0);

                // Smooth fade-in and fade-out tail so the animation dissolves cleanly into the real app
                let fade_in = (raw_t / 0.14).clamp(0.0, 1.0);
                let fade_out = (1.0 - ((raw_t - 0.52) / 0.48).clamp(0.0, 1.0)).powf(1.4);
                let master_alpha = fade_in * fade_out;

                let [r, g, b] = anim.color_rgb;
                let max_alpha = anim.cfg.color_opacity.clamp(0.1, 0.98) as f64 * master_alpha;
                let spread = anim.cfg.color_blur_spread.clamp(0.15, 1.0) as f64;

                if anim.cfg.color_fade_enabled {
                    match anim.cfg.launch_style {
                        LaunchStyle::ColorBloom => {
                            // Soft radial color diffusion expanding from the clicked icon across the screen
                            let max_rad = w.hypot(h) * (0.45 + 0.75 * spread);
                            let cur_rad = (anim.origin_size * 0.6 + max_rad * p.max(0.0)).max(8.0);
                            let cx = lerp(anim.origin_x, w * 0.5, p_clamped * 0.65);
                            let cy = lerp(anim.origin_y, h * 0.5, p_clamped * 0.65);

                            let grad = gtk4::cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, cur_rad);
                            if anim.cfg.color_mode == LaunchColorMode::Aurora {
                                grad.add_color_stop_rgba(0.0, 1.0, 0.49, 0.70, max_alpha);
                                grad.add_color_stop_rgba(0.42, 0.42, 0.52, 1.0, max_alpha * 0.72);
                                grad.add_color_stop_rgba(0.75, 0.16, 0.80, 0.95, max_alpha * 0.30);
                                grad.add_color_stop_rgba(1.0, 0.16, 0.80, 0.95, 0.0);
                            } else {
                                grad.add_color_stop_rgba(0.0, r, g, b, max_alpha);
                                grad.add_color_stop_rgba(0.48 * spread + 0.15, r, g, b, max_alpha * 0.65);
                                grad.add_color_stop_rgba(0.82, r, g, b, max_alpha * 0.18);
                                grad.add_color_stop_rgba(1.0, r, g, b, 0.0);
                            }
                            let _ = cr.set_source(&grad);
                            cr.rectangle(0.0, 0.0, w, h);
                            let _ = cr.fill();
                        }
                        LaunchStyle::MorphCard => {
                            // Faithful MiauLauncher `LaunchOverlay.kt` expanding rounded card with soft color wash
                            let half = anim.origin_size * 0.5;
                            let x0 = lerp(anim.origin_x - half, 0.0, p_clamped);
                            let y0 = lerp(anim.origin_y - half, 0.0, p_clamped);
                            let x1 = lerp(anim.origin_x + half, w, p_clamped);
                            let y1 = lerp(anim.origin_y + half, h, p_clamped);
                            let cw = (x1 - x0).max(2.0);
                            let ch = (y1 - y0).max(2.0);
                            let rad = lerp(24.0, 0.0, p_clamped * p_clamped);

                            let grad = gtk4::cairo::LinearGradient::new(x0, y0, x1, y1);
                            if anim.cfg.color_mode == LaunchColorMode::Aurora {
                                grad.add_color_stop_rgba(0.0, 1.0, 0.49, 0.70, max_alpha);
                                grad.add_color_stop_rgba(0.5, 0.45, 0.36, 0.96, max_alpha * 0.92);
                                grad.add_color_stop_rgba(1.0, 0.12, 0.74, 0.96, max_alpha * 0.85);
                            } else {
                                grad.add_color_stop_rgba(0.0, (r * 1.15).min(1.0), (g * 1.15).min(1.0), (b * 1.15).min(1.0), max_alpha);
                                grad.add_color_stop_rgba(1.0, r * 0.75, g * 0.75, b * 0.75, max_alpha * 0.88);
                            }
                            draw_rounded_rect(cr, x0, y0, cw, ch, rad);
                            let _ = cr.set_source(&grad);
                            let _ = cr.fill();
                        }
                        LaunchStyle::RippleGlow => {
                            // Ambient color wash + expanding luminous ring from icon
                            let max_rad = w.hypot(h) * (0.38 + 0.55 * spread);
                            let cur_rad = (anim.origin_size * 0.5 + max_rad * p.max(0.0)).max(6.0);
                            let cx = anim.origin_x;
                            let cy = anim.origin_y;

                            // Soft background wash
                            let bg = gtk4::cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, cur_rad * 1.25);
                            bg.add_color_stop_rgba(0.0, r, g, b, max_alpha * 0.50);
                            bg.add_color_stop_rgba(0.65, r, g, b, max_alpha * 0.16);
                            bg.add_color_stop_rgba(1.0, r, g, b, 0.0);
                            let _ = cr.set_source(&bg);
                            cr.rectangle(0.0, 0.0, w, h);
                            let _ = cr.fill();

                            // Crisp luminous wave ring
                            cr.arc(cx, cy, cur_rad, 0.0, 2.0 * PI);
                            cr.set_line_width(lerp(18.0 * spread, 2.0, p_clamped));
                            cr.set_source_rgba(
                                (r * 1.25).min(1.0),
                                (g * 1.25).min(1.0),
                                (b * 1.25).min(1.0),
                                max_alpha * 0.92,
                            );
                            let _ = cr.stroke();
                        }
                    }
                }

                // Draw scaling + fading app icon (just like LaunchOverlay.kt!)
                if let Some(tex) = &anim.icon_texture {
                    let icon_alpha = (1.0 - raw_t / 0.62).clamp(0.0, 1.0);
                    if icon_alpha > 0.01 {
                        let scale = 1.0 + 0.85 * p.max(0.0);
                        let sz = anim.origin_size * scale;
                        let cx = lerp(anim.origin_x, w * 0.5, p_clamped * 0.55);
                        let cy = lerp(anim.origin_y, h * 0.5, p_clamped * 0.55);

                        let snap = gtk4::Snapshot::new();
                        snap.push_opacity(icon_alpha);
                        snap.append_texture(
                            tex,
                            &gtk4::graphene::Rect::new(
                                (cx - sz * 0.5) as f32,
                                (cy - sz * 0.5) as f32,
                                sz as f32,
                                sz as f32,
                            ),
                        );
                        snap.pop();
                        if let Some(node) = snap.to_node() {
                            node.draw(cr);
                        }
                    }
                }
            });
        }

        win.set_child(Some(&area));

        {
            let w_m = win.clone();
            state.borrow_mut().on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    w_m.set_visible(false);
                    w_m.set_monitor(Some(mon));
                }
            }));
        }

        Self {
            win,
            area,
            state,
            active,
        }
    }

    /// Launches a `DesktopApp` with the configured curve, speed, and color fade animation
    /// originating from `(origin_x, origin_y)`.
    pub fn launch_app(&self, app: DesktopApp, origin_x: f64, origin_y: f64, origin_size: f64) {
        let icon_name = app.icon.clone();
        self.play_animation(
            &icon_name,
            origin_x,
            origin_y,
            origin_size,
            Some(Box::new(move || app.launch())),
        );
    }

    /// Plays a live test preview of the current animation settings without launching any app.
    pub fn play_test_preview(&self) {
        let (sw, sh) = {
            let st = self.state.borrow();
            (st.screen_w as f64, st.screen_h as f64)
        };
        self.play_animation("start-here-kde", sw * 0.5, sh - 44.0, 48.0, None);
    }

    fn play_animation(
        &self,
        icon_name: &str,
        origin_x: f64,
        origin_y: f64,
        origin_size: f64,
        on_launch: Option<Box<dyn FnOnce()>>,
    ) {
        let cfg = self.state.borrow().config.animation.clone();
        if !cfg.enabled {
            if let Some(f) = on_launch {
                f();
            }
            return;
        }

        let (tex, sampled_rgb) = load_icon_texture_and_color(icon_name);
        let color_rgb = match cfg.color_mode {
            LaunchColorMode::AutoFromIcon => sampled_rgb.unwrap_or([
                cfg.custom_color[0] as f64 / 255.0,
                cfg.custom_color[1] as f64 / 255.0,
                cfg.custom_color[2] as f64 / 255.0,
            ]),
            LaunchColorMode::Accent | LaunchColorMode::Aurora => [
                cfg.custom_color[0] as f64 / 255.0,
                cfg.custom_color[1] as f64 / 255.0,
                cfg.custom_color[2] as f64 / 255.0,
            ],
        };

        let already_ticking = self.active.borrow().is_some();
        *self.active.borrow_mut() = Some(ActiveAnim {
            started: Instant::now(),
            origin_x,
            origin_y,
            origin_size: origin_size.max(32.0),
            color_rgb,
            icon_texture: tex,
            cfg,
            launched: false,
            on_launch,
        });

        self.win.present();
        self.area.queue_draw();

        if !already_ticking {
            let active_t = self.active.clone();
            let area_t = self.area.clone();
            let win_t = self.win.clone();
            glib::timeout_add_local(Duration::from_millis(16), move || {
                let mut should_stop = false;
                let mut launch_now: Option<Box<dyn FnOnce()>> = None;

                {
                    let mut guard = active_t.borrow_mut();
                    if let Some(anim) = guard.as_mut() {
                        let dur_s = (anim.cfg.duration_ms.max(80) as f64) / 1000.0;
                        let t = anim.started.elapsed().as_secs_f64() / dur_s;
                        if !anim.launched && t >= 0.28 {
                            anim.launched = true;
                            launch_now = anim.on_launch.take();
                        }
                        if t >= 1.0 {
                            if !anim.launched {
                                launch_now = anim.on_launch.take();
                            }
                            should_stop = true;
                        }
                    } else {
                        should_stop = true;
                    }
                }

                if let Some(f) = launch_now {
                    f();
                }

                if should_stop {
                    *active_t.borrow_mut() = None;
                    win_t.set_visible(false);
                    glib::ControlFlow::Break
                } else {
                    area_t.queue_draw();
                    glib::ControlFlow::Continue
                }
            });
        }
    }
}

/// Evaluates the configured animation curve at normalized time `t` in `[0.0, 1.0]`.
/// Shared between the real launch overlay AND the live Curve Editor graph in Settings!
pub fn evaluate_curve(cfg: &AnimationConfig, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }

    match cfg.curve {
        AnimCurve::Spring => {
            // Exact analytical damped harmonic oscillator (mass = 1, stiffness = k, dampingRatio = zeta)
            // matching MiauLauncher's `Motion.kt`!
            let k = (cfg.spring_stiffness as f64).clamp(50.0, 2000.0);
            let zeta = (cfg.spring_damping as f64).clamp(0.2, 1.5);
            let wn = k.sqrt();
            // Map normalized [0, 1] over the real duration in seconds
            let time_s = t * ((cfg.duration_ms.max(80) as f64) / 1000.0) * 1.45;
            if zeta < 0.999 {
                let wd = wn * (1.0 - zeta * zeta).sqrt();
                let exp_term = (-zeta * wn * time_s).exp();
                let cos_term = (wd * time_s).cos();
                let sin_term = (wd * time_s).sin();
                1.0 - exp_term * (cos_term + (zeta * wn / wd) * sin_term)
            } else {
                let exp_term = (-wn * time_s).exp();
                1.0 - exp_term * (1.0 + wn * time_s)
            }
        }
        AnimCurve::EaseOutExpo => 1.0 - 2.0f64.powf(-10.0 * t),
        AnimCurve::EaseOutCubic => 1.0 - (1.0 - t).powi(3),
        AnimCurve::EaseInOutQuart => {
            if t < 0.5 {
                8.0 * t.powi(4)
            } else {
                1.0 - (-2.0 * t + 2.0).powi(4) / 2.0
            }
        }
        AnimCurve::BackOut => {
            const C1: f64 = 1.70158;
            const C3: f64 = C1 + 1.0;
            1.0 + C3 * (t - 1.0).powi(3) + C1 * (t - 1.0).powi(2)
        }
        AnimCurve::CustomBezier => eval_cubic_bezier(
            cfg.bezier_p1x as f64,
            cfg.bezier_p1y as f64,
            cfg.bezier_p2x as f64,
            cfg.bezier_p2y as f64,
            t,
        ),
    }
}

/// Solves cubic-bezier(p1x, p1y, p2x, p2y) for x = t via binary search + Newton refinement.
pub fn eval_cubic_bezier(p1x: f64, p1y: f64, p2x: f64, p2y: f64, x: f64) -> f64 {
    let bx = |u: f64| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1x + 3.0 * inv * u * u * p2x + u * u * u
    };
    let by = |u: f64| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1y + 3.0 * inv * u * u * p2y + u * u * u
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        if bx(mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    by((lo + hi) * 0.5)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn draw_rounded_rect(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// Loads the app's icon as a `gdk::Texture` and extracts a vibrant dominant RGB tone
/// (like `LaunchOverlay.tone()` in MiauLauncher!) for automatic color-fade launches.
fn load_icon_texture_and_color(icon_name: &str) -> (Option<gdk::Texture>, Option<[f64; 3]>) {
    let path_opt = if !icon_name.is_empty() && Path::new(icon_name).is_file() {
        Some(Path::new(icon_name).to_path_buf())
    } else if let Some(display) = gdk::Display::default() {
        let theme = gtk4::IconTheme::for_display(&display);
        let paintable = theme.lookup_icon(
            icon_name,
            &[],
            64,
            1,
            gtk4::TextDirection::Ltr,
            gtk4::IconLookupFlags::empty(),
        );
        paintable.file().and_then(|f| f.path())
    } else {
        None
    };

    let Some(path) = path_opt else {
        return (None, None);
    };

    let tex = gdk::Texture::from_filename(&path).ok();
    let tone = sample_dominant_color(&path);
    (tex, tone)
}

fn sample_dominant_color(path: &Path) -> Option<[f64; 3]> {
    let img = image::open(path).ok()?.to_rgba8();
    let mut sr = 0.0f64;
    let mut sg = 0.0f64;
    let mut sb = 0.0f64;
    let mut w_sum = 0.0f64;

    for px in img.pixels() {
        let a = px[3] as f64 / 255.0;
        if a < 0.35 {
            continue;
        }
        let r = px[0] as f64 / 255.0;
        let g = px[1] as f64 / 255.0;
        let b = px[2] as f64 / 255.0;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 0.001 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        // Weight vibrant pixels higher so white/dark borders don't wash out the icon color
        let weight = a * (0.25 + sat * 2.5);
        sr += r * weight;
        sg += g * weight;
        sb += b * weight;
        w_sum += weight;
    }

    if w_sum <= 0.01 {
        return None;
    }
    let mut r = (sr / w_sum).clamp(0.0, 1.0);
    let mut g = (sg / w_sum).clamp(0.0, 1.0);
    let mut b = (sb / w_sum).clamp(0.0, 1.0);

    // Avoid pure black or pure white (matching `LaunchOverlay.tone()` clamping lightness 0.22..0.78)
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.22 {
        let boost = (0.28 - luma).max(0.0);
        r = (r + boost).min(1.0);
        g = (g + boost).min(1.0);
        b = (b + boost).min(1.0);
    } else if luma > 0.80 {
        let scale = 0.78 / luma;
        r *= scale;
        g *= scale;
        b *= scale;
    }
    Some([r, g, b])
}
