use crate::bubble_physics::{BubbleDragHandle, BubblePhysicsTuning};
use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::state::{sync_dock_overlay, trim_heap, SharedState};
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use image::ImageReader;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_TEXT_ENTRIES: usize = 50;
const MAX_IMAGE_ENTRIES: usize = 15;
const MAX_SINGLE_TEXT_BYTES: usize = 64 * 1024;
const MAX_SINGLE_IMAGE_BYTES: usize = 6 * 1024 * 1024;
const MAX_TOTAL_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const PANEL_W: i32 = 384;

const PR_SET_PDEATHSIG: i32 = 1;
const SIGTERM: usize = 15;

extern "C" {
    fn prctl(option: i32, arg2: usize, arg3: usize, arg4: usize, arg5: usize) -> i32;
}

#[derive(Clone, Debug)]
pub enum ClipboardKind {
    Text(String),
    Image {
        png_bytes: Vec<u8>,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Debug)]
pub struct ClipboardEntry {
    pub id: u64,
    pub kind: ClipboardKind,
    pub hash: u64,
    pub timestamp: String,
    pub pinned: bool,
}

#[derive(Serialize, Deserialize)]
struct PersistedTextEntry {
    text: String,
    timestamp: String,
    pinned: bool,
}

struct ClipboardStore {
    next_id: u64,
    entries: Vec<ClipboardEntry>,
}

/// Event-driven Wayland clipboard history manager (`Ctrl+C` for BOTH text AND images!).
/// Watches `wl-paste --watch` on a single idle-zero-CPU background thread with `PR_SET_PDEATHSIG`
/// so exiting/restarting MiauShell leaves ZERO orphan child processes.
#[derive(Clone)]
pub struct ClipboardManager {
    store: Arc<Mutex<ClipboardStore>>,
    version: Arc<AtomicU64>,
    ignore_hash: Arc<AtomicU64>,
}

impl ClipboardManager {
    pub fn start() -> Self {
        let initial_entries = load_persisted_texts();
        let next_id = initial_entries.len() as u64 + 1;
        let mgr = Self {
            store: Arc::new(Mutex::new(ClipboardStore {
                next_id,
                entries: initial_entries,
            })),
            version: Arc::new(AtomicU64::new(1)),
            ignore_hash: Arc::new(AtomicU64::new(0)),
        };

        let store_w = mgr.store.clone();
        let ver_w = mgr.version.clone();
        let ign_w = mgr.ignore_hash.clone();
        thread::spawn(move || {
            run_clipboard_watcher(store_w, ver_w, ign_w);
        });

        mgr
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn entries(&self) -> Vec<ClipboardEntry> {
        self.store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .clone()
    }

    /// Copies the chosen history item (text or PNG image) straight back to the Wayland clipboard
    /// so the user can immediately press `Ctrl+V`!
    pub fn copy_entry(&self, id: u64) {
        let entry_opt = {
            let mut st = self.store.lock().unwrap_or_else(|e| e.into_inner());
            let found = st.entries.iter().position(|e| e.id == id);
            found.map(|idx| {
                let mut e = st.entries.remove(idx);
                e.timestamp = Local::now().format("%H:%M").to_string();
                st.entries.insert(0, e.clone());
                save_persisted_texts(&st.entries);
                e
            })
        };
        let Some(entry) = entry_opt else {
            return;
        };
        self.ignore_hash.store(entry.hash, Ordering::Release);
        self.version.fetch_add(1, Ordering::Release);

        thread::spawn(move || match entry.kind {
            ClipboardKind::Text(text) => {
                if let Ok(mut child) = Command::new("wl-copy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(text.as_bytes());
                    }
                    let _ = child.wait();
                }
            }
            ClipboardKind::Image { png_bytes, .. } => {
                if let Ok(mut child) = Command::new("wl-copy")
                    .args(["--type", "image/png"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(&png_bytes);
                    }
                    let _ = child.wait();
                }
            }
        });
    }

