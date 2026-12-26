use crate::liquid_glass::{GlassEngine, ShellConfig, Surface};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::atomic::{fence, AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

pub const MIAU_GLASS_SHM_NAME: &str = "/miau-liquid-glass-v1";
pub const MIAU_GLASS_MAGIC: u32 = 0x4D49_4155; // "MIAU"
pub const MIAU_GLASS_VERSION: u32 = 1;
pub const MIAU_MAX_RECTS: usize = 48;

pub const WIN_NONE: u32 = 0;
pub const WIN_DOCK: u32 = 1;
pub const WIN_LAUNCHER: u32 = 2;
pub const WIN_QUICK_PANEL: u32 = 3;
pub const WIN_CLIPBOARD: u32 = 4;
pub const WIN_OVERFLOW: u32 = 5;
pub const WIN_CONTEXT_MENU: u32 = 6;
pub const WIN_PREVIEW: u32 = 7;
pub const WIN_NOTIFICATION: u32 = 8;
pub const WIN_WIDGETS: u32 = 9;
const WIN_APP: u32 = 10;
const WIN_APP_MENU: u32 = 11;
/// The effect that is running knows about the windows of our other programs.
const FLAG_APPS: u32 = 1;

// Fixed rect slot indices
pub const SLOT_DOCK: usize = 0;
pub const SLOT_LAUNCHER: usize = 1;
pub const SLOT_QUICK_PANEL: usize = 2;
pub const SLOT_CLIPBOARD: usize = 3;
pub const SLOT_OVERFLOW: usize = 4;
pub const SLOT_CONTEXT_MENU: usize = 5;
pub const SLOT_PREVIEW: usize = 6;
pub const SLOT_NOTIFICATION: usize = 7;
pub const SLOT_WIDGETS_START: usize = 8;
/// The last ones are for the programs that are not in this process. They cost nothing without windows.
const SLOT_APP: usize = MIAU_MAX_RECTS - 2;
const SLOT_APP_MENU: usize = MIAU_MAX_RECTS - 1;
const SLOT_WIDGETS_END: usize = SLOT_APP;

/// Corners of the windows and of the menus of those programs, before the theme rounds them.
pub const APP_RADIUS: f32 = 14.0;
pub const APP_MENU_RADIUS: f32 = 12.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MiauSurfaceParams {
    pub use_liquid: u32,
    pub bevel: f32,
    pub profile: f32,
    pub thickness: f32,
    pub rim: f32,
    pub refraction: f32,
    pub frost: f32,
    pub rim_clear: f32,
    pub chroma: f32,
    pub specular: f32,
    pub shade: f32,
    pub saturation: f32,
    pub tint: f32,
    pub ior: f32,
    /// `theme::Rgb::packed`; 0 (older shell) keeps the colors built into the shader.
    pub glass_color: f32,
    pub edge_color: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MiauYoshukeParams {
    pub max_z: f32,
    pub displacement_scale: f32,
    pub profile_shape_n: f32,
    pub ior: f32,
    pub chroma_strength: f32,
    pub corner_smoothing: f32,
    pub rim_width: f32,
    pub rim_intensity: f32,
    pub rim_directional_power: f32,
    pub rim_power: f32,
    pub specular_intensity: f32,
    pub shininess: f32,
    pub sheen_intensity: f32,
    pub light_angle_deg: f32,
    pub ao_intensity: f32,
    pub ao_radius: f32,
    pub tint_strength: f32,
    pub blur_radius: f32,
    pub highlight_backdrop_color: u32,
    pub lens_flip: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MiauGlassRect {
    pub win_id: u32,
    pub surface_idx: u32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rot_deg: f32,
    pub alpha: f32,
    pub pad0: f32,
}

/// A window that the effect moves by itself, over what the shell drew the last time.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MiauLiveWindow {
    win_id: u32,
    gen: u32,
    base: [f32; 2],
    next: [f32; 2],
}

const MAX_LIVE: usize = 4;

#[repr(C)]
pub struct MiauGlassShm {
    pub magic: u32,
    pub version: u32,
    pub seq: AtomicU32,
    pub owner_pid: i32,
    pub enabled: u32,
    pub engine: u32,
    pub dark: u32,
    pub intensity: f32,
    pub passthrough_alpha: f32,
    pub rect_count: u32,
    pub config_gen: u32,
    pub flags: u32,
    pub surfaces: [MiauSurfaceParams; 5],
    pub yoshuke: MiauYoshukeParams,
    pub rects: [MiauGlassRect; MIAU_MAX_RECTS],
    live: [MiauLiveWindow; MAX_LIVE],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KwinPluginStatus {
    Active(String),
    NeedsUpdate { kwin_ver: String, plugin_ver: String },
    /// It runs, but the shell brings a newer one that knows more.
    Behind(String),
    InstalledInactive(String),
    NotInstalled(String),
}

// Minimal POSIX libc bindings (zero extra Cargo crates!)
extern "C" {
    fn shm_open(name: *const std::ffi::c_char, oflag: i32, mode: u32) -> i32;
    fn ftruncate(fd: i32, length: i64) -> i32;
    fn mmap(
        addr: *mut std::ffi::c_void,
        length: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut std::ffi::c_void;
    fn munmap(addr: *mut std::ffi::c_void, length: usize) -> i32;
    fn close(fd: i32) -> i32;
}

const O_CREAT_RDWR: i32 = 0o100 | 2; // O_CREAT | O_RDWR on Linux
const PROT_READ_WRITE: i32 = 1 | 2;
const MAP_SHARED: i32 = 1;

struct ShmWriter {
    ptr: *mut MiauGlassShm,
    slots: [MiauGlassRect; MIAU_MAX_RECTS],
}

// Safety: all accesses go through the global Mutex<Option<ShmWriter>>.
unsafe impl Send for ShmWriter {}

static SHM_WRITER: OnceLock<Mutex<Option<ShmWriter>>> = OnceLock::new();
static KWIN_PLUGIN_ACTIVE: AtomicBool = AtomicBool::new(false);
/// The loaded effect knows how to move windows (it may be older than the shell).
static KWIN_CAN_MOVE: AtomicBool = AtomicBool::new(false);
static KWIN_KNOWS_APPS: AtomicBool = AtomicBool::new(false);
static KWIN_GPU_ENABLED_BY_USER: AtomicBool = AtomicBool::new(true);

fn with_shm<F: FnOnce(&mut ShmWriter)>(f: F) {
    let lock = SHM_WRITER.get_or_init(|| Mutex::new(init_shm()));
    if let Ok(mut guard) = lock.lock() {
        if guard.is_none() {
            *guard = init_shm();
        }
        if let Some(writer) = guard.as_mut() {
            f(writer);
        }
    }
}

fn init_shm() -> Option<ShmWriter> {
    let cname = CString::new(MIAU_GLASS_SHM_NAME).ok()?;
    let size = std::mem::size_of::<MiauGlassShm>();
    unsafe {
        let fd = shm_open(cname.as_ptr(), O_CREAT_RDWR, 0o644);
        if fd < 0 {
            return None;
        }
        if ftruncate(fd, size as i64) != 0 {
            close(fd);
            return None;
        }
        let raw = mmap(ptr::null_mut(), size, PROT_READ_WRITE, MAP_SHARED, fd, 0);
        close(fd);
        if raw.is_null() || raw == usize::MAX as *mut std::ffi::c_void {
            return None;
        }
        let shm = raw as *mut MiauGlassShm;
        // The effect may be reading this mapping already (shell restart): clear it as a normal write
        let s = (*shm).seq.load(Ordering::Relaxed);
        (*shm).seq.store(s.wrapping_add(1) | 1, Ordering::Relaxed);
        fence(Ordering::Release);
        let seq_end = ptr::addr_of!((*shm).seq).add(1) as *mut u8;
        let tail = size - (seq_end as usize - raw as usize);
        ptr::write_bytes(seq_end, 0, tail);
        (*shm).magic = MIAU_GLASS_MAGIC;
        (*shm).version = MIAU_GLASS_VERSION;
        (*shm).owner_pid = std::process::id() as i32;
        (*shm).enabled = 1;
        (*shm).seq.store(s.wrapping_add(2) & !1, Ordering::Release);

        let mut slots = [MiauGlassRect::default(); MIAU_MAX_RECTS];
        // Pre-enable primary/secondary dock full-window slot by default
        slots[SLOT_DOCK] = MiauGlassRect {
            win_id: WIN_DOCK,
            surface_idx: 0,
            x: 0.0,
            y: 0.0,
            w: 0.0, // 0 => KWin uses full dock frameGeometry automatically!
            h: 0.0,
            radius: -1.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rot_deg: 0.0,
            alpha: 1.0,
            pad0: 0.0,
        };
        for (slot, win_id, surface_idx, radius) in [(SLOT_APP, WIN_APP, 1, APP_RADIUS), (SLOT_APP_MENU, WIN_APP_MENU, 2, APP_MENU_RADIUS)] {
            slots[slot] = MiauGlassRect { win_id, surface_idx, radius, scale_x: 1.0, scale_y: 1.0, alpha: 1.0, ..Default::default() };
        }
        let mut w = ShmWriter { ptr: shm, slots };
        flush_rects(&mut w);
        Some(w)
    }
}

fn flush_rects(w: &mut ShmWriter) {
    unsafe {
        let shm = &mut *w.ptr;
        let s = shm.seq.load(Ordering::Relaxed);
        shm.seq.store(s.wrapping_add(1) | 1, Ordering::Relaxed);
        // The odd sequence must be visible before any of the data written below
        fence(Ordering::Release);
        let mut out_idx = 0usize;
        for r in &w.slots {
            if r.win_id != WIN_NONE && r.alpha > 0.005 {
                shm.rects[out_idx] = MiauGlassRect {
                    radius: crate::theme::radius(r.radius),
                    ..*r
                };
                out_idx += 1;
            }
        }
        shm.rect_count = out_idx as u32;
        shm.owner_pid = std::process::id() as i32;
        shm.seq.store((s.wrapping_add(2)) & !1, Ordering::Release);
    }
}

/// Returns `true` when KWin's native `miau_liquid_glass` GPU plugin is loaded & active!
#[inline]
pub fn is_kwin_gpu_active() -> bool {
    KWIN_PLUGIN_ACTIVE.load(Ordering::Relaxed) && KWIN_GPU_ENABLED_BY_USER.load(Ordering::Relaxed)
}

/// Every version of the effect has its own name: this and a suffix.
const EFFECT: &str = "miau_liquid_glass";
const EFFECTS_DIR: &str = "/usr/lib/qt6/plugins/kwin/effects/plugins";

/// Asks KWin again whether the effect is running. Returns `true` if that changed.
pub fn refresh_kwin_plugin_active() -> bool {
    let before = KWIN_PLUGIN_ACTIVE.load(Ordering::Relaxed);
    before != query_kwin_effect_active()
}

/// The same without making anyone wait: this runs every few seconds, and KWin takes long to answer
/// just when it is busiest, in the middle of an animation.
pub async fn watch_kwin_plugin_active() -> bool {
    let before = KWIN_PLUGIN_ACTIVE.load(Ordering::Relaxed);
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    let ask = |(path, interface, method, args): Question| {
        let bus = bus.clone();
        async move {
            let flags = gio::DBusCallFlags::NO_AUTO_START;
            bus.call_future(Some("org.kde.KWin"), path, interface, method, Some(&args), None, flags, 4000)
                .await
                .ok()
        }
    };
    // No answer is not a no: turning the glass off and on again would be seen
    let Some(reply) = ask(loaded_effects()).await else {
        return false;
    };
    let effect = effect_among(&reply);
    let caps = match &effect {
        Some(name) => ask(capabilities(name)).await,
        None => None,
    };
    note_effect(effect.is_some(), caps);
    before != effect.is_some()
}

pub fn query_kwin_effect_active() -> bool {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
    let ask = |(path, interface, method, args): Question| {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.as_ref()?
            .call_sync(Some("org.kde.KWin"), path, interface, method, Some(&args), None, flags, 500, gio::Cancellable::NONE)
            .ok()
    };
    let effect = ask(loaded_effects()).and_then(|reply| effect_among(&reply));
    let caps = effect.as_deref().and_then(|name| ask(capabilities(name)));
    note_effect(effect.is_some(), caps);
    effect.is_some()
}

/// Object, interface, method and arguments of a call to KWin.
type Question = (&'static str, &'static str, &'static str, glib::Variant);

fn loaded_effects() -> Question {
    let args = ("org.kde.kwin.Effects", "loadedEffects").to_variant();
    ("/Effects", "org.freedesktop.DBus.Properties", "Get", args)
}

fn capabilities(effect: &str) -> Question {
    ("/Effects", "org.kde.kwin.Effects", "debug", (effect, "").to_variant())
}

fn effect_among(reply: &glib::Variant) -> Option<String> {
    let names = reply.child_value(0).as_variant()?.get::<Vec<String>>()?;
    names.into_iter().find(|name| name.starts_with(EFFECT))
}

fn note_effect(active: bool, caps: Option<glib::Variant>) {
    KWIN_PLUGIN_ACTIVE.store(active, Ordering::Relaxed);
    let caps = caps.and_then(|v| v.child_value(0).get::<String>());
    if caps.is_some() || !active {
        let caps = caps.as_deref().and_then(|c| c.lines().find_map(|l| l.strip_prefix("caps="))).unwrap_or_default();
        let can = |what: &str| caps.split(',').any(|c| c == what);
        KWIN_CAN_MOVE.store(can("live"), Ordering::Relaxed);
        KWIN_KNOWS_APPS.store(can("apps"), Ordering::Relaxed);
        let flags = if can("apps") { FLAG_APPS } else { 0 };
        with_shm(|w| {
            // Safety: the mapping lives as long as the program
            if unsafe { (*w.ptr).flags } != flags {
                write_shm(w, |shm| shm.flags = flags);
            }
        });
    }
}

/// Name of the installed effect.
fn installed_effect() -> Option<String> {
    fs::read_dir(EFFECTS_DIR)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_suffix(".so").map(str::to_string))
        .find(|name| name.starts_with(EFFECT))
}

/// Whether panels can be moved by KWin instead of being redrawn in every frame.
pub fn can_move_windows() -> bool {
    is_kwin_gpu_active() && KWIN_CAN_MOVE.load(Ordering::Relaxed)
}

/// From now on the effect draws window `win_id` moved from `content` (where its panel was last drawn)
/// to the place given with `set_panel_rect`.
pub fn start_moving(win_id: u32, content: (f64, f64)) {
    let at = [content.0 as f32, content.1 as f32];
    edit_live(win_id, |live| {
        live.gen = live.gen.wrapping_add(1);
        (live.base, live.next) = (at, at);
    });
}

/// The panel is about to be drawn at `content`: the effect switches when that drawing arrives, so
/// there is no frame with the new drawing at the old place or the other way around.
pub fn content_moves_to(win_id: u32, content: (f64, f64)) {
    edit_live(win_id, |live| {
        live.gen = live.gen.wrapping_add(1);
        live.base = live.next;
        live.next = [content.0 as f32, content.1 as f32];
    });
}

pub fn stop_moving(win_id: u32) {
    with_shm(|w| {
        write_shm(w, |shm| {
            for live in shm.live.iter_mut().filter(|l| l.win_id == win_id) {
                live.win_id = WIN_NONE;
            }
        });
    });
}

fn edit_live(win_id: u32, change: impl Fn(&mut MiauLiveWindow)) {
    with_shm(|w| {
        write_shm(w, |shm| {
            let slot = (0..MAX_LIVE)
                .find(|&i| shm.live[i].win_id == win_id)
                .or_else(|| (0..MAX_LIVE).find(|&i| shm.live[i].win_id == WIN_NONE));
            if let Some(i) = slot {
                shm.live[i].win_id = win_id;
                change(&mut shm.live[i]);
            }
        });
    });
}

/// One seqlock write: the effect never reads it half done.
fn write_shm(w: &mut ShmWriter, change: impl FnOnce(&mut MiauGlassShm)) {
    let shm = unsafe { &mut *w.ptr };
    let s = shm.seq.load(Ordering::Relaxed);
    shm.seq.store(s.wrapping_add(1) | 1, Ordering::Relaxed);
    fence(Ordering::Release);
    change(shm);
    shm.seq.store(s.wrapping_add(2) & !1, Ordering::Release);
}

pub fn try_load_kwin_effect() -> bool {
    let Some(effect) = installed_effect() else {
        return false;
    };
    let _ = Command::new("qdbus6")
        .args(["org.kde.KWin", "/Effects", "loadEffect", &effect])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    refresh_kwin_plugin_active();
    KWIN_PLUGIN_ACTIVE.load(Ordering::Relaxed)
}

/// Pushes all optical parameters (`MiauLiquidGlass` + `Liquid Glass de yoshuke123`) into
/// `/dev/shm/miau-liquid-glass-v1` immediately (~150 nanoseconds, lock-free seqlock!).
pub fn sync_config(cfg: &ShellConfig) {
    KWIN_GPU_ENABLED_BY_USER.store(cfg.live_backdrop_enabled, Ordering::Relaxed);
    with_shm(|w| unsafe {
        let shm = &mut *w.ptr;
        let s = shm.seq.load(Ordering::Relaxed);
        shm.seq.store(s.wrapping_add(1) | 1, Ordering::Relaxed);
        // The odd sequence must be visible before any of the data written below
        fence(Ordering::Release);

        shm.owner_pid = std::process::id() as i32;
        shm.enabled = if cfg.live_backdrop_enabled { 1 } else { 0 };
        shm.engine = match cfg.glass_engine {
            GlassEngine::MiauLiquidGlass => 0,
            GlassEngine::Yoshuke123 => 1,
        };
        shm.dark = if cfg.dark { 1 } else { 0 };
        shm.intensity = cfg.intensity;
        shm.passthrough_alpha = cfg.live_passthrough_alpha;
        shm.config_gen = shm.config_gen.wrapping_add(1);

        for (i, surf) in Surface::ALL.iter().enumerate() {
            if let Some(t) = cfg.type_for(*surf) {
                shm.surfaces[i] = MiauSurfaceParams {
                    use_liquid: if cfg.enabled { 1 } else { 0 },
                    bevel: t.bevel,
                    profile: t.profile,
                    thickness: t.thickness,
                    rim: t.rim,
                    refraction: t.refraction,
                    frost: t.frost,
                    rim_clear: t.rim_clear,
                    chroma: t.chroma,
                    specular: t.specular,
                    shade: t.shade,
                    saturation: t.saturation,
                    tint: t.tint,
                    ior: t.ior,
                    glass_color: cfg.theme.glass(cfg.dark).packed(),
                    edge_color: cfg.theme.edge.packed(),
                };
            } else {
                shm.surfaces[i] = MiauSurfaceParams {
                    use_liquid: 0,
                    glass_color: cfg.theme.glass(cfg.dark).packed(),
                    edge_color: cfg.theme.edge.packed(),
                    ..Default::default()
                };
            }
        }

        let y = &cfg.yoshuke;
        shm.yoshuke = MiauYoshukeParams {
            max_z: y.max_z,
            displacement_scale: y.displacement_scale,
            profile_shape_n: y.profile_shape_n,
            ior: y.ior,
            chroma_strength: y.chroma_strength,
            corner_smoothing: y.corner_smoothing,
            rim_width: y.rim_width,
            rim_intensity: y.rim_intensity,
            rim_directional_power: y.rim_directional_power,
            rim_power: y.rim_power,
            specular_intensity: y.specular_intensity,
            shininess: y.shininess,
            sheen_intensity: y.sheen_intensity,
            light_angle_deg: y.light_angle_deg,
            ao_intensity: y.ao_intensity,
            ao_radius: y.ao_radius,
            tint_strength: y.tint_strength,
            blur_radius: y.blur_radius,
            highlight_backdrop_color: if y.highlight_backdrop_color { 1 } else { 0 },
            lens_flip: if y.lens_flip { 1 } else { 0 },
        };

        shm.seq.store((s.wrapping_add(2)) & !1, Ordering::Release);
        // The corner radius depends on the theme too
        flush_rects(w);
    });
}

/// Whether the windows of another program (this one, `miau-shell fotos`) have glass behind right now: the
/// shell is running with it turned on, and the effect knows about them.
pub fn apps_have_glass() -> bool {
    let read = || -> Option<bool> {
        let cname = CString::new(MIAU_GLASS_SHM_NAME).ok()?;
        let size = std::mem::size_of::<MiauGlassShm>();
        // Safety: it is only read, and only if the whole of it is there
        let (magic, enabled, flags, pid) = unsafe {
            let fd = shm_open(cname.as_ptr(), 0, 0);
            if fd < 0 {
                return None;
            }
            let whole = fs::metadata(format!("/proc/self/fd/{fd}")).is_ok_and(|m| m.len() >= size as u64);
            let raw = if whole { mmap(ptr::null_mut(), size, 1, MAP_SHARED, fd, 0) } else { ptr::null_mut() };
            close(fd);
            if raw.is_null() || raw == usize::MAX as *mut std::ffi::c_void {
                return None;
            }
            let shm = &*(raw as *const MiauGlassShm);
            let said = (shm.magic, shm.enabled, shm.flags, shm.owner_pid);
            munmap(raw, size);
            said
        };
        let alive = fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|n| n.trim() == "miau-shell");
        Some(magic == MIAU_GLASS_MAGIC && enabled != 0 && flags & FLAG_APPS != 0 && alive)
    };
    read().unwrap_or(false)
}

/// Updates the dock corner radius (`-1.0` = full pill, `0.0` = full-width flat bar).
pub fn set_dock_radius(radius: f32) {
    with_shm(|w| {
        w.slots[SLOT_DOCK].win_id = WIN_DOCK;
        w.slots[SLOT_DOCK].surface_idx = 0;
        w.slots[SLOT_DOCK].radius = radius;
        w.slots[SLOT_DOCK].scale_x = 1.0;
        w.slots[SLOT_DOCK].scale_y = 1.0;
        w.slots[SLOT_DOCK].alpha = 1.0;
        flush_rects(w);
    });
}

/// Updates any floating panel's live 60/120 FPS geometry + soap-bubble transform in shared memory!
#[allow(clippy::too_many_arguments)]
pub fn set_panel_rect(
    slot: usize,
    win_id: u32,
    surface_idx: u32,
    x: f32,
    y: f32,
    w_px: f32,
    h_px: f32,
    radius: f32,
    scale_x: f32,
    scale_y: f32,
    rot_deg: f32,
    alpha: f32,
) {
    if slot >= MIAU_MAX_RECTS {
        return;
    }
    with_shm(|w| {
        w.slots[slot] = MiauGlassRect {
            win_id,
            surface_idx,
            x,
            y,
            w: w_px,
            h: h_px,
            radius,
            scale_x,
            scale_y,
            rot_deg,
            alpha,
            pad0: 0.0,
        };
        flush_rects(w);
    });
}

/// How many windows use each slot as a whole.
static WHOLE_WINDOWS: [AtomicU32; SLOT_WIDGETS_START] = [const { AtomicU32::new(0) }; SLOT_WIDGETS_START];

/// Glass for a window that is all panel. Several can share a slot: the effect paints each one.
pub fn hold_whole_window(slot: usize, win_id: u32) {
    WHOLE_WINDOWS[slot].fetch_add(1, Ordering::Relaxed);
    set_panel_rect(slot, win_id, 2, 0.0, 0.0, 0.0, 0.0, 18.0, 1.0, 1.0, 0.0, 1.0);
}

/// That window has closed.
pub fn release_whole_window(slot: usize) {
    if WHOLE_WINDOWS[slot].fetch_sub(1, Ordering::Relaxed) == 1 {
        clear_slot(slot);
    }
}

/// Hides/clears a floating panel slot when its window hides.
pub fn clear_slot(slot: usize) {
    if slot >= MIAU_MAX_RECTS {
        return;
    }
    with_shm(|w| {
        if w.slots[slot].win_id != WIN_NONE {
            w.slots[slot] = MiauGlassRect::default();
            flush_rects(w);
        }
    });
}

/// Replaces all desktop widget slots (`SLOT_WIDGETS_START..MIAU_MAX_RECTS`) in one atomic seqlock write!
pub fn set_desktop_widget_rects(widgets: &[MiauGlassRect]) {
    with_shm(|w| {
        for i in SLOT_WIDGETS_START..SLOT_WIDGETS_END {
            w.slots[i] = MiauGlassRect::default();
        }
        for (idx, r) in widgets.iter().enumerate() {
            let slot = SLOT_WIDGETS_START + idx;
            if slot >= SLOT_WIDGETS_END {
                break;
            }
            w.slots[slot] = *r;
        }
        flush_rects(w);
    });
}

/// Updates a single desktop widget's live transform during 60/120 FPS soap-bubble drag!
#[allow(clippy::too_many_arguments)]
pub fn update_desktop_widget_slot(
    widget_index: usize,
    x: f32,
    y: f32,
    w_px: f32,
    h_px: f32,
    radius: f32,
    scale_x: f32,
    scale_y: f32,
    rot_deg: f32,
) {
    let slot = SLOT_WIDGETS_START + widget_index;
    if slot >= SLOT_WIDGETS_END {
        return;
    }
    set_panel_rect(
        slot,
        WIN_WIDGETS,
        3, // Surface::Widgets
        x,
        y,
        w_px,
        h_px,
        radius,
        scale_x,
        scale_y,
        rot_deg,
        1.0,
    );
}

// ============================================================================
// Automatic KWin Version Watcher & Auto-Updater (100% Rust!)
// ============================================================================

pub fn running_kwin_version() -> String {
    Command::new("kwin_wayland")
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .nth(1)
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_else(|| "desconocida".to_string())
}

pub fn installed_plugin_version() -> Option<String> {
    fs::read_to_string("/usr/share/miau-shell/kwin-glass-version.txt")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn check_kwin_plugin_status() -> KwinPluginStatus {
    let kwin_ver = running_kwin_version();
    if installed_effect().is_none() {
        KWIN_PLUGIN_ACTIVE.store(false, Ordering::Relaxed);
        return KwinPluginStatus::NotInstalled(kwin_ver);
    }
    let plugin_ver = installed_plugin_version().unwrap_or_default();
    if !plugin_ver.is_empty() && kwin_ver != "desconocida" && plugin_ver != kwin_ver {
        KWIN_PLUGIN_ACTIVE.store(false, Ordering::Relaxed);
        return KwinPluginStatus::NeedsUpdate {
            kwin_ver,
            plugin_ver,
        };
    }
    if query_kwin_effect_active() {
        KWIN_PLUGIN_ACTIVE.store(true, Ordering::Relaxed);
        if KWIN_KNOWS_APPS.load(Ordering::Relaxed) {
            KwinPluginStatus::Active(kwin_ver)
        } else {
            KwinPluginStatus::Behind(kwin_ver)
        }
    } else {
        KWIN_PLUGIN_ACTIVE.store(false, Ordering::Relaxed);
        KwinPluginStatus::InstalledInactive(kwin_ver)
    }
}

/// Locates `kwin-miau-glass/build-and-install.sh` next to the running binary's project
/// (`dist-cloud/`, `target/release/`) or in the system-wide copy.
pub fn find_updater_script() -> Option<PathBuf> {
    const REL: &str = "kwin-miau-glass/build-and-install.sh";
    let exe = std::env::current_exe().ok();
    exe.iter()
        .flat_map(|e| e.ancestors().skip(1).take(3))
        .map(|dir| dir.join(REL))
        .chain([Path::new("/usr/share/miau-shell").join(REL)])
        .find(|p| p.is_file())
}

/// Spawns the KWin plugin builder/updater in the background (uses `pkexec` for install,
/// ~3s compile in `/tmp`, reloads KWin effect live, and notifies the user!).
pub fn spawn_kwin_plugin_updater(on_done: impl Fn(bool) + 'static) {
    let Some(script) = find_updater_script() else {
        on_done(false);
        return;
    };
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let ok = Command::new("bash")
            .arg(&script)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        let _ = tx.send(ok);
    });
    gtk4::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
        match rx.try_recv() {
            Ok(ok) => {
                refresh_kwin_plugin_active();
                on_done(ok);
                gtk4::glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => gtk4::glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                on_done(false);
                gtk4::glib::ControlFlow::Break
            }
        }
    });
}
