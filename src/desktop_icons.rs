//! The files of the desktop folder, as icons over the wallpaper.

use crate::apps::{self, DesktopApp};
use crate::context_menu::{app_actions, ContextMenuEntry, GlassContextMenu};
use crate::icons;
use crate::jobs;
use crate::notifications::{Notice, NotificationCenter};
use crate::state::{schedule_config_save, SharedState};
use crate::ui;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Column and row.
type Place = (i32, i32);

const EDGE: i32 = 10;
/// Says that what is in the clipboard has to disappear from where it was.
const CUT: &str = "application/x-kde-cutselection";

/// One file, as it was read from the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    path: PathBuf,
    /// Name of the file, which does not change with the language.
    key: String,
    name: String,
    icons: Vec<String>,
    is_dir: bool,
    is_link: bool,
    kind: String,
    changed: u64,
}

struct Tile {
    entry: Entry,
    root: gtk4::Box,
    label: gtk4::Label,
    place: Cell<Place>,
}

struct Inner {
    layer: gtk4::Fixed,
    band: gtk4::Box,
    state: SharedState,
    menu: GlassContextMenu,
    notifs: NotificationCenter,
    folder: PathBuf,
    tiles: RefCell<Vec<Tile>>,
    selected: RefCell<HashSet<String>>,
    /// Being dragged from here: the place where it was taken.
    dragging: Cell<Option<Place>>,
    reading: Cell<bool>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    /// What the icons on screen were made for.
    made_for: RefCell<Option<Look>>,
}

/// Whether they are shown, size of the screen and the taskbar, size of the icons and their theme.
type Look = (bool, i32, i32, i32, i32, String);

#[derive(Clone)]
pub struct DesktopIcons(Rc<Inner>);

impl DesktopIcons {
    pub fn new(state: SharedState, menu: GlassContextMenu, notifs: NotificationCenter) -> Self {
        let folder = glib::user_special_dir(glib::UserDirectory::Desktop)
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Desktop"));
        let layer = gtk4::Fixed::new();
        layer.set_focusable(true);
        let band = ui::hbox(0);
        band.add_css_class("desk-band");
        band.set_visible(false);
        band.set_can_target(false);
        layer.put(&band, 0.0, 0.0);
        let me = Self(Rc::new(Inner {
            layer,
            band,
            state,
            menu,
            notifs,
            folder,
            tiles: RefCell::default(),
            selected: RefCell::default(),
            dragging: Cell::new(None),
            reading: Cell::new(false),
            monitor: RefCell::default(),
            made_for: RefCell::default(),
        }));
        me.listen_pointer();
        me.listen_keys();
        me.listen_drops();
        me.sync();
        me
    }

    pub fn layer(&self) -> &gtk4::Fixed {
        &self.0.layer
    }

