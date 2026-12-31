//! Panels that open from the icons of the taskbar: sound, network, energy, Bluetooth and notices.
//! Each icon has its own; they share one window because only one is open at a time.

use crate::audio_home::{self, Side};
use crate::bluetooth::{panel::View as BluetoothView, Bluetooth};
use crate::clock::{self, Clock};
use crate::disks::{size_text, Disks, Volume};
use crate::glass_panel::GlassPanelOptions;
use crate::icons::make_themed_icon;
use crate::kwin_glass_bridge as kwin;
use crate::notifications::{picture_of, NotificationCenter};
use crate::phone::{Phone, Phones};
use crate::popup::{Popup, PopupSpec};
use crate::recorder::{self, RecordConfig, Stage};
use crate::screens::{self, Screen};
use crate::state::SharedState;
use crate::sys_control::{
    self, AudioDevice, AudioSnapshot, MediaInfo, NetworkSnapshot, PowerSnapshot, WifiNetwork,
};
use crate::tools::{self, Film, Shot, Tools};
use crate::ui;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WIDTH: i32 = 344;
const LIST_HEIGHT: i32 = 380;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickTab {
    Audio,
    Network,
    Power,
    Bluetooth,
    Notifications,
    Disks,
    Calendar,
    Clock,
    Phone,
    Screens,
    Tools,
}

#[derive(Clone)]
pub struct QuickPanel {
    popup: Popup,
    body: gtk4::Box,
    showing: Rc<Cell<QuickTab>>,
    notifs: NotificationCenter,
    disks: Disks,
    phones: Phones,
    state: SharedState,
    tools: Tools,
    clock: Clock,
    bluetooth: Bluetooth,
    /// Where to open as soon as the content is ready.
    opening_at: Rc<Cell<Option<i32>>>,
    /// Inside of the window of settings, instead of a panel of its own.
    inside: bool,
}

thread_local! {
    /// The one of the window of settings.
    static INSIDE: RefCell<Option<QuickPanel>> = const { RefCell::new(None) };
}