    pub fn toggle_pin(&self, id: u64) {
        let mut st = self.store.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = st.entries.iter_mut().find(|e| e.id == id) {
            e.pinned = !e.pinned;
            save_persisted_texts(&st.entries);
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn delete_entry(&self, id: u64) {
        let mut st = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let before = st.entries.len();
        st.entries.retain(|e| e.id != id);
        if st.entries.len() != before {
            save_persisted_texts(&st.entries);
            self.version.fetch_add(1, Ordering::Release);
        }
    }

    pub fn clear_unpinned(&self) {
        let mut st = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let before = st.entries.len();
        st.entries.retain(|e| e.pinned);
        if st.entries.len() != before {
            save_persisted_texts(&st.entries);
            self.version.fetch_add(1, Ordering::Release);
        }
    }
}

fn fnv1a_hash(tag: u8, bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64 ^ (tag as u64);
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h.max(1)
}

fn clipboard_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("miau-shell")
        .join("clipboard.json")
}

fn load_persisted_texts() -> Vec<ClipboardEntry> {
    let path = clipboard_path();
    // Files written by versions <= 0.23.0 were readable by every user of the machine
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<PersistedTextEntry>>(&raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .take(MAX_TEXT_ENTRIES)
        .enumerate()
        .map(|(i, p)| {
            let h = fnv1a_hash(1, p.text.as_bytes());
            ClipboardEntry {
                id: (i as u64) + 1,
                kind: ClipboardKind::Text(p.text),
                hash: h,
                timestamp: p.timestamp,
                pinned: p.pinned,
            }
        })
        .collect()
}

fn save_persisted_texts(entries: &[ClipboardEntry]) {
    let path = clipboard_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let items: Vec<PersistedTextEntry> = entries
        .iter()
        .filter_map(|e| match &e.kind {
            ClipboardKind::Text(t) => Some(PersistedTextEntry {
                text: t.clone(),
                timestamp: e.timestamp.clone(),
                pinned: e.pinned,
            }),
            ClipboardKind::Image { .. } => None,
        })
        .take(MAX_TEXT_ENTRIES)
        .collect();
    let Ok(json) = serde_json::to_string(&items) else {
        return;
    };
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let ok = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&tmp);
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, &path)?;
        Ok(())
    })();
    if ok.is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn run_clipboard_watcher(
    store: Arc<Mutex<ClipboardStore>>,
    version: Arc<AtomicU64>,
    ignore_hash: Arc<AtomicU64>,
) {
    // Capture anything already in clipboard on startup
    capture_current_clipboard(&store, &version, &ignore_hash);

    loop {
        let mut cmd = Command::new("wl-paste");
        cmd.args(["--watch", "echo", "MIAU_CLIP_EVT"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                // Kernel auto-kills `wl-paste --watch` if miau-shell exits/restarts -> 0 orphans!
                prctl(PR_SET_PDEATHSIG, SIGTERM, 0, 0, 0);
                Ok(())
            });
        }
        let Ok(mut child) = cmd.spawn() else {
            // `wl-paste` not installed or Wayland unavailable -> retry slowly
            thread::sleep(Duration::from_secs(10));
            continue;
        };

        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                if line.is_err() {
                    break;
                }
                capture_current_clipboard(&store, &version, &ignore_hash);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        thread::sleep(Duration::from_secs(2));
    }
}

fn capture_current_clipboard(
    store: &Arc<Mutex<ClipboardStore>>,
    version: &Arc<AtomicU64>,
    ignore_hash: &Arc<AtomicU64>,
) {
    let Ok(types_out) = Command::new("wl-paste")
        .arg("--list-types")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if !types_out.status.success() {
        return;
    }
    let types_str = String::from_utf8_lossy(&types_out.stdout);
    let types: Vec<&str> = types_str.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    if types.is_empty() || is_secret_clipboard(&types) {
        return;
    }

    // 1. Prefer image MIME if present (screenshots, browser "Copy Image", Krita, Spectacle, etc.)
    let img_mime = ["image/png", "image/jpeg", "image/webp", "image/bmp"]
        .into_iter()
        .find(|m| types.iter().any(|t| t.eq_ignore_ascii_case(m)));

    if let Some(mime) = img_mime {
        let Ok(img_out) = Command::new("wl-paste")
            .args(["--type", mime])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            return;
        };
        if !img_out.status.success()
            || img_out.stdout.is_empty()
            || img_out.stdout.len() > MAX_SINGLE_IMAGE_BYTES
        {
            return;
        }
        if let Some((png_bytes, w, h)) = normalize_image_to_png(&img_out.stdout, mime) {
            let hash = fnv1a_hash(2, &png_bytes);
            if ignore_hash.swap(0, Ordering::AcqRel) == hash {
                return;
            }
            insert_entry(
                store,
                version,
                ClipboardKind::Image {
                    png_bytes,
                    width: w,
                    height: h,
                },
                hash,
            );
        }
        return;
    }

    // 2. Otherwise capture UTF-8 text (`Ctrl+C`)
    let text_mime = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]
        .into_iter()
        .find(|m| types.iter().any(|t| t.eq_ignore_ascii_case(m)));

    let Some(mime) = text_mime else {
        return;
    };
    let Ok(txt_out) = Command::new("wl-paste")
        .args(["--no-newline", "--type", mime])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if !txt_out.status.success() || txt_out.stdout.is_empty() {
        return;
    }
    let mut text = String::from_utf8_lossy(&txt_out.stdout).to_string();
    if text.trim().is_empty() {
        return;
    }
    if text.len() > MAX_SINGLE_TEXT_BYTES {
        // UTF-8 safe truncation
        let mut end = MAX_SINGLE_TEXT_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    let hash = fnv1a_hash(1, text.as_bytes());
    if ignore_hash.swap(0, Ordering::AcqRel) == hash {
        return;
    }
    insert_entry(store, version, ClipboardKind::Text(text), hash);
}