    /// The settings, the screen or the widgets changed.
    pub fn sync(&self) {
        let look: Look = {
            let s = self.0.state.borrow();
            let on = s.config.desktop_icons && s.config.desktop_enabled;
            let size = s.config.desktop_icon_size;
            (on, s.screen_w as i32, s.screen_h as i32, s.dock_reserved_bottom, size, s.kde_icon_theme.clone())
        };
        let (on, w, h) = (look.0, look.1, look.2);
        // It is called for every change of color too
        if self.0.made_for.replace(Some(look.clone())) == Some(look) {
            return;
        }
        self.0.layer.set_size_request(w, h);
        self.0.layer.set_visible(on);
        if !on {
            self.0.monitor.take();
            self.show(Vec::new());
            return;
        }
        if self.0.monitor.borrow().is_none() {
            let folder = gio::File::for_path(&self.0.folder);
            if let Ok(m) = folder.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE) {
                let me = self.clone();
                m.connect_changed(move |_, _, _, _| me.read_soon());
                *self.0.monitor.borrow_mut() = Some(m);
            }
            self.read_soon();
        } else {
            // With another size the icons have to be made again
            let entries: Vec<Entry> = self.0.tiles.borrow().iter().map(|t| t.entry.clone()).collect();
            self.show(entries);
        }
    }

    /// Unpacking or copying changes the folder many times per second.
    fn read_soon(&self) {
        if self.0.reading.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(250)).await;
            me.0.reading.set(false);
            let folder = me.0.folder.clone();
            let Ok(entries) = gio::spawn_blocking(move || read_folder(&folder)).await else {
                return;
            };
            let same = me.0.tiles.borrow().iter().map(|t| &t.entry).eq(entries.iter());
            if !same && me.0.monitor.borrow().is_some() {
                me.show(entries);
            }
        });
    }

    fn show(&self, entries: Vec<Entry>) {
        for tile in self.0.tiles.borrow_mut().drain(..) {
            self.0.layer.remove(&tile.root);
        }
        let size = self.icon_size();
        let (cell_w, _) = cell(size);
        self.0.selected.borrow_mut().retain(|k| entries.iter().any(|e| e.key == *k));
        for entry in entries {
            let root = ui::vbox(3);
            root.add_css_class("desk-icon");
            root.set_size_request(cell_w - 8, -1);
            let img = gtk4::Image::new();
            icons::set_icon(&img, &known_icon(&entry.icons), size);
            let label = gtk4::Label::new(Some(&entry.name));
            label.add_css_class("desk-name");
            label.set_wrap(true);
            label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            label.set_lines(2);
            label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            label.set_justify(gtk4::Justification::Center);
            label.set_max_width_chars(1);
            root.append(&img);
            root.append(&label);
            if self.0.selected.borrow().contains(&entry.key) {
                root.add_css_class("desk-selected");
            }
            self.0.layer.put(&root, 0.0, 0.0);
            preview(&entry, &img, size);
            self.0.tiles.borrow_mut().push(Tile { entry, root, label, place: Cell::new((0, 0)) });
        }
        self.arrange();
    }

    fn icon_size(&self) -> i32 {
        self.0.state.borrow().config.desktop_icon_size.clamp(32, 96)
    }

    fn grid(&self) -> (i32, i32) {
        let (cell_w, cell_h) = cell(self.icon_size());
        let s = self.0.state.borrow();
        let h = s.screen_h as i32 - s.dock_reserved_bottom;
        (((s.screen_w as i32 - 2 * EDGE) / cell_w).max(1), ((h - 2 * EDGE) / cell_h).max(1))
    }

    /// Puts each icon in its place: the one the user gave it, or the first free one.
    pub fn arrange(&self) {
        let (cols, rows) = self.grid();
        let (cell_w, cell_h) = cell(self.icon_size());
        let tiles = self.0.tiles.borrow();
        let keys: Vec<&str> = tiles.iter().map(|t| t.entry.key.as_str()).collect();
        let places = {
            let s = self.0.state.borrow();
            // Widgets are drawn on top
            let covered: HashSet<Place> = (0..cols)
                .flat_map(|c| (0..rows).map(move |r| (c, r)))
                .filter(|(c, r)| {
                    let (x, y) = (EDGE + c * cell_w, EDGE + r * cell_h);
                    s.config.desktop_widgets.iter().any(|w| {
                        let (wx, wy) = (w.x as i32, w.y as i32);
                        wx < x + cell_w - 8 && wx + w.w > x + 8 && wy < y + cell_h - 8 && wy + w.h > y + 8
                    })
                })
                .collect();
            place_all(&keys, &s.config.desktop_icon_places, (cols, rows), &covered)
        };
        for (tile, place) in tiles.iter().zip(places) {
            tile.place.set(place);
            let (x, y) = (EDGE + place.0 * cell_w + 4, EDGE + place.1 * cell_h);
            self.0.layer.move_(&tile.root, x as f64, y as f64);
        }
    }

    fn cell_at(&self, x: f64, y: f64) -> Place {
        let (cell_w, cell_h) = cell(self.icon_size());
        (((x as i32 - EDGE).max(0)) / cell_w, ((y as i32 - EDGE).max(0)) / cell_h)
    }

    /// The icon under a point: its drawing or its name, not the empty space around.
    fn icon_at(&self, x: f64, y: f64) -> Option<String> {
        let p = gtk4::graphene::Point::new(x as f32, y as f32);
        let tiles = self.0.tiles.borrow();
        let tile = tiles.iter().find(|t| t.root.compute_bounds(&self.0.layer).is_some_and(|b| b.contains_point(&p)))?;
        Some(tile.entry.key.clone())
    }

    fn select(&self, keys: impl IntoIterator<Item = String>) {
        *self.0.selected.borrow_mut() = keys.into_iter().collect();
        self.paint_selection();
    }

    fn paint_selection(&self) {
        let selected = self.0.selected.borrow();
        for t in self.0.tiles.borrow().iter() {
            if selected.contains(&t.entry.key) {
                t.root.add_css_class("desk-selected");
            } else {
                t.root.remove_css_class("desk-selected");
            }
        }
    }

    fn chosen(&self) -> Vec<Entry> {
        let selected = self.0.selected.borrow();
        self.0.tiles.borrow().iter().filter(|t| selected.contains(&t.entry.key)).map(|t| t.entry.clone()).collect()
    }

    fn entry(&self, key: &str) -> Option<Entry> {
        self.0.tiles.borrow().iter().find(|t| t.entry.key == key).map(|t| t.entry.clone())
    }

    // -------------------------------------------------------------- pointer

    fn listen_pointer(&self) {
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        {
            let me = self.clone();
            click.connect_pressed(move |g, times, x, y| {
                let on = me.icon_at(x, y);
                me.0.layer.grab_focus();
                if g.current_button() == gdk::BUTTON_SECONDARY {
                    let Some(key) = on else {
                        // The menu of the desktop itself comes after
                        me.select([]);
                        return;
                    };
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    if !me.0.selected.borrow().contains(&key) {
                        me.select([key.clone()]);
                    }
                    me.icon_menu(&key, x as i32, y as i32);
                    return;
                }
                me.0.menu.hide();
                let adding = g.current_event_state().intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK);
                match on {
                    Some(key) if g.current_button() == gdk::BUTTON_PRIMARY => {
                        if times == 2 && !adding {
                            me.open(&key);
                        } else if adding {
                            let mut s = me.0.selected.borrow_mut();
                            if !s.remove(&key) {
                                s.insert(key);
                            }
                            drop(s);
                            me.paint_selection();
                        } else if !me.0.selected.borrow().contains(&key) {
                            me.select([key]);
                        }
                    }
                    None if !adding => me.select([]),
                    _ => {}
                }
            });
        }
        {
            // One of several selected: letting go without dragging leaves only that one
            let me = self.clone();
            click.connect_released(move |g, times, x, y| {
                let plain = !g.current_event_state().intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK);
                if g.current_button() == gdk::BUTTON_PRIMARY && plain && times == 1 && me.0.selected.borrow().len() > 1 {
                    me.select(me.icon_at(x, y));
                }
            });
        }
        self.0.layer.add_controller(click);

        // Dragging from an empty place draws a rectangle that selects what it touches
        let band = gtk4::GestureDrag::new();
        band.set_button(1);
        let from: Rc<Cell<(f64, f64)>> = Rc::default();
        {
            let (me, from) = (self.clone(), from.clone());
            band.connect_drag_begin(move |g, x, y| {
                from.set((x, y));
                if me.icon_at(x, y).is_some() {
                    g.set_state(gtk4::EventSequenceState::Denied);
                }
            });
        }
        {
            let me = self.clone();
            band.connect_drag_update(move |_, dx, dy| {
                let (x, y) = from.get();
                let (left, top) = (x.min(x + dx), y.min(y + dy));
                let (w, h) = (dx.abs(), dy.abs());
                if !me.0.band.is_visible() && w.max(h) < 5.0 {
                    return;
                }
                me.0.band.set_size_request(w as i32, h as i32);
                me.0.layer.move_(&me.0.band, left, top);
                me.0.band.set_visible(true);
                let area = gtk4::graphene::Rect::new(left as f32, top as f32, w as f32, h as f32);
                let touched: HashSet<String> = me
                    .0
                    .tiles
                    .borrow()
                    .iter()
                    .filter(|t| t.root.compute_bounds(&me.0.layer).is_some_and(|b| b.intersection(&area).is_some()))
                    .map(|t| t.entry.key.clone())
                    .collect();
                if *me.0.selected.borrow() != touched {
                    me.select(touched);
                }
            });
        }
        {
            let me = self.clone();
            band.connect_drag_end(move |_, _, _| me.0.band.set_visible(false));
        }
        self.0.layer.add_controller(band);
    }

    fn listen_drops(&self) {
        let source = gtk4::DragSource::new();
        source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK);
        {
            let me = self.clone();
            source.connect_prepare(move |source, x, y| {
                let key = me.icon_at(x, y)?;
                if !me.0.selected.borrow().contains(&key) {
                    me.select([key.clone()]);
                }
                me.0.dragging.set(Some(me.cell_at(x, y)));
                if let Some(t) = me.0.tiles.borrow().iter().find(|t| t.entry.key == key) {
                    let picture = gtk4::WidgetPaintable::new(Some(&t.root));
                    source.set_icon(Some(&picture), t.root.width() / 2, t.root.height() / 3);
                }
                let files: Vec<gio::File> = me.chosen().iter().map(|e| gio::File::for_path(&e.path)).collect();
                Some(gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()))
            });
        }
        {
            let me = self.clone();
            source.connect_drag_end(move |_, _, _| me.0.dragging.set(None));
        }
        self.0.layer.add_controller(source);

        let target = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK,
        );
        let me = self.clone();
        target.connect_drop(move |_, value, x, y| {
            let Ok(list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let files: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            // Onto a folder, or onto an application that can open them
            let onto = me.icon_at(x, y).filter(|k| !me.0.selected.borrow().contains(k) || me.0.dragging.get().is_none());
            let onto = onto.and_then(|k| me.entry(&k));
            match (onto, me.0.dragging.get()) {
                (Some(e), inside) if e.is_dir => {
                    if inside.is_some() {
                        transfer(&me.0.notifs, "move", &files, &e.path);
                    } else {
                        me.ask_what_to_do(files, e.path, x as i32, y as i32);
                    }
                }
                (Some(e), _) if program_of(&e).is_some_and(|a| a.takes_files()) && !files.iter().any(|f| is_launcher(f)) => {
                    if let Some(app) = program_of(&e) {
                        app.launch_with(&files);
                    }
                }
                (_, Some(from)) => me.move_by(from, me.cell_at(x, y)),
                _ => me.ask_what_to_do(files, me.0.folder.clone(), x as i32, y as i32),
            }
            true
        });
        self.0.layer.add_controller(target);
    }

    /// Moves the selected icons as much as the pointer moved, and leaves all of them fixed.
    fn move_by(&self, from: Place, to: Place) {
        let by = (to.0 - from.0, to.1 - from.1);
        if by == (0, 0) {
            return;
        }
        let (cols, rows) = self.grid();
        {
            let selected = self.0.selected.borrow();
            let tiles = self.0.tiles.borrow();
            let mut s = self.0.state.borrow_mut();
            let places = &mut s.config.desktop_icon_places;
            places.clear();
            for t in tiles.iter() {
                let (c, r) = t.place.get();
                let moved = selected.contains(&t.entry.key);
                let place = if moved { ((c + by.0).clamp(0, cols - 1), (r + by.1).clamp(0, rows - 1)) } else { (c, r) };
                places.insert(t.entry.key.clone(), place);
            }
            // Whoever was there gives way
            for t in tiles.iter().filter(|t| !selected.contains(&t.entry.key)) {
                let taken = tiles.iter().any(|m| selected.contains(&m.entry.key) && places[&m.entry.key] == places[&t.entry.key]);
                if taken {
                    places.remove(&t.entry.key);
                }
            }
        }
        self.arrange();
        self.remember();
    }

    /// Saves where everything is now.
    fn remember(&self) {
        let places = self.0.tiles.borrow().iter().map(|t| (t.entry.key.clone(), t.place.get())).collect();
        self.0.state.borrow_mut().config.desktop_icon_places = places;
        schedule_config_save(&self.0.state);
    }

    fn ask_what_to_do(&self, files: Vec<PathBuf>, to: PathBuf, x: i32, y: i32) {
        let title = match files.as_slice() {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            many => format!("{} elementos", many.len()),
        };
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "document-import".into(), title, subtitle: None },
            ContextMenuEntry::Separator,
        ];
        for (how, icon, label) in
            [("move", "edit-cut", "Mover aquí"), ("copy", "edit-copy", "Copiar aquí"), ("link", "edit-link", "Enlazar aquí")]
        {
            let (files, to, notifs) = (files.clone(), to.clone(), self.0.notifs.clone());
            entries.push(item(icon, label, move || transfer(&notifs, how, &files, &to)));
        }
        entries.push(item("dialog-cancel", "Cancelar", || {}));
        self.0.menu.show_at(x, y, false, entries);
    }

    // ------------------------------------------------------------- keyboard

    fn listen_keys(&self) {
        let keys = gtk4::EventControllerKey::new();
        let me = self.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    for e in me.chosen() {
                        me.open(&e.key);
                    }
                }
                gdk::Key::Delete => me.trash(),
                gdk::Key::F2 => {
                    if let [one] = me.chosen().as_slice() {
                        me.rename(&one.key);
                    }
                }
                gdk::Key::F5 => me.read_soon(),
                gdk::Key::Escape => me.select([]),
                gdk::Key::a if ctrl => me.select(me.0.tiles.borrow().iter().map(|t| t.entry.key.clone()).collect::<Vec<_>>()),
                gdk::Key::c if ctrl => me.copy(false),
                gdk::Key::x if ctrl => me.copy(true),
                gdk::Key::v if ctrl => me.paste(),
                gdk::Key::Left => me.walk((-1, 0)),
                gdk::Key::Right => me.walk((1, 0)),
                gdk::Key::Up => me.walk((0, -1)),
                gdk::Key::Down => me.walk((0, 1)),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.0.layer.add_controller(keys);
    }

    /// To the closest icon in that direction.
    fn walk(&self, (dx, dy): Place) {
        let next = {
            let tiles = self.0.tiles.borrow();
            let selected = self.0.selected.borrow();
            let Some(from) = tiles.iter().find(|t| selected.contains(&t.entry.key)).map(|t| t.place.get()) else {
                drop(selected);
                let first = tiles.iter().min_by_key(|t| t.place.get()).map(|t| t.entry.key.clone());
                drop(tiles);
                return self.select(first);
            };
            tiles
                .iter()
                .filter_map(|t| {
                    let (c, r) = t.place.get();
                    let (ahead, aside) = ((c - from.0) * dx + (r - from.1) * dy, ((c - from.0) * dy + (r - from.1) * dx).abs());
                    (ahead > 0).then_some((ahead + 3 * aside, t.entry.key.clone()))
                })
                .min()
                .map(|(_, k)| k)
        };
        if next.is_some() {
            self.select(next);
        }
    }

    // -------------------------------------------------------------- actions

    fn open(&self, key: &str) {
        let Some(e) = self.entry(key) else {
            return;
        };
        if e.is_dir {
            apps::show_folder(&e.path.to_string_lossy());
        } else if let Some(app) = program_of(&e).filter(|_| is_trusted(&e.path)) {
            app.launch();
        } else if is_launcher(&e.path) {
            // KDE asks whether to trust it
            apps::run_command("kioclient", &["exec", &gio::File::for_path(&e.path).uri()]);
        } else {
            apps::open_uri(&gio::File::for_path(&e.path).uri());
        }
    }

    fn trash(&self) {
        for e in self.chosen() {
            let notifs = self.0.notifs.clone();
            glib::spawn_future_local(async move {
                let file = gio::File::for_path(&e.path);
                if let Err(error) = file.trash_future(glib::Priority::DEFAULT).await {
                    let notice = Notice {
                        app_name: "Escritorio".into(),
                        icon: "user-trash".into(),
                        summary: format!("No se pudo mover {} a la papelera", e.name),
                        body: error.message().to_string(),
                        ..Default::default()
                    };
                    notifs.tell(notice, |_| {});
                }
            });
        }
    }

    fn copy(&self, cut: bool) {
        let files: Vec<gio::File> = self.chosen().iter().map(|e| gio::File::for_path(&e.path)).collect();
        if files.is_empty() {
            return;
        }
        let list = gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value());
        let how = gdk::ContentProvider::for_bytes(CUT, &glib::Bytes::from_static(if cut { b"1" } else { b"0" }));
        let _ = self.0.layer.clipboard().set_content(Some(&gdk::ContentProvider::new_union(&[list, how])));
    }

    pub fn paste(&self) {
        let (board, to, notifs) = (self.0.layer.clipboard(), self.0.folder.clone(), self.0.notifs.clone());
        glib::spawn_future_local(async move {
            let cut = match board.read_future(&[CUT], glib::Priority::DEFAULT).await {
                Ok((stream, _)) => stream.read_bytes_future(1, glib::Priority::DEFAULT).await.is_ok_and(|b| b.as_ref() == b"1"),
                Err(_) => false,
            };
            let Ok(value) = board.read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT).await else {
                return;
            };
            if let Ok(list) = value.get::<gdk::FileList>() {
                let files: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
                transfer(&notifs, if cut { "move" } else { "copy" }, &files, &to);
            }
        });
    }

    pub fn new_folder(&self) {
        let free = (0..)
            .map(|n| if n == 0 { "Carpeta nueva".to_string() } else { format!("Carpeta nueva {n}") })
            .find(|name| !self.0.folder.join(name).exists());
        let Some(name) = free.filter(|n| std::fs::create_dir(self.0.folder.join(n)).is_ok()) else {
            return;
        };
        // Once it is on screen, asks for its name
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(600), move || {
            if me.entry(&name).is_some() {
                me.select([name.clone()]);
                me.rename(&name);
            }
        });
    }

    /// Forgets the places the user chose.
    pub fn tidy(&self) {
        self.0.state.borrow_mut().config.desktop_icon_places.clear();
        self.arrange();
        schedule_config_save(&self.0.state);
    }

    pub fn open_folder(&self) {
        apps::show_folder(&self.0.folder.to_string_lossy());
    }

    pub fn is_on(&self) -> bool {
        self.0.monitor.borrow().is_some()
    }

    fn rename(&self, key: &str) {
        let Some(e) = self.entry(key).filter(can_rename) else {
            return;
        };
        // A launcher shows the name it has inside
        let launcher = is_launcher(&e.path);
        let old = if launcher { e.name.clone() } else { e.key.clone() };
        let (x, y, w) = {
            let tiles = self.0.tiles.borrow();
            let Some(b) = tiles.iter().find(|t| t.entry.key == key).and_then(|t| t.label.compute_bounds(&self.0.layer)) else {
                return;
            };
            (b.x() as f64, b.y() as f64, b.width() as i32)
        };
        let field = gtk4::Entry::new();
        field.add_css_class("desk-rename");
        field.set_text(&old);
        field.set_size_request(w.max(150), -1);
        let Some(window) = self.field_window((x - (150 - w).max(0) as f64 / 2.0).max(4.0) as i32, y as i32) else {
            return;
        };
        window.set_child(Some(&field));
        window.present();
        field.grab_focus();
        // Without the extension, like file managers do
        let stem = if e.is_dir || launcher { None } else { old.rfind('.').filter(|i| *i > 0) };
        field.select_region(0, stem.map_or(-1, |i| old[..i].chars().count() as i32));

        let done = Rc::new(Cell::new(false));
        let me = self.clone();
        let finish = Rc::new(move |field: &gtk4::Entry, save: bool| {
            if done.replace(true) {
                return;
            }
            let name = field.text().trim().to_string();
            if !save || name.is_empty() || name == old {
                // Nothing to do
            } else if launcher {
                let _ = apps::rename_launcher(&e.path, &name);
            } else if !name.contains('/') {
                let to = e.path.with_file_name(&name);
                // Never over another one
                if !to.exists() && std::fs::rename(&e.path, &to).is_ok() {
                    let mut s = me.0.state.borrow_mut();
                    if let Some(place) = s.config.desktop_icon_places.remove(&e.key) {
                        s.config.desktop_icon_places.insert(name, place);
                    }
                }
            }
            // Later: GTK is still in the middle of an event of the field
            let window = field.root().and_downcast::<gtk4::Window>();
            glib::idle_add_local_once(move || {
                if let Some(w) = window {
                    GtkWindowExt::set_focus(&w, None::<&gtk4::Widget>);
                    w.destroy();
                }
            });
        });
        field.connect_activate({
            let finish = finish.clone();
            move |f| finish(f, true)
        });
        {
            // A click somewhere else also accepts it
            let (finish, f) = (finish.clone(), field.downgrade());
            let had_focus = Cell::new(false);
            window.connect_is_active_notify(move |w| {
                if w.is_active() {
                    had_focus.set(true);
                } else if had_focus.get() {
                    if let Some(f) = f.upgrade() {
                        finish(&f, true);
                    }
                }
            });
        }
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let f = field.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(f) = f.upgrade() {
                    finish(&f, false);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        field.add_controller(keys);
    }

    /// Small window over the desktop that takes the keyboard: the desktop itself only gets it with a
    /// click, and the name may be asked for from the menu.
    fn field_window(&self, x: i32, y: i32) -> Option<gtk4::Window> {
        let desktop = self.0.layer.root().and_downcast::<gtk4::Window>()?;
        let window = gtk4::Window::builder().decorated(false).resizable(false).title("MiauShell Nombre").build();
        window.set_application(desktop.application().as_ref());
        window.add_css_class("transparent-window");
        if desktop.is_layer_window() {
            window.init_layer_shell();
            window.set_monitor(desktop.monitor().as_ref());
            window.set_namespace(Some("miau-rename"));
            window.set_layer(Layer::Overlay);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
            window.set_exclusive_zone(-1);
            window.set_margin(Edge::Left, x);
            window.set_margin(Edge::Top, y);
            window.set_keyboard_mode(KeyboardMode::Exclusive);
        }
        Some(window)
    }

    fn icon_menu(&self, key: &str, x: i32, y: i32) {
        let (Some(e), chosen) = (self.entry(key), self.chosen()) else {
            return;
        };
        let several = chosen.len() > 1;
        let title = if several { format!("{} elementos", chosen.len()) } else { e.name.clone() };
        let kind = gio::content_type_get_description(&e.kind).to_string();
        let mut entries = vec![
            ContextMenuEntry::Header {
                icon: known_icon(&e.icons),
                title,
                subtitle: (!several).then_some(kind),
            },
            ContextMenuEntry::Separator,
        ];
        {
            let me = self.clone();
            entries.push(item("document-open", "Abrir", move || {
                for e in me.chosen() {
                    me.open(&e.key);
                }
            }));
        }
        if let Some(app) = program_of(&e).filter(|_| !several) {
            entries.extend(app_actions(&app));
        } else if !e.is_dir {
            let (me, kind) = (self.clone(), e.kind.clone());
            entries.push(ContextMenuEntry::Submenu {
                icon: "document-open-with".into(),
                label: "Abrir con…".into(),
                on_click: Box::new(move || me.open_with_menu(&kind, x, y)),
            });
        }
        entries.push(ContextMenuEntry::Separator);
        let add = |icon: &str, label: &str, run: fn(&Self)| {
            let me = self.clone();
            item(icon, label, move || run(&me))
        };
        entries.push(add("edit-cut", "Cortar", |me| me.copy(true)));
        entries.push(add("edit-copy", "Copiar", |me| me.copy(false)));
        if !several && can_rename(&e) {
            let (me, key) = (self.clone(), key.to_string());
            entries.push(item("edit-rename", "Cambiar nombre", move || me.rename(&key)));
        }
        entries.push(ContextMenuEntry::Separator);
        entries.push(add("documentinfo", "Propiedades", |me| {
            let uris = me.chosen().iter().map(|e| gio::File::for_path(&e.path).uri().to_string()).collect();
            apps::show_properties(uris);
        }));
        let me = self.clone();
        entries.push(ContextMenuEntry::Action {
            icon: "user-trash".into(),
            label: "Mover a la papelera".into(),
            destructive: true,
            on_click: Box::new(move || me.trash()),
        });
        self.0.menu.show_at(x, y, false, entries);
    }

    fn open_with_menu(&self, kind: &str, x: i32, y: i32) {
        let mut entries = vec![
            ContextMenuEntry::Header {
                icon: "document-open-with".into(),
                title: "Abrir con".into(),
                subtitle: Some(gio::content_type_get_description(kind).to_string()),
            },
            ContextMenuEntry::Separator,
        ];
        let programs: Vec<DesktopApp> = {
            let s = self.0.state.borrow();
            let ids = gio::AppInfo::all_for_type(kind).into_iter().filter_map(|a| a.id());
            ids.filter_map(|id| s.app_by_id(&id).cloned()).take(9).collect()
        };
        if programs.is_empty() {
            entries.push(item("dialog-information", "Ninguna aplicación lo abre", || {}));
        }
        for app in programs {
            let me = self.clone();
            entries.push(item(&app.icon.clone(), &app.name.clone(), move || {
                let files: Vec<PathBuf> = me.chosen().into_iter().map(|e| e.path).collect();
                app.launch_with(&files);
            }));
        }
        self.0.menu.show_at(x, y, false, entries);
    }
}

