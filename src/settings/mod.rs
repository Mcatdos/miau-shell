//! The window with the settings of the shell: the sections on the left, the chosen one on the right, and a
//! search that brings together the matching rows of all of them. Each section is a file with a function
//! that fills a `Sheet`; what they share, like rows and groups, is in `rows`.

mod about;
mod bar;
mod desk;
mod games;
mod glass;
mod look;
mod printers;
mod rest;
mod rows;
mod sound;
mod system;

use crate::liquid_glass::ShellConfig;
use crate::quick_panel::QuickPanel;
use crate::state::{self, SharedState};
use crate::sys_control::AudioSnapshot;
use crate::ui;
use gtk4::glib;
use gtk4::prelude::*;
use rows::Sheet;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Network,
    Bluetooth,
    Sound,
    Screens,
    Power,
    Notices,
    Printers,
    Look,
    Glass,
    Bar,
    Drawer,
    Desk,
    Capture,
    Games,
    More,
    Shell,
    Kde,
}

impl Page {
    /// In the order of the list, that is the one of the type.
    const ALL: [(Page, &str, &str); 17] = [
        (Page::Network, "Red", "network-wireless-symbolic"),
        (Page::Bluetooth, "Bluetooth", "network-bluetooth-symbolic"),
        (Page::Sound, "Sonido", "audio-volume-high-symbolic"),
        (Page::Screens, "Pantallas", "monitor-symbolic"),
        (Page::Power, "Energía", "battery-good-symbolic"),
        (Page::Notices, "Avisos", "preferences-desktop-notification-symbolic"),
        (Page::Printers, "Impresoras", "printer-symbolic"),
        (Page::Look, "Apariencia", "preferences-desktop-theme-global-symbolic"),
        (Page::Glass, "Cristal", "blur-symbolic"),
        (Page::Bar, "Barra de tareas", "view-more-horizontal-symbolic"),
        (Page::Drawer, "Cajón de apps", "view-app-grid-symbolic"),
        (Page::Desk, "Escritorio y fondo", "user-desktop-symbolic"),
        (Page::Capture, "Captura y grabación", "camera-photo-symbolic"),
        (Page::Games, "Modo juego", "input-gaming-symbolic"),
        (Page::More, "Plasma y atajos", "plugins-symbolic"),
        (Page::Shell, "miau-shell", "system-software-update-symbolic"),
        (Page::Kde, "Todo lo de KDE", "configure-symbolic"),
    ];

    /// The name to open it from outside: `panel 'settings:sound'`.
    fn called(name: &str) -> Option<Page> {
        const NAMES: [&str; 17] = [
            "network", "bluetooth", "sound", "screens", "power", "notices", "printers", "look", "glass", "bar", "drawer", "desktop", "capture",
            "games", "plasma", "shell", "kde",
        ];
        NAMES.iter().position(|n| *n == name).map(|i| Page::ALL[i].0)
    }

    fn fill(self, sheet: &Sheet) {
        match self {
            Page::Network => system::network(sheet),
            Page::Bluetooth => system::bluetooth(sheet),
            Page::Sound => sound::fill(sheet),
            Page::Screens => rest::screens(sheet),
            Page::Power => system::power(sheet),
            Page::Notices => system::notices(sheet),
            Page::Printers => printers::fill(sheet),
            Page::Look => look::fill(sheet),
            Page::Glass => glass::fill(sheet),
            Page::Bar => bar::fill(sheet),
            Page::Drawer => rest::drawer(sheet),
            Page::Desk => desk::fill(sheet),
            Page::Capture => rest::capture(sheet),
            Page::Games => games::fill(sheet),
            Page::More => rest::more(sheet),
            Page::Shell => about::fill(sheet),
            Page::Kde => system::everything(sheet),
        }
    }
}

/// Who has to know about a change.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Colors and glass.
    Look,
    /// The taskbar, the drawer and the desktop place their things again.
    Layout,
    /// The taskbar of the second screen.
    Second,
    Nothing,
}

pub struct Settings {
    state: SharedState,
    pub win: gtk4::Window,
    nav: gtk4::Box,
    body: gtk4::Box,
    /// Above what scrolls.
    pinned: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    page: Cell<Page>,
    query: RefCell<String>,
    scene: glass::Scene,
    part: Cell<bar::Part>,
    panels: QuickPanel,
    /// The last answer.
    sound: RefCell<Option<Rc<AudioSnapshot>>>,
    printers: RefCell<Option<Rc<printers::Printers>>>,
    said: RefCell<String>,
    activities: RefCell<Vec<crate::activities::Activity>>,
}