impl QuickPanel {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
        notifs: NotificationCenter,
        disks: Disks,
        phones: Phones,
        tools: Tools,
        clock: Clock,
    ) -> Self {
        let root = ui::vbox(0);
        root.add_css_class("p-panel");
        root.set_size_request(WIDTH, -1);
        root.append(&ui::grip());
        let body = ui::vbox(0);
        root.append(&body);

        let popup = Popup::new(
            app,
            &state,
            monitor,
            PopupSpec {
                title: "MiauShell Quick Panel",
                namespace: "miau-quick-panel",
                slot: kwin::SLOT_QUICK_PANEL,
                win_id: kwin::WIN_QUICK_PANEL,
                glass: GlassPanelOptions::popup(22.0),
                // The title, leaving the switches and buttons on its right free
                drag_zone: |x, y, w, _| y <= 22.0 || (y <= 66.0 && x <= w - 120.0),
                strict_focus: false,
                grab_keyboard: false,
                quick: false,
            },
            &root,
        );
        let panel = Self {
            popup: popup.clone(),
            body: body.clone(),
            showing: Rc::new(Cell::new(QuickTab::Audio)),
            notifs: notifs.clone(),
            disks: disks.clone(),
            phones: phones.clone(),
            state: state.clone(),
            tools: tools.clone(),
            clock: clock.clone(),
            bluetooth: Bluetooth::default(),
            opening_at: Rc::new(Cell::new(None)),
            inside: false,
        };
        let bluetooth = panel.bluetooth.clone();
        popup.connect_visibility(move |open| {
            state.borrow_mut().quick_panel_visible = open;
            if !open {
                bluetooth.rest();
                ui::clear(&body);
            }
        });
        panel.listen();
        panel
    }

    /// The same panels as a part of another window.
    pub fn inside(&self, tab: QuickTab) -> gtk4::Box {
        let me = INSIDE.with_borrow_mut(|i| {
            i.get_or_insert_with(|| {
                let body = ui::vbox(0);
                body.add_css_class("set-inside");
                let me = Self {
                    body,
                    showing: Rc::new(Cell::new(tab)),
                    bluetooth: Bluetooth::default(),
                    opening_at: Rc::default(),
                    inside: true,
                    ..self.clone()
                };
                me.listen();
                me
            })
            .clone()
        });
        me.showing.set(tab);
        me.bluetooth.rest();
        ui::clear(&me.body);
        me.body.append(&ui::empty("Un momento…"));
        // Once it is in its place
        let later = me.clone();
        glib::idle_add_local_once(move || later.load());
        me.body.clone()
    }

    /// The window of settings shows something else, or is gone.
    pub fn leave_inside() {
        if let Some(me) = INSIDE.with_borrow(|i| i.clone()) {
            me.bluetooth.rest();
            ui::clear(&me.body);
        }
    }

    /// Keeps up with what changes while it is seen.
    fn listen(&self) {
        let panel = self;
        {
            let p = panel.clone();
            self.notifs.connect_changed(move || {
                if p.is_visible() && p.showing.get() == QuickTab::Notifications {
                    p.load();
                }
            });
        }
        {
            let p = panel.clone();
            self.disks.connect_changed(move || {
                if p.is_visible() && p.showing.get() == QuickTab::Disks {
                    p.load();
                }
            });
            let p = panel.clone();
            self.phones.connect_changed(move || {
                if p.is_visible() && p.showing.get() == QuickTab::Phone {
                    p.load();
                }
            });
            let p = panel.clone();
            // Something has sounded, or it was changed from outside
            self.clock.connect_rang(move || {
                if p.is_visible() && p.showing.get() == QuickTab::Clock {
                    p.load();
                }
            });
            let p = panel.clone();
            self.tools.connect_changed(move || {
                if p.is_visible() && p.showing.get() == QuickTab::Tools {
                    p.load();
                }
            });
        }
    }

    pub fn connect_visibility_changed(&self, cb: impl Fn(bool) + 'static) {
        self.popup.connect_visibility(cb);
    }

    pub fn recorder(&self) -> &recorder::Recorder {
        self.tools.recorder()
    }

    pub fn notifications(&self) -> &NotificationCenter {
        &self.notifs
    }

    pub fn is_visible(&self) -> bool {
        if self.inside { self.body.root().is_some() } else { self.popup.is_visible() }
    }

    pub fn hide(&self) {
        if self.inside {
            return;
        }
        self.opening_at.set(None);
        self.popup.hide();
    }

    pub fn toggle_at(&self, tab: QuickTab, x: i32) {
        if self.wants(tab) {
            self.hide();
        } else {
            self.show_at(tab, x);
        }
    }

    pub fn show_at(&self, tab: QuickTab, x: i32) {
        self.showing.set(tab);
        self.bluetooth.rest();
        if tab == QuickTab::Notifications {
            self.notifs.mark_all_read();
        }
        self.opening_at.set(Some(x));
        self.load();
        // Slow answer (network, Bluetooth...): open anyway and say so
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(200), move || {
            if me.opening_at.get().is_some() {
                ui::clear(&me.body);
                me.body.append(&ui::empty("Un momento…"));
                me.content_ready();
            }
        });
    }

    /// Whether data that just arrived for `tab` is still worth showing.
    fn wants(&self, tab: QuickTab) -> bool {
        self.showing.get() == tab && (self.is_visible() || self.opening_at.get().is_some())
    }

    /// The content is in place: open with its real size, or adapt if it was open.
    fn content_ready(&self) {
        match self.opening_at.take() {
            _ if self.inside => {}
            Some(x) => self.popup.open_above_dock(x),
            None => self.popup.refit(),
        }
    }

    /// Reads the data of the current panel and draws it. What is on screen stays until then.
    fn load(&self) {
        match self.showing.get() {
            QuickTab::Audio => self.fetch(QuickTab::Audio, sys_control::fetch_audio_snapshot, Self::build_audio),
            QuickTab::Network => self.load_network(false),
            QuickTab::Power => self.fetch(QuickTab::Power, sys_control::fetch_power_snapshot, Self::build_power),
            QuickTab::Bluetooth => self.load_bluetooth(),
            QuickTab::Notifications => {
                self.fetch(QuickTab::Notifications, sys_control::fetch_mpris_info, Self::build_notifications)
            }
            QuickTab::Disks => {
                let mounted: Vec<_> = self.disks.volumes().into_iter().filter_map(|v| v.mounted_at).collect();
                let free = move || mounted.into_iter().map(|at| (Volume::free(&at), at)).collect::<Vec<_>>();
                self.fetch(QuickTab::Disks, free, Self::build_disks)
            }
            QuickTab::Screens => self.fetch(QuickTab::Screens, screens::read, Self::build_screens),
            QuickTab::Tools => self.fetch(QuickTab::Tools, tools::missing_for_text, Self::build_tools),
            QuickTab::Phone => {
                ui::clear(&self.body);
                self.build_phones();
                self.content_ready();
            }
            QuickTab::Calendar => {
                ui::clear(&self.body);
                let popup = self.popup.clone();
                let weather = crate::weather::card(&self.state, Rc::new(move || popup.refit()));
                crate::calendar::build(&self.body, &weather);
                let clock = ui::row_button(&ui::row(Some(&ui::icon("alarm-symbolic", 18)), "Reloj", &self.clock.summary()));
                let me = self.clone();
                clock.connect_clicked(move |_| {
                    me.showing.set(QuickTab::Clock);
                    let me = me.clone();
                    glib::idle_add_local_once(move || me.load());
                });
                self.body.append(&clock);
                self.content_ready();
            }
            QuickTab::Clock => {
                ui::clear(&self.body);
                let (refit, hold) = (self.popup.clone(), self.popup.clone());
                let host = clock::panel::Host { refit: Rc::new(move || refit.refit()), hold: Rc::new(move || hold.hold_open(300)) };
                clock::panel::build(&self.body, &self.clock, host);
                self.content_ready();
            }
        }
    }

    fn fetch<T: Send + 'static>(&self, tab: QuickTab, read: impl FnOnce() -> T + Send + 'static, build: fn(&Self, T)) {
        let me = self.clone();
        ui::background(read, move |data| {
            if me.wants(tab) {
                ui::clear(&me.body);
                build(&me, data);
                me.content_ready();
            }
        });
    }

    fn scroll(&self, list: &gtk4::Box, most: i32) -> gtk4::Widget {
        if self.inside { list.clone().upcast() } else { ui::scroll(list, most).upcast() }
    }

    /// Refreshes a panel some time after an action, if it is still open.
    fn reload_in(&self, tab: QuickTab, ms: u64) {
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            if me.is_visible() && me.showing.get() == tab {
                me.load();
            }
        });
    }

    // ---------------------------------------------------------------- sound

    fn build_audio(&self, snap: AudioSnapshot) {
        let snap = AudioSnapshot { sinks: named(snap.sinks), sources: named(snap.sources), ..snap };
        let output = snap.sinks.iter().find(|s| s.is_default);
        let detail = output.map_or("Sin salida de audio".into(), |s| {
            if s.muted {
                format!("{} · silenciado", s.description)
            } else {
                s.description.clone()
            }
        });
        self.head("Sonido", &detail, "sound");
        if let Some(s) = output {
            let row = sink_volume(s);
            row.add_css_class("p-main-slider");
            self.body.append(&row);
        }

        let list = ui::vbox(0);
        let home = audio_home::view(Side::Out);
        if snap.sinks.len() > 1 || !home.main.is_empty() && output.is_some_and(|s| s.name != home.main) {
            list.append(&ui::section("Salida"));
            for s in &snap.sinks {
                self.device_row(&list, s, false);
            }
            self.missing_and_spare(&list, Side::Out, &home, &snap.sinks);
        }
        {
            let row = ui::row(Some(&ui::icon("audio-card-symbolic", 18)), "Mezclador", "Cada app a varias salidas, con cables");
            row.append(&ui::icon("go-next-symbolic", 14));
            let b = ui::row_button(&row);
            let me = self.clone();
            b.connect_clicked(move |_| {
                me.hide();
                open_mixer();
            });
            list.append(&b);
        }
        list.append(&ui::section("Aplicaciones"));
        if snap.app_streams.is_empty() {
            list.append(&ui::empty("Aquí aparece cada app que esté sonando, con su volumen y su salida."));
        }
        for app in &snap.app_streams {
            let want = home.want(app.index);
            // Its own one is not connected
            let several = want.is_some_and(crate::mixer::is_own);
            let away = want.filter(|w| !several && !snap.sinks.iter().any(|s| s.name == *w));
            let on = snap.sinks.iter().find(|s| s.index == app.sink_index);
            let media = match away {
                Some(_) => on.map_or("Desconectada".into(), |s| format!("Por ahora en {}", s.description)),
                None if app.media_name == app.app_name => String::new(),
                None => app.media_name.clone(),
            };
            let row = ui::row(Some(&make_themed_icon(&app.icon_name, 24)), &app.app_name, &media);
            if several {
                let b = ui::text_button("Varias salidas");
                let me = self.clone();
                b.connect_clicked(move |_| {
                    me.hide();
                    open_mixer();
                });
                row.append(&b);
            } else if snap.sinks.len() > 1 || away.is_some() {
                let mut names = vec![String::new()];
                let mut labels = vec!["La principal".to_string()];
                for s in &snap.sinks {
                    names.push(s.name.clone());
                    labels.push(s.description.clone());
                }
                if let Some(w) = away {
                    names.push(w.to_string());
                    labels.push(home.label(w));
                }
                let now = on.filter(|s| !s.is_default).map(|s| s.name.as_str());
                let chosen = want.or(now).and_then(|w| names.iter().position(|n| n == w)).unwrap_or(0);
                let (id, key) = (app.index, app.key.clone());
                row.append(&self.device_picker(&labels, chosen, "Salida de esta app", move |n| {
                    let Some(name) = names.get(n) else { return };
                    audio_home::choose_app(Side::Out, id, &key, Some(name.clone()).filter(|n| !n.is_empty()));
                }));
            }
            let block = ui::vbox(2);
            block.add_css_class("p-block");
            block.append(&row);
            let id = app.index;
            block.append(&ui::volume(
                app.volume_pct,
                app.muted,
                false,
                move |v| sys_control::set_app_volume(id, v),
                move || sys_control::toggle_app_mute(id),
            ));
            list.append(&block);
        }
        if !snap.sources.is_empty() {
            list.append(&ui::section("Entrada"));
            for s in &snap.sources {
                self.device_row(&list, s, true);
            }
            let home = audio_home::view(Side::In);
            if snap.sources.len() > 1 || !snap.sources.iter().any(|s| s.name == home.main) {
                self.missing_and_spare(&list, Side::In, &home, &snap.sources);
            }
        }
        self.body.append(&self.scroll(&list, LIST_HEIGHT));
    }

    /// The title, with the way to the section of the settings with everything about it.
    fn head(&self, title: &str, detail: &str, page: &'static str) -> gtk4::Label {
        let (head, status) = ui::header(title, detail);
        if !self.inside {
            let more = ui::icon_button("configure-symbolic", "Todos los ajustes");
            let me = self.clone();
            more.connect_clicked(move |_| {
                me.hide();
                open_settings(page);
            });
            head.append(&more);
        }
        self.body.append(&head);
        status
    }

    fn device_picker(&self, labels: &[String], chosen: usize, tip: &str, run: impl Fn(usize) + 'static) -> gtk4::DropDown {
        let pick = gtk4::DropDown::from_strings(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        pick.add_css_class("p-dropdown");
        pick.set_valign(gtk4::Align::Center);
        pick.set_size_request(118, -1);
        // Long names whole in the list, and cut in the button: what tells them apart is at the end
        pick.set_list_factory(pick.factory().as_ref());
        let short = gtk4::SignalListItemFactory::new();
        short.connect_setup(|_, item| {
            let l = gtk4::Label::builder().ellipsize(gtk4::pango::EllipsizeMode::Middle).max_width_chars(15).xalign(0.0).build();
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                item.set_child(Some(&l));
            }
        });
        short.connect_bind(|_, item| {
            let Some(item) = item.downcast_ref::<gtk4::ListItem>() else { return };
            if let Some((l, s)) = item.child().and_downcast::<gtk4::Label>().zip(item.item().and_downcast::<gtk4::StringObject>()) {
                l.set_text(&s.string());
            }
        });
        pick.set_factory(Some(&short));
        pick.set_tooltip_text(Some(tip));
        pick.set_selected(chosen as u32);
        let popup = self.popup.clone();
        pick.connect_selected_notify(move |d| {
            // The focus comes back from the list of the dropdown
            popup.hold_open(600);
            run(d.selected() as usize);
        });
        pick
    }

    /// The main device when it is not connected, and which one to use then.
    fn missing_and_spare(&self, list: &gtk4::Box, side: Side, home: &audio_home::View, there: &[AudioDevice]) {
        let microphone = side == Side::In;
        if !home.main.is_empty() && !there.iter().any(|d| d.name == home.main) {
            let icon = if microphone { "audio-input-microphone" } else { "audio-speakers" };
            let row = ui::row(Some(&make_themed_icon(icon, 18)), &home.label(&home.main), if microphone { "Desconectado · vuelve al conectarlo" } else { "Desconectada · vuelve al conectarla" });
            row.add_css_class("p-plain");
            row.add_css_class("p-away");
            list.append(&row);
        }
        let mut names = vec![String::new()];
        let mut labels = vec!["Automática".to_string()];
        for d in there {
            names.push(d.name.clone());
            labels.push(d.description.clone());
        }
        if !home.spare.is_empty() && !names.contains(&home.spare) {
            names.push(home.spare.clone());
            labels.push(format!("{} (desconectada)", home.label(&home.spare)));
        }
        let chosen = names.iter().position(|n| *n == home.spare).unwrap_or(0);
        let row = ui::row(None, "De respaldo", if microphone { "Si se desconecta el que se usa" } else { "Si se desconecta la que se usa" });
        row.add_css_class("p-plain");
        let tip = if microphone { "Micrófono al que pasan las apps mientras falta el suyo" } else { "Salida a la que pasan las apps mientras falta la suya" };
        row.append(&self.device_picker(&labels, chosen, tip, move |n| {
            if let Some(name) = names.get(n) {
                audio_home::choose_spare(side, name);
            }
        }));
        list.append(&row);
    }

    /// A device has been connected or has gone.
    pub fn devices_changed(&self) {
        self.reload_in(QuickTab::Audio, 350);
    }

    /// Click to use the device. The microphone in use shows its slider; the others hide it behind an arrow.
    fn device_row(&self, list: &gtk4::Box, dev: &AudioDevice, microphone: bool) {
        let port = dev.port_desc.as_deref().filter(|p| !dev.description.contains(p)).unwrap_or("");
        let content = ui::row(Some(&make_themed_icon(&dev.icon_name, 18)), &dev.description, port);
        if dev.is_default {
            content.append(&ui::check());
        }
        let pick = ui::row_button(&content);
        pick.set_hexpand(true);
        {
            let (me, name) = (self.clone(), dev.name.clone());
            pick.connect_clicked(move |_| {
                audio_home::choose_main(if microphone { Side::In } else { Side::Out }, &name);
                me.reload_in(QuickTab::Audio, 260);
            });
        }
        let line = ui::hbox(0);
        line.append(&pick);
        list.append(&line);

        let volume = if microphone { source_volume(dev) } else { sink_volume(dev) };
        if dev.is_default {
            // The output in use has the big slider at the top
            if microphone {
                list.append(&volume);
            }
            return;
        }
        let more = ui::icon_button("pan-down-symbolic", "Volumen de este dispositivo");
        line.append(&more);
        volume.set_visible(false);
        list.append(&volume);
        let popup = self.popup.clone();
        more.connect_clicked(move |b| {
            let open = !volume.is_visible();
            volume.set_visible(open);
            b.set_icon_name(if open { "pan-up-symbolic" } else { "pan-down-symbolic" });
            popup.refit();
        });
    }

    // -------------------------------------------------------------- network

    fn load_network(&self, rescan: bool) {
        self.fetch(QuickTab::Network, move || sys_control::fetch_network_snapshot(rescan), Self::build_network);
    }

    fn build_network(&self, snap: NetworkSnapshot) {
        let summary = if snap.ip_address.is_empty() {
            snap.active_summary.clone()
        } else {
            format!("{} · {}", snap.active_summary, snap.ip_address)
        };
        let (head, status) = ui::header("Red", &summary);
        if snap.wifi_enabled {
            let scan = ui::icon_button("view-refresh-symbolic", "Buscar redes");
            let (me, status) = (self.clone(), status.clone());
            scan.connect_clicked(move |_| {
                status.set_text("Buscando redes…");
                status.set_visible(true);
                me.load_network(true);
            });
            head.append(&scan);
        }
        let wifi = gtk4::Switch::new();
        wifi.set_active(snap.wifi_enabled);
        wifi.set_valign(gtk4::Align::Center);
        wifi.set_tooltip_text(Some("Wi-Fi"));
        {
            let me = self.clone();
            wifi.connect_state_set(move |_, on| {
                sys_control::set_wifi_enabled(on);
                me.reload_in(QuickTab::Network, 600);
                glib::Propagation::Proceed
            });
        }
        head.append(&wifi);
        self.body.append(&head);

        let list = ui::vbox(0);
        let connected = |kind: &'static str| snap.devices.iter().filter(move |d| d.state == "connected" && d.kind == kind);
        for dev in connected("ethernet") {
            let row = ui::row(Some(&ui::icon("network-wired-activated-symbolic", 18)), &dev.connection, &dev.device);
            row.add_css_class("p-block");
            row.append(&self.disconnect_button(&dev.device));
            list.append(&row);
        }

        if !snap.vpns.is_empty() {
            list.append(&ui::section("VPN"));
        }
        for vpn in &snap.vpns {
            let detail = if vpn.active { "Conectada" } else { "" };
            let row = ui::row(Some(&ui::icon("network-vpn-symbolic", 18)), &vpn.name, detail);
            row.add_css_class("p-block");
            let sw = gtk4::Switch::new();
            sw.set_active(vpn.active);
            sw.set_valign(gtk4::Align::Center);
            let (me, uuid, status) = (self.clone(), vpn.uuid.clone(), status.clone());
            sw.connect_state_set(move |_, on| {
                status.set_text(if on { "Conectando la VPN…" } else { "Desconectando la VPN…" });
                status.set_visible(true);
                let (tx, rx) = std::sync::mpsc::channel();
                sys_control::set_vpn(&uuid, on, move |r| {
                    let _ = tx.send(r);
                });
                let (me, status) = (me.clone(), status.clone());
                ui::background(
                    move || rx.recv().unwrap_or_else(|_| Err(String::new())),
                    move |r| {
                        if let Err(e) = &r {
                            status.set_text(e);
                        }
                        // With the error in sight for a moment
                        me.reload_in(QuickTab::Network, if r.is_ok() { 0 } else { 2500 });
                    },
                );
                glib::Propagation::Proceed
            });
            row.append(&sw);
            list.append(&row);
        }

        list.append(&ui::section("Wi-Fi"));
        if !snap.wifi_enabled {
            list.append(&ui::empty("El Wi-Fi está apagado."));
        } else if snap.wifi_networks.is_empty() {
            list.append(&ui::empty("No hay redes a la vista."));
        }
        let password = Password::new(self, &status);
        for net in snap.wifi_networks.iter().filter(|_| snap.wifi_enabled) {
            let device = connected("wifi").next().filter(|_| net.in_use);
            self.wifi_row(&list, net, device.map(|d| d.device.as_str()), &status, &password);
        }
        self.body.append(&self.scroll(&list, LIST_HEIGHT));
    }

    fn disconnect_button(&self, device: &str) -> gtk4::Button {
        let b = ui::text_button("Desconectar");
        let (me, device) = (self.clone(), device.to_string());
        b.connect_clicked(move |_| {
            sys_control::disconnect_device(&device);
            me.reload_in(QuickTab::Network, 450);
        });
        b
    }

    /// `device` is the Wi-Fi card, when this is the network it is using.
    fn wifi_row(
        &self,
        list: &gtk4::Box,
        net: &WifiNetwork,
        device: Option<&str>,
        status: &gtk4::Label,
        password: &Password,
    ) {
        let detail = if net.in_use { "Conectada" } else { "" };
        let content = ui::row(Some(&ui::icon(signal_icon(net.signal), 18)), &net.ssid, detail);
        content.set_tooltip_text(Some(&format!(
            "{} · señal {}%",
            if net.security.is_empty() { "Abierta" } else { &net.security },
            net.signal
        )));
        if !net.security.is_empty() {
            let lock = ui::icon("object-locked-symbolic", 13);
            lock.add_css_class("p-faint");
            content.append(&lock);
        }
        if net.in_use {
            content.add_css_class("p-block");
            if let Some(d) = device {
                content.append(&self.disconnect_button(d));
            }
            list.append(&content);
            return;
        }
        let btn = ui::row_button(&content);
        list.append(&btn);
        let (me, net, status, password) = (self.clone(), net.clone(), status.clone(), password.clone());
        btn.connect_clicked(move |b| {
            let (net2, password, row) = (net.clone(), password.clone(), b.clone());
            // Known and open networks connect right away; the others need the password
            me.connect_wifi(&net.ssid, None, &status, move |error| {
                if net2.security.is_empty() {
                    Some(error)
                } else {
                    password.ask_below(&row, &net2.ssid);
                    None
                }
            });
        });
    }

    /// `on_error` returns the text to show, if any.
    fn connect_wifi(&self, ssid: &str, password: Option<String>, status: &gtk4::Label, on_error: impl FnOnce(String) -> Option<String> + 'static) {
        status.set_text(&format!("Conectando a {ssid}…"));
        status.set_visible(true);
        let (tx, rx) = std::sync::mpsc::channel();
        sys_control::connect_wifi_async(ssid.to_string(), password, move |r| {
            let _ = tx.send(r);
        });
        let (me, status) = (self.clone(), status.clone());
        ui::background(
            move || rx.recv().unwrap_or_else(|_| Err("No se pudo conectar.".into())),
            move |r| match r {
                Ok(()) => me.reload_in(QuickTab::Network, 0),
                Err(e) => {
                    status.set_text(&on_error(e).unwrap_or_else(|| "Escribe la contraseña".into()));
                    me.popup.refit();
                }
            },
        );
    }

    // --------------------------------------------------------------- energy

    fn build_power(&self, snap: PowerSnapshot) {
        let bat = &snap.battery;
        let state = match bat.status.as_str() {
            "Charging" => "Cargando",
            "Discharging" => "Usando batería",
            "Full" => "Carga completa",
            "Not charging" => "Conectada, sin cargar",
            other => other,
        };
        let detail = match bat.power_watts {
            Some(w) if w > 0.1 => format!("{state} · {w:.1} W"),
            _ => state.to_string(),
        };
        if bat.present {
            let (head, _) = ui::header("Batería", &detail);
            let pct = gtk4::Label::new(Some(&format!("{}%", bat.capacity)));
            pct.add_css_class("p-big");
            head.append(&pct);
            self.body.append(&head);
            let bar = gtk4::ProgressBar::new();
            bar.add_css_class("p-battery");
            if bat.capacity <= 15 && !bat.ac_online {
                bar.add_css_class("p-battery-low");
            }
            bar.set_fraction((bat.capacity as f64 / 100.0).clamp(0.0, 1.0));
            self.body.append(&bar);
        } else {
            self.body.append(&ui::header("Energía", "Conectada a la corriente").0);
        }

        let modes: Vec<(&str, &str, &str)> = [
            ("power-saver", "battery-profile-powersave-symbolic", "Ahorro"),
            ("balanced", "speedometer-symbolic", "Equilibrado"),
            ("performance", "battery-profile-performance-symbolic", "Rendimiento"),
        ]
        .into_iter()
        .filter(|(key, ..)| snap.profiles.iter().any(|p| p == key))
        .collect();
        if !modes.is_empty() {
            self.body.append(&ui::section("Rendimiento"));
            let shown: Vec<(&str, &str)> = modes.iter().map(|m| (m.1, m.2)).collect();
            let active = modes.iter().position(|m| m.0 == snap.active_profile).unwrap_or(usize::MAX);
            let keys: Vec<&'static str> = modes.iter().map(|m| m.0).collect();
            self.body
                .append(&ui::choices(&shown, active, move |i| sys_control::set_power_profile(keys[i])));
        }

        if let Some(v) = snap.brightness_pct {
            self.body.append(&ui::section("Brillo"));
            let (row, _) = ui::slider(v, (5.0, 100.0), sys_control::set_brightness_pct);
            row.prepend(&ui::icon("brightness-high-symbolic", 18));
            self.body.append(&row);
        }

        {
            let monitors = gdk::Display::default().map_or(0, |d| d.monitors().n_items());
            let detail = if monitors > 1 { format!("{monitors} encendidas") } else { "Duplicar, extender o apagar".into() };
            let row = ui::row(Some(&ui::icon("video-display-symbolic", 18)), "Pantallas", &detail);
            row.append(&ui::icon("go-next-symbolic", 14));
            let b = ui::row_button(&row);
            b.set_margin_top(8);
            let me = self.clone();
            b.connect_clicked(move |_| {
                if me.inside {
                    return open_settings("screens");
                }
                me.showing.set(QuickTab::Screens);
                me.load();
            });
            self.body.append(&b);
        }
        if let Some(night) = snap.night {
            self.night_light(night);
        }

        self.body.append(&ui::section("Sesión"));
        let bar = ui::hbox(4);
        bar.set_homogeneous(true);
        for (action, icon, text, ask) in [
            ("lock", "system-lock-screen-symbolic", "Bloquear", false),
            ("suspend", "system-suspend-symbolic", "Suspender", false),
            ("logout", "system-log-out-symbolic", "Salir", true),
            ("reboot", "system-reboot-symbolic", "Reiniciar", true),
            ("poweroff", "system-shutdown-symbolic", "Apagar", true),
        ] {
            bar.append(&self.session_button(action, icon, text, ask));
        }
        self.body.append(&bar);
    }

    fn night_light(&self, night: sys_control::NightLight) {
        use sys_control::NightMode;
        self.body.append(&ui::section("Luz nocturna"));
        let modes = [
            (NightMode::Off, "weather-clear-symbolic", "Apagada"),
            (NightMode::AtNight, "weather-clear-night-symbolic", "De noche"),
            (NightMode::Always, "night-light-symbolic", "Siempre"),
        ];
        let shown: Vec<(&str, &str)> = modes.iter().map(|m| (m.1, m.2)).collect();
        let active = modes.iter().position(|m| m.0 == night.mode).unwrap_or(0);
        // The more to the right, the warmer
        let (warmest, coldest) = sys_control::WARMTH;
        let to_percent = |k: u32| (coldest.saturating_sub(k.max(warmest)) * 100) / (coldest - warmest);
        let (warmth, _) = ui::slider(to_percent(night.temperature), (0.0, 100.0), move |p| {
            sys_control::set_night_temperature(coldest - (coldest - warmest) * p / 100);
        });
        warmth.prepend(&ui::icon("weather-clear-symbolic", 18));
        warmth.set_tooltip_text(Some("Calidez"));
        warmth.set_margin_top(8);
        warmth.set_visible(night.mode != NightMode::Off);
        let (popup, row) = (self.popup.clone(), warmth.clone());
        self.body.append(&ui::choices(&shown, active, move |i| {
            sys_control::set_night_mode(modes[i].0);
            row.set_visible(modes[i].0 != NightMode::Off);
            popup.refit();
        }));
        self.body.append(&warmth);
    }

    /// The ones that close everything need a second click.
    fn session_button(&self, action: &'static str, icon: &str, text: &'static str, ask: bool) -> gtk4::Button {
        let b = gtk4::Button::new();
        b.add_css_class("p-choice");
        let inner = ui::vbox(5);
        inner.append(&ui::icon(icon, 18));
        let name = gtk4::Label::new(Some(text));
        inner.append(&name);
        b.set_child(Some(&inner));
        let armed = Rc::new(Cell::new(!ask));
        let me = self.clone();
        b.connect_clicked(move |b| {
            if armed.get() {
                me.hide();
                sys_control::run_session_action(action);
                return;
            }
            armed.set(true);
            name.set_text("¿Seguro?");
            b.add_css_class("p-danger");
            let (armed, name, b) = (armed.clone(), name.clone(), b.clone());
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                armed.set(false);
                name.set_text(text);
                b.remove_css_class("p-danger");
            });
        });
        b
    }

    // ------------------------------------------------------------ Bluetooth

    fn load_bluetooth(&self) {
        let me = self.clone();
        let view: Rc<RefCell<Option<Rc<BluetoothView>>>> = Rc::default();
        let built = view.clone();
        let ready = move || {
            if me.wants(QuickTab::Bluetooth) {
                ui::clear(&me.body);
                *built.borrow_mut() = Some(BluetoothView::build(&me.body, &me.bluetooth));
                me.content_ready();
            }
        };
        let (me, connected) = (self.clone(), Cell::new(None));
        self.bluetooth.open(ready, move || {
            let view = view.borrow().clone();
            if let Some(view) = view.filter(|_| me.wants(QuickTab::Bluetooth)) {
                view.fill();
                me.popup.refit();
            }
            // The icon of the taskbar says how many there are
            let now = me.bluetooth.now();
            let now = Some((now.powered, now.connected()));
            if connected.replace(now) != now {
                crate::state::notify_status_change(&me.state);
            }
        });
    }

    // -------------------------------------------------------------- notices

    fn build_notifications(&self, media: Option<MediaInfo>) {
        let items = self.notifs.items();
        let detail = match (self.notifs.is_dnd(), items.len()) {
            (true, _) => "No molestar activado".to_string(),
            (_, 0) => "Todo al día".into(),
            (_, 1) => "1 aviso".into(),
            (_, n) => format!("{n} avisos"),
        };
        let (head, status) = ui::header("Avisos", &detail);
        if !items.is_empty() {
            let clear = ui::icon_button("edit-clear-all-symbolic", "Quitar todos");
            let n = self.notifs.clone();
            clear.connect_clicked(move |_| n.clear_all());
            head.append(&clear);
        }
        let dnd = gtk4::ToggleButton::new();
        dnd.set_icon_name("notifications-disabled-symbolic");
        dnd.add_css_class("p-icon-btn");
        dnd.set_valign(gtk4::Align::Center);
        dnd.set_active(self.notifs.is_dnd());
        dnd.set_tooltip_text(Some("No molestar"));
        {
            let n = self.notifs.clone();
            dnd.connect_toggled(move |b| {
                n.set_dnd(b.is_active());
                status.set_text(if b.is_active() { "No molestar activado" } else { "No molestar desactivado" });
            });
        }
        head.append(&dnd);
        self.body.append(&head);

        if let Some(m) = media {
            self.body.append(&self.media_card(&m));
        }
        let list = ui::vbox(0);
        if items.is_empty() {
            list.append(&ui::empty("No tienes avisos."));
        }
        for item in items {
            let block = ui::vbox(3);
            block.add_css_class("p-block");
            let top = ui::hbox(8);
            if item.notice.picture.is_none() {
                top.append(&picture_of(&item.notice, 16));
            }
            let app = ui::label(&item.notice.app_name, "p-detail");
            app.set_hexpand(true);
            top.append(&app);
            top.append(&ui::label(&item.time_str, "p-detail"));
            let close = ui::icon_button("window-close-symbolic", "Quitar");
            let (n, id) = (self.notifs.clone(), item.id);
            close.connect_clicked(move |_| n.remove(id));
            top.append(&close);
            block.append(&top);
            let text = ui::vbox(3);
            text.set_hexpand(true);
            text.append(&ui::paragraph(&item.notice.summary, "p-name"));
            if !item.notice.body.is_empty() {
                text.append(&ui::paragraph(&item.notice.body, "p-text"));
            }
            let middle = ui::hbox(10);
            if item.notice.picture.is_some() {
                middle.append(&picture_of(&item.notice, 16));
            }
            middle.append(&text);
            block.append(&middle);
            self.notifs.add_actions(&block, &item);
            list.append(&block);
        }
        self.body.append(&self.scroll(&list, LIST_HEIGHT));
    }

    fn media_card(&self, m: &MediaInfo) -> gtk4::Box {
        let title = if m.title.is_empty() { &m.player_name } else { &m.title };
        let detail = if m.artist.is_empty() {
            m.player_name.clone()
        } else {
            format!("{} · {}", m.artist, m.player_name)
        };
        let row = ui::row(Some(&ui::icon("emblem-music-symbolic", 20)), title, &detail);
        row.add_css_class("p-card");
        let controls = ui::hbox(2);
        let playing = m.status == "Playing";
        for (icon, tip, action) in [
            ("media-skip-backward-symbolic", "Anterior", "Previous"),
            (
                if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" },
                "Reproducir o pausar",
                "PlayPause",
            ),
            ("media-skip-forward-symbolic", "Siguiente", "Next"),
        ] {
            let b = ui::icon_button(icon, tip);
            let (me, bus) = (self.clone(), m.bus_name.clone());
            b.connect_clicked(move |_| {
                sys_control::mpris_action(&bus, action);
                me.reload_in(QuickTab::Notifications, 220);
            });
            controls.append(&b);
        }
        row.append(&controls);
        row
    }
}