pub fn item(icon: &str, label: &str, run: impl Fn() + 'static) -> ContextMenuEntry {
    ContextMenuEntry::Action { icon: icon.into(), label: label.into(), destructive: false, on_click: Box::new(run) }
}

/// Size of the space of each icon.
fn cell(icon: i32) -> (i32, i32) {
    (icon + 52, icon + 50)
}

/// Copies, moves or links `files` into a folder.
fn transfer(notifs: &NotificationCenter, how: &'static str, files: &[PathBuf], to: &Path) {
    let files = files.iter().filter(|f| f.parent() != Some(to) || how == "copy");
    let (here, others): (Vec<PathBuf>, Vec<PathBuf>) = files.cloned().partition(|f| f.parent() == Some(to));
    if how == "link" {
        for f in others {
            if let Some(name) = f.file_name() {
                let _ = std::os::unix::fs::symlink(&f, to.join(name));
            }
        }
        return;
    }
    // In the folder where it already is, it needs another name
    for f in here {
        let copy = copy_name(&f, |p| p.exists());
        jobs::transfer(notifs, how, vec![f], vec![copy], to.to_path_buf());
    }
    if !others.is_empty() {
        let targets = others.iter().filter_map(|f| Some(to.join(f.file_name()?))).collect();
        jobs::transfer(notifs, how, others, targets, to.to_path_buf());
    }
}