impl Settings {
    pub fn build(app: &gtk4::Application, state: &SharedState, panels: &QuickPanel) -> Rc<Self> {
        let win = gtk4::Window::builder()
            .application(app)
            .title("Ajustes")
            .default_width(1000)
            .default_height(660)
            .build();
        win.add_css_class("settings");
        let root = ui::hbox(0);
        root.add_css_class("p-panel");

        let left = ui::vbox(0);
        left.set_size_request(224, -1);
        left.set_hexpand(false);
        let search = gtk4::SearchEntry::new();
        search.add_css_class("p-search");
        search.set_placeholder_text(Some("Buscar un ajuste"));
        left.append(&search);
        let nav = ui::vbox(0);
        nav.add_css_class("set-nav");
        let sections = ui::scroll(&nav, 4000);
        sections.set_vexpand(true);
        left.append(&sections);
        root.append(&left);

        let body = ui::vbox(0);
        body.add_css_class("set-body");
        let scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .hexpand(true)
            .vexpand(true)
            .child(&body)
            .build();
        scroll.add_css_class("p-scroll");
        let pinned = ui::vbox(0);
        pinned.add_css_class("set-pinned");
        let right = ui::vbox(0);
        right.add_css_class("ctl-body");
        right.append(&pinned);
        right.append(&scroll);
        root.append(&right);
        win.set_child(Some(&root));

        let me = Rc::new(Self {
            state: state.clone(),
            win: win.clone(),
            nav,
            body,
            pinned,
            scroll,
            page: Cell::new(Page::Look),
            query: RefCell::default(),
            scene: glass::Scene::new(state),
            part: Cell::new(bar::Part::Tasks),
            panels: panels.clone(),
            sound: RefCell::default(),
            printers: RefCell::default(),
            said: RefCell::default(),
            activities: RefCell::default(),
        });
        {
            let me = Rc::downgrade(&me);
            search.connect_search_changed(move |s| {
                if let Some(me) = me.upgrade() {
                    me.query.replace(s.text().trim().to_string());
                    me.fill();
                    me.scroll.vadjustment().set_value(0.0);
                }
            });
        }
        search.connect_stop_search(|s| s.set_text(""));
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, held| {
            let find = key == gtk4::gdk::Key::f && held.contains(gtk4::gdk::ModifierType::CONTROL_MASK);
            if find {
                search.grab_focus();
            }
            if find { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        win.add_controller(keys);
        {
            let state = state.clone();
            win.connect_unrealize(move |_| {
                QuickPanel::leave_inside();
                state.borrow().config.save();
                state::trim_heap();
            });
        }
        me.fill();
        me
    }

    /// Something short, at the top of the section, until the next change.
    fn say(self: &Rc<Self>, text: &str) {
        self.said.replace(text.into());
        self.refill();
    }

    /// Shows the section with this name.
    pub fn show_page(self: &Rc<Self>, name: &str) {
        if let Some(page) = Page::called(name) {
            self.go(page);
        }
    }

    fn go(self: &Rc<Self>, page: Page) {
        self.page.set(page);
        self.query.replace(String::new());
        self.scroll.vadjustment().set_value(0.0);
        self.refill();
    }

    /// Something has been asked to PipeWire, and it takes a moment.
    fn read_sound_soon(self: &Rc<Self>) {
        self.refill();
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
            if let Some(me) = me.upgrade() {
                me.read_sound();
            }
        });
    }

    /// Writes everything that is on the right again, and which section is chosen.
    fn fill(self: &Rc<Self>) {
        if self.state.borrow().config.dark {
            self.win.remove_css_class("light-glass-text");
        } else {
            self.win.add_css_class("light-glass-text");
        }
        let query = self.query.borrow().clone();
        ui::clear(&self.nav);
        for (page, name, icon) in Page::ALL {
            match page {
                Page::Network => self.nav.append(&ui::label("Sistema", "set-nav-title")),
                Page::Look => self.nav.append(&ui::label("miau-shell", "set-nav-title")),
                Page::Kde => self.nav.append(&ui::label("KDE", "set-nav-title")),
                _ => {}
            }
            let b = ui::row_button(&ui::row(Some(&ui::icon(icon, 18)), name, ""));
            if query.is_empty() && page == self.page.get() {
                b.add_css_class("ctl-chosen");
            }
            self.when_clicked(&b, move |me| me.go(page));
            self.nav.append(&b);
        }

        ui::clear(&self.body);
        ui::clear(&self.pinned);
        self.pinned.set_visible(query.is_empty());
        if query.is_empty() {
            let (page, name, _) = Page::ALL[self.page.get() as usize];
            // The panels bring their own title
            if !matches!(page, Page::Network | Page::Bluetooth | Page::Power | Page::Screens) {
                self.pinned.append(&ui::label(name, "set-title"));
            }
            let said = self.said.take();
            if !said.is_empty() {
                self.pinned.append(&ui::paragraph(&said, "set-said"));
            }
            page.fill(&Sheet::new(self, &self.body, name, ""));
            return;
        }
        let sheet = Sheet::new(self, &self.body, "", &query);
        system::sections(&sheet);
        let mut found = sheet.rows();
        for (page, name, _) in Page::ALL {
            let sheet = Sheet::new(self, &self.body, name, &query);
            page.fill(&sheet);
            found += sheet.rows();
        }
        if found == 0 {
            self.body.append(&ui::empty(&format!("Nada se llama “{query}”")));
        }
    }

    /// The same, once what was clicked has finished: it is about to be replaced.
    fn refill(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(me) = me.upgrade() {
                me.fill();
            }
        });
    }

    fn change(&self, then: Then, how: impl FnOnce(&mut ShellConfig)) {
        how(&mut self.state.borrow_mut().config);
        self.tell(then);
    }

    fn tell(&self, then: Then) {
        state::schedule_config_save(&self.state);
        match then {
            Then::Look => {
                self.state.borrow_mut().disp_cache.clear();
                state::notify_visual_change(&self.state);
            }
            Then::Layout => state::notify_layout_change(&self.state),
            Then::Second => state::notify_secondary_change(&self.state),
            Then::Nothing => return,
        }
        self.scene.redraw();
    }

    fn when_clicked(self: &Rc<Self>, button: &gtk4::Button, run: impl Fn(&Rc<Self>) + 'static) {
        let me = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                run(&me);
            }
        });
    }
}