impl QuickPanel {
    // ---------------------------------------------------------------- disks

    /// `free` is the free space of each place where something is mounted.
    fn build_disks(&self, free: Vec<(Option<u64>, String)>) {
        let volumes = self.disks.volumes();
        let detail = match volumes.len() {
            0 => "No hay nada conectado".to_string(),
            1 => "1 unidad conectada".into(),
            n => format!("{n} unidades conectadas"),
        };
        let (head, status) = ui::header("Unidades", &detail);
        self.body.append(&head);
        let list = ui::vbox(0);
        if volumes.is_empty() {
            list.append(&ui::empty("Aquí aparecen tus memorias USB, tarjetas y discos externos."));
        }
        for v in volumes {
            let size = size_text(v.size);
            let detail = match &v.mounted_at {
                _ if v.locked => format!("{size} · cifrada"),
                None => size,
                Some(at) => match free.iter().find(|(_, p)| p == at) {
                    Some((Some(f), _)) => format!("{} libres de {size}", size_text(*f)),
                    _ => format!("{size} · abierta"),
                },
            };
            let content = ui::row(Some(&ui::icon(v.icon, 20)), &v.name, &detail);
            let open = ui::row_button(&content);
            open.set_hexpand(true);
            open.set_tooltip_text(Some("Abrir en el administrador de archivos"));
            let line = ui::hbox(2);
            line.append(&open);
            if v.mounted_at.is_some() || !v.locked {
                let eject = ui::icon_button("media-eject-symbolic", "Expulsar");
                let (me, v, status) = (self.clone(), v.clone(), status.clone());
                eject.connect_clicked(move |b| {
                    b.set_sensitive(false);
                    status.set_text(&format!("Expulsando {}…", v.name));
                    let (me, v, status, b) = (me.clone(), v.clone(), status.clone(), b.clone());
                    glib::spawn_future_local(async move {
                        let done = me.disks.eject(&v).await;
                        b.set_sensitive(true);
                        status.set_text(&match done {
                            Ok(()) => format!("Ya puedes quitar {}", v.name),
                            Err(e) => e,
                        });
                    });
                });
                line.append(&eject);
            }
            list.append(&line);
            let me = self.clone();
            if v.locked {
                let field = gtk4::PasswordEntry::new();
                field.add_css_class("p-entry");
                field.set_show_peek_icon(true);
                field.set_visible(false);
                field.set_margin_start(8);
                field.set_margin_end(8);
                list.append(&field);
                open.connect_clicked({
                    let (me, field) = (me.clone(), field.clone());
                    move |_| {
                        field.set_visible(true);
                        field.grab_focus();
                        me.popup.refit();
                    }
                });
                let status = status.clone();
                field.connect_activate(move |f| me.open_volume(&v, Some(f.text().to_string()), &status));
                continue;
            }
            let status = status.clone();
            open.connect_clicked(move |_| me.open_volume(&v, None, &status));
        }
        self.body.append(&self.scroll(&list, LIST_HEIGHT));
    }