/// "Notas (copia).txt", "Notas (copia 2).txt"...
fn copy_name(path: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let text = |t: Option<&std::ffi::OsStr>| t.map(|t| t.to_string_lossy().into_owned());
    let stem = text(path.file_stem()).unwrap_or_default();
    let extension = text(path.extension()).map(|e| format!(".{e}")).unwrap_or_default();
    (1..)
        .map(|n| if n == 1 { format!("{stem} (copia){extension}") } else { format!("{stem} (copia {n}){extension}") })
        .map(|name| path.with_file_name(name))
        .find(|p| !exists(p))
        .unwrap_or_else(|| path.to_path_buf())
}

/// The application behind a `.desktop` file.
fn program_of(e: &Entry) -> Option<DesktopApp> {
    is_launcher(&e.path).then(|| apps::read_launcher(&e.path))?
}

fn is_launcher(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "desktop")
}

/// Whether the user (or the system) has already said that this launcher can run.
fn is_trusted(path: &Path) -> bool {
    let runs = std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
    let real = path.canonicalize().unwrap_or_default();
    runs || real.starts_with("/usr") || dirs::data_local_dir().is_some_and(|d| real.starts_with(d.join("applications")))
}

/// Not the links to the launcher of an installed application: its name would change everywhere.
fn can_rename(e: &Entry) -> bool {
    !(e.is_link && is_launcher(&e.path))
}

