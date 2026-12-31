use crate::glass_panel::GlassPanelOptions;
use crate::kwin_glass_bridge as kwin;
use crate::popup::{Popup, PopupSpec};
use crate::state::{sync_dock_overlay, SharedState};
use crate::ui;
use chrono::Local;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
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
const PANEL_W: i32 = 344;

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
    popup: Popup,
    list_box: gtk4::Box,
    count_lbl: gtk4::Label,
    search_entry: gtk4::SearchEntry,
    active_filter: Rc<Cell<ClipFilter>>,
    query: Rc<RefCell<String>>,
    manager: ClipboardManager,
    state: SharedState,
    last_rendered_ver: Rc<Cell<u64>>,
}

impl ClipboardPopup {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        manager: ClipboardManager,
    ) -> Self {
        let active_filter = Rc::new(Cell::new(ClipFilter::All));
        let query = Rc::new(RefCell::new(String::new()));
        let last_rendered_ver = Rc::new(Cell::new(0u64));

        let root = ui::vbox(0);
        root.add_css_class("p-panel");
        root.set_size_request(PANEL_W, -1);
        root.append(&ui::grip());

        let (head, count_lbl) = ui::header("Portapapeles", " ");
        let clear_btn = ui::icon_button("edit-clear-all-symbolic", "Vaciar (conserva los fijados)");
        head.append(&clear_btn);
        root.append(&head);

        let search_entry = gtk4::SearchEntry::new();
        search_entry.add_css_class("p-search");
        search_entry.set_placeholder_text(Some("Buscar en lo copiado"));
        root.append(&search_entry);

        let list_box = ui::vbox(0);

        let window = Popup::new(
            app,
            &state,
            monitor,
            PopupSpec {
                title: "MiauShell Portapapeles",
                namespace: "miau-clipboard",
                slot: kwin::SLOT_CLIPBOARD,
                win_id: kwin::WIN_CLIPBOARD,
                glass: GlassPanelOptions::popup(20.0),
                // The title, leaving its button free
                drag_zone: |x, y, w, _| y <= 22.0 || (y <= 66.0 && x <= w - 70.0),
                strict_focus: false,
                grab_keyboard: false,
                quick: false,
            },
            &root,
        );

        let popup = Self {
            popup: window.clone(),
            list_box: list_box.clone(),
            count_lbl,
            search_entry: search_entry.clone(),
            active_filter,
            query,
            manager,
            state: state.clone(),
            last_rendered_ver,
        };

        {
            let p = popup.clone();
            let names = ClipFilter::ALL.map(|f| ("", f.label()));
            let filters = ui::choices(&names, 0, move |i| {
                p.active_filter.set(ClipFilter::ALL[i]);
                p.rebuild_list();
            });
            filters.add_css_class("p-filters");
            root.append(&filters);
            root.append(&ui::scroll(&popup.list_box, 380));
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
            let p_esc = popup.clone();
            search_entry.connect_stop_search(move |_| p_esc.hide());
            let p_act = popup.clone();
            search_entry.connect_activate(move |e| {
                // `search-changed` is delayed: Enter right after typing must use the current text
                *p_act.query.borrow_mut() = e.text().to_string();
                p_act.copy_first_visible();
            });
        }

        window.connect_visibility(move |open| {
            state.borrow_mut().clipboard_visible = open;
            sync_dock_overlay(&state);
            if !open {
                while let Some(c) = list_box.first_child() {
                    list_box.remove(&c);
                }
            }
        });

        // Live refresh ONLY while popup is visible (zero overhead while hidden!)
        {
            let p_tick = popup.clone();
            let w_weak = window.win.downgrade();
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

        popup
    }

    pub fn hide(&self) {
        self.popup.hide();
    }

    pub fn toggle_at(&self, anchor_x: i32) {
        if self.popup.is_visible() {
            self.hide();
            return;
        }
        self.search_entry.set_text("");
        self.query.borrow_mut().clear();
        self.rebuild_list();
        self.popup.open_above_dock(anchor_x);
        self.search_entry.grab_focus();
    }

    /// Opened with `Win + V`.
    pub fn toggle_centered(&self) {
        let middle = self.state.borrow().screen_w as i32 / 2;
        self.toggle_at(middle);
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
            self.popup.hide();
        }
    }

    fn rebuild_list(&self) {
        self.fill_list();
        self.popup.refit();
    }

    fn fill_list(&self) {
        while let Some(c) = self.list_box.first_child() {
            self.list_box.remove(&c);
        }

        let cur_filter = self.active_filter.get();
        self.last_rendered_ver.set(self.manager.version());
        let all = self.manager.entries();
        self.count_lbl.set_text(&match all.len() {
            0 => "Vacío".to_string(),
            1 => "1 elemento".to_string(),
            n => format!("{n} elementos"),
        });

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
            self.list_box.append(&ui::empty(if q.is_empty() {
                "Lo que copies con Ctrl+C aparecerá aquí."
            } else {
                "No hay nada que coincida."
            }));
            return;
        }

        for entry in filtered {
            let content = ui::hbox(10);
            let main = ui::vbox(3);
            main.set_hexpand(true);
            let detail = match &entry.kind {
                ClipboardKind::Text(text) => {
                    let l = ui::paragraph(&compact_preview(text, 220), "p-text");
                    l.set_lines(3);
                    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    main.append(&l);
                    entry.timestamp.clone()
                }
                ClipboardKind::Image {
                    png_bytes,
                    width,
                    height,
                } => {
                    if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(png_bytes.as_slice())) {
                        let pic = gtk4::Picture::for_paintable(&tex);
                        pic.set_content_fit(gtk4::ContentFit::Contain);
                        pic.set_can_shrink(true);
                        pic.set_size_request(-1, 110);
                        pic.set_halign(gtk4::Align::Start);
                        pic.add_css_class("p-picture");
                        main.append(&pic);
                    }
                    format!("Imagen {width}×{height} · {}", entry.timestamp)
                }
            };
            main.append(&ui::label(&detail, "p-detail"));
            content.append(&main);

            // Click anywhere copies it and closes
            let copy = ui::row_button(&content);
            copy.set_hexpand(true);
            copy.set_tooltip_text(Some("Clic para copiar"));
            {
                let (manager, popup, id) = (self.manager.clone(), self.popup.clone(), entry.id);
                copy.connect_clicked(move |_| {
                    manager.copy_entry(id);
                    popup.hide();
                });
            }
            let line = ui::hbox(0);
            line.add_css_class("p-line");
            line.append(&copy);

            let pin = ui::icon_button(
                "window-pin-symbolic",
                if entry.pinned { "Dejar de fijar" } else { "Fijar: no se borra al vaciar" },
            );
            if entry.pinned {
                pin.add_css_class("p-icon-btn-on");
            } else {
                pin.add_css_class("p-on-hover");
            }
            let (me, id) = (self.clone(), entry.id);
            pin.connect_clicked(move |_| {
                me.manager.toggle_pin(id);
                me.rebuild_list();
            });
            line.append(&pin);

            let delete = ui::icon_button("window-close-symbolic", "Quitar");
            delete.add_css_class("p-on-hover");
            let me = self.clone();
            delete.connect_clicked(move |_| {
                me.manager.delete_entry(id);
                me.rebuild_list();
            });
            line.append(&delete);
            self.list_box.append(&line);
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