    // ---------------------------------------------------------------- tools

    /// `missing` is what has to be installed to read text from the screen.
    fn build_tools(&self, missing: Option<&'static str>) {
        self.body.append(&ui::header("Herramientas", "").0);
        let list = ui::vbox(0);
        // Buttons side by side, each one closes the panel and does its thing
        let bar = |options: Vec<(&str, &str, Box<dyn Fn()>)>| {
            let bar = ui::hbox(4);
            bar.set_homogeneous(true);
            for (icon, text, run) in options {
                let b = gtk4::Button::new();
                b.add_css_class("p-choice");
                let inner = ui::vbox(5);
                inner.append(&ui::icon(icon, 18));
                inner.append(&gtk4::Label::new(Some(text)));
                b.set_child(Some(&inner));
                let me = self.clone();
                b.connect_clicked(move |_| {
                    me.hide();
                    run();
                });
                bar.append(&b);
            }
            bar
        };

        {
            let wait = Rc::new(Cell::new(false));
            let title = ui::hbox(8);
            let name = ui::section("Capturar");
            name.set_hexpand(true);
            title.append(&name);
            let later = gtk4::ToggleButton::with_label("En 5 s");
            later.add_css_class("p-btn");
            later.set_valign(gtk4::Align::End);
            later.set_tooltip_text(Some("Espera cinco segundos, para que abras un menú o prepares la ventana"));
            {
                let wait = wait.clone();
                later.connect_toggled(move |b| wait.set(b.is_active()));
            }
            title.append(&later);
            // Out of the way of the scroll bar
            title.set_margin_end(10);
            list.append(&title);
            let shoot = |what: Shot| -> Box<dyn Fn()> {
                let (tools, wait) = (self.tools.clone(), wait.clone());
                Box::new(move || tools.shoot(what, Duration::from_secs(if wait.get() { 5 } else { 0 })))
            };
            list.append(&bar(vec![
                ("select-rectangular-symbolic", "Región", shoot(Shot::Region)),
                ("window-symbolic", "Ventana", shoot(Shot::Window)),
                ("view-fullscreen-symbolic", "Todo", shoot(Shot::Everything)),
            ]));
        }
        let ours = recorder::available();
        if ours || tools::has("spectacle") {
            list.append(&ui::section("Grabar"));
            if self.tools.recorder().status().is_some() {
                self.add_recording(&list);
            } else {
                let film = |what: Film| -> Box<dyn Fn()> {
                    let tools = self.tools.clone();
                    Box::new(move || tools.film(what))
                };
                list.append(&bar(vec![
                    ("select-rectangular-symbolic", "Región", film(Film::Region)),
                    ("window-symbolic", "Ventana", film(Film::Window)),
                    ("media-record-symbolic", "Pantalla", film(Film::Screen)),
                    ("audio-input-microphone-symbolic", "Audio", film(Film::Sound)),
                ]));
            }
        }
        if ours {
            self.add_record_options(&list);
        }

        list.append(&ui::section("Utilidades"));
        let add = |icon: &str, name: &str, detail: &str, run: Box<dyn Fn()>| {
            let b = ui::row_button(&ui::row(Some(&ui::icon(icon, 18)), name, detail));
            let me = self.clone();
            b.connect_clicked(move |_| {
                me.hide();
                run();
            });
            list.append(&b);
        };
        let with = |run: fn(&Tools)| -> Box<dyn Fn()> {
            let tools = self.tools.clone();
            Box::new(move || run(&tools))
        };
        add("color-picker-symbolic", "Copiar un color", "Haz clic en cualquier punto de la pantalla", with(Tools::pick_color));
        match missing {
            None => add("edit-find-symbolic", "Copiar texto de la pantalla", "También de imágenes y videos", with(Tools::read_text)),
            Some(package) => {
                let command = format!("sudo pacman -S {package}");
                let detail = format!("Falta {package}: clic y copio la orden");
                add("edit-find-symbolic", "Copiar texto de la pantalla", &detail, Box::new(move || tools::copy(&command)));
            }
        }
        if tools::has("zbarimg") {
            add("view-barcode-qr", "Leer un código QR", "De cualquier parte de la pantalla", with(Tools::read_code));
        }
        add("input-gaming-symbolic", "Modo TV", "Tus juegos en grande, con el control", Box::new(crate::tv::open));
        {
            let app = gtk4::gio::Application::default();
            let open = move || {
                if let Some(app) = &app {
                    app.activate_action("panel", Some(&"controls".to_variant()));
                }
            };
            add("input-keyboard-symbolic", "Controles y teclados", "Qué hace cada botón: mouse, teclas, apps…", Box::new(open));
        }
        if tools::has("plasma-emojier") {
            add("face-smile-symbolic", "Emojis", "", Box::new(|| crate::apps::run_command("plasma-emojier", &[])));
        }
        {
            let row = ui::row(Some(&ui::icon("view-visible-symbolic", 18)), "No dormirse", "Ni la pantalla ni el equipo");
            row.add_css_class("p-block");
            let sw = gtk4::Switch::new();
            sw.set_valign(gtk4::Align::Center);
            sw.set_active(self.tools.is_awake());
            let tools = self.tools.clone();
            sw.connect_state_set(move |_, on| {
                tools.stay_awake(on);
                glib::Propagation::Proceed
            });
            row.append(&sw);
            list.append(&row);
        }

        list.append(&ui::section("Tus plugins"));
        for plugin in self.tools.plugins() {
            let content = ui::row(Some(&make_themed_icon(&plugin.icon, 18)), &plugin.name, "");
            let value = ui::label("", "p-detail");
            content.append(&value);
            let b = ui::row_button(&content);
            b.set_hexpand(true);
            {
                let (plugin, value) = (plugin.clone(), value.downgrade());
                glib::spawn_future_local(async move {
                    if let (Some(text), Some(value)) = (plugin.read().await, value.upgrade()) {
                        value.set_text(&text);
                    }
                });
            }
            let (me, p) = (self.clone(), plugin.clone());
            b.connect_clicked(move |_| {
                me.hide();
                p.click();
            });
            list.append(&b);
            for option in plugin.menu {
                let row = ui::row(Some(&make_themed_icon(&option.icon, 16)), &option.name, "");
                row.set_margin_start(24);
                let b = ui::row_button(&row);
                let me = self.clone();
                b.connect_clicked(move |_| {
                    me.hide();
                    tools::run_line(&option.run);
                });
                list.append(&b);
            }
        }
        for (file, why) in self.tools.broken() {
            list.append(&ui::row(Some(&ui::icon("dialog-warning-symbolic", 18)), &format!("{file}.json"), &why));
        }
        let folder = ui::row(Some(&ui::icon("folder-symbolic", 18)), "Carpeta de plugins", "Agrega los tuyos con un archivo de texto");
        let b = ui::row_button(&folder);
        let me = self.clone();
        b.connect_clicked(move |_| {
            me.hide();
            me.tools.open_folder();
        });
        list.append(&b);
        self.body.append(&self.scroll(&list, 520));
    }

