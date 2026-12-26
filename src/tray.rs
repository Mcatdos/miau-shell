use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

const WATCHER_BUS: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
const SNI_IFACE: &str = "org.kde.StatusNotifierItem";
const DBUSMENU_IFACE: &str = "com.canonical.dbusmenu";

#[derive(Clone)]
pub struct TrayItem {
    pub raw_id: String,
    pub service: String,
    pub path: String,
    pub title: String,
    pub tooltip: String,
    pub icon_name: String,
    pub icon_theme_path: String,
    pub icon_texture: Option<gdk::MemoryTexture>,
    pub menu_path: String,
    pub item_is_menu: bool,
    pub fingerprint: u64,
}

#[derive(Clone)]
pub struct TrayManager {
    conn: Option<gio::DBusConnection>,
    items: Rc<RefCell<Vec<TrayItem>>>,
    on_update: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
    refreshing: Rc<Cell<bool>>,
    refresh_again: Rc<Cell<bool>>,
}

impl TrayManager {
    pub fn new() -> Self {
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
        let mgr = Self {
            conn: conn.clone(),
            items: Rc::new(RefCell::new(Vec::new())),
            on_update: Rc::new(RefCell::new(Vec::new())),
            refreshing: Rc::new(Cell::new(false)),
            refresh_again: Rc::new(Cell::new(false)),
        };

        if let Some(ref c) = conn {
            // Register ourselves as a StatusNotifierHost so SNI apps (MiauMouse, Discord, Qt, GTK)
            // know a tray host is active!
            let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
            let _ = c.call_sync(
                Some(WATCHER_BUS),
                WATCHER_PATH,
                WATCHER_IFACE,
                "RegisterStatusNotifierHost",
                Some(&(host_name,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                300,
                gio::Cancellable::NONE,
            );

            // Event-driven updates whenever a tray app registers or unregisters!
            for sig in ["StatusNotifierItemRegistered", "StatusNotifierItemUnregistered"] {
                let mgr_s = mgr.clone();
                c.signal_subscribe(
                    Some(WATCHER_BUS),
                    Some(WATCHER_IFACE),
                    Some(sig),
                    Some(WATCHER_PATH),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_, _, _, _, _, _| {
                        let m = mgr_s.clone();
                        glib::idle_add_local_once(move || {
                            m.refresh();
                        });
                    },
                );
            }
        }

        mgr.refresh();
        mgr
    }

    pub fn items(&self) -> Vec<TrayItem> {
        self.items.borrow().clone()
    }

    pub fn connect_changed<F: Fn() + 'static>(&self, f: F) {
        self.on_update.borrow_mut().push(Rc::new(f));
    }

    /// Asks every tray app for its state on a worker thread: one that hangs must not freeze the bar.
    pub fn refresh(&self) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        if self.refreshing.replace(true) {
            self.refresh_again.set(true);
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            loop {
                me.refresh_again.set(false);
                let c = conn.clone();
                let parsed = gio::spawn_blocking(move || {
                    let ids = query_registered_items(&c);
                    ids.into_iter().map(|raw| (fetch_tray_item(&c, &raw), raw)).collect::<Vec<_>>()
                })
                .await;
                if let Ok(parsed) = parsed {
                    let before = me.items();
                    let now = parsed.into_iter().filter_map(|(answer, raw)| match answer {
                        Ok(item) => item,
                        // Busy, not gone: taking its icon away would move the rest for an instant
                        Err(Late) => before.iter().find(|i| i.raw_id == raw).cloned(),
                    });
                    me.apply_items(now.collect());
                }
                if !me.refresh_again.get() {
                    break;
                }
            }
            me.refreshing.set(false);
        });
    }

    fn apply_items(&self, parsed: Vec<TrayItem>) {
        // Skip UI rebuild completely when tray items & icons did not change!
        let changed = {
            let cur = self.items.borrow();
            cur.len() != parsed.len()
                || cur
                    .iter()
                    .zip(parsed.iter())
                    .any(|(a, b)| a.fingerprint != b.fingerprint)
        };
        if !changed {
            return;
        }

        *self.items.borrow_mut() = parsed;
        let cbs = self.on_update.borrow().clone();
        for cb in cbs {
            cb();
        }
        crate::state::trim_heap();
    }

    /// Left-click action: Activate(x, y) or show its DBusMenu if ItemIsMenu == true.
    pub fn activate(&self, item: &TrayItem, sx: i32, sy: i32, ctx_menu: &GlassContextMenu) {
        if item.item_is_menu && !item.menu_path.is_empty() {
            self.open_context_menu(item, (sx, sy), true, ctx_menu);
            return;
        }
        let Some(ref conn) = self.conn else {
            return;
        };
        let (me, it, menu) = (self.clone(), item.clone(), ctx_menu.clone());
        conn.call(
            Some(&item.service),
            &item.path,
            SNI_IFACE,
            "Activate",
            Some(&(sx, sy).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
            move |res| {
                // Some apps (like Qt tray-only apps) don't implement Activate -> fall back to menu!
                // A slow answer is not a refusal: the app may still be opening its window
                let refused = res.is_err_and(|e| !e.matches(gio::IOErrorEnum::TimedOut));
                if refused && !it.menu_path.is_empty() {
                    me.open_context_menu(&it, (sx, sy), true, &menu);
                }
            },
        );
    }

    /// Right-click action: reads live `com.canonical.dbusmenu` and renders it inside our
    /// MiauShell Liquid Glass `GlassContextMenu`! It rests on that point, or hangs from it if not `above`.
    /// Returns `false` if the application was asked to show a menu of its own instead.
    pub fn open_context_menu(
        &self,
        item: &TrayItem,
        (sx, sy): (i32, i32),
        above: bool,
        ctx_menu: &GlassContextMenu,
    ) -> bool {
        let Some(ref conn) = self.conn else {
            return false;
        };

        if !item.menu_path.is_empty() {
            // Ask app to refresh dynamic menu items before fetching layout (Qt/MiauMouse)
            let _ = conn.call_sync(
                Some(&item.service),
                &item.menu_path,
                DBUSMENU_IFACE,
                "AboutToShow",
                Some(&(0i32,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                300,
                gio::Cancellable::NONE,
            );

            let mut entries = fetch_dbusmenu_entries(conn, &item.service, &item.menu_path, item);
            if !entries.is_empty() {
                // Prepend sleek header
                entries.insert(
                    0,
                    ContextMenuEntry::Header {
                        icon: if !item.icon_name.is_empty() {
                            item.icon_name.clone()
                        } else {
                            "application-x-executable".into()
                        },
                        title: item.title.clone(),
                        subtitle: if item.tooltip.is_empty() || item.tooltip == item.title {
                            Some("Bandeja del sistema".into())
                        } else {
                            Some(item.tooltip.clone())
                        },
                    },
                );
                entries.insert(1, ContextMenuEntry::Separator);
                ctx_menu.show_at(sx, sy, above, entries);
                return true;
            }
        }

        // Fallback: native SNI ContextMenu(x, y) (async, non-blocking!)
        conn.call(
            Some(&item.service),
            &item.path,
            SNI_IFACE,
            "ContextMenu",
            Some(&(sx, sy).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            400,
            gio::Cancellable::NONE,
            |_| {},
        );
        false
    }
}

pub fn make_tray_icon_widget(item: &TrayItem, size: i32) -> gtk4::Image {
    if let Some(ref tex) = item.icon_texture {
        let img = gtk4::Image::from_paintable(Some(tex));
        img.set_pixel_size(size);
        return img;
    }
    if !item.icon_name.is_empty() {
        if Path::new(&item.icon_name).is_file() {
            return crate::icons::make_themed_icon(&item.icon_name, size);
        }
        if !item.icon_theme_path.is_empty() {
            for ext in ["svg", "png"] {
                let candidate = format!("{}/{}.{}", item.icon_theme_path, item.icon_name, ext);
                if Path::new(&candidate).is_file() {
                    return crate::icons::make_themed_icon(&candidate, size);
                }
            }
        }
        return crate::icons::make_themed_icon(&item.icon_name, size);
    }
    crate::icons::make_themed_icon("application-x-executable", size)
}

fn query_registered_items(conn: &gio::DBusConnection) -> Vec<String> {
    let Ok(reply) = conn.call_sync(
        Some(WATCHER_BUS),
        WATCHER_PATH,
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&(WATCHER_IFACE, "RegisteredStatusNotifierItems").to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        300,
        gio::Cancellable::NONE,
    ) else {
        return Vec::new();
    };

    // Reply is (v) where v is `as`
    if let Some(inner_v) = reply.try_child_get::<glib::Variant>(0).ok().flatten() {
        if let Some(list) = inner_v.get::<Vec<String>>() {
            return list;
        }
    }
    Vec::new()
}

fn split_sni_id(raw: &str) -> Option<(String, String)> {
    if let Some(idx) = raw.find('/') {
        let svc = raw[..idx].to_string();
        let path = raw[idx..].to_string();
        if !svc.is_empty() && !path.is_empty() {
            return Some((svc, path));
        }
    } else if !raw.is_empty() {
        return Some((raw.to_string(), "/StatusNotifierItem".to_string()));
    }
    None
}

/// The application is there, but did not answer in time.
struct Late;

fn fetch_tray_item(conn: &gio::DBusConnection, raw: &str) -> Result<Option<TrayItem>, Late> {
    let Some((service, path)) = split_sni_id(raw) else {
        return Ok(None);
    };
    let reply = conn
        .call_sync(
            Some(&service),
            &path,
            "org.freedesktop.DBus.Properties",
            "GetAll",
            Some(&(SNI_IFACE,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            300,
            gio::Cancellable::NONE,
        );
    match reply {
        Ok(reply) => Ok(parse_tray_item(raw, service, path, &reply)),
        Err(e) if e.matches(gio::IOErrorEnum::TimedOut) || e.matches(gio::DBusError::NoReply) => Err(Late),
        Err(_) => Ok(None),
    }
}

fn parse_tray_item(raw: &str, service: String, path: String, reply: &glib::Variant) -> Option<TrayItem> {
    let dict = reply.child_value(0);
    let props = glib::VariantDict::new(Some(&dict));

    let status = props
        .lookup::<String>("Status")
        .ok()
        .flatten()
        .unwrap_or_else(|| "Active".into());
    if status == "Passive" {
        return None;
    }

    let id = props.lookup::<String>("Id").ok().flatten().unwrap_or_default();
    let mut title = props
        .lookup::<String>("Title")
        .ok()
        .flatten()
        .unwrap_or_default();
    if title.is_empty() {
        title = if !id.is_empty() {
            id.clone()
        } else {
            service.clone()
        };
    }

    let icon_name = props
        .lookup::<String>("IconName")
        .ok()
        .flatten()
        .unwrap_or_default();
    let icon_theme_path = props
        .lookup::<String>("IconThemePath")
        .ok()
        .flatten()
        .unwrap_or_default();
    let item_is_menu = props
        .lookup::<bool>("ItemIsMenu")
        .ok()
        .flatten()
        .unwrap_or(false);
    let menu_path = props
        .lookup_value("Menu", None)
        .and_then(|v| v.str().map(|s| s.to_string()))
        .unwrap_or_default();

    // Parse ToolTip (sa(iiay)ss) -> title + body
    let tooltip = props
        .lookup_value("ToolTip", None)
        .map(|tt| {
            let t1 = tt
                .try_child_get::<String>(2)
                .ok()
                .flatten()
                .unwrap_or_default();
            let t2 = tt
                .try_child_get::<String>(3)
                .ok()
                .flatten()
                .unwrap_or_default();
            match (t1.trim(), t2.trim()) {
                ("", "") => title.clone(),
                (a, "") => a.to_string(),
                ("", b) => b.to_string(),
                (a, b) if a == b => a.to_string(),
                (a, b) => format!("{a} — {b}"),
            }
        })
        .unwrap_or_else(|| title.clone());

    // Decode IconPixmap a(iiay) -> best ARGB32 big-endian texture (essential for MiauMouse & Qt apps!)
    let (icon_texture, pixmap_hash) = props
        .lookup_value("IconPixmap", None)
        .and_then(|v| decode_sni_pixmap(&v))
        .map(|(t, h)| (Some(t), h))
        .unwrap_or((None, 0));

    let mut fp = 0xcbf29ce484222325u64;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            fp ^= b as u64;
            fp = fp.wrapping_mul(0x100000001b3);
        }
        fp ^= 0xff;
    };
    mix(raw.as_bytes());
    mix(title.as_bytes());
    mix(tooltip.as_bytes());
    mix(icon_name.as_bytes());
    mix(icon_theme_path.as_bytes());
    mix(menu_path.as_bytes());
    mix(&[item_is_menu as u8]);
    mix(&pixmap_hash.to_le_bytes());

    Some(TrayItem {
        raw_id: raw.to_string(),
        service,
        path,
        title,
        tooltip,
        icon_name,
        icon_theme_path,
        icon_texture,
        menu_path,
        item_is_menu,
        fingerprint: fp,
    })
}

/// Converts SNI `a(iiay)` (network byte order ARGB32) into a crisp `gdk::MemoryTexture` (RGBA8),
/// choosing the pixmap size closest to 24px, along with a stable content hash.
fn decode_sni_pixmap(val: &glib::Variant) -> Option<(gdk::MemoryTexture, u64)> {
    let n = val.n_children();
    if n == 0 {
        return None;
    }
    let mut best: Option<(i32, i32, Vec<u8>)> = None;
    let mut best_score = i32::MAX;

    for i in 0..n {
        let entry = val.child_value(i);
        if entry.n_children() < 3 {
            continue;
        }
        let w = entry.child_value(0).get::<i32>().unwrap_or(0);
        let h = entry.child_value(1).get::<i32>().unwrap_or(0);
        if w <= 0 || h <= 0 || w > 256 || h > 256 {
            continue;
        }
        let bytes_var = entry.child_value(2);
        let expected = (w as usize) * (h as usize) * 4;
        let Ok(raw_slice) = bytes_var.fixed_array::<u8>() else {
            continue;
        };
        if raw_slice.len() < expected {
            continue;
        }
        let raw_bytes = raw_slice.to_vec();
        // Prefer icons >= 22px closest to 32px
        let score = (w - 32).abs() + if w < 20 { 40 } else { 0 };
        if score < best_score {
            best_score = score;
            best = Some((w, h, raw_bytes));
        }
    }

    let (w, h, argb) = best?;
    let mut hash = 0xcbf29ce484222325u64 ^ ((w as u64) << 32) ^ (h as u64);
    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    for px in 0..((w as usize) * (h as usize)) {
        let i = px * 4;
        let a = argb[i];
        let r = argb[i + 1];
        let g = argb[i + 2];
        let b = argb[i + 3];
        rgba[i] = r;
        rgba[i + 1] = g;
        rgba[i + 2] = b;
        rgba[i + 3] = a;
        if (px & 3) == 0 {
            hash ^= u32::from_le_bytes([r, g, b, a]) as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    let bytes = glib::Bytes::from_owned(rgba);
    Some((
        gdk::MemoryTexture::new(
            w,
            h,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (w as usize) * 4,
        ),
        hash,
    ))
}

fn fetch_dbusmenu_entries(
    conn: &gio::DBusConnection,
    service: &str,
    menu_path: &str,
    _item: &TrayItem,
) -> Vec<ContextMenuEntry> {
    let empty_props: Vec<&str> = Vec::new();
    let Ok(reply) = conn.call_sync(
        Some(service),
        menu_path,
        DBUSMENU_IFACE,
        "GetLayout",
        Some(&(0i32, -1i32, empty_props).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        400,
        gio::Cancellable::NONE,
    ) else {
        return Vec::new();
    };

    // Reply is (u(ia{sv}av)) -> child 1 is root node (i, a{sv}, av)
    if reply.n_children() < 2 {
        return Vec::new();
    }
    let root_node = reply.child_value(1);
    let mut out = Vec::new();
    parse_dbusmenu_children(conn, service, menu_path, &root_node, 0, &mut out);
    out
}

fn parse_dbusmenu_children(
    conn: &gio::DBusConnection,
    service: &str,
    menu_path: &str,
    node: &glib::Variant,
    depth: usize,
    out: &mut Vec<ContextMenuEntry>,
) {
    if node.n_children() < 3 || depth > 2 {
        return;
    }
    let children_av = node.child_value(2);
    for i in 0..children_av.n_children() {
        let child_v = children_av.child_value(i);
        // Each element of `av` is a boxed variant wrapping `(ia{sv}av)`
        let child = child_v.as_variant().unwrap_or(child_v);
        if child.n_children() < 3 {
            continue;
        }
        let id = child.child_value(0).get::<i32>().unwrap_or(0);
        let props_dict = glib::VariantDict::new(Some(&child.child_value(1)));

        let visible = props_dict.lookup::<bool>("visible").ok().flatten().unwrap_or(true);
        if !visible {
            continue;
        }
        let enabled = props_dict.lookup::<bool>("enabled").ok().flatten().unwrap_or(true);
        let kind = props_dict
            .lookup::<String>("type")
            .ok()
            .flatten()
            .unwrap_or_default();
        if kind == "separator" {
            if !matches!(out.last(), None | Some(ContextMenuEntry::Separator)) {
                out.push(ContextMenuEntry::Separator);
            }
            continue;
        }

        let raw_label = props_dict
            .lookup::<String>("label")
            .ok()
            .flatten()
            .unwrap_or_default();
        let clean_label = clean_mnemonic(&raw_label);
        let sub_children = child.child_value(2);
        let has_children = sub_children.n_children() > 0;

        if clean_label.is_empty() && !has_children {
            continue;
        }

        let toggle_state = props_dict
            .lookup::<i32>("toggle-state")
            .ok()
            .flatten()
            .unwrap_or(-1);
        let icon_name = props_dict
            .lookup::<String>("icon-name")
            .ok()
            .flatten()
            .unwrap_or_default();

        let prefix = if depth > 0 { "  ↳ " } else { "" };
        let check = if toggle_state == 1 { "✓ " } else { "" };
        let label = format!("{prefix}{check}{clean_label}");

        if !clean_label.is_empty() {
            let destructive = clean_label.to_lowercase().contains("salir")
                || clean_label.to_lowercase().contains("cerrar")
                || clean_label.to_lowercase().contains("quit")
                || clean_label.to_lowercase().contains("exit");

            let conn_c = conn.clone();
            let svc_c = service.to_string();
            let mpath_c = menu_path.to_string();
            let click_enabled = enabled;
            out.push(ContextMenuEntry::Action {
                icon: if !icon_name.is_empty() {
                    icon_name
                } else if toggle_state == 1 {
                    "emblem-ok-symbolic".into()
                } else if has_children {
                    "go-next-symbolic".into()
                } else {
                    "application-menu-symbolic".into()
                },
                label,
                destructive,
                on_click: Box::new(move || {
                    if !click_enabled {
                        return;
                    }
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as u32)
                        .unwrap_or(0);
                    let empty_data = "".to_variant();
                    conn_c.call(
                        Some(&svc_c),
                        &mpath_c,
                        DBUSMENU_IFACE,
                        "Event",
                        Some(&(id, "clicked", empty_data, ts).to_variant()),
                        None,
                        gio::DBusCallFlags::NONE,
                        400,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }),
            });
        }

        if has_children {
            parse_dbusmenu_children(conn, service, menu_path, &child, depth + 1, out);
        }
    }
}

fn clean_mnemonic(s: &str) -> String {
    // Strip GTK/Qt single-underscore mnemonics while preserving doubled `__` -> `_`
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_' {
            if chars.peek() == Some(&'_') {
                chars.next();
                out.push('_');
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}
