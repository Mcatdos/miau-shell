//! The window: a title bar that changes with the page, and three pages (gallery, viewer and editor).

use super::editor::Editor;
use super::files::Settings;
use super::gallery::Gallery;
use super::look;
use super::thumbs::Thumbs;
use super::viewer::Viewer;
use crate::phone::Phones;
use crate::ui::hbox;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Gallery,
    Viewer,
    Editor,
}

struct Inner {
    win: gtk4::Window,
    settings: RefCell<Settings>,
    thumbs: Thumbs,
    phones: OnceCell<Phones>,
    heads: gtk4::Stack,
    pages: gtk4::Stack,
    toasts: gtk4::Box,
    page: Cell<Page>,
    gallery: OnceCell<Gallery>,
    viewer: OnceCell<Viewer>,
    editor: RefCell<Option<Editor>>,
    toast_turn: Cell<u32>,
}

#[derive(Clone)]
pub struct Window(Rc<Inner>);

impl Window {
    pub fn new() -> Self {
        let settings = Settings::load();
        let win = gtk4::Window::builder()
            .title("Fotos")
            .default_width(settings.width.clamp(480, 4000))
            .default_height(settings.height.clamp(360, 3000))
            .maximized(settings.maximized)
            .build();
        win.add_css_class("photos");
        let stack = || {
            let s = gtk4::Stack::new();
            s.set_hhomogeneous(false);
            s.set_vhomogeneous(false);
            s
        };
        let (heads, pages) = (stack(), stack());
        pages.set_vexpand(true);
        pages.set_hexpand(true);
        let bar = gtk4::WindowHandle::new();
        bar.set_child(Some(&heads));
        win.set_titlebar(Some(&bar));
        let over = gtk4::Overlay::new();
        over.set_child(Some(&pages));
        let toasts = hbox(0);
        toasts.set_halign(gtk4::Align::Center);
        toasts.set_valign(gtk4::Align::End);
        toasts.set_margin_bottom(56);
        toasts.set_visible(false);
        over.add_overlay(&toasts);
        win.set_child(Some(&over));
        let me = Self(Rc::new(Inner {
            win,
            settings: RefCell::new(settings),
            thumbs: Thumbs::new(),
            phones: OnceCell::new(),
            heads,
            pages,
            toasts,
            page: Cell::new(Page::Viewer),
            gallery: OnceCell::new(),
            viewer: OnceCell::new(),
            editor: RefCell::default(),
            toast_turn: Cell::new(0),
        }));
        {
            let me = me.clone();
            me.0.win.clone().connect_close_request(move |w| {
                if me.0.page.get() == Page::Editor && me.editor().is_some_and(|e| e.is_changed()) {
                    let again = me.clone();
                    me.editor_then(move || {
                        again.leave_editor();
                        again.0.win.close();
                    });
                    return glib::Propagation::Stop;
                }
                me.change_settings(|s| {
                    s.maximized = w.is_maximized();
                    if !s.maximized && !w.is_fullscreen() {
                        (s.width, s.height) = (w.width(), w.height());
                    }
                });
                glib::Propagation::Proceed
            });
        }
        me.0.win.connect_is_active_notify(|w| {
            if w.is_active() {
                look::refresh_style();
            }
        });
        me.listen_keys();
        me.take_drops();
        me
    }

    pub fn win(&self) -> &gtk4::Window {
        &self.0.win
    }

    pub fn thumbs(&self) -> &Thumbs {
        &self.0.thumbs
    }

    /// The phones of KDE Connect. They are asked for when they are needed.
    pub fn phones(&self) -> &Phones {
        self.0.phones.get_or_init(Phones::watch)
    }

    pub fn settings(&self) -> Settings {
        self.0.settings.borrow().clone()
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut s = self.0.settings.borrow_mut();
        let before = s.clone();
        change(&mut s);
        if *s != before {
            s.save();
        }
    }

    pub fn page(&self) -> Page {
        self.0.page.get()
    }

    // --------------------------------------------------------------- pages