    /// How long it is, and what can be done with it.
    fn add_recording(&self, list: &gtk4::Box) {
        let recorder = self.tools.recorder().clone();
        let row = ui::hbox(8);
        row.add_css_class("p-block");
        let dot = ui::icon("media-record-symbolic", 18);
        dot.add_css_class("rec-dot");
        row.append(&dot);
        let text = ui::label("", "p-name");
        text.add_css_class("rec-time");
        text.set_hexpand(true);
        row.append(&text);
        let pause = ui::text_button("Pausar");
        let stop = ui::text_button("Terminar");
        stop.add_css_class("p-btn-main");
        row.append(&pause);
        row.append(&stop);
        let show = {
            // Weak: the recorder keeps this for as long as the shell lives
            let (recorder, text, pause) = (recorder.clone(), text.downgrade(), pause.downgrade());
            move || {
                let (Some((stage, length)), Some(text), Some(pause)) = (recorder.status(), text.upgrade(), pause.upgrade()) else {
                    return;
                };
                text.set_text(&match stage {
                    Stage::Preparing => "Preparando…".to_string(),
                    Stage::Saving => "Guardando…".to_string(),
                    Stage::Running | Stage::Paused => recorder::clock(length),
                });
                pause.set_label(if stage == Stage::Paused { "Continuar" } else { "Pausar" });
                pause.set_sensitive(matches!(stage, Stage::Running | Stage::Paused));
            }
        };
        show();
        // The rest of the changes build the panel again
        let shown = row.downgrade();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            if shown.upgrade().is_none_or(|r| r.root().is_none()) {
                return glib::ControlFlow::Break;
            }
            show();
            glib::ControlFlow::Continue
        });
        {
            let recorder = recorder.clone();
            pause.connect_clicked(move |_| recorder.toggle_pause());
        }
        let me = self.clone();
        stop.connect_clicked(move |_| {
            me.hide();
            recorder.stop();
        });
        list.append(&row);
    }

    fn add_record_options(&self, list: &gtk4::Box) {
        let recorder = self.tools.recorder();
        let config = recorder.config();
        let toggles = ui::hbox(6);
        toggles.add_css_class("p-slider-row");
        toggles.set_homogeneous(true);
        toggles.set_margin_top(6);
        type Set = fn(&mut RecordConfig, bool);
        let options: [(&str, bool, Set); 3] = [
            ("Sonido", config.sound, |c, on| c.sound = on),
            ("Micrófono", config.microphone, |c, on| c.microphone = on),
            ("Puntero", config.pointer, |c, on| c.pointer = on),
        ];
        for (name, on, set) in options {
            let b = gtk4::ToggleButton::with_label(name);
            b.add_css_class("p-btn");
            b.set_active(on);
            b.set_tooltip_text(Some("Para la próxima grabación"));
            let recorder = recorder.clone();
            b.connect_toggled(move |b| {
                recorder.set_config(|c| set(c, b.is_active()));
                recorder.restart_replay();
            });
            toggles.append(&b);
        }
        list.append(&toggles);

        let heard = ui::row(Some(&ui::icon("audio-volume-high-symbolic", 18)), "Qué se escucha", &config.heard());
        heard.append(&ui::icon("go-next-symbolic", 14));
        let heard = ui::row_button(&heard);
        let me = self.clone();
        heard.connect_clicked(move |_| {
            me.hide();
            open_settings("capture");
        });
        list.append(&heard);

        let detail = format!("Últimos {}", recorder::seconds_text(config.replay_seconds));
        let row = ui::row(Some(&ui::icon("media-seek-backward-symbolic", 18)), "Repetición", &detail);
        row.add_css_class("p-block");
        let on = recorder.is_replaying();
        if on {
            let save = ui::text_button("Guardar");
            save.add_css_class("p-btn-main");
            save.set_valign(gtk4::Align::Center);
            save.set_tooltip_text(Some("Win + Alt + G"));
            let (me, recorder) = (self.clone(), recorder.clone());
            save.connect_clicked(move |_| {
                me.hide();
                recorder.save_replay();
            });
            row.append(&save);
        }
        let sw = gtk4::Switch::new();
        sw.set_valign(gtk4::Align::Center);
        sw.set_active(on);
        let recorder = recorder.clone();
        sw.connect_state_set(move |_, on| {
            // Later: the panel is built again, with this switch in it
            let recorder = recorder.clone();
            glib::idle_add_local_once(move || recorder.set_replay(on));
            glib::Propagation::Proceed
        });
        row.append(&sw);
        list.append(&row);
    }

    // -------------------------------------------------------------- screens

    fn build_screens(&self, list: Vec<Screen>) {
        self.body.append(&ui::header("Pantallas", screens::summary(&list)).0);
        self.body.append(&screens::rows(&list));
        let options = screens::choices(&list);
        if options.is_empty() {
            self.body.append(&ui::empty("Conecta otra pantalla para duplicar o extender el escritorio."));
        } else {
            self.body.append(&ui::section("Cómo usarlas"));
        }
        let now = screens::current(&list);
        for (layout, icon, text) in options {
            let row = ui::row(Some(&ui::icon(icon, 18)), &text, "");
            if now == Some(layout) {
                row.append(&ui::check());
            }
            let b = ui::row_button(&row);
            let (me, list) = (self.clone(), list.clone());
            b.connect_clicked(move |_| {
                me.hide();
                screens::apply(list.clone(), layout, &me.notifs);
            });
            self.body.append(&b);
        }
        let more = ui::text_button("Más opciones");
        more.set_margin_top(10);
        more.set_halign(gtk4::Align::Center);
        let me = self.clone();
        more.connect_clicked(move |_| {
            me.hide();
            crate::apps::run_command("systemsettings", &["kcm_kscreen"]);
        });
        self.body.append(&more);
    }

    // ---------------------------------------------------------------- phone

    fn build_phones(&self) {
        let phones = self.phones.list();
        let title = match phones.as_slice() {
            [one] => one.name.clone(),
            _ => "Dispositivos".into(),
        };
        let (head, status) = ui::header(&title, if phones.is_empty() { "KDE Connect" } else { "Conectado" });
        self.body.append(&head);
        if phones.is_empty() {
            self.body.append(&ui::empty(
                "No hay ninguno a la vista. Abre KDE Connect en tu teléfono, en la misma red.",
            ));
        }
        for phone in &phones {
            if phones.len() > 1 {
                self.body.append(&ui::section(&phone.name));
            }
            if let Some(charge) = phone.battery {
                let row = ui::hbox(10);
                row.add_css_class("p-slider-row");
                row.append(&ui::icon(sys_control::battery_icon_name(charge, phone.charging), 18));
                let bar = gtk4::ProgressBar::new();
                bar.add_css_class("p-battery");
                bar.set_hexpand(true);
                bar.set_valign(gtk4::Align::Center);
                bar.set_fraction(charge.min(100) as f64 / 100.0);
                if charge <= 15 && !phone.charging {
                    bar.add_css_class("p-battery-low");
                }
                row.append(&bar);
                row.append(&ui::label(&format!("{charge}%"), "p-value"));
                self.body.append(&row);
            }
            self.phone_actions(phone, &status);
        }
    }

    fn phone_actions(&self, phone: &Phone, status: &gtk4::Label) {
        let bar = ui::hbox(4);
        bar.set_homogeneous(true);
        bar.set_margin_top(10);
        for (ability, icon, text, done) in [
            ("share", "document-send-symbolic", "Enviar", ""),
            ("sftp", "folder-symbolic", "Archivos", "Abriendo sus archivos…"),
            ("clipboard", "edit-paste-symbolic", "Portapapeles", "Portapapeles enviado"),
            ("findmyphone", "audio-volume-high-symbolic", "Hacer sonar", "Está sonando"),
        ] {
            if !phone.can(ability) {
                continue;
            }
            let b = gtk4::Button::new();
            b.add_css_class("p-choice");
            let inner = ui::vbox(5);
            inner.append(&ui::icon(icon, 18));
            inner.append(&gtk4::Label::new(Some(text)));
            b.set_child(Some(&inner));
            let (me, phone, status) = (self.clone(), phone.clone(), status.clone());
            b.connect_clicked(move |_| {
                match ability {
                    "share" => return me.pick_files(&phone, &status),
                    "sftp" => me.phones.browse(&phone),
                    "clipboard" => me.phones.send_clipboard(&phone),
                    _ => me.phones.ring(&phone),
                }
                status.set_text(done);
            });
            bar.append(&b);
        }
        self.body.append(&bar);
    }

    fn pick_files(&self, phone: &Phone, status: &gtk4::Label) {
        let dialog = gtk4::FileDialog::builder().title(format!("Enviar a {}", phone.name)).build();
        // The panel would be over the dialog
        self.hide();
        let (phones, phone, status) = (self.phones.clone(), phone.clone(), status.clone());
        dialog.open_multiple(None::<&gtk4::Window>, gtk4::gio::Cancellable::NONE, move |chosen| {
            let Ok(files) = chosen else {
                return;
            };
            let uris: Vec<String> = (0..files.n_items())
                .filter_map(|i| files.item(i).and_downcast::<gtk4::gio::File>())
                .map(|f| f.uri().to_string())
                .collect();
            status.set_text("Enviando…");
            phones.send_files(&phone, uris);
        });
    }

    fn open_volume(&self, v: &Volume, password: Option<String>, status: &gtk4::Label) {
        status.set_text(&format!("Abriendo {}…", v.name));
        let (me, v, status) = (self.clone(), v.clone(), status.clone());
        glib::spawn_future_local(async move {
            match me.disks.open(&v, password.as_deref()).await {
                Ok(at) => {
                    crate::apps::show_folder(&at);
                    me.hide();
                }
                Err(e) => status.set_text(&e),
            }
        });
    }
}

