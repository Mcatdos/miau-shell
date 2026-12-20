use crate::icons::make_themed_icon;
use crate::liquid_glass::{render_liquid_panel_alpha, GlassMaterial, Surface};
use crate::state::{image_buf_to_texture, trim_heap, SharedState};
use chrono::Local;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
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
    toast_glass: gtk4::DrawingArea,
    toast_gen: u64,
}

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

        let overlay = gtk4::Overlay::new();
        let toast_glass = gtk4::DrawingArea::new();
        toast_glass.set_hexpand(true);
        toast_glass.set_vexpand(true);
        let tex_cache: Rc<RefCell<Option<((u64, i32, i32), gdk::MemoryTexture)>>> =
            Rc::new(RefCell::new(None));

        {
            let st_d = state.clone();
            let cache_d = tex_cache.clone();
            toast_glass.set_draw_func(move |_area, cr, width, height| {
                if width < 4 || height < 4 {
                    return;
                }
                let ver = st_d.borrow().visual_version;
                let key = (ver, width, height);
                let tex = {
                    let mut cache = cache_d.borrow_mut();
                    if let Some((k, t)) = cache.as_ref() {
                        if *k == key {
                            t.clone()
                        } else {
                            let new_t = render_toast_tex(&st_d, width, height);
                            *cache = Some((key, new_t.clone()));
                            new_t
                        }
                    } else {
                        let new_t = render_toast_tex(&st_d, width, height);
                        *cache = Some((key, new_t.clone()));
                        new_t
                    }
                };
                let snap = gtk4::Snapshot::new();
                snap.append_texture(
                    &tex,
                    &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
                );
                if let Some(node) = snap.to_node() {
                    node.draw(cr);
                }
            });
        }

        let toast_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        toast_box.add_css_class("notif-toast-box");
        toast_box.set_size_request(330, -1);

        // Free toast child widgets & cached glass texture when hidden -> 0 idle RAM!
        {
            let tb_h = toast_box.clone();
            let tc_h = tex_cache.clone();
            toast_win.connect_hide(move |_| {
                while let Some(c) = tb_h.first_child() {
                    tb_h.remove(&c);
                }
                *tc_h.borrow_mut() = None;
                trim_heap();
            });
        }

        overlay.set_child(Some(&toast_glass));
        overlay.add_overlay(&toast_box);
        overlay.set_measure_overlay(&toast_box, true);
        toast_win.set_child(Some(&overlay));

        // Update monitor if user moves primary screen
        {
            let tw_m = toast_win.clone();
            state.borrow_mut().on_monitor_change.push(Rc::new(move |mon| {
                if gtk4_layer_shell::is_supported() {
                    tw_m.set_monitor(Some(mon));
                }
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
                                c_call.remove(id);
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
        let (id, show_toast, item) = {
            let mut inn = self.inner.borrow_mut();
            let id = if replaces_id > 0 {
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
                app_icon,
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
            (id, !inn.dnd, item)
        };

        if show_toast {
            let ms = if expire_timeout > 500 && expire_timeout <= 20_000 {
                expire_timeout as u64
            } else {
                5000
            };
            self.show_toast(&item, ms);
        }
        self.emit_change();
        id
    }

    fn show_toast(&self, item: &NotificationItem, timeout_ms: u64) {
        let (win, tbox, glass, my_gen) = {
            let mut inn = self.inner.borrow_mut();
            inn.toast_gen = inn.toast_gen.wrapping_add(1);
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
            close_btn.connect_clicked(move |_| w_c.set_visible(false));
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

        glass.queue_draw();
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
        {
            let mut inn = self.inner.borrow_mut();
            inn.items.retain(|it| it.id != id);
        }
        self.emit_change();
    }

    pub fn clear_all(&self) {
        {
            let mut inn = self.inner.borrow_mut();
            inn.items.clear();
            inn.toast_win.set_visible(false);
        }
        self.emit_change();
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

fn strip_basic_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}

fn render_toast_tex(state: &SharedState, width: i32, height: i32) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let sw = st.screen_w as f32;
    let tx = (sw - width as f32 - 16.0).max(0.0);
    let ty = 16.0f32;
    let lg_type = st.config.type_for(Surface::Menus).cloned();
    let mut veil = st.config.veil_rgba(GlassMaterial::Regular);
    veil[3] = veil[3].max(0.68);
    let backdrop = st.backdrop.clone();
    let rendered = render_liquid_panel_alpha(
        &backdrop,
        tx,
        ty,
        width as u32,
        height as u32,
        18.0,
        lg_type.as_ref(),
        veil,
        1.0,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}
