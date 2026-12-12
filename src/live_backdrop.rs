use crate::wallpaper::{center_crop, BackdropPyramid, ImageBuf};
use image::GenericImageView;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Background live screen capture worker so Liquid Glass surfaces (Taskbar, Launcher, Context Menus)
/// refract and blur the REAL open windows behind them with 1:1 monitor-exact pixel alignment!
pub struct LiveBackdropWorker {
    pub latest: Arc<Mutex<Option<BackdropPyramid>>>,
    pub version: Arc<Mutex<u64>>,
    pub enabled: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub request_now: Arc<AtomicBool>,
    monitor_rect: Arc<Mutex<(i32, i32, u32, u32)>>,
    dock_band_px: Arc<Mutex<u32>>,
    wallpaper_fallback: Arc<Mutex<ImageBuf>>,
}

impl LiveBackdropWorker {
    pub fn start(
        mon_x: i32,
        mon_y: i32,
        screen_w: u32,
        screen_h: u32,
        initial_enabled: bool,
        initial_wallpaper: ImageBuf,
    ) -> Self {
        let latest: Arc<Mutex<Option<BackdropPyramid>>> = Arc::new(Mutex::new(None));
        let version = Arc::new(Mutex::new(0u64));
        let enabled = Arc::new(AtomicBool::new(initial_enabled));
        let paused = Arc::new(AtomicBool::new(false));
        let request_now = Arc::new(AtomicBool::new(initial_enabled));
        let monitor_rect = Arc::new(Mutex::new((mon_x, mon_y, screen_w, screen_h)));
        let dock_band_px = Arc::new(Mutex::new(76u32));
        let wallpaper_fallback = Arc::new(Mutex::new(initial_wallpaper));

        let l_c = latest.clone();
        let v_c = version.clone();
        let e_c = enabled.clone();
        let p_c = paused.clone();
        let r_c = request_now.clone();
        let m_c = monitor_rect.clone();
        let d_c = dock_band_px.clone();
        let w_c = wallpaper_fallback.clone();

        thread::spawn(move || {
            let mut last_cap = Instant::now() - Duration::from_secs(10);
            let is_hyprland = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok();
            let interval = if is_hyprland {
                Duration::from_millis(650)
            } else {
                Duration::from_millis(2600)
            };

            loop {
                thread::sleep(Duration::from_millis(160));
                if !e_c.load(Ordering::Relaxed) || p_c.load(Ordering::Relaxed) {
                    continue;
                }
                let forced = r_c.swap(false, Ordering::Relaxed);
                if !forced && last_cap.elapsed() < interval {
                    continue;
                }
                last_cap = Instant::now();

                let (mx, my, sw, sh) = *m_c.lock().unwrap();
                if let Some(mut sharp) = capture_monitor_exact(mx, my, sw, sh, is_hyprland) {
                    let band = *d_c.lock().unwrap();
                    let wall_ref = w_c.lock().unwrap().clone();
                    patch_dock_band(&mut sharp, &wall_ref, band);

                    if p_c.load(Ordering::Relaxed) {
                        continue;
                    }
                    let pyramid = BackdropPyramid::from_sharp(sharp, "Ventanas en vivo".into());
                    *l_c.lock().unwrap() = Some(pyramid);
                    *v_c.lock().unwrap() += 1;
                }
            }
        });

        Self {
            latest,
            version,
            enabled,
            paused,
            request_now,
            monitor_rect,
            dock_band_px,
            wallpaper_fallback,
        }
    }

