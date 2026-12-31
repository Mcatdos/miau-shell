use crate::glass_panel::{GlassPanel, GlassPanelOptions};
use crate::icons::make_themed_icon;
use crate::kwin_glass_bridge as kwin;
use crate::state::{trim_heap, SharedState};
use chrono::Local;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use crate::ui;
use std::cell::{Cell, RefCell};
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
    <signal name='ActivationToken'>
      <arg type='u' name='id'/>
      <arg type='s' name='activation_token'/>
    </signal>
    <signal name='NotificationReplied'>
      <arg type='u' name='id'/>
      <arg type='s' name='text'/>
    </signal>
  </interface>
</node>
"#;

/// Toasts on screen at the same time; older ones stay in the panel only.
const MAX_TOASTS: usize = 3;
/// Notifications that keep the picture of what they tell about; it is 200 KB each.
const MAX_PREVIEWS: usize = 6;
/// Side of the picture of a notification (contact photo, album cover...).
const PICTURE: i32 = 40;

/// How far a task has got. What shows it is brought up to date in place: a new notification for every
/// step would take the buttons away from under the pointer.
#[derive(Clone, Default)]
pub struct Progress(Rc<ProgressInner>);

#[derive(Default)]
struct ProgressInner {
    percent: Cell<u32>,
    detail: RefCell<String>,
    shown_in: RefCell<Vec<(glib::WeakRef<gtk4::ProgressBar>, glib::WeakRef<gtk4::Label>)>>,
}

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}%", self.0.percent.get())
    }
}

impl Progress {
    pub fn set(&self, percent: u32, detail: &str) {
        if self.0.percent.replace(percent) == percent && *self.0.detail.borrow() == detail {
            return;
        }
        *self.0.detail.borrow_mut() = detail.into();
        self.0.shown_in.borrow_mut().retain(|(bar, label)| {
            let (Some(bar), Some(label)) = (bar.upgrade(), label.upgrade()) else {
                return false;
            };
            bar.set_fraction(percent as f64 / 100.0);
            label.set_text(detail);
            true
        });
    }

    fn view(&self) -> gtk4::Box {
        let label = ui::label(&self.0.detail.borrow(), "p-detail");
        let bar = gtk4::ProgressBar::new();
        bar.add_css_class("level-bar");
        bar.set_fraction(self.0.percent.get() as f64 / 100.0);
        self.0.shown_in.borrow_mut().push((bar.downgrade(), label.downgrade()));
        let v = ui::vbox(5);
        v.append(&bar);
        v.append(&label);
        v
    }
}

/// When and who does not come up on the screen. It is kept in the panel anyway.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Quiet {
    /// Names of applications.
    pub apps: Vec<String>,
    /// Every day from the first minute to the second one, counted from midnight.
    pub hours: Option<(u32, u32)>,
}

impl Quiet {
    fn covers(&self, app: &str, minute: u32) -> bool {
        let at_this_hour = self.hours.is_some_and(|(from, to)| if from <= to { (from..to).contains(&minute) } else { minute >= from || minute < to });
        at_this_hour || self.apps.iter().any(|a| a == app)
    }
}

/// What an application (or the shell itself) wants to tell.
#[derive(Clone, Debug, Default)]
pub struct Notice {
    pub app_name: String,
    pub icon: String,
    pub picture: Option<gdk::Texture>,
    /// Something to look at, as wide as the notification.
    pub preview: Option<gdk::Texture>,
    pub summary: String,
    pub body: String,
    /// Identifier and text of each button. "default" is the click on the notification itself.
    pub actions: Vec<(String, String)>,
    /// The user may write an answer; this is the text of the empty field.
    pub reply: Option<String>,
    /// From 0 to 100.
    pub progress: Option<u32>,
    /// A task in progress.
    pub live: Option<Progress>,
    /// Stays on screen until it is closed, also with "do not disturb".
    pub critical: bool,
    /// Not worth keeping in the panel.
    pub transient: bool,
    /// Its buttons can be used more than once.
    pub resident: bool,
}

