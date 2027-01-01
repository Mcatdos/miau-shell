//! The files of the desktop folder, as icons over the wallpaper.

use crate::apps::{self, DesktopApp};
use crate::context_menu::{app_actions, ContextMenuEntry, GlassContextMenu};
use crate::flock::{self, Flock, Wobble};
use crate::icons;
use crate::jobs;
use crate::magnet::{Dots, Field, Names, Pattern, Wheel};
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

/// Left and top side of an icon on the screen.
type Place = (i32, i32);

/// The dots the icons being dragged are stopping at.
struct Magnet {
    pattern: Pattern,
    dots: Dots,
    /// Each icon and where it would stay, the one under the pointer first.
    places: Vec<(String, Place)>,
}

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
    /// The trash, from a file that points to it as the ones of KDE.
    is_bin: bool,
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
    /// Being dragged: the point where they were taken.
    dragging: Cell<Option<Place>>,
    /// Where the pointer is meanwhile, if it is over the desktop.
    pointer: Cell<Option<Place>>,
    /// The icon they were taken by.
    held: RefCell<String>,
    magnet: RefCell<Option<Magnet>>,
    /// The wheel or Alt asked for the dots, without Ctrl.
    asked_dots: Cell<bool>,
    alt: Cell<bool>,
    field: Field,
    names: Names,
    wheel: RefCell<Option<Wheel>>,
    keys: RefCell<Option<(gdk::Device, glib::SignalHandlerId)>>,
    /// The icons under the pointer meanwhile.
    flock: RefCell<Option<Flock>>,
    /// Identifies the last landing.
    landing: Rc<Cell<u32>>,
    /// The folder they would go into.
    over: RefCell<Option<gtk4::Box>>,
    /// Where the user last asked for a menu: what is made with it appears there.
    asked_at: Cell<Option<Place>>,
    reading: Cell<bool>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    /// Of the look of each folder, which is written inside of it.
    faces: RefCell<Vec<gio::FileMonitor>>,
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
        let (field, names) = (Field::default(), Names::default());
        layer.put(&field, 0.0, 0.0);
        layer.put(&names.root, 0.0, 0.0);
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
            pointer: Cell::new(None),
            held: RefCell::default(),
            magnet: RefCell::default(),
            asked_dots: Cell::new(false),
            alt: Cell::new(false),
            field,
            names,
            wheel: RefCell::default(),
            keys: RefCell::default(),
            flock: RefCell::default(),
            landing: Rc::default(),
            over: RefCell::default(),
            asked_at: Cell::new(None),
            reading: Cell::new(false),
            monitor: RefCell::default(),
            faces: RefCell::default(),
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
        self.leave_the_grid();
        self.0.layer.set_visible(on);
        if !on {
            self.0.monitor.take();
            self.0.faces.borrow_mut().clear();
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

    /// Until 0.33 icons were kept by column and row.
    fn leave_the_grid(&self) {
        let mut s = self.0.state.borrow_mut();
        if s.config.desktop_icon_places.is_empty() {
            return;
        }
        let size = s.config.desktop_icon_size.clamp(32, 96);
        let old = std::mem::take(&mut s.config.desktop_icon_places);
        let spots = old.into_iter().map(|(k, (c, r))| (k, (EDGE + c * (size + 52) - 7, EDGE + r * (size + 50))));
        s.config.desktop_icon_spots.extend(spots);
        drop(s);
        schedule_config_save(&self.0.state);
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
            // The ones being dragged have to be there until the end
            if me.0.dragging.get().is_some() {
                me.read_soon();
            } else if !same && me.0.monitor.borrow().is_some() {
                me.watch_faces(&entries);
                me.show(entries);
            }
        });
    }

    /// The file manager writes the icon of a folder inside of it, and this folder does not notice.
    fn watch_faces(&self, entries: &[Entry]) {
        let folders = entries.iter().filter(|e| e.is_dir).take(200);
        let watched = folders.filter_map(|e| {
            let file = gio::File::for_path(e.path.join(".directory"));
            let m = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE).ok()?;
            let me = self.clone();
            m.connect_changed(move |_, _, _, _| me.read_soon());
            Some(m)
        });
        let mut watched: Vec<gio::FileMonitor> = watched.collect();
        if entries.iter().any(|e| e.is_bin) {
            let _ = std::fs::create_dir_all(bin_folder());
            if let Ok(m) = gio::File::for_path(bin_folder()).monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                let me = self.clone();
                m.connect_changed(move |_, _, _, _| me.read_soon());
                watched.push(m);
            }
        }
        *self.0.faces.borrow_mut() = watched;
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
            root.set_size_request(tile_w(cell_w), -1);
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
            // A name cut in two is not another word
            let whole = gtk4::pango::AttrList::new();
            whole.insert(gtk4::pango::AttrInt::new_insert_hyphens(false));
            label.set_attributes(Some(&whole));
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

    fn area(&self) -> Area {
        let (cell_w, cell_h) = cell(self.icon_size());
        let s = self.0.state.borrow();
        let widgets = s.config.desktop_widgets.iter().map(|w| (w.x as i32, w.y as i32, w.w, w.h)).collect();
        Area { size: (s.screen_w as i32, s.screen_h as i32 - s.dock_reserved_bottom), cell: (cell_w, cell_h), widgets }
    }

    /// Puts each icon in its place: the one the user gave it, or the first free one.
    pub fn arrange(&self) {
        let area = self.area();
        let tiles = self.0.tiles.borrow();
        let keys: Vec<&str> = tiles.iter().map(|t| t.entry.key.as_str()).collect();
        let places = area.place_all(&keys, &self.0.state.borrow().config.desktop_icon_spots);
        let mut new = Vec::new();
        for (tile, place) in tiles.iter().zip(places) {
            tile.place.set(place);
            self.0.layer.move_(&tile.root, place.0 as f64, place.1 as f64);
            if !self.0.state.borrow().config.desktop_icon_spots.contains_key(&tile.entry.key) {
                new.push((tile.entry.key.clone(), place));
            }
        }
        // From now on it stays there, whatever comes and goes around it
        if !new.is_empty() {
            self.0.state.borrow_mut().config.desktop_icon_spots.extend(new);
            schedule_config_save(&self.0.state);
        }
    }

    /// The icon under a point: its drawing or its name, not the empty space around.
    fn icon_at(&self, x: f64, y: f64) -> Option<String> {
        // The one on top, if there are several
        let mut under = self.0.layer.pick(x, y, gtk4::PickFlags::DEFAULT)?;
        while under.parent()? != self.0.layer {
            under = under.parent()?;
        }
        let tiles = self.0.tiles.borrow();
        tiles.iter().find(|t| t.root == under).map(|t| t.entry.key.clone())
    }

    fn select(&self, keys: impl IntoIterator<Item = String>) {
        *self.0.selected.borrow_mut() = keys.into_iter().collect();
        self.paint_selection();
    }

    fn paint_selection(&self) {
        let selected = self.0.selected.borrow();
        for t in self.0.tiles.borrow().iter() {
            let on = selected.contains(&t.entry.key);
            if on {
                t.root.add_css_class("desk-selected");
            } else {
                t.root.remove_css_class("desk-selected");
            }
            // Alone, its whole name can be read
            t.label.set_lines(if on && selected.len() == 1 { 6 } else { 2 });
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
        let pressed: Rc<RefCell<Option<(String, f64, f64)>>> = Rc::default();
        {
            let (me, pressed) = (self.clone(), pressed.clone());
            click.connect_pressed(move |g, times, x, y| {
                let on = me.icon_at(x, y);
                *pressed.borrow_mut() = on.clone().map(|k| (k, x, y));
                me.0.layer.grab_focus();
                me.0.asked_at.set(None);
                if g.current_button() == gdk::BUTTON_SECONDARY {
                    me.0.asked_at.set(Some((x as i32, y as i32)));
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
            // One of several selected: letting go without dragging leaves only that one. This also comes
            // at the end of the rectangle that selects them, and then all of them have to stay
            let me = self.clone();
            click.connect_released(move |g, times, x, y| {
                let plain = !g.current_event_state().intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK);
                let here = pressed.take().filter(|(_, px, py)| (x - px).hypot(y - py) < 5.0);
                if g.current_button() == gdk::BUTTON_PRIMARY && plain && times == 1 && me.0.selected.borrow().len() > 1 {
                    if let Some((key, _, _)) = here {
                        me.select([key]);
                    }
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
                    // With Ctrl, the click has just taken it out of the others
                    let together = source.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
                    let others = if together { me.0.selected.borrow().clone() } else { HashSet::new() };
                    me.select(others.into_iter().chain([key.clone()]));
                }
                me.0.held.replace(key);
                me.0.dragging.set(Some(pixel(x, y)));
                source.set_icon(None::<&gdk::Paintable>, 0, 0);
                let files: Vec<gio::File> = me.chosen().iter().map(|e| gio::File::for_path(&e.path)).collect();
                Some(gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()))
            });
        }
        {
            let me = self.clone();
            source.connect_drag_begin(move |_, drag| me.lift(drag));
        }
        {
            let me = self.clone();
            source.connect_drag_end(move |_, _, _| me.let_go());
        }
        self.0.layer.add_controller(source);

        let target = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE | gdk::DragAction::LINK,
        );
        {
            let me = self.clone();
            target.connect_motion(move |_, x, y| {
                if let Some(flock) = me.0.flock.borrow().as_ref() {
                    flock.follow(x, y);
                }
                me.0.pointer.set(Some(pixel(x, y)));
                me.pull();
                me.light_up(me.target_at(x, y).filter(|e| e.is_dir || e.is_bin));
                if me.0.dragging.get().is_some() {
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::COPY
                }
            });
        }
        {
            let me = self.clone();
            target.connect_leave(move |_| {
                if let Some(flock) = me.0.flock.borrow().as_ref() {
                    flock.lose();
                }
                me.0.pointer.set(None);
                me.pull();
                me.light_up(None);
            });
        }
        let me = self.clone();
        target.connect_drop(move |_, value, x, y| {
            let Ok(list) = value.get::<gdk::FileList>() else {
                return false;
            };
            let files: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            // Onto a folder, or onto an application that can open them
            let onto = me.target_at(x, y);
            me.light_up(None);
            me.0.pointer.set(Some(pixel(x, y)));
            me.pull();
            if me.stay() {
                return true;
            }
            match (onto, me.0.dragging.get()) {
                (Some(e), _) if e.is_bin => {
                    me.nudge(&e.key);
                    // Not the trash into itself
                    me.throw_away(files.into_iter().filter(|f| *f != e.path).collect());
                }
                (Some(e), inside) if e.is_dir => {
                    me.nudge(&e.key);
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
                (_, Some(from)) => me.move_by(from, pixel(x, y)),
                _ => me.ask_what_to_do(files, me.0.folder.clone(), x as i32, y as i32),
            }
            true
        });
        self.0.layer.add_controller(target);
    }

    /// What is dragged would go into this one.
    fn target_at(&self, x: f64, y: f64) -> Option<Entry> {
        let own = self.0.dragging.get().is_some();
        // With the dots they are being put in order: beside a folder, not into it
        if own && (self.0.asked_dots.get() || self.ctrl()) {
            return None;
        }
        let found = self.icon_at(x, y).filter(|k| !own || !self.0.selected.borrow().contains(k));
        found.and_then(|k| self.entry(&k))
    }

    fn light_up(&self, folder: Option<Entry>) {
        let root = folder.and_then(|e| self.0.tiles.borrow().iter().find(|t| t.entry.key == e.key).map(|t| t.root.clone()));
        if *self.0.over.borrow() == root {
            return;
        }
        if let Some(r) = &root {
            r.add_css_class("desk-target");
        }
        if let Some(before) = self.0.over.replace(root) {
            before.remove_css_class("desk-target");
        }
    }

    /// Takes the selected icons from the desktop and hangs them from the pointer.
    fn lift(&self, drag: &gdk::Drag) {
        let Some(from) = self.0.dragging.get() else {
            return;
        };
        self.0.landing.set(self.0.landing.get().wrapping_add(1));
        let selected = self.0.selected.borrow();
        let tiles = self.0.tiles.borrow();
        let mut icons = Vec::new();
        for t in tiles.iter().filter(|t| selected.contains(&t.entry.key)) {
            let (x, y) = t.place.get();
            let (w, h) = flock::whole_size(&t.root);
            icons.push((flock::photo(&t.root), gtk4::graphene::Rect::new(x as f32, y as f32, w as f32, h as f32)));
        }
        let from = (from.0 as f64, from.1 as f64);
        let (flock, (hx, hy)) = Flock::new(icons, from);
        flock.follow(from.0, from.1);
        let show = || {
            if let Ok(icon) = gtk4::DragIcon::for_drag(drag).downcast::<gtk4::DragIcon>() {
                icon.set_child(Some(&flock));
            }
        };
        crate::state::with_gpu(&self.0.layer.display(), show);
        drag.set_hotspot(hx, hy);
        *self.0.flock.borrow_mut() = Some(flock.clone());
        let taken: Vec<gtk4::Box> = tiles.iter().filter(|t| selected.contains(&t.entry.key)).map(|t| t.root.clone()).collect();
        for t in &taken {
            t.set_can_target(false);
        }
        // Not before the others can be seen: they would disappear for an instant
        let me = self.clone();
        flock.connect_shown(move || {
            if me.0.flock.borrow().is_some() {
                // Unless they are already at the dots
                if me.0.magnet.borrow().is_none() {
                    taken.iter().for_each(|t| t.set_opacity(0.0));
                }
            }
        });
        drop(tiles);
        drop(selected);
        self.0.pointer.set(Some((from.0 as i32, from.1 as i32)));
        self.listen_dots();
    }

    // ----------------------------------------------------------------- dots

    /// Ctrl, Alt and the wheel, until they are let go.
    fn listen_dots(&self) {
        self.0.asked_dots.set(false);
        let me = self.clone();
        self.0.wheel.replace(Some(Wheel::listen(move |by| me.turn(by))));
        if let Some(keyboard) = self.0.layer.display().default_seat().and_then(|s| s.keyboard()) {
            let me = self.clone();
            let id = keyboard.connect_notify_local(Some("modifier-state"), move |_, _| me.keys_changed());
            self.0.keys.replace(Some((keyboard, id)));
        }
        self.0.alt.set(self.holds(gdk::ModifierType::ALT_MASK));
        self.pull();
    }

    fn holds(&self, key: gdk::ModifierType) -> bool {
        self.0.keys.borrow().as_ref().is_some_and(|(k, _)| k.property::<gdk::ModifierType>("modifier-state").contains(key))
    }

    fn ctrl(&self) -> bool {
        self.holds(gdk::ModifierType::CONTROL_MASK)
    }

    fn keys_changed(&self) {
        let alt = self.holds(gdk::ModifierType::ALT_MASK);
        if alt && !self.0.alt.replace(alt) {
            self.turn(1);
        }
        self.0.alt.set(alt);
        self.pull();
    }

    /// Another pattern. If there were no dots yet, the first time only shows them.
    fn turn(&self, by: i32) {
        if self.0.pointer.get().is_none() || self.0.dragging.get().is_none() {
            return;
        }
        if self.0.magnet.borrow().is_none() {
            self.0.asked_dots.set(true);
        } else {
            {
                let c = &mut self.0.state.borrow_mut().config;
                c.desktop_pattern = c.desktop_pattern.step(by);
            }
            schedule_config_save(&self.0.state);
        }
        self.pull();
    }

    /// Takes the icons to the closest dots, or back to the pointer if there should be none.
    fn pull(&self) {
        let (always, pattern) = {
            let c = &self.0.state.borrow().config;
            (c.desktop_snap, c.desktop_pattern)
        };
        let wanted = self.0.asked_dots.get() || self.ctrl() != always;
        let (Some(from), Some(to), true) = (self.0.dragging.get(), self.0.pointer.get(), wanted) else {
            return self.release();
        };
        if self.target_at(to.0 as f64, to.1 as f64).is_some_and(|e| e.is_dir || e.is_bin || is_launcher(&e.path)) {
            return self.release();
        }
        let area = self.area();
        let selected = self.0.selected.borrow();
        let tiles = self.0.tiles.borrow();
        let (mut moving, others): (Vec<&Tile>, Vec<&Tile>) = tiles.iter().partition(|t| selected.contains(&t.entry.key));
        // The one under the pointer chooses first, and then the ones closest to it
        let middle = moving.iter().find(|t| t.entry.key == *self.0.held.borrow()).map_or((0, 0), |t| t.place.get());
        moving.sort_by_key(|t| distance(t.place.get(), middle));
        let hanging: Vec<Place> = moving.iter().map(|t| t.place.get()).map(|p| (p.0 + to.0 - from.0, p.1 + to.1 - from.1)).collect();
        let others: Vec<Place> = others.iter().map(|t| t.place.get()).collect();
        let mut magnet = self.0.magnet.borrow_mut();
        let first = magnet.is_none();
        let dots = match magnet.take() {
            Some(m) if m.pattern == pattern => (m.dots, Some(m.places)),
            old => (area.dots(pattern), old.map(|m| m.places)),
        };
        let (dots, before) = dots;
        let to = area.stick(&dots, &hanging, &others);
        let places: Vec<(String, Place)> = moving.iter().map(|t| t.entry.key.clone()).zip(to.iter().copied()).collect();
        let same = before.as_ref() == Some(&places);
        // The middle of the picture of an icon
        let half = (tile_w(area.cell.0) / 2, 5 + self.icon_size() / 2);
        let middle = |p: &Place| (p.0 + half.0, p.1 + half.1);
        let another = self.0.names.light(pattern);
        if !same || another {
            let free = dots.places.iter().filter(|p| !to.contains(p) && area.has_room(**p, &others, dots.room));
            self.0.field.show(free.map(middle), to.iter().map(middle));
        }
        *magnet = Some(Magnet { pattern, dots, places });
        drop(magnet);
        if same {
            return;
        }
        if first {
            if let Some(flock) = self.0.flock.borrow().as_ref() {
                // Nothing at all would not be sent to the screen, and they would still be seen
                flock.set_opacity(0.01);
            }
        }
        let steps = moving.iter().zip(&hanging).zip(&to).map(|((t, hangs), to)| {
            let (x, y) = self.0.layer.child_position(&t.root);
            t.root.set_opacity(1.0);
            (t.root.clone().upcast(), if first { *hangs } else { pixel(x, y) }, *to)
        });
        flock::glide(&self.0.layer, steps.collect(), 110, &self.0.landing);
        if let Some(at) = to.first() {
            self.name_dots(*at);
        }
    }

    /// The names of the patterns, over the icon that is at `at`.
    fn name_dots(&self, at: Place) {
        let names = &self.0.names.root;
        names.set_visible(true);
        names.insert_before(&self.0.layer, None::<&gtk4::Widget>);
        let (_, size) = names.preferred_size();
        let screen = self.area().size;
        let x = (at.0 + (tile_w(cell(self.icon_size()).0) - size.width()) / 2).clamp(8, (screen.0 - size.width() - 8).max(8));
        let above = at.1 - size.height() - 12;
        let y = if above >= 8 { above } else { at.1 + cell(self.icon_size()).1 };
        self.0.layer.move_(names, x as f64, y as f64);
    }

    /// No dots: they hang from the pointer again.
    fn release(&self) {
        let Some(magnet) = self.0.magnet.take() else {
            return;
        };
        self.hide_dots();
        self.0.landing.set(self.0.landing.get().wrapping_add(1));
        for t in self.0.tiles.borrow().iter().filter(|t| magnet.places.iter().any(|(k, _)| *k == t.entry.key)) {
            t.root.set_opacity(0.0);
        }
        if let Some(flock) = self.0.flock.borrow().as_ref() {
            flock.set_opacity(1.0);
        }
    }

    fn hide_dots(&self) {
        self.0.field.set_visible(false);
        self.0.names.root.set_visible(false);
    }

    /// They were let go at the dots. Says if there were any.
    fn stay(&self) -> bool {
        let Some(magnet) = self.0.magnet.take() else {
            return false;
        };
        self.hide_dots();
        {
            let tiles = self.0.tiles.borrow();
            let mut s = self.0.state.borrow_mut();
            for (key, place) in magnet.places {
                if let Some(t) = tiles.iter().find(|t| t.entry.key == key) {
                    t.place.set(place);
                    t.root.insert_before(&self.0.layer, None::<&gtk4::Widget>);
                }
                s.config.desktop_icon_spots.insert(key, place);
            }
        }
        self.remember();
        true
    }

    /// The drag is over, whatever happened.
    fn let_go(&self) {
        self.0.wheel.take();
        if let Some((keyboard, id)) = self.0.keys.take() {
            keyboard.disconnect(id);
        }
        if self.0.magnet.borrow().is_some() {
            // Cancelled: back to where they were
            self.release();
            let selected = self.0.selected.borrow();
            let tiles = self.0.tiles.borrow();
            let back = tiles.iter().filter(|t| selected.contains(&t.entry.key)).map(|t| {
                let (x, y) = self.0.layer.child_position(&t.root);
                (t.root.clone().upcast(), pixel(x, y), t.place.get())
            });
            flock::glide(&self.0.layer, back.collect(), 160, &self.0.landing);
        }
        self.0.pointer.set(None);
        self.0.dragging.set(None);
        self.0.flock.borrow_mut().take();
        self.light_up(None);
        for t in self.0.tiles.borrow().iter() {
            t.root.set_opacity(1.0);
            t.root.set_can_target(true);
        }
    }

    /// Moves the selected icons as much as the pointer moved: they stay where it leaves them.
    fn move_by(&self, from: Place, to: Place) {
        let by = (to.0 - from.0, to.1 - from.1);
        let wobble = self.0.flock.borrow().as_ref().map_or(Wobble::REST, |f| f.wobble());
        let mut landing: Vec<(gtk4::Widget, (f64, f64))> = Vec::new();
        {
            let selected = self.0.selected.borrow();
            let tiles = self.0.tiles.borrow();
            let area = self.area();
            let (moving, others): (Vec<&Tile>, Vec<&Tile>) = tiles.iter().partition(|t| selected.contains(&t.entry.key));
            let from: Vec<Place> = moving.iter().map(|t| t.place.get()).collect();
            let biggest = moving.iter().map(|t| flock::whole_size(&t.root)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
            let mut places = area.shift(&from, by, biggest);
            let others: Vec<Place> = others.iter().map(|t| t.place.get()).collect();
            places = area.in_sight(places, &others);
            let mut s = self.0.state.borrow_mut();
            for (t, place) in moving.iter().zip(places) {
                t.place.set(place);
                s.config.desktop_icon_spots.insert(t.entry.key.clone(), place);
                // On top of the rest
                t.root.insert_before(&self.0.layer, None::<&gtk4::Widget>);
                landing.push((t.root.clone().upcast(), (place.0 as f64, place.1 as f64)));
            }
        }
        for (tile, _) in &landing {
            tile.set_opacity(1.0);
        }
        flock::land(&self.0.layer, landing, (to.0 as f64, to.1 as f64), wobble, &self.0.landing);
        self.remember();
    }

    /// A small jump, as an answer.
    fn nudge(&self, key: &str) {
        let tile = self.0.tiles.borrow().iter().find(|t| t.entry.key == key).map(|t| (t.root.clone(), t.place.get()));
        let Some((root, (x, y))) = tile else {
            return;
        };
        let (x, y) = (x as f64, y as f64);
        let (w, h) = flock::whole_size(&root);
        let middle = (x + w as f64 / 2.0, y + h as f64 / 2.0);
        flock::land(&self.0.layer, vec![(root.upcast(), (x, y))], middle, Wobble::pushed(), &self.0.landing);
    }

    /// Saves where everything is now.
    fn remember(&self) {
        {
            let tiles = self.0.tiles.borrow();
            let spots = &mut self.0.state.borrow_mut().config.desktop_icon_spots;
            // The ones covered by a widget keep the place the user gave them
            spots.retain(|k, _| tiles.iter().any(|t| t.entry.key == *k));
        }
        schedule_config_save(&self.0.state);
    }

    /// What is about to appear with these names goes around this point.
    fn expect(&self, names: impl Iterator<Item = String>, (x, y): Place) {
        let area = self.area();
        let first = (x - tile_w(area.cell.0) / 2, y - self.icon_size() / 2);
        let taken: Vec<Place> = self.0.tiles.borrow().iter().map(|t| t.place.get()).collect();
        let mut here = taken;
        let mut s = self.0.state.borrow_mut();
        for name in names {
            let place = area.near(first, &here);
            here.push(place);
            s.config.desktop_icon_spots.insert(name, place);
        }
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
            let (me, files, to) = (self.clone(), files.clone(), to.clone());
            entries.push(item(icon, label, move || {
                if to == me.0.folder {
                    me.expect(names_of(&files), (x, y));
                }
                transfer(&me.0.notifs, how, &files, &to);
            }));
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
                    (ahead > 8).then_some((ahead + 3 * aside, t.entry.key.clone()))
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
        if e.is_bin {
            apps::open_uri("trash:/");
        } else if e.is_dir {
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
        // The trash itself only stops being here
        let (bin, others): (Vec<Entry>, Vec<Entry>) = self.chosen().into_iter().partition(|e| e.is_bin);
        for e in bin {
            let _ = std::fs::remove_file(e.path);
        }
        self.throw_away(others.into_iter().map(|e| e.path).collect());
    }

    fn throw_away(&self, files: Vec<PathBuf>) {
        for path in files {
            let notifs = self.0.notifs.clone();
            glib::spawn_future_local(async move {
                let file = gio::File::for_path(&path);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if let Err(error) = file.trash_future(glib::Priority::DEFAULT).await {
                    let notice = Notice {
                        app_name: "Escritorio".into(),
                        icon: "user-trash".into(),
                        summary: format!("No se pudo mover {name} a la papelera"),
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
        let (board, to, me) = (self.0.layer.clipboard(), self.0.folder.clone(), self.clone());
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
                if let Some(at) = me.0.asked_at.get() {
                    me.expect(names_of(&files), at);
                }
                transfer(&me.0.notifs, if cut { "move" } else { "copy" }, &files, &to);
            }
        });
    }

    pub fn new_folder(&self) {
        if let Some(name) = self.make_folder(self.0.asked_at.get()) {
            self.name_soon(name);
        }
    }

    fn make_folder(&self, at: Option<Place>) -> Option<String> {
        let free = (0..)
            .map(|n| if n == 0 { "Carpeta nueva".to_string() } else { format!("Carpeta nueva {n}") })
            .find(|name| !self.0.folder.join(name).exists())?;
        if let Some(at) = at {
            self.expect(std::iter::once(free.clone()), at);
        }
        std::fs::create_dir(self.0.folder.join(&free)).ok()?;
        Some(free)
    }

    /// Once it is on screen, asks for its name.
    fn name_soon(&self, name: String) {
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(700), move || {
            if me.entry(&name).is_some() {
                me.select([name.clone()]);
                me.rename(&name);
            }
        });
    }

    /// Puts the selected ones in a new folder, in the place of the one that was clicked.
    fn group(&self, key: &str) {
        let files: Vec<PathBuf> = self.chosen().into_iter().map(|e| e.path).collect();
        let at = self.0.tiles.borrow().iter().find(|t| t.entry.key == key).map(|t| t.place.get());
        let Some(name) = self.make_folder(None) else {
            return;
        };
        if let Some(at) = at {
            self.0.state.borrow_mut().config.desktop_icon_spots.insert(name.clone(), at);
        }
        transfer(&self.0.notifs, "move", &files, &self.0.folder.join(&name));
        self.name_soon(name);
    }

    /// Fills the columns from the left in this order.
    fn sort_by(&self, order: Order) {
        let mut entries: Vec<Entry> = self.0.tiles.borrow().iter().map(|t| t.entry.clone()).collect();
        let about = |e: &Entry| std::fs::metadata(&e.path).ok();
        match order {
            // They are always read in this one
            Order::Name => entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase())),
            Order::Kind => entries.sort_by_cached_key(|e| (!e.is_dir, e.kind.clone(), e.name.to_lowercase())),
            Order::Date => entries.sort_by_cached_key(|e| std::cmp::Reverse(about(e).and_then(|m| m.modified().ok()))),
            Order::Size => entries.sort_by_cached_key(|e| (!e.is_dir, std::cmp::Reverse(about(e).map(|m| m.len())))),
        }
        let keys: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
        let places = self.area().place_all(&keys, &HashMap::new());
        self.go_to(keys.iter().map(|k| k.to_string()).zip(places).collect());
    }

    /// New places for some of the icons. They go there by themselves.
    fn go_to(&self, places: HashMap<String, Place>) {
        self.0.state.borrow_mut().config.desktop_icon_spots.extend(places.clone());
        let tiles = self.0.tiles.borrow();
        let moving: Vec<(gtk4::Widget, Place, Place)> = tiles
            .iter()
            .filter_map(|t| {
                let to = *places.get(&t.entry.key)?;
                Some((t.root.clone().upcast(), t.place.replace(to), to))
            })
            .collect();
        flock::glide(&self.0.layer, moving, 260, &self.0.landing);
        drop(tiles);
        self.remember();
    }

    /// The selected ones, or all of them.
    fn line_up(&self, how: Line) {
        let selected = self.0.selected.borrow().clone();
        let all = selected.len() < 2;
        let mut some: Vec<(String, Place)> = self
            .0
            .tiles
            .borrow()
            .iter()
            .filter(|t| all || selected.contains(&t.entry.key))
            .map(|t| (t.entry.key.clone(), t.place.get()))
            .collect();
        let others: Vec<Place> =
            self.0.tiles.borrow().iter().filter(|t| !all && !selected.contains(&t.entry.key)).map(|t| t.place.get()).collect();
        let area = self.area();
        match how {
            Line::Row => some.sort_by_key(|(_, p)| p.0),
            Line::Column => some.sort_by_key(|(_, p)| p.1),
            Line::Grid => some.sort_by_key(|(_, p)| *p),
        }
        let now: Vec<Place> = some.iter().map(|(_, p)| *p).collect();
        let places = match how {
            Line::Grid => area.snap(&now, &others),
            Line::Row | Line::Column => area.in_line(&now, how == Line::Row),
        };
        self.go_to(some.into_iter().map(|(k, _)| k).zip(places).collect());
    }

    pub fn align_all(&self) {
        self.select([]);
        self.line_up(Line::Grid);
    }

    pub fn sort_menu(&self) {
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "view-sort".into(), title: "Ordenar por".into(), subtitle: None },
            ContextMenuEntry::Separator,
        ];
        for (icon, label, order) in [
            ("sort-name", "Nombre", Order::Name),
            ("application-x-zerosize", "Tipo", Order::Kind),
            ("view-calendar", "Fecha, lo más nuevo primero", Order::Date),
            ("drive-harddisk", "Tamaño", Order::Size),
        ] {
            let me = self.clone();
            entries.push(item(icon, label, move || me.sort_by(order)));
        }
        self.show_menu(entries);
    }

    /// In the place of the menu that was open.
    fn show_menu(&self, entries: Vec<ContextMenuEntry>) {
        let (x, y) = self.0.asked_at.get().unwrap_or((200, 200));
        self.0.menu.show_at(x, y, false, entries);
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
                    if let Some(place) = s.config.desktop_icon_spots.remove(&e.key) {
                        s.config.desktop_icon_spots.insert(name, place);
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
        if e.is_bin && !several {
            return self.bin_menu(&e, x, y);
        }
        let title = if several { format!("{} elementos", chosen.len()) } else { e.name.clone() };
        let subtitle = if several { count(&chosen) } else { gio::content_type_get_description(&e.kind).to_string() };
        let mut entries = vec![
            ContextMenuEntry::Header { icon: known_icon(&e.icons), title, subtitle: Some(subtitle) },
            ContextMenuEntry::Separator,
        ];
        let add = |icon: &str, label: &str, run: fn(&Self)| {
            let me = self.clone();
            item(icon, label, move || run(&me))
        };
        let more = |icon: &str, label: &str, run: fn(&Self)| {
            let me = self.clone();
            ContextMenuEntry::Submenu { icon: icon.into(), label: label.into(), on_click: Box::new(move || run(&me)) }
        };
        entries.push(add("document-open", if several { "Abrir todos" } else { "Abrir" }, |me| {
            for e in me.chosen() {
                me.open(&e.key);
            }
        }));
        if let Some(app) = program_of(&e).filter(|_| !several) {
            entries.extend(app_actions(&app));
        } else if chosen.iter().all(|e| !e.is_dir && !is_launcher(&e.path)) {
            let (me, kind) = (self.clone(), e.kind.clone());
            entries.push(ContextMenuEntry::Submenu {
                icon: "document-open-with".into(),
                label: "Abrir con…".into(),
                on_click: Box::new(move || me.open_with_menu(&kind, x, y)),
            });
        }
        if e.is_dir && !several && crate::tools::has("konsole") {
            entries.push(add("utilities-terminal", "Abrir en la terminal", |me| {
                for e in me.chosen() {
                    apps::run_command("konsole", &["--workdir", &e.path.to_string_lossy()]);
                }
            }));
        }
        entries.push(ContextMenuEntry::Separator);
        if several {
            let (me, key) = (self.clone(), key.to_string());
            entries.push(item("folder-new", "Meter en una carpeta nueva", move || me.group(&key)));
        }
        entries.push(more("go-jump", "Mover a…", Self::move_menu));
        if several {
            entries.push(more("align-horizontal-left", "Alinear…", Self::line_menu));
        }
        entries.push(ContextMenuEntry::Separator);
        entries.push(add("edit-cut", "Cortar", |me| me.copy(true)));
        entries.push(add("edit-copy", "Copiar", |me| me.copy(false)));
        entries.push(add("edit-duplicate", "Duplicar", |me| {
            let files: Vec<PathBuf> = me.chosen().into_iter().map(|e| e.path).collect();
            transfer(&me.0.notifs, "copy", &files, &me.0.folder);
        }));
        if crate::tools::has("ark") {
            entries.push(more("archive-insert", "Comprimir…", Self::pack_menu));
        }
        entries.push(add("edit-copy-path", if several { "Copiar las rutas" } else { "Copiar la ruta" }, |me| {
            let paths: Vec<String> = me.chosen().iter().map(|e| e.path.to_string_lossy().into_owned()).collect();
            crate::tools::copy(&paths.join("\n"));
        }));
        if !several && can_rename(&e) {
            let (me, key) = (self.clone(), key.to_string());
            entries.push(item("edit-rename", "Cambiar nombre", move || me.rename(&key)));
        }
        entries.push(ContextMenuEntry::Separator);
        entries.push(add("documentinfo", if e.is_dir && !several { "Propiedades e icono" } else { "Propiedades" }, |me| {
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

    fn bin_menu(&self, e: &Entry, x: i32, y: i32) {
        let count = std::fs::read_dir(bin_folder()).map_or(0, |d| d.count());
        let detail = match count {
            0 => "Vacía".to_string(),
            1 => "1 elemento".to_string(),
            n => format!("{n} elementos"),
        };
        let head = |title: &str, detail: &str| ContextMenuEntry::Header { icon: known_icon(&e.icons), title: title.into(), subtitle: Some(detail.into()) };
        let mut entries = vec![head(&e.name, &detail), ContextMenuEntry::Separator, item("document-open", "Abrir", || apps::open_uri("trash:/"))];
        if count > 0 {
            let (me, question) = (self.clone(), head("¿Vaciar la papelera?", &format!("{detail}, para siempre")));
            let question = RefCell::new(Some(question));
            entries.push(ContextMenuEntry::Submenu {
                icon: "trash-empty".into(),
                label: "Vaciar…".into(),
                on_click: Box::new(move || {
                    let Some(question) = question.take() else { return };
                    let confirm = vec![
                        question,
                        ContextMenuEntry::Separator,
                        item("dialog-cancel-symbolic", "Cancelar", || {}),
                        ContextMenuEntry::Action {
                            icon: "trash-empty".into(),
                            label: "Vaciar".into(),
                            destructive: true,
                            on_click: Box::new(|| match ["ktrash6", "gio"].into_iter().find(|p| crate::tools::has(p)) {
                                Some("gio") => apps::run_command("gio", &["trash", "--empty"]),
                                Some(program) => apps::run_command(program, &["--empty"]),
                                None => {}
                            }),
                        },
                    ];
                    me.show_menu(confirm);
                }),
            });
        }
        entries.push(ContextMenuEntry::Separator);
        let me = self.clone();
        entries.push(item("list-remove", "Quitar del escritorio", move || me.trash()));
        self.0.menu.show_at(x, y, false, entries);
    }

    /// The folders of the desktop, and any other.
    fn move_menu(&self) {
        let selected = self.0.selected.borrow().clone();
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "go-jump".into(), title: "Mover a".into(), subtitle: None },
            ContextMenuEntry::Separator,
        ];
        let folders: Vec<Entry> =
            self.0.tiles.borrow().iter().filter(|t| t.entry.is_dir && !selected.contains(&t.entry.key)).map(|t| t.entry.clone()).collect();
        for f in folders.into_iter().take(10) {
            let me = self.clone();
            entries.push(item(&known_icon(&f.icons), &f.name, move || {
                me.nudge(&f.key);
                let files: Vec<PathBuf> = me.chosen().into_iter().map(|e| e.path).collect();
                transfer(&me.0.notifs, "move", &files, &f.path);
            }));
        }
        let me = self.clone();
        entries.push(item("folder-open", "Otra carpeta…", move || {
            let files: Vec<PathBuf> = me.chosen().into_iter().map(|e| e.path).collect();
            let window = me.0.layer.root().and_downcast::<gtk4::Window>();
            let notifs = me.0.notifs.clone();
            let ask = gtk4::FileDialog::builder().title("Mover a").build();
            ask.select_folder(window.as_ref(), gio::Cancellable::NONE, move |chosen| {
                if let Some(to) = chosen.ok().and_then(|f| f.path()) {
                    transfer(&notifs, "move", &files, &to);
                }
            });
        }));
        self.show_menu(entries);
    }

    fn line_menu(&self) {
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "align-horizontal-left".into(), title: "Alinear".into(), subtitle: None },
            ContextMenuEntry::Separator,
        ];
        for (icon, label, how) in [
            ("distribute-horizontal-x", "En una fila", Line::Row),
            ("distribute-vertical-y", "En una columna", Line::Column),
            ("view-grid", "En cuadrícula", Line::Grid),
        ] {
            let me = self.clone();
            entries.push(item(icon, label, move || me.line_up(how)));
        }
        self.show_menu(entries);
    }

    fn pack_menu(&self) {
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "archive-insert".into(), title: "Comprimir".into(), subtitle: None },
            ContextMenuEntry::Separator,
        ];
        for (label, how) in [("En un ZIP", "zip"), ("En un 7z", "7z"), ("En un TAR.GZ", "tar.gz"), ("Con otras opciones…", "")] {
            let me = self.clone();
            entries.push(item("application-zip", label, move || {
                let files: Vec<String> = me.chosen().iter().map(|e| e.path.to_string_lossy().into_owned()).collect();
                let mut args = vec!["--add", "--changetofirstpath"];
                if how.is_empty() {
                    args.push("--dialog");
                } else {
                    args.extend(["--batch", "--autofilename", how]);
                }
                args.extend(files.iter().map(String::as_str));
                apps::run_command("ark", &args);
            }));
        }
        self.show_menu(entries);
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Name,
    Kind,
    Date,
    Size,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Row,
    Column,
    Grid,
}

