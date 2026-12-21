use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::icons::make_themed_icon;
use crate::state::{trim_heap, SharedState};
use chrono::Local;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const NOTIF_XML: &str = r#"
<node>
  <interface name='org.freedesktop.Notifications'>
    <method name='GetCapabilities'>
      <arg type='as' name='capabilities' direction='out'/>
    </method>
    <method name='Notify'>
      <arg type='s' name='app_name' direction='in'/>
      <arg type='u' name='replaces_id' direction='in'/>
      <arg type='s' name='app_icon' direction='in'/>
      <arg type='s' name='summary' direction='in'/>
      <arg type='s' name='body' direction='in'/>
      <arg type='as' name='actions' direction='in'/>
      <arg type='a{sv}' name='hints' direction='in'/>
      <arg type='i' name='expire_timeout' direction='in'/>
      <arg type='u' name='id' direction='out'/>
    </method>
    <method name='CloseNotification'>
      <arg type='u' name='id' direction='in'/>
    </method>
    <method name='GetServerInformation'>
      <arg type='s' name='name' direction='out'/>
      <arg type='s' name='vendor' direction='out'/>
      <arg type='s' name='version' direction='out'/>
      <arg type='s' name='spec_version' direction='out'/>
    </method>
    <signal name='NotificationClosed'>
      <arg type='u' name='id'/>
      <arg type='u' name='reason'/>
    </signal>
    <signal name='ActionInvoked'>
      <arg type='u' name='id'/>
      <arg type='s' name='action_key'/>
    </signal>
  </interface>
</node>
"#;

#[derive(Clone, Debug)]
pub struct NotificationItem {
    pub id: u32,
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub time_str: String,
    pub unread: bool,
}

struct NotifInner {
    items: Vec<NotificationItem>,
    next_id: u32,
    dnd: bool,
    on_change: Vec<Rc<dyn Fn()>>,
    _owner_id: Option<gio::OwnerId>,
    _reg_id: Option<gio::RegistrationId>,
    toast_win: gtk4::Window,
    toast_box: gtk4::Box,
    toast_glass: GlassPanel,
    toast_gen: u64,
    /// Id shown in the toast right now.
    toast_id: u32,
    conn: Option<gio::DBusConnection>,
    /// Notifications whose `NotificationClosed` was not sent yet -> push counter.
    open: HashMap<u32, u64>,
    push_seq: u64,
}

/// `NotificationClosed` reasons from the freedesktop specification.
const CLOSED_EXPIRED: u32 = 1;
const CLOSED_DISMISSED: u32 = 2;
const CLOSED_BY_CALL: u32 = 3;

#[derive(Clone)]
pub struct NotificationCenter {
    inner: Rc<RefCell<NotifInner>>,
    state: SharedState,
}

impl NotificationCenter {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        // Floating Liquid Glass notification toast in top-right corner
        let toast_win = gtk4::Window::builder()
            .application(app)
            .title("MiauShell Notification")
            .decorated(false)
            .resizable(false)
            .build();
        toast_win.set_hide_on_close(true);
        toast_win.add_css_class("transparent-window");

        if gtk4_layer_shell::is_supported() {
            toast_win.init_layer_shell();
            if let Some(m) = monitor {
                toast_win.set_monitor(Some(m));
            }
            toast_win.set_namespace(Some("miau-notification"));
            toast_win.set_layer(Layer::Overlay);
            toast_win.set_anchor(Edge::Top, true);
            toast_win.set_anchor(Edge::Right, true);
            toast_win.set_margin(Edge::Top, 16);
            toast_win.set_margin(Edge::Right, 16);
            toast_win.set_keyboard_mode(KeyboardMode::None);
        }

        let toast_glass = {
            let st_fb = state.clone();
            GlassPanel::new(
                state.clone(),
                GlassPanelOptions::popup(18.0),
                Some(Rc::new(move |w, _h| {
                    let sw = st_fb.borrow().screen_w as f32;
                    ((sw - w as f32 - 16.0).max(0.0), 16.0)
                })),
            )
        };

        let toast_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        toast_box.add_css_class("notif-toast-box");
        toast_box.set_size_request(330, -1);