/// The first icon that the theme has.
fn known_icon(names: &[String]) -> String {
    let theme = gdk::Display::default().map(|d| gtk4::IconTheme::for_display(&d));
    names
        .iter()
        .find(|n| n.starts_with('/') || theme.as_ref().is_some_and(|t| t.has_icon(n)))
        .or(names.first())
        .cloned()
        .unwrap_or_else(|| "text-x-generic".into())
}

/// Shows the picture itself, or the preview the file manager made, once it has been read.
fn preview(e: &Entry, img: &gtk4::Image, size: i32) {
    let own = matches!(e.kind.as_str(), "image/png" | "image/jpeg" | "image/webp");
    let made_by_others = e.kind.starts_with("video/") || e.kind.starts_with("image/") || e.kind == "application/pdf";
    if !own && !made_by_others {
        return;
    }
    let (path, img) = (e.path.clone(), img.downgrade());
    glib::spawn_future_local(async move {
        let mut candidates = Vec::new();
        if own {
            candidates.push(path.clone());
        } else if let Some(name) = glib::compute_checksum_for_string(glib::ChecksumType::Md5, &gio::File::for_path(&path).uri()) {
            let folder = dirs::cache_dir().unwrap_or_default().join("thumbnails");
            candidates.extend(["large", "normal", "x-large"].map(|s| folder.join(s).join(format!("{name}.png"))));
        }
        for file in candidates {
            if let Some(picture) = icons::small_picture(file, size).await {
                if let Some(img) = img.upgrade() {
                    img.set_paintable(Some(&picture));
                }
                return;
            }
        }
    });
}