/// Opens the board of the mixer.
pub fn open_mixer() {
    if let Some(app) = gtk4::gio::Application::default() {
        app.activate_action("panel", Some(&"mixer".to_variant()));
    }
}

/// Opens the window of settings in one of its sections.
pub fn open_settings(page: &str) {
    if let Some(app) = gtk4::gio::Application::default() {
        app.activate_action("panel", Some(&format!("settings:{page}").to_variant()));
    }
}

/// The devices of the mixer, as the user calls them.
fn named(mut devices: Vec<AudioDevice>) -> Vec<AudioDevice> {
    // The hidden ones of the programs with several cables are only seen on the board
    devices.retain(|d| !crate::mixer::is_own(&d.name));
    for d in &mut devices {
        if let Some(name) = crate::mixer::name_of(&d.name) {
            (d.description, d.icon_name) = (name, "audio-card".into());
        }
    }
    devices
}

fn sink_volume(s: &AudioDevice) -> gtk4::Box {
    let (a, b) = (s.name.clone(), s.name.clone());
    ui::volume(
        s.volume_pct,
        s.muted,
        false,
        move |v| sys_control::set_sink_volume(&a, v),
        move || sys_control::toggle_sink_mute(&b),
    )
}

fn source_volume(s: &AudioDevice) -> gtk4::Box {
    let (a, b) = (s.name.clone(), s.name.clone());
    ui::volume(
        s.volume_pct,
        s.muted,
        true,
        move |v| sys_control::set_source_volume(&a, v),
        move || sys_control::toggle_source_mute(&b),
    )
}