/// Password managers (KeePassXC, Bitwarden, KWallet...) mark what they copy with this type so that
/// clipboard histories do not keep it.
fn is_secret_clipboard(types: &[&str]) -> bool {
    types
        .iter()
        .any(|t| t.eq_ignore_ascii_case("x-kde-passwordManagerHint"))
}

fn normalize_image_to_png(raw: &[u8], mime: &str) -> Option<(Vec<u8>, u32, u32)> {
    // Fast-path: if already PNG and <= 1.5 MiB, just inspect dimensions without re-encoding!
    if mime.eq_ignore_ascii_case("image/png") && raw.len() <= 1_500_000 {
        if let Ok(reader) = ImageReader::new(Cursor::new(raw)).with_guessed_format() {
            if let Ok((w, h)) = reader.into_dimensions() {
                if w > 0 && h > 0 {
                    return Some((raw.to_vec(), w, h));
                }
            }
        }
    }

    // Decode & optionally downscale huge screenshots (>1600px) so clipboard RAM stays compact!
    let mut img = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let (w0, h0) = (img.width(), img.height());
    if w0 > 1600 || h0 > 1200 {
        img = img.thumbnail(1600, 1200);
    }
    let (w, h) = (img.width(), img.height());
    let mut png_bytes = Vec::with_capacity(64 * 1024);
    let mut cursor = Cursor::new(&mut png_bytes);
    img.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
    if png_bytes.len() > MAX_SINGLE_IMAGE_BYTES {
        return None;
    }
    Some((png_bytes, w, h))
}

fn insert_entry(
    store: &Arc<Mutex<ClipboardStore>>,
    version: &Arc<AtomicU64>,
    kind: ClipboardKind,
    hash: u64,
) {
    let now_str = Local::now().format("%H:%M").to_string();
    let mut st = store.lock().unwrap_or_else(|e| e.into_inner());

    // Deduplicate: promote existing identical item to top while preserving its pinned flag
    if let Some(pos) = st.entries.iter().position(|e| e.hash == hash) {
        let mut existing = st.entries.remove(pos);
        existing.timestamp = now_str;
        st.entries.insert(0, existing);
        save_persisted_texts(&st.entries);
        version.fetch_add(1, Ordering::Release);
        return;
    }

    let id = st.next_id;
    st.next_id = st.next_id.wrapping_add(1).max(1);
    let is_text = matches!(kind, ClipboardKind::Text(_));
    st.entries.insert(
        0,
        ClipboardEntry {
            id,
            kind,
            hash,
            timestamp: now_str,
            pinned: false,
        },
    );

    enforce_limits(&mut st.entries);
    if is_text {
        save_persisted_texts(&st.entries);
    }
    version.fetch_add(1, Ordering::Release);
}

fn enforce_limits(entries: &mut Vec<ClipboardEntry>) {
    // 1. Cap text entries (evict oldest unpinned first)
    loop {
        let txt_count = entries
            .iter()
            .filter(|e| matches!(e.kind, ClipboardKind::Text(_)))
            .count();
        if txt_count <= MAX_TEXT_ENTRIES {
            break;
        }
        if let Some(pos) = entries
            .iter()
            .rposition(|e| !e.pinned && matches!(e.kind, ClipboardKind::Text(_)))
        {
            entries.remove(pos);
        } else {
            break;
        }
    }

    // 2. Cap image entries count & total memory footprint
    loop {
        let (img_count, img_bytes) = entries.iter().fold((0usize, 0usize), |(c, b), e| {
            if let ClipboardKind::Image { png_bytes, .. } = &e.kind {
                (c + 1, b + png_bytes.len())
            } else {
                (c, b)
            }
        });
        if img_count <= MAX_IMAGE_ENTRIES && img_bytes <= MAX_TOTAL_IMAGE_BYTES {
            break;
        }
        if let Some(pos) = entries
            .iter()
            .rposition(|e| !e.pinned && matches!(e.kind, ClipboardKind::Image { .. }))
        {
            entries.remove(pos);
        } else if img_bytes > MAX_TOTAL_IMAGE_BYTES * 2 {
            // Emergency cap even if user pinned many huge images
            if let Some(pos) = entries
                .iter()
                .rposition(|e| matches!(e.kind, ClipboardKind::Image { .. }))
            {
                entries.remove(pos);
            } else {
                break;
            }
        } else {
            break;
        }
    }
}

