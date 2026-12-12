use crate::wallpaper::{center_crop, BackdropPyramid, ImageBuf};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Background live screen capture worker so Liquid Glass surfaces (Taskbar, Launcher, Context Menus)
/// refract and blur the REAL open windows behind them, not just the static wallpaper!
pub struct LiveBackdropWorker {
    pub latest: Arc<Mutex<Option<BackdropPyramid>>>,
    pub version: Arc<Mutex<u64>>,
    pub enabled: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub request_now: Arc<AtomicBool>,
    dock_band_px: Arc<Mutex<u32>>,
    wallpaper_fallback: Arc<Mutex<ImageBuf>>,
}

impl LiveBackdropWorker {
    pub fn start(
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
        let dock_band_px = Arc::new(Mutex::new(82u32));
        let wallpaper_fallback = Arc::new(Mutex::new(initial_wallpaper));

        let l_c = latest.clone();
        let v_c = version.clone();
        let e_c = enabled.clone();
        let p_c = paused.clone();
        let r_c = request_now.clone();
        let d_c = dock_band_px.clone();
        let w_c = wallpaper_fallback.clone();

        thread::spawn(move || {
            let mut last_cap = Instant::now() - Duration::from_secs(10);
            let is_hyprland = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok();
            let interval = if is_hyprland {
                Duration::from_millis(600)
            } else {
                Duration::from_millis(2400)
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

                if let Some(mut sharp) = capture_screen(screen_w, screen_h, is_hyprland) {
                    // Prevent infinite mirror feedback inside the bottom dock band by smoothly
                    // extending the real window pixels right above the taskbar into the dock strip.
                    let band = *d_c.lock().unwrap();
                    let wall_ref = w_c.lock().unwrap().clone();
                    patch_dock_band(&mut sharp, &wall_ref, band);

                    // Skip storing if a popup opened while spectacle was capturing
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
            dock_band_px,
            wallpaper_fallback,
        }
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

fn capture_screen(target_w: u32, target_h: u32, is_hyprland: bool) -> Option<ImageBuf> {
    let tmp_path = temp_capture_path();

    let ok = if is_hyprland {
        Command::new("grim")
            .arg(&tmp_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        // KWin Wayland: silent active-monitor screenshot via authorized spectacle
        Command::new("spectacle")
            .args(["-b", "-n", "-m", "-o"])
            .arg(&tmp_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };

    if !ok {
        return None;
    }

    let img = image::open(&tmp_path).ok()?;
    let _ = fs::remove_file(&tmp_path);
    Some(center_crop(&img, target_w, target_h))
}

fn temp_capture_path() -> PathBuf {
    let uid = std::env::var("UID").unwrap_or_else(|_| "1000".into());
    PathBuf::from(format!("/tmp/miau-shell-live-{uid}.png"))
}

/// Replaces the bottom strip where our own taskbar sits with a clean downward mirror/blend of the
/// real window content immediately above the taskbar + subtle wallpaper blend, avoiding self-capture
/// recursion while keeping the taskbar's Liquid Glass reflecting the live windows right above/behind it.
fn patch_dock_band(img: &mut ImageBuf, wallpaper: &ImageBuf, band_px: u32) {
    let h = img.h;
    let w = img.w;
    let band = band_px.clamp(36, h / 3);
    if h <= band + 8 {
        return;
    }
    let seam_y = h - band;
    let src_row_base = seam_y.saturating_sub(4);

    for y in seam_y..h {
        let dy = y - seam_y;
        // Sample mirrored row just above the dock (gives real window colors & shapes under the glass)
        let mirror_y = src_row_base.saturating_sub((dy / 2).min(src_row_base));
        let t = (dy as f32 / band as f32).clamp(0.0, 1.0);
        // Keep mostly live window color near top of dock, gently blending toward wallpaper near bottom edge
        let wall_w = t * 0.30;
        let win_w = 1.0 - wall_w;

        for x in 0..w {
            let si = ((mirror_y * w + x) * 4) as usize;
            let di = ((y * w + x) * 4) as usize;
            let wi = if wallpaper.w == w && wallpaper.h == h {
                di
            } else {
                0
            };
            let (wr, wg, wb) = if wallpaper.w == w && wallpaper.h == h {
                (
                    wallpaper.data[wi] as f32,
                    wallpaper.data[wi + 1] as f32,
                    wallpaper.data[wi + 2] as f32,
                )
            } else {
                (img.data[si] as f32, img.data[si + 1] as f32, img.data[si + 2] as f32)
            };

            img.data[di] = (img.data[si] as f32 * win_w + wr * wall_w).round() as u8;
            img.data[di + 1] = (img.data[si + 1] as f32 * win_w + wg * wall_w).round() as u8;
            img.data[di + 2] = (img.data[si + 2] as f32 * win_w + wb * wall_w).round() as u8;
            img.data[di + 3] = 255;
        }
    }
}