fn signal_icon(signal: u8) -> &'static str {
    match signal {
        75.. => "network-wireless-signal-excellent-symbolic",
        50.. => "network-wireless-signal-good-symbolic",
        25.. => "network-wireless-signal-ok-symbolic",
        _ => "network-wireless-signal-weak-symbolic",
    }
}

/// The password field, which appears under the network that needs it.
#[derive(Clone)]
struct Password {
    row: gtk4::Box,
    entry: gtk4::PasswordEntry,
    ssid: Rc<RefCell<String>>,
}

impl Password {
    fn new(panel: &QuickPanel, status: &gtk4::Label) -> Self {
        let row = ui::hbox(8);
        row.add_css_class("p-block");
        let entry = gtk4::PasswordEntry::new();
        entry.add_css_class("p-entry");
        entry.set_hexpand(true);
        entry.set_show_peek_icon(true);
        let go = ui::text_button("Conectar");
        go.add_css_class("p-btn-main");
        row.append(&entry);
        row.append(&go);
        let me = Self {
            row,
            entry: entry.clone(),
            ssid: Rc::new(RefCell::new(String::new())),
        };
        let send = {
            // Weak: the field holds this closure
            let (entry, ssid) = (entry.downgrade(), me.ssid.clone());
            let (panel, status) = (panel.clone(), status.clone());
            Rc::new(move || {
                let text = entry.upgrade().map(|e| e.text().to_string()).unwrap_or_default();
                let ssid = ssid.borrow().clone();
                if !text.is_empty() {
                    panel.connect_wifi(&ssid, Some(text), &status, Some);
                }
            })
        };
        let s = send.clone();
        entry.connect_activate(move |_| s());
        go.connect_clicked(move |_| send());
        me
    }

    fn ask_below(&self, network: &gtk4::Button, ssid: &str) {
        let Some(list) = network.parent().and_downcast::<gtk4::Box>() else {
            return;
        };
        if self.row.parent().is_some() {
            list.remove(&self.row);
        }
        list.insert_child_after(&self.row, Some(network));
        *self.ssid.borrow_mut() = ssid.to_string();
        self.entry.set_text("");
        self.entry.set_placeholder_text(Some(&format!("Contraseña de {ssid}")));
        self.entry.grab_focus();
    }
}
