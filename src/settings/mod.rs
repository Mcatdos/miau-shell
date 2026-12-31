//! The window with the settings of the shell: the sections on the left, the chosen one on the right, and a
//! search that brings together the matching rows of all of them. Each section is a file with a function
//! that fills a `Sheet`; what they share, like rows and groups, is in `rows`.

mod bar;
mod desk;
mod glass;
mod look;
mod rest;
mod rows;

use crate::liquid_glass::ShellConfig;
use crate::state::{self, SharedState};
use crate::ui;
use gtk4::glib;
use gtk4::prelude::*;
use rows::Sheet;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Look,
    Glass,
    Bar,
    Drawer,
    Desk,
    Screens,
    Capture,
    More,
}

impl Page {
    const ALL: [(Page, &str, &str); 8] = [
        (Page::Look, "Apariencia", "preferences-desktop-theme-global-symbolic"),
        (Page::Glass, "Cristal", "blur-symbolic"),
        (Page::Bar, "Barra de tareas", "view-more-horizontal-symbolic"),
        (Page::Drawer, "Cajón de apps", "view-app-grid-symbolic"),
        (Page::Desk, "Escritorio y fondo", "user-desktop-symbolic"),
        (Page::Screens, "Pantallas", "monitor-symbolic"),
        (Page::Capture, "Captura y grabación", "camera-photo-symbolic"),
        (Page::More, "Compatibilidad", "plugins-symbolic"),
    ];

    fn fill(self, sheet: &Sheet) {
        match self {
            Page::Look => look::fill(sheet),
            Page::Glass => glass::fill(sheet),
            Page::Bar => bar::fill(sheet),
            Page::Drawer => rest::drawer(sheet),
            Page::Desk => desk::fill(sheet),
            Page::Screens => rest::screens(sheet),
            Page::Capture => rest::capture(sheet),
            Page::More => rest::more(sheet),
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
}

impl Settings {
    pub fn build(app: &gtk4::Application, state: &SharedState) -> Rc<Self> {
        let win = gtk4::Window::builder()
            .application(app)
            .title("Ajustes de miau-shell")
            .default_width(980)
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
        let nav = ui::vbox(2);
        nav.add_css_class("set-nav");
        nav.set_vexpand(true);
        left.append(&nav);
        let system = ui::row_button(&ui::row(Some(&ui::icon("configure-symbolic", 18)), "Preferencias del sistema", "Las de KDE"));
        system.connect_clicked(|_| crate::apps::run_command("systemsettings", &[]));
        left.append(&system);
        left.append(&ui::label(concat!("miau-shell ", env!("CARGO_PKG_VERSION")), "set-version"));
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
                state.borrow().config.save();
                state::trim_heap();
            });
        }
        me.fill();
        me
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
            let b = ui::row_button(&ui::row(Some(&ui::icon(icon, 18)), name, ""));
            if query.is_empty() && page == self.page.get() {
                b.add_css_class("ctl-chosen");
            }
            self.when_clicked(&b, move |me| {
                me.page.set(page);
                me.query.replace(String::new());
                me.scroll.vadjustment().set_value(0.0);
                me.refill();
            });
            self.nav.append(&b);
        }

        ui::clear(&self.body);
        ui::clear(&self.pinned);
        self.pinned.set_visible(query.is_empty());
        if query.is_empty() {
            let (page, name, _) = Page::ALL[self.page.get() as usize];
            self.pinned.append(&ui::label(name, "set-title"));
            page.fill(&Sheet::new(self, &self.body, name, ""));
            return;
        }
        let mut found = 0;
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