    pub fn update_monitor_rect(&self, mon_x: i32, mon_y: i32, screen_w: u32, screen_h: u32) {
        *self.monitor_rect.lock().unwrap() = (mon_x, mon_y, screen_w, screen_h);
        self.request_now.store(true, Ordering::Relaxed);
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
        if on {
            self.request_now.store(true, Ordering::Relaxed);
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn trigger_refresh(&self) {
        if self.enabled.load(Ordering::Relaxed) && !self.paused.load(Ordering::Relaxed) {
            self.request_now.store(true, Ordering::Relaxed);
        }
    }

    pub fn update_dock_band(&self, px: u32) {
        *self.dock_band_px.lock().unwrap() = px;
    }

    pub fn update_wallpaper_fallback(&self, sharp: ImageBuf) {
        *self.wallpaper_fallback.lock().unwrap() = sharp;
    }

    pub fn snapshot(&self) -> (u64, Option<BackdropPyramid>) {
        let v = *self.version.lock().unwrap();
        let p = self.latest.lock().unwrap().clone();
        (v, p)
    }
}

/// Captures the full workspace and crops the exact rectangle `(mon_x, mon_y, target_w, target_h)`
/// so dual-monitor setups NEVER stretch or mix monitors into the Liquid Glass backdrop.
fn capture_monitor_exact(
    mon_x: i32,
    mon_y: i32,
    target_w: u32,
    target_h: u32,
    is_hyprland: bool,
) -> Option<ImageBuf> {
    let tmp_path = temp_capture_path();
    let _ = fs::remove_file(&tmp_path);

    let ok = if is_hyprland {
        Command::new("grim")
            .args([
                "-g",
                &format!("{mon_x},{mon_y} {target_w}x{target_h}"),
            ])
            .arg(&tmp_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        // KWin Wayland: capture full virtual desktop silently, then crop exact monitor rect!
        Command::new("spectacle")
            .args(["-b", "-n", "-f", "-o"])
            .arg(&tmp_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };

    if !ok || !tmp_path.is_file() {
        return None;
    }

    let img = image::open(&tmp_path).ok()?;
    let _ = fs::remove_file(&tmp_path);
    let (iw, ih) = img.dimensions();

    // Exact monitor crop when workspace image contains our monitor rectangle
    let cx = mon_x.max(0) as u32;
    let cy = mon_y.max(0) as u32;
    if cx + target_w <= iw && cy + target_h <= ih {
        let cropped = img.crop_imm(cx, cy, target_w, target_h);
        return Some(ImageBuf::from_rgba_image(cropped.to_rgba8()));
    }

    Some(center_crop(&img, target_w, target_h))
}

fn temp_capture_path() -> PathBuf {
    let uid = std::env::var("UID").unwrap_or_else(|_| "1000".into());
    PathBuf::from(format!("/tmp/miau-shell-live-{uid}.png"))
}

/// Cleanly fills the bottom strip where our taskbar sits using a gentle vertical continuation
/// of the real window row immediately above the dock (blended softly with the wallpaper),
/// avoiding both self-capture loops and ugly upside-down mirrors.
fn patch_dock_band(img: &mut ImageBuf, wallpaper: &ImageBuf, band_px: u32) {
    let h = img.h;
    let w = img.w;
    let band = band_px.clamp(32, h / 3);
    if h <= band + 10 {
        return;
    }
    let seam_y = h - band;
    let sample_top = seam_y.saturating_sub(6);
    let sample_bot = seam_y.saturating_sub(2);
    let has_wall = wallpaper.w == w && wallpaper.h == h;

    // Average 5 clean rows right above the taskbar per column to get a smooth ambient window color
    let mut col_rgb = vec![[0.0f32; 3]; w as usize];
    let rows = (sample_bot - sample_top + 1) as f32;
    for y in sample_top..=sample_bot {
        for x in 0..w {
            let si = ((y * w + x) * 4) as usize;
            col_rgb[x as usize][0] += img.data[si] as f32 / rows;
            col_rgb[x as usize][1] += img.data[si + 1] as f32 / rows;
            col_rgb[x as usize][2] += img.data[si + 2] as f32 / rows;
        }
    }

    for y in seam_y..h {
        let dy = y - seam_y;
        let t = (dy as f32 / band as f32).clamp(0.0, 1.0);
        let wall_w = if has_wall { t * 0.45 } else { 0.0 };
        let win_w = 1.0 - wall_w;

        for x in 0..w {
            let di = ((y * w + x) * 4) as usize;
            let [sr, sg, sb] = col_rgb[x as usize];
            let (wr, wg, wb) = if has_wall {
                (
                    wallpaper.data[di] as f32,
                    wallpaper.data[di + 1] as f32,
                    wallpaper.data[di + 2] as f32,
                )
            } else {
                (sr, sg, sb)
            };

            img.data[di] = (sr * win_w + wr * wall_w).round() as u8;
            img.data[di + 1] = (sg * win_w + wg * wall_w).round() as u8;
            img.data[di + 2] = (sb * win_w + wb * wall_w).round() as u8;
            img.data[di + 3] = 255;
        }
    }
}