// ============================================================================
// Floating Liquid Glass Clipboard History Popup (`ClipboardPopup`)
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipFilter {
    All,
    Text,
    Images,
    Pinned,
}

impl ClipFilter {
    const ALL: [ClipFilter; 4] = [
        ClipFilter::All,
        ClipFilter::Text,
        ClipFilter::Images,
        ClipFilter::Pinned,
    ];

    fn label(&self) -> &'static str {
        match self {
            ClipFilter::All => "Todo",
            ClipFilter::Text => "Texto",
            ClipFilter::Images => "Imágenes",
            ClipFilter::Pinned => "Fijados",
        }
    }
}

#[derive(Clone)]
pub struct ClipboardPopup {
    win: gtk4::Window,
    backdrop_catcher: gtk4::Box,
    glass: GlassPanel,
    bubble: BubbleDragHandle,
    list_box: gtk4::Box,
    count_lbl: gtk4::Label,
    search_entry: gtk4::SearchEntry,
    filter_btns: Rc<RefCell<Vec<(ClipFilter, gtk4::Button)>>>,
    active_filter: Rc<Cell<ClipFilter>>,
    query: Rc<RefCell<String>>,
    manager: ClipboardManager,
    state: SharedState,
    anchor: Rc<Cell<(i32, i32)>>,
    just_opened: Rc<Cell<bool>>,
    last_rendered_ver: Rc<Cell<u64>>,
}