impl Notice {
    fn has_actions(&self) -> bool {
        !self.actions.is_empty() || self.reply.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct NotificationItem {
    pub id: u32,
    pub notice: Notice,
    pub time_str: String,
    pub unread: bool,
}

struct Toast {
    id: u32,
    /// Push it belongs to, because an id can be used again.
    seq: u64,
    row: gtk4::Box,
}

/// Gets the identifier of the button that was pressed.
type OnAction = Rc<dyn Fn(&str)>;

struct NotifInner {
    items: Vec<NotificationItem>,
    next_id: u32,
    dnd: bool,
    on_change: Vec<Rc<dyn Fn()>>,
    on_progress: Vec<Rc<dyn Fn()>>,
    _owner_id: Option<gio::OwnerId>,
    _reg_id: Option<gio::RegistrationId>,
    toast_win: gtk4::Window,
    toast_box: gtk4::Box,
    toast_glass: GlassPanel,
    /// The newest one goes first.
    toasts: Vec<Toast>,
    conn: Option<gio::DBusConnection>,
    /// Notifications whose `NotificationClosed` was not sent yet -> push counter.
    open: HashMap<u32, u64>,
    push_seq: u64,
    /// The ones of the shell itself.
    ours: HashMap<u32, OnAction>,
}

/// `NotificationClosed` reasons from the freedesktop specification.
const CLOSED_EXPIRED: u32 = 1;
const CLOSED_DISMISSED: u32 = 2;
const CLOSED_BY_CALL: u32 = 3;

#[derive(Clone)]
pub struct NotificationCenter {
    inner: Rc<RefCell<NotifInner>>,
    state: SharedState,
    /// The pointer is over the toasts, or the user is writing in one: they do not go away.
    busy: Rc<Cell<bool>>,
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
        toast_win.connect_show(|_| kwin::hold_whole_window(kwin::SLOT_NOTIFICATION, kwin::WIN_NOTIFICATION));

        // Free toast child widgets & cached glass texture when hidden -> 0 idle RAM!
        {
            let tb_h = toast_box.clone();
            let tg_h = toast_glass.clone();
            toast_win.connect_hide(move |_| {
                kwin::release_whole_window(kwin::SLOT_NOTIFICATION);
                ui::clear(&tb_h);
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
                on_progress: Vec::new(),
                _owner_id: None,
                _reg_id: None,
                toast_win: toast_win.clone(),
                toast_box,
                toast_glass,
                toasts: Vec::new(),
                conn: None,
                open: HashMap::new(),
                push_seq: 0,
                ours: HashMap::new(),
            })),
            state,
            busy: Rc::default(),
        };
        let pointer = gtk4::EventControllerMotion::new();
        {
            let busy = center.busy.clone();
            pointer.connect_enter(move |_, _, _| busy.set(true));
            let busy = center.busy.clone();
            let win = toast_win.clone();
            pointer.connect_leave(move |_| busy.set(win.keyboard_mode() != KeyboardMode::None));
        }
        toast_win.add_controller(pointer);
        {
            let me = center.clone();
            toast_win.connect_hide(move |_| {
                me.busy.set(false);
                me.typing(false);
                me.inner.borrow_mut().toasts.clear();
            });
        }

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
                                    "actions",
                                    "body",
                                    "body-markup",
                                    "icon-static",
                                    "inline-reply",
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
                                let replaces_id = params.child_value(1).get::<u32>().unwrap_or(0);
                                let timeout = params.child_value(7).get::<i32>().unwrap_or(-1);
                                let id = c_call.push(notice_from(&params), replaces_id, timeout);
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

    /// Shows something of the shell itself. `on_action` gets the button that was pressed.
    pub fn tell(&self, notice: Notice, on_action: impl Fn(&str) + 'static) -> u32 {
        self.tell_as(0, notice, on_action)
    }

    /// The same, in the place of notification `id` if it is not 0.
    pub fn tell_as(&self, id: u32, notice: Notice, on_action: impl Fn(&str) + 'static) -> u32 {
        let id = self.push(notice, id, -1);
        self.inner.borrow_mut().ours.insert(id, Rc::new(on_action));
        id
    }

    fn push(&self, notice: Notice, replaces_id: u32, expire_timeout: i32) -> u32 {
        let (item, seq, dnd) = {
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
            let time_str = Local::now().format("%H:%M").to_string();
            let item = NotificationItem { id, notice, time_str, unread: true };
            inn.items.retain(|it| it.id != id);
            if !item.notice.transient {
                inn.items.insert(0, item.clone());
                inn.items.truncate(40);
                for old in inn.items.iter_mut().filter(|i| i.notice.preview.is_some()).skip(MAX_PREVIEWS) {
                    old.notice.preview = None;
                }
            }
            inn.push_seq += 1;
            let seq = inn.push_seq;
            inn.open.insert(id, seq);
            (item, seq, inn.dnd)
        };

        let id = item.id;
        let notice = &item.notice;
        let stays = notice.critical || expire_timeout == 0 && notice.has_actions();
        let ms = match expire_timeout {
            501.. => (expire_timeout as u64).min(20_000),
            _ if notice.has_actions() => 8000,
            _ => 5000,
        };
        let now = Local::now();
        let quiet = self.state.borrow().config.quiet.covers(&notice.app_name, chrono::Timelike::hour(&now) * 60 + chrono::Timelike::minute(&now));
        if !(dnd || quiet) || notice.critical {
            self.show_toast(&item, seq);
        }
        if !stays {
            // With buttons, its sender must keep listening while it is in the panel. Without them it is
            // over already (`notify-send --wait`)
            let ends = !notice.has_actions() || notice.transient;
            self.expire_in(id, seq, ms, ends);
        }
        self.emit_change();
        id
    }

    fn expire_in(&self, id: u32, seq: u64, ms: u64, ends: bool) {
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            let on_screen = me.inner.borrow().toasts.iter().any(|t| t.seq == seq);
            if on_screen && me.busy.get() {
                me.expire_in(id, seq, 1000, ends);
                return;
            }
            if on_screen {
                me.drop_toast(id);
            }
            let current = me.inner.borrow().open.get(&id) == Some(&seq);
            if current && ends {
                me.inner.borrow_mut().ours.remove(&id);
                me.emit_closed(id, CLOSED_EXPIRED);
            }
        });
    }

    fn show_toast(&self, item: &NotificationItem, seq: u64) {
        let (win, tbox, glass) = {
            let inn = self.inner.borrow();
            (inn.toast_win.clone(), inn.toast_box.clone(), inn.toast_glass.clone())
        };
        if self.state.borrow().config.dark {
            win.remove_css_class("light-glass-text");
        } else {
            win.add_css_class("light-glass-text");
        }

        let row = ui::vbox(8);
        row.add_css_class("notif-toast");
        let top = ui::hbox(12);
        top.append(&picture_of(&item.notice, 32));
        let text = ui::vbox(2);
        text.set_hexpand(true);
        text.append(&ui::label(&item.notice.app_name, "p-detail"));
        // As wide as the toast, not the other way around
        let summary = ui::paragraph(&item.notice.summary, "p-name");
        summary.set_max_width_chars(1);
        text.append(&summary);
        if !item.notice.body.is_empty() {
            let body = ui::paragraph(&item.notice.body, "p-text");
            body.set_max_width_chars(1);
            body.set_lines(3);
            body.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            text.append(&body);
        }
        top.append(&text);
        let close = ui::icon_button("window-close-symbolic", "Cerrar");
        close.set_valign(gtk4::Align::Start);
        {
            let (me, id) = (self.clone(), item.id);
            close.connect_clicked(move |_| {
                me.drop_toast(id);
                // It stays in the panel, with its buttons working
                let over = !me.items().iter().any(|i| i.id == id && i.notice.has_actions());
                if over {
                    me.emit_closed(id, CLOSED_DISMISSED);
                }
            });
        }
        top.append(&close);
        row.append(&top);
        self.add_actions(&row, item);

        // The same notification again takes the place of the old one
        let old = {
            let mut inn = self.inner.borrow_mut();
            let place = inn.toasts.iter().position(|t| t.id == item.id);
            let old = place.map(|i| inn.toasts.remove(i).row);
            inn.toasts.insert(0, Toast { id: item.id, seq, row: row.clone() });
            let mut old: Vec<gtk4::Box> = old.into_iter().collect();
            while inn.toasts.len() > MAX_TOASTS {
                old.extend(inn.toasts.pop().map(|t| t.row));
            }
            old
        };
        for r in old {
            ui::clear(&r);
            tbox.remove(&r);
        }
        tbox.prepend(&row);
        glass.sync_style();
        win.present();
    }

    fn drop_toast(&self, id: u32) {
        let (row, empty, win, tbox) = {
            let mut inn = self.inner.borrow_mut();
            let Some(i) = inn.toasts.iter().position(|t| t.id == id) else {
                return;
            };
            let row = inn.toasts.remove(i).row;
            (row, inn.toasts.is_empty(), inn.toast_win.clone(), inn.toast_box.clone())
        };
        if empty {
            win.set_visible(false);
        } else {
            ui::clear(&row);
            tbox.remove(&row);
        }
    }

    /// Lets the toasts take the keyboard while an answer is being written.
    fn typing(&self, on: bool) {
        let win = self.inner.borrow().toast_win.clone();
        if win.is_layer_window() {
            win.set_keyboard_mode(if on { KeyboardMode::Exclusive } else { KeyboardMode::None });
        }
        if on {
            self.busy.set(true);
        }
    }

    /// Adds to `block`, which shows the notification, its progress, buttons and answer field, and makes
    /// a click on it do what the application wants.
    pub fn add_actions(&self, block: &gtk4::Box, item: &NotificationItem) {
        let notice = &item.notice;
        if let Some(p) = notice.progress {
            let bar = gtk4::ProgressBar::new();
            bar.add_css_class("level-bar");
            bar.set_fraction(p.min(100) as f64 / 100.0);
            block.append(&bar);
        }
        if let Some(p) = &notice.preview {
            let view = gtk4::Picture::for_paintable(p);
            view.add_css_class("notif-preview");
            view.set_content_fit(gtk4::ContentFit::Contain);
            view.set_can_shrink(true);
            view.set_size_request(-1, p.height().clamp(40, 170));
            block.append(&view);
        }
        if let Some(live) = &notice.live {
            block.append(&live.view());
        }
        let id = item.id;
        if notice.actions.iter().any(|(key, _)| key == "default") {
            let click = gtk4::GestureClick::new();
            let me = self.clone();
            click.connect_released(move |g, _, _, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                me.invoke(id, "default");
            });
            block.add_controller(click);
            block.set_cursor_from_name(Some("pointer"));
        }
        let buttons = gtk4::FlowBox::new();
        buttons.set_selection_mode(gtk4::SelectionMode::None);
        // Four fit in one line, and look better than three and one
        let four = notice.actions.iter().filter(|(k, _)| k != "default").count() == 4;
        buttons.set_max_children_per_line(if four { 4 } else { 3 });
        if four {
            buttons.add_css_class("notif-four");
        }
        buttons.set_column_spacing(6);
        buttons.set_row_spacing(6);
        buttons.set_homogeneous(true);
        let add = |b: &gtk4::Button| {
            buttons.insert(b, -1);
            if let Some(cell) = b.parent() {
                cell.set_focusable(false);
            }
        };
        if let Some(hint) = &notice.reply {
            let label = notice.actions.iter().find(|(key, _)| key == "inline-reply").map(|(_, l)| l.as_str());
            let b = ui::text_button(label.filter(|l| !l.is_empty()).unwrap_or("Responder"));
            let entry = gtk4::Entry::new();
            entry.add_css_class("p-entry");
            entry.set_placeholder_text(Some(if hint.is_empty() { "Escribe tu respuesta" } else { hint }));
            entry.set_secondary_icon_name(Some("document-send-symbolic"));
            entry.set_visible(false);
            let send = {
                let me = self.clone();
                move |e: &gtk4::Entry| {
                    let text = e.text().to_string();
                    if !text.trim().is_empty() {
                        me.typing(false);
                        me.reply(id, &text);
                    }
                }
            };
            entry.connect_icon_press({
                let send = send.clone();
                move |e, _| send(e)
            });
            entry.connect_activate(send);
            let (me, field) = (self.clone(), entry.clone());
            b.connect_clicked(move |b| {
                let on_toast = b.root().and_downcast::<gtk4::Window>() == Some(me.inner.borrow().toast_win.clone());
                if on_toast {
                    me.typing(true);
                }
                field.set_visible(true);
                field.grab_focus();
            });
            add(&b);
            block.append(&buttons);
            block.append(&entry);
        } else {
            block.append(&buttons);
        }
        for (key, label) in notice.actions.iter().filter(|(k, l)| k != "default" && k != "inline-reply" && !l.is_empty()) {
            let b = ui::text_button(label);
            let (me, key) = (self.clone(), key.clone());
            b.connect_clicked(move |_| me.invoke(id, &key));
            add(&b);
        }
        buttons.set_visible(buttons.first_child().is_some());
    }

    /// The user pressed one of the buttons.
    fn invoke(&self, id: u32, action: &str) {
        let ours = self.inner.borrow().ours.get(&id).cloned();
        match ours {
            Some(run) => run(action),
            None => {
                // Lets the application come to the front
                if let Some(token) = crate::state::activation_token() {
                    self.signal("ActivationToken", &(id, token).to_variant());
                }
                self.signal("ActionInvoked", &(id, action).to_variant());
            }
        }
        self.answered(id);
    }

    fn reply(&self, id: u32, text: &str) {
        self.signal("NotificationReplied", &(id, text).to_variant());
        self.answered(id);
    }

    fn answered(&self, id: u32) {
        let stays = self.inner.borrow().items.iter().any(|i| i.id == id && i.notice.resident);
        if !stays {
            // Later: the button that was pressed is inside of what goes away
            let me = self.clone();
            glib::idle_add_local_once(move || me.close(id, CLOSED_DISMISSED));
        }
    }

    fn signal(&self, name: &str, args: &glib::Variant) {
        let conn = self.inner.borrow().conn.clone();
        if let Some(conn) = conn {
            let _ = conn.emit_signal(
                None,
                "/org/freedesktop/Notifications",
                "org.freedesktop.Notifications",
                name,
                Some(args),
            );
        }
    }

    pub fn items(&self) -> Vec<NotificationItem> {
        self.inner.borrow().items.clone()
    }

    pub fn unread_count(&self) -> usize {
        self.inner.borrow().items.iter().filter(|i| i.unread && i.notice.live.is_none()).count()
    }

    /// The task that is furthest behind, from 0 to 100, if there is any.
    pub fn task_progress(&self) -> Option<u32> {
        self.inner.borrow().items.iter().filter_map(|i| i.notice.live.as_ref()).map(|p| p.0.percent.get()).min()
    }

    pub fn connect_progress(&self, cb: impl Fn() + 'static) {
        self.inner.borrow_mut().on_progress.push(Rc::new(cb));
    }

    pub fn progress_changed(&self) {
        let cbs = self.inner.borrow().on_progress.clone();
        for cb in cbs {
            cb();
        }
    }

    /// The applications that have told something.
    pub fn senders(&self) -> Vec<String> {
        let mut all: Vec<String> = self.inner.borrow().items.iter().map(|i| i.notice.app_name.clone()).filter(|n| !n.is_empty()).collect();
        all.sort();
        all.dedup();
        all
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
        {
            let mut inn = self.inner.borrow_mut();
            inn.items.retain(|it| it.id != id);
            inn.ours.remove(&id);
        }
        self.drop_toast(id);
        self.emit_closed(id, reason);
        self.emit_change();
    }

    pub fn clear_all(&self) {
        let (win, open) = {
            let mut inn = self.inner.borrow_mut();
            // Tasks in progress are not notices to be read
            inn.items.retain(|i| i.notice.live.is_some());
            let stay: Vec<u32> = inn.items.iter().map(|i| i.id).collect();
            inn.ours.retain(|id, _| stay.contains(id));
            let open: Vec<u32> = inn.open.keys().copied().filter(|id| !stay.contains(id)).collect();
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
        if self.inner.borrow_mut().open.remove(&id).is_some() {
            self.signal("NotificationClosed", &(id, reason).to_variant());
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

/// The picture of the notification, or the icon of who sends it.
pub fn picture_of(notice: &Notice, icon_size: i32) -> gtk4::Image {
    let img = match &notice.picture {
        Some(p) => {
            let img = gtk4::Image::from_paintable(Some(p));
            img.set_pixel_size(PICTURE);
            img.add_css_class("notif-picture");
            img
        }
        None if notice.icon.is_empty() => make_themed_icon("preferences-desktop-notification", icon_size),
        None => make_themed_icon(&notice.icon, icon_size),
    };
    img.set_valign(gtk4::Align::Start);
    img
}

/// Reads the arguments of `Notify`.
fn notice_from(args: &glib::Variant) -> Notice {
    let text = |i: usize| args.child_value(i).str().unwrap_or_default().to_string();
    let hints = glib::VariantDict::new(Some(&args.child_value(6)));
    let hint = |name: &str| hints.lookup_value(name, None);
    let hint_text = |name: &str| hint(name).and_then(|v| v.str().map(str::to_string)).unwrap_or_default();
    let hint_flag = |name: &str| hint(name).is_some_and(|v| v.get::<bool>().unwrap_or(false));
    let or = |a: String, b: &str| if a.trim().is_empty() { b.to_string() } else { a };

    let list = args.child_value(5).get::<Vec<String>>().unwrap_or_default();
    let actions: Vec<(String, String)> = list
        .chunks_exact(2)
        // An underscore marks the letter of a shortcut
        .map(|c| (c[0].clone(), c[1].replace('_', "")))
        .collect();
    let picture = ["image-data", "image_data", "icon_data"].iter().find_map(|n| picture_from(&hint(n)?));
    let path = or(hint_text("image-path"), &hint_text("image_path"));
    let icon = or(or(text(2), &path), &hint_text("desktop-entry"));
    // KDE Connect says here which phone it comes from
    let origin = hint_text("x-kde-origin-name");
    let app_name = or(text(0), "Sistema");
    Notice {
        app_name: if origin.is_empty() { app_name } else { format!("{app_name} · {origin}") },
        icon: crate::wallpaper::path_from_uri(&icon).to_string_lossy().into_owned(),
        picture,
        preview: None,
        summary: or(text(3), "Notificación"),
        live: None,
        body: strip_basic_markup(&text(4)),
        reply: actions.iter().any(|(k, _)| k == "inline-reply").then(|| hint_text("x-kde-reply-placeholder-text")),
        actions,
        progress: hint("value").and_then(|v| v.get::<i32>()).map(|v| v.clamp(0, 100) as u32),
        critical: hint("urgency").and_then(|v| v.get::<u8>()) == Some(2),
        transient: hint_flag("transient"),
        resident: hint_flag("resident"),
    }
}

/// `image-data`: width, height, bytes per row, alpha, bits, channels and the pixels. It is kept small,
/// because up to forty of them stay in the panel.
fn picture_from(v: &glib::Variant) -> Option<gdk::Texture> {
    let (w, h, stride, alpha, bits, channels, data) = v.get::<(i32, i32, i32, bool, i32, i32, Vec<u8>)>()?;
    let n = if alpha { 4 } else { 3 };
    if w <= 0 || h <= 0 || bits != 8 || channels != n || stride < w.checked_mul(n)? {
        return None;
    }
    if (data.len() as i64) < stride as i64 * (h as i64 - 1) + (w * n) as i64 {
        return None;
    }
    // Twice the size it is shown at, for screens with scaling
    let step = (w.max(h) as f64 / (PICTURE * 2) as f64).max(1.0);
    let (tw, th) = (((w as f64 / step) as i32).max(1), ((h as f64 / step) as i32).max(1));
    let mut out = Vec::with_capacity((tw * th * n) as usize);
    for y in 0..th {
        for x in 0..tw {
            // Average of the square of pixels that this one stands for
            let span = |i: i32, max: i32| {
                let from = (i as f64 * step) as i32;
                from..(((i + 1) as f64 * step) as i32).clamp(from + 1, max)
            };
            for c in 0..n {
                let (mut sum, mut count) = (0u32, 0u32);
                for sy in span(y, h) {
                    for sx in span(x, w) {
                        sum += data[(sy * stride + sx * n + c) as usize] as u32;
                        count += 1;
                    }
                }
                out.push((sum / count.max(1)) as u8);
            }
        }
    }
    let format = if alpha { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let bytes = glib::Bytes::from_owned(out);
    Some(gdk::MemoryTexture::new(tw, th, format, &bytes, (tw * n) as usize).upcast())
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
    use super::{notice_from, picture_from};
    use gtk4::prelude::*;
    use std::collections::HashMap;

    #[test]
    fn when_not_to_interrupt() {
        let mut q = super::Quiet { apps: vec!["Brave".into()], hours: None };
        assert!(q.covers("Brave", 600) && !q.covers("Discord", 600));
        q.hours = Some((22 * 60, 7 * 60));
        assert!(q.covers("Discord", 23 * 60) && q.covers("Discord", 0) && !q.covers("Discord", 7 * 60) && !q.covers("Discord", 600));
        q.hours = Some((60, 120));
        assert!(q.covers("Discord", 60) && !q.covers("Discord", 120));
    }

    #[test]
    fn what_applications_send() {
        let hints: HashMap<&str, gtk4::glib::Variant> = HashMap::from([
            ("urgency", 2u8.to_variant()),
            ("desktop-entry", "org.telegram.desktop".to_variant()),
            ("x-kde-reply-placeholder-text", "Mensaje".to_variant()),
            ("value", 140i32.to_variant()),
        ]);
        let actions = vec!["default", "", "inline-reply", "Responder", "leido", "_Marcar"];
        let args = ("Telegram", 0u32, "", "Ana", "<b>Hola</b>", actions, hints, -1i32).to_variant();
        let n = notice_from(&args);
        assert_eq!((n.icon.as_str(), n.body.as_str()), ("org.telegram.desktop", "Hola"));
        assert_eq!((n.critical, n.progress, n.reply.as_deref()), (true, Some(100), Some("Mensaje")));
        assert_eq!(n.actions[2], ("leido".to_string(), "Marcar".to_string()));
    }

    #[test]
    fn pictures_are_checked_and_made_small() {
        let image = |w: i32, h: i32, stride: i32, data: Vec<u8>| (w, h, stride, false, 8i32, 3i32, data).to_variant();
        let p = picture_from(&image(400, 200, 1200, vec![90; 1200 * 200])).unwrap();
        assert_eq!((p.width(), p.height()), (80, 40));
        assert!(picture_from(&image(400, 200, 1200, vec![90; 100])).is_none());
        assert!(picture_from(&image(-1, 200, 1200, vec![])).is_none());
        assert!(picture_from(&image(i32::MAX, 1, 4, vec![0; 16])).is_none());
    }

    #[test]
    fn markup() {
        assert_eq!(strip("<b>Hola</b> <a href=\"x\">link</a>"), "Hola link");
        assert_eq!(strip("2 < 3 y 5 > 4"), "2 < 3 y 5 > 4");
        assert_eq!(strip("te quiero <3"), "te quiero <3");
        assert_eq!(strip("corte <sin cerrar"), "corte <sin cerrar");
        assert_eq!(strip("a &amp;lt; b &amp; c &#39;d&apos;"), "a &lt; b & c 'd'");
    }
}