fn read_folder(folder: &Path) -> Vec<Entry> {
    let wanted = "standard::name,standard::display-name,standard::is-hidden,standard::is-symlink,standard::icon,standard::content-type,standard::type,time::modified";
    let Ok(files) = gio::File::for_path(folder).enumerate_children(wanted, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE) else {
        return Vec::new();
    };
    let mut found: Vec<Entry> = files
        .flatten()
        .filter(|i| !i.is_hidden())
        .map(|info| {
            let path = folder.join(info.name());
            let key = info.name().to_string_lossy().into_owned();
            let mut name = info.display_name().to_string();
            let themed = info.icon().and_downcast::<gio::ThemedIcon>();
            let mut icons: Vec<String> = themed.map(|t| t.names().iter().map(|n| n.to_string()).collect()).unwrap_or_default();
            if is_launcher(&path) {
                let (own_name, icon) = apps::launcher_face(&path);
                name = own_name.unwrap_or(name);
                icons.splice(0..0, icon);
            }
            Entry {
                is_dir: info.file_type() == gio::FileType::Directory,
                is_link: info.is_symlink(),
                kind: info.content_type().map(|c| c.to_string()).unwrap_or_default(),
                // Only matters for the preview: a file being written changes all the time
                changed: info.modification_date_time().filter(|_| info.content_type().is_some_and(|c| c.starts_with("image/"))).map_or(0, |t| t.to_unix() as u64),
                path,
                key,
                name,
                icons,
            }
        })
        .collect();
    found.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    found
}