/// Size of the space of each icon when they are in order.
fn cell(icon: i32) -> (i32, i32) {
    (icon + 70, icon + 54)
}

/// The pixel where the pointer is, the same way KWin places what hangs from it.
fn pixel(x: f64, y: f64) -> Place {
    (x.round() as i32, y.round() as i32)
}

/// What it takes of that space.
fn tile_w(cell_w: i32) -> i32 {
    cell_w - 4
}

fn names_of(files: &[PathBuf]) -> impl Iterator<Item = String> + '_ {
    files.iter().filter_map(|f| Some(f.file_name()?.to_string_lossy().into_owned()))
}

/// "2 carpetas, 3 archivos".
fn count(chosen: &[Entry]) -> String {
    let folders = chosen.iter().filter(|e| e.is_dir).count();
    let files = chosen.len() - folders;
    let some = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let both = [some(folders, "carpeta", "carpetas"), some(files, "archivo", "archivos")];
    both.into_iter().flatten().collect::<Vec<_>>().join(", ")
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

/// Where the files of the trash are.
fn bin_folder() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join("Trash/files")
}

fn bin_is_empty() -> bool {
    std::fs::read_dir(bin_folder()).map_or(true, |mut d| d.next().is_none())
}

/// The file with which the trash is on the desktop.
fn bin_file() -> PathBuf {
    let folder = glib::user_special_dir(glib::UserDirectory::Desktop).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Desktop"));
    folder.join("papelera.desktop")
}