impl ClipboardPopup {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        manager: ClipboardManager,
    ) -> Self {
        let (init_sw, init_sh, init_dock) = {
            let st = state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.dock_reserved_bottom.max(56),
            )
        };

        let win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Portapapeles")
            .decorated(false)
            .default_width(init_sw)
            .default_height((init_sh - init_dock).max(200))
            .build();
        win.set_hide_on_close(true);
        win.add_css_class("transparent-window");

        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            if let Some(m) = monitor {
                win.set_monitor(Some(m));
            }
            win.set_namespace(Some("miau-clipboard"));
            win.set_layer(Layer::Overlay);
            win.set_anchor(Edge::Top, true);
            win.set_anchor(Edge::Bottom, true);
            win.set_anchor(Edge::Left, true);
            win.set_anchor(Edge::Right, true);
            win.set_margin(Edge::Bottom, init_dock);
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::OnDemand);
        }

        let anchor = Rc::new(Cell::new((760i32, 160i32)));
        let just_opened = Rc::new(Cell::new(false));
        let active_filter = Rc::new(Cell::new(ClipFilter::All));
        let query = Rc::new(RefCell::new(String::new()));
        let last_rendered_ver = Rc::new(Cell::new(0u64));

        let fixed = gtk4::Fixed::new();
        fixed.set_hexpand(true);
        fixed.set_vexpand(true);

        // Zero-RAM CSS click-catcher behind panel -> instant click-outside dismiss!
        let backdrop_catcher = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        backdrop_catcher.add_css_class("launcher-click-catcher");
        backdrop_catcher.set_size_request(init_sw, (init_sh - init_dock).max(200));
        {
            let outside = gtk4::GestureClick::new();
            outside.set_button(0);
            let win_o = win.clone();
            outside.connect_pressed(move |g, _, _, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                win_o.set_visible(false);
            });
            backdrop_catcher.add_controller(outside);
        }
        fixed.put(&backdrop_catcher, 0.0, 0.0);

        let glass = {
            let anc_fb = anchor.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::popup(20.0),
                Some(Rc::new(move |_w, _h| {
                    let (px, py) = anc_fb.get();
                    (px as f32, py as f32)
                })),
            )
        };

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        root.add_css_class("qp-shell");
        root.set_size_request(PANEL_W, -1);

        // Subtle drag pill indicator
        let drag_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_pill.add_css_class("qp-drag-pill");
        drag_pill.set_halign(gtk4::Align::Center);
        drag_pill.set_tooltip_text(Some("Arrastra desde la cabecera para mover"));
        root.append(&drag_pill);

        // Header row
        let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let ic = gtk4::Image::from_icon_name("edit-paste-symbolic");
        ic.set_pixel_size(18);
        hdr.append(&ic);

        let title = gtk4::Label::new(Some("Portapapeles"));
        title.add_css_class("qp-title-sm");
        title.set_halign(gtk4::Align::Start);
        hdr.append(&title);

        let count_lbl = gtk4::Label::new(Some("0"));
        count_lbl.add_css_class("wprev-count-badge");
        count_lbl.set_halign(gtk4::Align::Start);
        count_lbl.set_hexpand(true);
        hdr.append(&count_lbl);

        let clear_btn = gtk4::Button::with_label("Limpiar");
        clear_btn.add_css_class("qp-pill-btn");
        clear_btn.set_tooltip_text(Some("Borrar historial (mantiene elementos fijados)"));
        hdr.append(&clear_btn);
        root.append(&hdr);

        // Search input
        let search_entry = gtk4::SearchEntry::new();
        search_entry.add_css_class("launcher-search");
        search_entry.set_placeholder_text(Some("Buscar textos copiados..."));
        root.append(&search_entry);

        // Filter chips (Todo | Texto | Imágenes | Fijados)
        let filter_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        filter_row.add_css_class("qp-seg-bar");
        filter_row.set_homogeneous(true);
        let filter_btns: Rc<RefCell<Vec<(ClipFilter, gtk4::Button)>>> =
            Rc::new(RefCell::new(Vec::new()));
        root.append(&filter_row);

        // Scrollable entries list
        let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .max_content_height(350)
            .propagate_natural_height(true)
            .child(&list_box)
            .build();
        scroll.add_css_class("qp-scroll");
        root.append(&scroll);

        glass.set_content(&root);
        fixed.put(&glass.overlay, 760.0, 160.0);
        win.set_child(Some(&fixed));

        // VSync 60/120 FPS soap-bubble drag physics (grab top header, leaving "Limpiar" button free!)
        let bubble = {
            let st_b = state.clone();
            let anc_s = anchor.clone();
            let glass_d = glass.clone();
            let glass_f = glass.clone();
            let glass_s = glass.clone();
            let st_s = state.clone();
            BubbleDragHandle::attach(
                &fixed,
                &glass.overlay,
                (760.0, 160.0),
                BubblePhysicsTuning::popup(),
                move || {
                    let st = st_b.borrow();
                    (
                        st.screen_w as f64,
                        (st.screen_h as f64 - st.dock_reserved_bottom as f64).max(240.0),
                    )
                },
                |x, y, cx, cy, pw, _ph| {
                    x >= cx && x <= cx + (pw - 86.0).max(160.0) && y >= cy && y <= cy + 56.0
                },
                Some(Rc::new(move || {
                    glass_d.set_dragging(true);
                })),
                Some(Rc::new(move |cx, cy, w, h, sx, sy, rot| {
                    glass_f.update_drag_pos(cx, cy);
                    crate::kwin_glass_bridge::set_panel_rect(
                        crate::kwin_glass_bridge::SLOT_CLIPBOARD,
                        crate::kwin_glass_bridge::WIN_CLIPBOARD,
                        2,
                        cx as f32,
                        cy as f32,
                        w as f32,
                        h as f32,
                        22.0,
                        sx as f32,
                        sy as f32,
                        rot as f32,
                        1.0,
                    );
                })),
                Some(Rc::new(move |nx, ny| {
                    anc_s.set((nx.round() as i32, ny.round() as i32));
                    glass_s.set_dragging(false);
                    if !st_s.borrow().use_live_gpu_blur() {
                        glass_s.clear_cache();
                        glass_s.queue_draw();
                    }
                })),
            )
        };

        let popup = Self {
            win: win.clone(),
            backdrop_catcher,
            glass: glass.clone(),
            bubble,
            list_box: list_box.clone(),
            count_lbl: count_lbl.clone(),
            search_entry: search_entry.clone(),
            filter_btns: filter_btns.clone(),
            active_filter: active_filter.clone(),
            query: query.clone(),
            manager: manager.clone(),
            state: state.clone(),
            anchor: anchor.clone(),
            just_opened: just_opened.clone(),
            last_rendered_ver: last_rendered_ver.clone(),
        };

        // Wire filter buttons
        for f in ClipFilter::ALL {
            let b = gtk4::Button::with_label(f.label());
            b.add_css_class("qp-seg-btn");
            let p_c = popup.clone();
            b.connect_clicked(move |_| {
                p_c.active_filter.set(f);
                p_c.rebuild_list();
            });
            filter_row.append(&b);
            filter_btns.borrow_mut().push((f, b));
        }

        // Wire Clear button
        {
            let p_c = popup.clone();
            clear_btn.connect_clicked(move |_| {
                p_c.manager.clear_unpinned();
                p_c.rebuild_list();
            });
        }

        // Wire Search input (+ Enter copies the first matching entry!)
        {
            let p_c = popup.clone();
            search_entry.connect_search_changed(move |e| {
                *p_c.query.borrow_mut() = e.text().to_string();
                p_c.rebuild_list();
            });
            let p_act = popup.clone();
            search_entry.connect_activate(move |e| {
                // `search-changed` is delayed: Enter right after typing must use the current text
                *p_act.query.borrow_mut() = e.text().to_string();
                p_act.copy_first_visible();
            });
        }

        // Escape dismisses
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            let w_k = win.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    w_k.set_visible(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
            win.add_controller(key_ctrl);
        }

        // Dismiss on outside focus loss
        {
            let jo = just_opened.clone();
            let app_c = app.clone();
            win.connect_is_active_notify(move |w| {
                if !w.is_active() && !jo.get() && w.is_visible() {
                    let w2 = w.clone();
                    let jo2 = jo.clone();
                    let app2 = app_c.clone();
                    glib::timeout_add_local_once(Duration::from_millis(60), move || {
                        if !w2.is_visible() || jo2.get() || w2.is_active() {
                            return;
                        }
                        let other_shell_active = app2
                            .windows()
                            .iter()
                            .any(|aw| aw != &w2 && aw.is_active());
                        if !other_shell_active {
                            w2.set_visible(false);
                        }
                    });
                }
            });
        }

        // Track visibility for dock overlay elevation + destroy cards/image textures on hide -> 0 UI RAM!
        {
            let st_s = state.clone();
            win.connect_show(move |_| {
                st_s.borrow_mut().clipboard_visible = true;
                sync_dock_overlay(&st_s);
            });
        }
        {
            let lb_h = list_box.clone();
            let g_h = glass.clone();
            let st_h = state.clone();
            let bub_h = popup.bubble.clone();
            win.connect_hide(move |_| {
                bub_h.cancel_anim();
                st_h.borrow_mut().clipboard_visible = false;
                crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_CLIPBOARD);
                sync_dock_overlay(&st_h);
                while let Some(c) = lb_h.first_child() {
                    lb_h.remove(&c);
                }
                g_h.set_dragging(false);
                g_h.clear_cache();
                trim_heap();
            });
        }

        // Live refresh ONLY while popup is visible (zero overhead while hidden!)
        {
            let p_tick = popup.clone();
            let w_weak = win.downgrade();
            glib::timeout_add_local(Duration::from_millis(450), move || {
                let Some(w) = w_weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if w.is_visible() {
                    let cur_v = p_tick.manager.version();
                    if cur_v != p_tick.last_rendered_ver.get() {
                        p_tick.rebuild_list();
                    }
                }
                glib::ControlFlow::Continue
            });
        }

        // Follow monitor & theme changes
        {
            let w_m = win.clone();
            let w_v = win.clone();
            let g_v = glass.clone();
            let st_v = state.clone();
            let mut st = state.borrow_mut();
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    w_m.set_visible(false);
                    w_m.set_monitor(Some(mon));
                }
            }));
            st.on_change.push(Rc::new(move || {
                let dark = st_v.borrow().config.dark;
                if dark {
                    w_v.remove_css_class("light-glass-text");
                } else {
                    w_v.add_css_class("light-glass-text");
                }
                g_v.sync_style();
            }));
        }

        popup
    }

    pub fn hide(&self) {
        self.win.set_visible(false);
    }

    pub fn toggle_at(&self, anchor_x: i32, anchor_y_bottom: i32) {
        if self.win.is_visible() {
            self.win.set_visible(false);
            return;
        }
        self.show_at(anchor_x, anchor_y_bottom);
    }

    /// Toggles the clipboard history popup centered cleanly above the taskbar (triggered by `Win + V`!).
    pub fn toggle_centered(&self) {
        if self.win.is_visible() {
            self.win.set_visible(false);
            return;
        }
        let (sw, sh, dock_res) = {
            let st = self.state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.dock_reserved_bottom.max(56),
            )
        };
        self.show_at(sw / 2, sh - dock_res - 8);
    }

    pub fn show_at(&self, anchor_x: i32, _anchor_y_bottom: i32) {
        let (sw, sh, dock_res, dark) = {
            let st = self.state.borrow();
            (
                st.screen_w as i32,
                st.screen_h as i32,
                st.dock_reserved_bottom.max(56),
                st.config.dark,
            )
        };
        if dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }

        let usable_h = (sh - dock_res).max(240);
        if gtk4_layer_shell::is_supported() {
            self.win.set_margin(Edge::Bottom, dock_res);
            self.win.set_keyboard_mode(KeyboardMode::OnDemand);
        }
        self.backdrop_catcher.set_size_request(sw, usable_h);

        self.just_opened.set(true);
        let jo = self.just_opened.clone();
        glib::timeout_add_local_once(Duration::from_millis(320), move || {
            jo.set(false);
        });

        self.search_entry.set_text("");
        *self.query.borrow_mut() = String::new();
        self.rebuild_list();

        let (_, nat) = self.glass.overlay.preferred_size();
        let pw = nat.width().max(PANEL_W + 28) as f64;
        let ph = (nat.height().max(220) as f64).min((usable_h - 16) as f64);
        let x = (anchor_x as f64 - pw * 0.5).clamp(12.0, (sw as f64 - pw - 12.0).max(12.0));
        let y = (usable_h as f64 - ph - 8.0).clamp(12.0, (usable_h as f64 - ph - 8.0).max(12.0));
        self.anchor.set((x.round() as i32, y.round() as i32));

        self.glass.sync_style();
        self.bubble.pop_in_at(x, y, pw, ph);
        self.win.present();
        self.search_entry.grab_focus();
    }

    fn copy_first_visible(&self) {
        let cur_filter = self.active_filter.get();
        let q = self.query.borrow().trim().to_lowercase();
        let mut filtered: Vec<ClipboardEntry> = self
            .manager
            .entries()
            .into_iter()
            .filter(|e| {
                let pass_f = match cur_filter {
                    ClipFilter::All => true,
                    ClipFilter::Text => matches!(e.kind, ClipboardKind::Text(_)),
                    ClipFilter::Images => matches!(e.kind, ClipboardKind::Image { .. }),
                    ClipFilter::Pinned => e.pinned,
                };
                if !pass_f {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                match &e.kind {
                    ClipboardKind::Text(t) => t.to_lowercase().contains(&q),
                    ClipboardKind::Image { width, height, .. } => {
                        format!("imagen png {width}x{height}").contains(&q)
                    }
                }
            })
            .collect();
        filtered.sort_by_key(|e| !e.pinned);
        if let Some(first) = filtered.first() {
            self.manager.copy_entry(first.id);
            self.win.set_visible(false);
        }
    }

    fn rebuild_list(&self) {
        while let Some(c) = self.list_box.first_child() {
            self.list_box.remove(&c);
        }

        let cur_filter = self.active_filter.get();
        for (f, btn) in self.filter_btns.borrow().iter() {
            if *f == cur_filter {
                btn.add_css_class("qp-seg-active");
            } else {
                btn.remove_css_class("qp-seg-active");
            }
        }

        self.last_rendered_ver.set(self.manager.version());
        let all = self.manager.entries();
        self.count_lbl.set_text(&format!("{}", all.len()));

        let q = self.query.borrow().trim().to_lowercase();

        // Pinned items first, then chronological recent
        let mut filtered: Vec<ClipboardEntry> = all
            .into_iter()
            .filter(|e| {
                let pass_f = match cur_filter {
                    ClipFilter::All => true,
                    ClipFilter::Text => matches!(e.kind, ClipboardKind::Text(_)),
                    ClipFilter::Images => matches!(e.kind, ClipboardKind::Image { .. }),
                    ClipFilter::Pinned => e.pinned,
                };
                if !pass_f {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                match &e.kind {
                    ClipboardKind::Text(t) => t.to_lowercase().contains(&q),
                    ClipboardKind::Image { width, height, .. } => {
                        let s = format!("imagen png {width}x{height}");
                        s.contains(&q)
                    }
                }
            })
            .collect();
        filtered.sort_by_key(|e| !e.pinned);

        if filtered.is_empty() {
            let empty = gtk4::Label::new(Some(if q.is_empty() {
                "Copia texto o imágenes con Ctrl+C y aparecerán aquí."
            } else {
                "Sin coincidencias en el historial."
            }));
            empty.add_css_class("qp-muted");
            empty.set_margin_top(26);
            empty.set_margin_bottom(26);
            empty.set_wrap(true);
            self.list_box.append(&empty);
            return;
        }

        for entry in filtered {
            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
            card.add_css_class("qp-card");
            if entry.pinned {
                card.add_css_class("qp-card-active");
            }

            // Main clickable body -> copies straight to clipboard and closes popup!
            let copy_btn = gtk4::Button::new();
            copy_btn.add_css_class("clip-copy-btn");
            copy_btn.set_tooltip_text(Some("Clic para copiar al portapapeles (listo para Ctrl+V)"));

            let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            match &entry.kind {
                ClipboardKind::Text(txt) => {
                    let preview = compact_preview(txt, 220);
                    let lbl = gtk4::Label::new(Some(&preview));
                    lbl.add_css_class("clip-text-preview");
                    lbl.set_halign(gtk4::Align::Start);
                    lbl.set_xalign(0.0);
                    lbl.set_wrap(true);
                    lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                    lbl.set_lines(3);
                    lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    lbl.set_max_width_chars(44);
                    inner.append(&lbl);
                }
                ClipboardKind::Image {
                    png_bytes,
                    width,
                    height,
                } => {
                    let bytes = glib::Bytes::from(png_bytes.as_slice());
                    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
                        let pic = gtk4::Picture::for_paintable(&tex);
                        pic.set_content_fit(gtk4::ContentFit::Contain);
                        pic.set_can_shrink(true);
                        pic.set_size_request(320, 118);
                        pic.add_css_class("clip-img-preview");
                        inner.append(&pic);
                    } else {
                        let fallback = gtk4::Label::new(Some(&format!("🖼 Imagen {width}×{height}")));
                        fallback.add_css_class("qp-item-title");
                        inner.append(&fallback);
                    }
                }
            }
            copy_btn.set_child(Some(&inner));
            {
                let mgr_c = self.manager.clone();
                let id_c = entry.id;
                let win_c = self.win.clone();
                copy_btn.connect_clicked(move |_| {
                    mgr_c.copy_entry(id_c);
                    win_c.set_visible(false);
                });
            }
            card.append(&copy_btn);

            // Footer metadata + Pin + Delete buttons
            let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            foot.set_valign(gtk4::Align::Center);
            let meta_str = match &entry.kind {
                ClipboardKind::Text(t) => {
                    let chars = t.chars().count();
                    format!("Texto · {chars} car. · {}", entry.timestamp)
                }
                ClipboardKind::Image { width, height, .. } => {
                    format!("Imagen · {width}×{height} · {}", entry.timestamp)
                }
            };
            let meta = gtk4::Label::new(Some(&meta_str));
            meta.add_css_class("qp-muted-sm");
            meta.set_halign(gtk4::Align::Start);
            meta.set_hexpand(true);
            foot.append(&meta);

            // Explicit Copy button on every text & image card (in addition to clicking the card body!)
            let copy_pill = gtk4::Button::with_label("Copiar");
            copy_pill.add_css_class("clip-action-btn");
            copy_pill.add_css_class("clip-copy-pill");
            copy_pill.set_tooltip_text(Some("Copiar al portapapeles (listo para Ctrl+V)"));
            {
                let mgr_cp = self.manager.clone();
                let id_cp = entry.id;
                let win_cp = self.win.clone();
                copy_pill.connect_clicked(move |_| {
                    mgr_cp.copy_entry(id_cp);
                    win_cp.set_visible(false);
                });
            }
            foot.append(&copy_pill);

            let pin_btn = gtk4::Button::with_label(if entry.pinned { "★ Fijado" } else { "☆ Fijar" });
            pin_btn.add_css_class("clip-action-btn");
            if entry.pinned {
                pin_btn.add_css_class("clip-pin-active");
            }
            {
                let p_c = self.clone();
                let id_p = entry.id;
                pin_btn.connect_clicked(move |_| {
                    p_c.manager.toggle_pin(id_p);
                    p_c.rebuild_list();
                });
            }
            foot.append(&pin_btn);

            let del_btn = gtk4::Button::with_label("✕");
            del_btn.add_css_class("clip-action-btn");
            del_btn.set_tooltip_text(Some("Eliminar del historial"));
            {
                let p_c = self.clone();
                let id_d = entry.id;
                del_btn.connect_clicked(move |_| {
                    p_c.manager.delete_entry(id_d);
                    p_c.rebuild_list();
                });
            }
            foot.append(&del_btn);

            card.append(&foot);
            self.list_box.append(&card);
        }
    }
}

fn compact_preview(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    let mut out = String::with_capacity(trimmed.len().min(max_chars + 4));
    for (i, ch) in trimmed.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_manager_hint_is_secret() {
        assert!(is_secret_clipboard(&["text/plain", "x-kde-passwordManagerHint"]));
        assert!(!is_secret_clipboard(&["text/plain", "UTF8_STRING"]));
    }
}