    fn add(&self, name: &str, head: &impl IsA<gtk4::Widget>, body: &impl IsA<gtk4::Widget>) {
        self.0.heads.add_named(head, Some(name));
        self.0.pages.add_named(body, Some(name));
    }

    pub fn viewer(&self) -> &Viewer {
        self.0.viewer.get_or_init(|| {
            let v = Viewer::new(self);
            self.add("viewer", v.head(), v.body());
            v
        })
    }

    pub fn gallery(&self) -> &Gallery {
        self.0.gallery.get_or_init(|| {
            let g = Gallery::new(self);
            self.add("gallery", g.head(), g.body());
            g
        })
    }

    fn editor(&self) -> Option<Editor> {
        self.0.editor.borrow().clone()
    }

    fn show(&self, page: Page) {
        let name = match page {
            Page::Gallery => "gallery",
            Page::Viewer => "viewer",
            Page::Editor => "editor",
        };
        self.0.heads.set_visible_child_name(name);
        self.0.pages.set_visible_child_name(name);
        self.0.page.set(page);
    }

    /// The gallery, where it was; or in a folder.
    pub fn show_gallery(&self, folder: Option<&Path>) {
        let first = self.0.gallery.get().is_none();
        let g = self.gallery().clone();
        self.viewer().rest();
        self.show(Page::Gallery);
        self.0.win.set_title(Some("Fotos"));
        match folder {
            Some(f) => g.go_to_folder(f),
            None if first => g.start(),
            None => g.refresh(),
        }
        g.focus();
    }

    pub fn show_viewer(&self) {
        self.viewer();
        self.show(Page::Viewer);
        self.viewer().focus();
    }

    /// Opens what came from outside: a file with its folder, several files, or a folder.
    pub fn open(&self, paths: &[PathBuf]) {
        match paths {
            [] => self.show_gallery(None),
            [one] if one.is_dir() => self.show_gallery(Some(one)),
            [one] => {
                self.show_viewer();
                self.viewer().open_file(one);
            }
            several => {
                self.show_viewer();
                self.viewer().open_these(several.iter().filter_map(|p| super::files::Item::read(p)).collect(), 0);
            }
        }
    }

    /// `drawing` begins with the pencil in the hand.
    pub fn edit(&self, file: &Path, drawing: bool) {
        self.leave_editor();
        let e = Editor::new(self, file, drawing);
        self.add("editor", e.head(), e.body());
        *self.0.editor.borrow_mut() = Some(e.clone());
        self.viewer().rest();
        self.show(Page::Editor);
        self.0.win.set_title(Some(&format!("{} — Editar", super::files::name_of(file))));
        e.focus();
    }

    /// Frees the editor and everything it has in memory.
    fn leave_editor(&self) {
        if let Some(e) = self.0.editor.take() {
            e.stop();
            self.0.heads.remove(e.head());
            self.0.pages.remove(e.body());
            crate::state::trim_heap();
        }
    }

    /// Back from the editor to the picture, or to another one that has just been made.
    pub fn close_editor(&self, show: &Path) {
        self.leave_editor();
        self.show(Page::Viewer);
        self.viewer().open_file(show);
        self.viewer().focus();
    }

    /// Asks before losing changes, if there are.
    pub fn editor_then(&self, run: impl Fn() + 'static) {
        if self.editor().is_none_or(|e| !e.is_changed()) {
            return run();
        }
        let note = look::text("Los cambios que no guardaste se van a perder.", "dim");
        look::ask(self.0.win.upcast_ref(), "¿Salir sin guardar?", &note, "Salir sin guardar", run);
    }

    // ------------------------------------------------------------- toasts

    /// A few words at the bottom, that go away alone.
    pub fn toast(&self, words: &str) {
        self.toast_with(words, None);
    }