        // Sync Notification toast full-window glass slot with KWin GPU shader
        toast_win.connect_show(|_| {
            crate::kwin_glass_bridge::set_panel_rect(
                crate::kwin_glass_bridge::SLOT_NOTIFICATION,
                crate::kwin_glass_bridge::WIN_NOTIFICATION,
                2,
                0.0,
                0.0,
                0.0,
                0.0,
                18.0,
                1.0,
                1.0,
                0.0,
                1.0,
            );
        });

        // Free toast child widgets & cached glass texture when hidden -> 0 idle RAM!
        {
            let tb_h = toast_box.clone();
            let tg_h = toast_glass.clone();
            toast_win.connect_hide(move |_| {
                crate::kwin_glass_bridge::clear_slot(crate::kwin_glass_bridge::SLOT_NOTIFICATION);
                while let Some(c) = tb_h.first_child() {
                    tb_h.remove(&c);
                }
                tg_h.clear_cache();
                trim_heap();
            });
        }

        toast_glass.set_content(&toast_box);
        toast_win.set_child(Some(&toast_glass.overlay));

        // Update monitor & glass style on config changes
        {
            let tw_m = toast_win.clone();
            let tg_c = toast_glass.clone();
            let tw_c = toast_win.clone();
            let st_c = state.clone();
            let mut st = state.borrow_mut();
            st.on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    tw_m.set_monitor(Some(mon));
                }
            }));
            st.on_change.push(Rc::new(move || {
                let dark = st_c.borrow().config.dark;
                if dark {
                    tw_c.remove_css_class("light-glass-text");
                } else {
                    tw_c.add_css_class("light-glass-text");
                }
                tg_c.sync_style();
            }));
        }

        let center = Self {
            inner: Rc::new(RefCell::new(NotifInner {
                items: Vec::new(),
                next_id: 1,
                dnd: false,
                on_change: Vec::new(),
                _owner_id: None,
                _reg_id: None,
                toast_win,
                toast_box,
                toast_glass,
                toast_gen: 0,
                toast_id: 0,
                conn: None,
                open: HashMap::new(),
                push_seq: 0,
            })),
            state,
        };

        center.register_dbus_service();
        center
    }

    fn register_dbus_service(&self) {
        let Ok(node_info) = gio::DBusNodeInfo::for_xml(NOTIF_XML) else {
            return;
        };
        let Some(iface_info) = node_info.lookup_interface("org.freedesktop.Notifications") else {
            return;
        };

        let center_bus = self.clone();
        let owner_id = gio::bus_own_name(
            gio::BusType::Session,
            "org.freedesktop.Notifications",
            gio::BusNameOwnerFlags::ALLOW_REPLACEMENT,
            move |conn, _name| {
                center_bus.inner.borrow_mut().conn = Some(conn.clone());
                let c_call = center_bus.clone();
                let reg_res = conn
                    .register_object("/org/freedesktop/Notifications", &iface_info)
                    .method_call(move |_conn, _sender, _path, _iface, method, params, inv| {
                        match method {
                            "GetCapabilities" => {
                                let caps: Vec<&str> = vec![
                                    "body",
                                    "body-markup",
                                    "icon-static",
                                    "persistence",
                                ];
                                inv.return_value(Some(&(caps,).to_variant()));
                            }
                            "GetServerInformation" => {
                                inv.return_value(Some(
                                    &("MiauShell", "MiauShell", env!("CARGO_PKG_VERSION"), "1.2")
                                        .to_variant(),
                                ));
                            }
                            "Notify" => {
                                let app_name = params
                                    .child_value(0)
                                    .str()
                                    .unwrap_or("Sistema")
                                    .to_string();
                                let replaces_id =
                                    params.child_value(1).get::<u32>().unwrap_or(0);
                                let app_icon =
                                    params.child_value(2).str().unwrap_or("").to_string();
                                let summary =
                                    params.child_value(3).str().unwrap_or("").to_string();
                                let body =
                                    params.child_value(4).str().unwrap_or("").to_string();
                                let expire_timeout =
                                    params.child_value(7).get::<i32>().unwrap_or(-1);

                                let id = c_call.push_notification(
                                    app_name,
                                    replaces_id,
                                    app_icon,
                                    summary,
                                    body,
                                    expire_timeout,
                                );
                                inv.return_value(Some(&(id,).to_variant()));
                            }
                            "CloseNotification" => {
                                let id = params.child_value(0).get::<u32>().unwrap_or(0);
                                c_call.close(id, CLOSED_BY_CALL);
                                inv.return_value(None);
                            }
                            _ => {
                                inv.return_value(None);
                            }
                        }
                    })
                    .build();

                if let Ok(reg_id) = reg_res {
                    center_bus.inner.borrow_mut()._reg_id = Some(reg_id);
                }
            },
            |_conn, _name| {},
            |_conn, _name| {},
        );

        self.inner.borrow_mut()._owner_id = Some(owner_id);
    }

    pub fn push_notification(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        expire_timeout: i32,
    ) -> u32 {
        let (id, show_toast, item, seq) = {
            let mut inn = self.inner.borrow_mut();
            let id = if replaces_id > 0 {
                // Never hand out later an id that a client is already using
                if replaces_id >= inn.next_id {
                    inn.next_id = replaces_id.wrapping_add(1).max(1);
                }
                replaces_id
            } else {
                let id = inn.next_id;
                inn.next_id = inn.next_id.wrapping_add(1).max(1);
                id
            };
            let clean_body = strip_basic_markup(&body);
            let item = NotificationItem {
                id,
                app_name: if app_name.trim().is_empty() {
                    "Sistema".into()
                } else {
                    app_name
                },
                app_icon: crate::wallpaper::path_from_uri(&app_icon)
                    .to_string_lossy()
                    .into_owned(),
                summary: if summary.trim().is_empty() {
                    "Notificación".into()
                } else {
                    summary
                },
                body: clean_body,
                time_str: Local::now().format("%H:%M").to_string(),
                unread: true,
            };
            inn.items.retain(|it| it.id != id);
            inn.items.insert(0, item.clone());
            if inn.items.len() > 40 {
                inn.items.truncate(40);
            }
            inn.push_seq += 1;
            let seq = inn.push_seq;
            inn.open.insert(id, seq);
            (id, !inn.dnd, item, seq)
        };

        let ms = if expire_timeout > 500 && expire_timeout <= 20_000 {
            expire_timeout as u64
        } else {
            5000
        };
        if show_toast {
            self.show_toast(&item, ms);
        }
        // The item stays in the panel, but for its sender it is over (`notify-send --wait`)
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            let current = me.inner.borrow().open.get(&id) == Some(&seq);
            if current {
                me.emit_closed(id, CLOSED_EXPIRED);
            }
        });
        self.emit_change();
        id
    }

    fn show_toast(&self, item: &NotificationItem, timeout_ms: u64) {
        let (win, tbox, glass, my_gen) = {
            let mut inn = self.inner.borrow_mut();
            inn.toast_gen = inn.toast_gen.wrapping_add(1);
            inn.toast_id = item.id;
            (
                inn.toast_win.clone(),
                inn.toast_box.clone(),
                inn.toast_glass.clone(),
                inn.toast_gen,
            )
        };

        let dark = self.state.borrow().config.dark;
        if dark {
            win.remove_css_class("light-glass-text");
        } else {
            win.add_css_class("light-glass-text");
        }

        while let Some(c) = tbox.first_child() {
            tbox.remove(&c);
        }

        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let icon_name = if item.app_icon.is_empty() {
            "preferences-desktop-notification"
        } else {
            &item.app_icon
        };
        let img = make_themed_icon(icon_name, 24);
        header.append(&img);

        let app_lbl = gtk4::Label::new(Some(&item.app_name));
        app_lbl.add_css_class("qp-muted");
        app_lbl.set_halign(gtk4::Align::Start);
        app_lbl.set_hexpand(true);
        app_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        header.append(&app_lbl);

        let close_btn = gtk4::Button::with_label("✕");
        close_btn.add_css_class("qp-icon-btn");
        {
            let w_c = win.clone();
            let me = self.clone();
            let id = item.id;
            close_btn.connect_clicked(move |_| {
                w_c.set_visible(false);
                me.emit_closed(id, CLOSED_DISMISSED);
            });
        }
        header.append(&close_btn);
        tbox.append(&header);

        let sum_lbl = gtk4::Label::new(Some(&item.summary));
        sum_lbl.add_css_class("qp-title-sm");
        sum_lbl.set_halign(gtk4::Align::Start);
        sum_lbl.set_wrap(true);
        sum_lbl.set_max_width_chars(38);
        tbox.append(&sum_lbl);

        if !item.body.is_empty() {
            let body_lbl = gtk4::Label::new(Some(&item.body));
            body_lbl.add_css_class("qp-body");
            body_lbl.set_halign(gtk4::Align::Start);
            body_lbl.set_wrap(true);
            body_lbl.set_lines(3);
            body_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            body_lbl.set_max_width_chars(40);
            tbox.append(&body_lbl);
        }

        glass.sync_style();
        win.present();

        let inner_t = self.inner.clone();
        let w_t = win.clone();
        glib::timeout_add_local_once(Duration::from_millis(timeout_ms), move || {
            if inner_t.borrow().toast_gen == my_gen {
                w_t.set_visible(false);
            }
        });
    }

    pub fn items(&self) -> Vec<NotificationItem> {
        self.inner.borrow().items.clone()
    }

    pub fn unread_count(&self) -> usize {
        self.inner.borrow().items.iter().filter(|i| i.unread).count()
    }

    pub fn is_dnd(&self) -> bool {
        self.inner.borrow().dnd
    }

    pub fn set_dnd(&self, dnd: bool) {
        {
            let mut inn = self.inner.borrow_mut();
            inn.dnd = dnd;
            if dnd {
                inn.toast_win.set_visible(false);
            }
        }
        self.emit_change();
    }

    pub fn mark_all_read(&self) {
        let mut changed = false;
        {
            let mut inn = self.inner.borrow_mut();
            for it in &mut inn.items {
                if it.unread {
                    it.unread = false;
                    changed = true;
                }
            }
        }
        if changed {
            self.emit_change();
        }
    }

    pub fn remove(&self, id: u32) {
        self.close(id, CLOSED_DISMISSED);
    }

    fn close(&self, id: u32, reason: u32) {
        let toast = {
            let mut inn = self.inner.borrow_mut();
            inn.items.retain(|it| it.id != id);
            (inn.toast_id == id).then(|| inn.toast_win.clone())
        };
        if let Some(win) = toast {
            win.set_visible(false);
        }
        self.emit_closed(id, reason);
        self.emit_change();
    }

    pub fn clear_all(&self) {
        let (win, open) = {
            let mut inn = self.inner.borrow_mut();
            inn.items.clear();
            let open: Vec<u32> = inn.open.keys().copied().collect();
            (inn.toast_win.clone(), open)
        };
        win.set_visible(false);
        for id in open {
            self.emit_closed(id, CLOSED_DISMISSED);
        }
        self.emit_change();
    }

    /// Sends `NotificationClosed` at most once per notification.
    fn emit_closed(&self, id: u32, reason: u32) {
        let conn = {
            let mut inn = self.inner.borrow_mut();
            if inn.open.remove(&id).is_none() {
                return;
            }
            inn.conn.clone()
        };
        if let Some(conn) = conn {
            let _ = conn.emit_signal(
                None,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                "NotificationClosed",
                Some(&(id, reason).to_variant()),
            );
        }
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.inner.borrow_mut().on_change.push(Rc::new(cb));
    }

    fn emit_change(&self) {
        let cbs = self.inner.borrow().on_change.clone();
        for cb in cbs {
            cb();
        }
    }
}

/// Removes markup tags and decodes entities. A `<` that does not open a tag ("2 < 3") is text.
fn strip_basic_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let opens_tag = after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match after.find('>') {
            Some(end) if opens_tag => rest = &after[end + 1..],
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    // `&amp;` goes last so that "&amp;lt;" becomes the literal text "&lt;"
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::strip_basic_markup as strip;

    #[test]
    fn markup() {
        assert_eq!(strip("<b>Hola</b> <a href=\"x\">link</a>"), "Hola link");
        assert_eq!(strip("2 < 3 y 5 > 4"), "2 < 3 y 5 > 4");
        assert_eq!(strip("te quiero <3"), "te quiero <3");
        assert_eq!(strip("corte <sin cerrar"), "corte <sin cerrar");
        assert_eq!(strip("a &amp;lt; b &amp; c &#39;d&apos;"), "a &lt; b & c 'd'");
    }
}