pub fn has_bin() -> bool {
    bin_file().exists()
}

pub fn put_bin(on: bool) {
    let text = "[Desktop Entry]\nType=Link\nName=Papelera\nIcon=user-trash-full\nEmptyIcon=user-trash\nURL=trash:/\n";
    let _ = if on { std::fs::write(bin_file(), text) } else { std::fs::remove_file(bin_file()) };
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
            let is_bin = is_launcher(&path) && std::fs::read_to_string(&path).is_ok_and(|t| t.lines().any(|l| l.trim() == "URL=trash:/" || l.trim() == "URL[$e]=trash:/"));
            if is_bin {
                icons = vec![if bin_is_empty() { "user-trash" } else { "user-trash-full" }.into()];
            }
            let is_dir = info.file_type() == gio::FileType::Directory;
            if is_dir {
                icons.splice(0..0, folder_face(&path));
            }
            Entry {
                is_dir,
                is_bin,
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

/// The icon the user gave to a folder in the file manager, or the one of its kind.
fn folder_face(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(folder.join(".directory")).ok()?;
    let icon = icon_in(&text)?;
    // It may be a picture of the folder itself
    let own = folder.join(&icon);
    if icon.contains('/') && !icon.starts_with('/') && own.is_file() {
        return Some(own.to_string_lossy().into_owned());
    }
    Some(icon)
}

fn icon_in(text: &str) -> Option<String> {
    let mut inside = false;
    text.lines().map(str::trim).find_map(|line| {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
        }
        let value = line.strip_prefix("Icon").filter(|_| inside)?.trim_start().strip_prefix('=')?.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

/// The space there is for the icons.
struct Area {
    size: (i32, i32),
    cell: (i32, i32),
    /// Left, top, width and height. They are drawn on top of the icons.
    widgets: Vec<(i32, i32, i32, i32)>,
}

impl Area {
    fn cells(&self) -> impl Iterator<Item = Place> + '_ {
        let cols = ((self.size.0 - 2 * EDGE) / self.cell.0).max(1);
        let rows = ((self.size.1 - 2 * EDGE) / self.cell.1).max(1);
        (0..cols).flat_map(move |c| (0..rows).map(move |r| (EDGE + c * self.cell.0, EDGE + r * self.cell.1)))
    }

    fn inside(&self, (x, y): Place) -> Place {
        let most = (self.size.0 - self.cell.0, self.size.1 - self.cell.1);
        (x.min(most.0).max(0), y.min(most.1).max(0))
    }

    /// The same for one the user left there: the free space around the smallest icon may go out.
    fn reachable(&self, (x, y): Place) -> Place {
        let most = (self.size.0 - tile_w(self.cell.0), self.size.1 - (self.cell.1 - 23));
        (x.min(most.0).max(0), y.min(most.1).max(0))
    }

    /// A widget is over its drawing, and it could not be found.
    fn is_hidden(&self, (x, y): Place) -> bool {
        let (mx, my) = (x + self.cell.0 / 2, y + self.cell.1 / 3);
        self.widgets.iter().any(|(wx, wy, ww, wh)| (*wx..wx + ww).contains(&mx) && (*wy..wy + wh).contains(&my))
    }

    fn touches_widget(&self, (x, y): Place) -> bool {
        let (w, h) = self.cell;
        self.widgets.iter().any(|(wx, wy, ww, wh)| *wx < x + w - 8 && wx + ww > x + 8 && *wy < y + h - 8 && wy + wh > y + 8)
    }

    /// The same places, or the closest free ones for what nobody would see there.
    fn in_sight(&self, places: Vec<Place>, others: &[Place]) -> Vec<Place> {
        let mut taken: Vec<Place> = others.iter().chain(&places).copied().collect();
        let mut seen = |p: Place| {
            if !self.is_hidden(p) {
                return p;
            }
            let free = self.cells().filter(|c| self.is_free(*c, &taken)).min_by_key(|c| distance(*c, p)).unwrap_or(p);
            taken.push(free);
            free
        };
        places.into_iter().map(&mut seen).collect()
    }

    fn is_free(&self, p: Place, taken: &[Place]) -> bool {
        // They may touch a little: the names are rarely as wide as their space
        self.has_room(p, taken, (self.cell.0 - 14, self.cell.1 - 14))
    }

    fn has_room(&self, p: Place, taken: &[Place], (w, h): (i32, i32)) -> bool {
        !self.touches_widget(p) && !taken.iter().any(|t| (t.0 - p.0).abs() < w && (t.1 - p.1).abs() < h)
    }

    /// Where each icon goes: exactly where it was left, or in the first free place from the top of the
    /// first column. If a widget hides it, in the closest one.
    fn place_all(&self, keys: &[&str], saved: &HashMap<String, Place>) -> Vec<Place> {
        let wish: Vec<Option<Place>> = keys.iter().map(|k| saved.get(*k).map(|p| self.reachable(*p))).collect();
        let mut places: Vec<Option<Place>> = wish.iter().map(|p| p.filter(|p| !self.is_hidden(*p))).collect();
        let mut taken: Vec<Place> = places.iter().flatten().copied().collect();
        for (place, wish) in places.iter_mut().zip(wish) {
            if place.is_none() {
                let free = self.cells().filter(|p| self.is_free(*p, &taken));
                let best = match wish {
                    Some(w) => free.min_by_key(|p| distance(*p, w)),
                    None => free.min(),
                };
                // More files than places: the last ones pile up in the corner
                let p = best.or_else(|| self.cells().last()).unwrap_or((EDGE, EDGE));
                taken.push(p);
                *place = Some(p);
            }
        }
        places.into_iter().flatten().collect()
    }

    /// All of them the same distance, as far as the first one that would go out of the screen. `tile` is the
    /// size of the biggest one.
    fn shift(&self, from: &[Place], by: Place, tile: (i32, i32)) -> Vec<Place> {
        let most = |of: fn(&Place) -> i32, by: i32, room: i32| {
            let (low, high) = (from.iter().map(of).min().unwrap_or(0), from.iter().map(of).max().unwrap_or(0));
            by.min(room - high).max(-low)
        };
        let dx = most(|p| p.0, by.0, self.size.0 - tile.0);
        let dy = most(|p| p.1, by.1, self.size.1 - tile.1);
        from.iter().map(|p| (p.0 + dx, p.1 + dy)).collect()
    }

    fn dots(&self, pattern: Pattern) -> Dots {
        pattern.dots(self.size, self.cell, (tile_w(self.cell.0), self.cell.1 - 23), EDGE)
    }

    /// Each one to its closest free dot.
    fn stick(&self, dots: &Dots, from: &[Place], others: &[Place]) -> Vec<Place> {
        let mut taken = others.to_vec();
        for p in from {
            let free = dots.places.iter().filter(|d| self.has_room(**d, &taken, dots.room));
            let best = free.min_by_key(|d| distance(**d, *p)).copied();
            // More icons than dots: that one stays under the pointer
            taken.push(best.unwrap_or_else(|| self.reachable(*p)));
        }
        taken.split_off(others.len())
    }

    /// Each one to its closest free cell.
    fn snap(&self, from: &[Place], others: &[Place]) -> Vec<Place> {
        let mut taken = others.to_vec();
        let mut to = Vec::new();
        for p in from {
            let best = self.cells().filter(|c| self.is_free(*c, &taken)).min_by_key(|c| distance(*c, *p)).unwrap_or(*p);
            taken.push(best);
            to.push(best);
        }
        to
    }

    /// One after another from the first of them. What does not fit goes on in the next line.
    fn in_line(&self, from: &[Place], row: bool) -> Vec<Place> {
        let Some(&first) = from.first() else {
            return Vec::new();
        };
        let (step, room, start) = if row { (self.cell.0, self.size.0, first.0) } else { (self.cell.1, self.size.1, first.1) };
        // From further back if that is enough for all of them
        let n = from.len() as i32;
        let start = start.min((room - EDGE - n * step).max(EDGE));
        let each = ((room - start) / step).max(1);
        (0..n)
            .map(|i| {
                let (along, line) = (start + i % each * step, i / each);
                let p = if row { (along, first.1 + line * self.cell.1) } else { (first.0 + line * self.cell.0, along) };
                self.inside(p)
            })
            .collect()
    }

    /// Exactly here if there is nothing, or beside it.
    fn near(&self, p: Place, taken: &[Place]) -> Place {
        let p = self.inside(p);
        let (w, h) = self.cell;
        let around = (0..6i32).flat_map(|far| (-far..=far).flat_map(move |c| (-far..=far).map(move |r| (c, r)))).map(|(c, r)| (p.0 + c * w, p.1 + r * h));
        let mut free = around.filter(|q| self.inside(*q) == *q && self.is_free(*q, taken));
        free.next().unwrap_or(p)
    }
}

fn distance(a: Place, b: Place) -> i64 {
    let (x, y) = ((a.0 - b.0) as i64, (a.1 - b.1) as i64);
    x * x + y * y
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three columns of two, of 100 × 90.
    fn area(widgets: Vec<(i32, i32, i32, i32)>) -> Area {
        Area { size: (330, 205), cell: (100, 90), widgets }
    }

    #[test]
    fn new_icons_fill_columns_around_the_widgets() {
        let a = area(vec![(10, 100, 90, 90)]);
        assert_eq!(a.place_all(&["a", "b", "c"], &HashMap::new()), [(10, 10), (110, 10), (110, 100)]);
    }

    #[test]
    fn icons_stay_exactly_where_they_were_left() {
        let saved = HashMap::from([("b".to_string(), (57, 33)), ("c".to_string(), (60, 35)), ("d".to_string(), (900, 900))]);
        let p = area(vec![]).place_all(&["a", "b", "c", "d"], &saved);
        // Even one over another; "d" comes back to the screen, and "a" finds a place of its own
        assert_eq!(p[1..], [(57, 33), (60, 35), (234, 138)]);
        assert_eq!(p[0], (210, 10));
    }

    #[test]
    fn under_a_widget_it_moves_aside() {
        let saved = HashMap::from([("a".to_string(), (12, 12))]);
        let a = area(vec![(0, 0, 105, 95)]);
        assert_eq!(a.place_all(&["a"], &saved), [(10, 100)]);
        assert_eq!(a.in_sight(vec![(12, 12), (90, 20)], &[(10, 100)]), [(110, 100), (90, 20)]);
    }

    #[test]
    fn a_group_keeps_its_shape() {
        let a = area(vec![]);
        assert_eq!(a.shift(&[(10, 10), (110, 60)], (13, 7), (100, 90)), [(23, 17), (123, 67)]);
        // The one on the right touches the edge, and stops all of them
        assert_eq!(a.shift(&[(10, 10), (110, 60)], (500, -40), (100, 90)), [(130, 0), (230, 50)]);
    }

    #[test]
    fn each_icon_to_its_own_dot() {
        let a = area(vec![(210, 10, 90, 90)]);
        let dots = a.dots(Pattern::Grid);
        assert_eq!(a.stick(&dots, &[(20, 18), (25, 30)], &[]), [(10, 10), (10, 100)]);
        // Neither under a widget nor over another one
        assert_eq!(a.stick(&dots, &[(205, 12)], &[(110, 10)]), [(210, 100)]);
        let many = vec![(20, 18); 9];
        assert_eq!(a.stick(&dots, &many, &[])[8], (20, 18));
    }

    #[test]
    fn in_order_when_asked() {
        let a = area(vec![]);
        assert_eq!(a.snap(&[(20, 18), (25, 30)], &[(110, 10)]), [(10, 10), (10, 100)]);
        assert_eq!(a.in_line(&[(40, 33), (90, 70)], true), [(40, 33), (140, 33)]);
        assert_eq!(a.in_line(&[(40, 33), (90, 70), (0, 0)], true), [(20, 33), (120, 33), (220, 33)]);
        assert_eq!(a.near((15, 12), &[]), (15, 12));
        assert_ne!(a.near((15, 12), &[(15, 12)]), (15, 12));
    }

    #[test]
    fn the_icon_of_a_folder() {
        assert_eq!(icon_in("[Desktop Entry]\nIcon=folder-green\n").as_deref(), Some("folder-green"));
        assert_eq!(icon_in("[Dolphin]\nIcon=no\n[Desktop Entry]\nIcon = /a/b.png").as_deref(), Some("/a/b.png"));
        assert_eq!(icon_in("[Desktop Entry]\nIconos=x\nIcon=\n"), None);
    }

    #[test]
    fn copies_get_another_name() {
        let taken = ["/d/Notas (copia).txt"];
        let name = |p: &str| copy_name(Path::new(p), |c| taken.contains(&&*c.to_string_lossy()));
        assert_eq!(name("/d/Notas.txt"), Path::new("/d/Notas (copia 2).txt"));
        assert_eq!(name("/d/Fotos"), Path::new("/d/Fotos (copia)"));
    }
}