/// Where each icon goes: in the place saved for it, or in the first free one from the top of the first
/// column. If its place is taken or covered, in the closest one.
fn place_all(keys: &[&str], saved: &HashMap<String, Place>, (cols, rows): Place, covered: &HashSet<Place>) -> Vec<Place> {
    let mut taken = covered.clone();
    let mut places: Vec<Option<Place>> = keys
        .iter()
        .map(|k| {
            let p = *saved.get(*k)?;
            ((0..cols).contains(&p.0) && (0..rows).contains(&p.1) && taken.insert(p)).then_some(p)
        })
        .collect();
    for (key, place) in keys.iter().zip(&mut places) {
        if place.is_some() {
            continue;
        }
        let free = (0..cols).flat_map(|c| (0..rows).map(move |r| (c, r))).filter(|p| !taken.contains(p));
        let best = match saved.get(*key) {
            Some(wish) => free.min_by_key(|p| (p.0 - wish.0).pow(2) + (p.1 - wish.1).pow(2)),
            None => free.min(),
        };
        // More files than places: the last ones pile up in the corner
        let p = best.unwrap_or((cols - 1, rows - 1));
        taken.insert(p);
        *place = Some(p);
    }
    places.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_fill_columns_around_the_widgets() {
        let none = HashMap::new();
        let covered = HashSet::from([(0, 1)]);
        assert_eq!(place_all(&["a", "b", "c"], &none, (3, 2), &covered), [(0, 0), (1, 0), (1, 1)]);
    }

    #[test]
    fn saved_places_win() {
        let saved = HashMap::from([("b".to_string(), (0, 0)), ("c".to_string(), (0, 0)), ("d".to_string(), (9, 9))]);
        let p = place_all(&["a", "b", "c", "d"], &saved, (3, 2), &HashSet::new());
        // "c" wanted a taken place, and "d" one that is not there with this screen
        assert_eq!(p, [(0, 1), (0, 0), (1, 0), (2, 1)]);
    }

    #[test]
    fn copies_get_another_name() {
        let taken = ["/d/Notas (copia).txt"];
        let name = |p: &str| copy_name(Path::new(p), |c| taken.contains(&&*c.to_string_lossy()));
        assert_eq!(name("/d/Notas.txt"), Path::new("/d/Notas (copia 2).txt"));
        assert_eq!(name("/d/Fotos"), Path::new("/d/Fotos (copia)"));
    }

    #[test]
    fn more_files_than_places() {
        assert_eq!(place_all(&["a", "b", "c"], &HashMap::new(), (1, 2), &HashSet::new()), [(0, 0), (0, 1), (0, 1)]);
    }
}