    pub fn toast_with(&self, words: &str, action: Option<(&str, Box<dyn Fn()>)>) {
        let i = &self.0;
        crate::ui::clear(&i.toasts);
        let b = hbox(10);
        b.add_css_class("toast");
        let l = look::text(words, "");
        l.set_wrap(true);
        l.set_max_width_chars(60);
        l.set_margin_end(6);
        b.append(&l);
        let lasts = if action.is_some() { 7 } else { 4 };
        if let Some((name, run)) = action {
            let button = gtk4::Button::with_label(name);
            let me = self.clone();
            button.connect_clicked(move |_| {
                me.0.toasts.set_visible(false);
                run();
            });
            b.append(&button);
        }
        i.toasts.append(&b);
        i.toasts.set_visible(true);
        let turn = i.toast_turn.get() + 1;
        i.toast_turn.set(turn);
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_secs(lasts), move || {
            if me.0.toast_turn.get() == turn {
                me.0.toasts.set_visible(false);
            }
        });
    }

    // ---------------------------------------------------------- full screen

    pub fn set_full(&self, on: bool) {
        if on {
            self.0.win.fullscreen();
        } else {
            self.0.win.unfullscreen();
        }
    }

    pub fn is_full(&self) -> bool {
        self.0.win.is_fullscreen()
    }

    /// Minimize, maximize and close, as Windows has them.
    pub fn buttons(&self) -> gtk4::Box {
        let row = hbox(0);
        let add = |icon: &str, tip: &str, class: &str| {
            let b = look::tool(icon, tip);
            b.remove_css_class("tool");
            b.add_css_class("win");
            if !class.is_empty() {
                b.add_css_class(class);
            }
            row.append(&b);
            b
        };
        let win = &self.0.win;
        {
            let win = win.downgrade();
            add("min", "Minimizar", "").connect_clicked(move |_| {
                if let Some(w) = win.upgrade() {
                    w.minimize();
                }
            });
        }
        let big = add("max", "Maximizar", "");
        {
            let win = win.downgrade();
            big.connect_clicked(move |_| {
                if let Some(w) = win.upgrade() {
                    w.set_maximized(!w.is_maximized());
                }
            });
        }
        let show = {
            let big = big.downgrade();
            move |w: &gtk4::Window| {
                if let Some(b) = big.upgrade() {
                    look::set_icon(&b, if w.is_maximized() { "restore" } else { "max" });
                    b.set_tooltip_text(Some(if w.is_maximized() { "Restaurar" } else { "Maximizar" }));
                }
            }
        };
        show(win);
        win.connect_maximized_notify(show);
        {
            let win = win.downgrade();
            add("close", "Cerrar", "close").connect_clicked(move |_| {
                if let Some(w) = win.upgrade() {
                    w.close();
                }
            });
        }
        row
    }

    // ------------------------------------------------------------ keyboard

    fn listen_keys(&self) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let me = self.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            // What is being written comes first
            let writing = gtk4::prelude::GtkWindowExt::focus(&me.0.win).is_some_and(|f| f.is::<gtk4::Text>() || f.is::<gtk4::TextView>());
            let control = state.contains(gdk::ModifierType::CONTROL_MASK);
            if writing && !(key == gdk::Key::Escape || control && matches!(key, gdk::Key::w | gdk::Key::q)) {
                return glib::Propagation::Proceed;
            }
            if control && matches!(key, gdk::Key::w | gdk::Key::q) {
                me.0.win.close();
                return glib::Propagation::Stop;
            }
            let done = match me.page() {
                Page::Viewer => me.viewer().key(key, state),
                Page::Gallery => me.gallery().key(key, state),
                Page::Editor => me.editor().is_some_and(|e| e.key(key, state)),
            };
            if done { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.0.win.add_controller(keys);
    }

    /// Files dropped on the window are opened.
    fn take_drops(&self) {
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let me = self.clone();
        drop.connect_drop(move |d, value, _, _| {
            // Something of ours that did not go anywhere
            if d.current_drop().and_then(|d| d.drag()).is_some() || me.page() == Page::Editor {
                return false;
            }
            let Ok(list) = value.get::<gdk::FileList>() else { return false };
            let paths: Vec<PathBuf> = list.files().iter().filter_map(gio::File::path).collect();
            if paths.is_empty() {
                return false;
            }
            me.open(&paths);
            true
        });
        self.0.win.add_controller(drop);
    }
}
