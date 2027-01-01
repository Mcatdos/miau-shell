//! The window: what is behind, the screens, the bars, the panels at the sides and, over everything, the
//! animations. It takes what is asked to whoever is in front.

use super::art::Store;
use super::backdrop::Backdrop;
use super::front::{self, Doing};
use super::games::{self, Game};
use super::pad::{self, Act};
use super::page::{sign, text, Page};
use super::pages::{browse::Browse, game::Opening, menu};
use super::theme::{self, Bar, Pages, Theme};
use super::veil::{Clip, Veil};
use super::Config;
use crate::ui::hbox;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

struct Inner {
    win: gtk4::Window,
    body: gtk4::Overlay,
    backdrop: Backdrop,
    stack: gtk4::Stack,
    head: gtk4::CenterBox,
    title: gtk4::Label,
    status: gtk4::Box,
    clock: gtk4::Label,
    foot: gtk4::Box,
    hints: gtk4::Box,
    /// Darkens the screen under a panel.
    shade: gtk4::Box,
    side: gtk4::Revealer,
    toast: gtk4::Label,
    veil: Veil,
    store: Store,
    style: gtk4::CssProvider,
    unit: Cell<f32>,
    games: RefCell<Vec<Rc<Game>>>,
    theme: RefCell<Rc<Theme>>,
    config: RefCell<Config>,
    pages: RefCell<Vec<Rc<dyn Page>>>,
    panel: RefCell<Option<Rc<dyn Page>>>,
    said: Cell<u32>,
    left: Cell<u32>,
    leaving: Cell<bool>,
    /// The user has gone to see Steam.
    steam: Cell<bool>,
    watch: RefCell<Vec<gio::FileMonitor>>,
    pointer: Cell<u32>,
}

#[derive(Clone)]
pub struct Tv(Rc<Inner>);

impl Tv {
    pub fn new() -> Self {
        let config = Config::load();
        let store = Store::default();
        let win = gtk4::Window::builder().title(Doing::Nothing.title()).decorated(false).default_width(1280).default_height(720).build();
        win.add_css_class("tv");
        win.add_css_class("clear");
        let head = gtk4::CenterBox::new();
        head.add_css_class("head");
        let title = text("", "where");
        let clock = text("", "clock");
        let status = hbox(0);
        let foot = hbox(0);
        foot.add_css_class("foot");
        foot.set_valign(gtk4::Align::End);
        let hints = hbox(0);
        let shade = hbox(0);
        shade.add_css_class("shade");
        shade.set_visible(false);
        let side = gtk4::Revealer::new();
        let toast = text("", "toast");
        toast.set_halign(gtk4::Align::Center);
        toast.set_valign(gtk4::Align::End);
        toast.set_visible(false);
        toast.set_can_target(false);
        let stack = gtk4::Stack::new();
        let backdrop = Backdrop::new(&store);
        let body = gtk4::Overlay::new();
        body.set_child(Some(&backdrop));
        for w in [stack.upcast_ref::<gtk4::Widget>(), head.upcast_ref(), foot.upcast_ref(), shade.upcast_ref(), side.upcast_ref(), toast.upcast_ref()] {
            body.add_overlay(w);
        }
        let veil = Veil::new();
        let all = gtk4::Overlay::new();
        all.set_child(Some(&body));
        all.add_overlay(&veil);
        win.set_child(Some(&all));
        let style = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(&WidgetExt::display(&win), &style, gtk4::STYLE_PROVIDER_PRIORITY_USER + 1);

        let theme = Rc::new(theme::get(&config.theme));
        let me = Self(Rc::new(Inner {
            win, body, backdrop, stack, head, title, status, clock, foot, hints, shade, side, toast, veil, store, style,
            unit: Cell::new(0.0),
            games: RefCell::default(),
            theme: RefCell::new(theme),
            config: RefCell::new(config),
            pages: RefCell::default(),
            panel: RefCell::default(),
            said: Cell::default(),
            left: Cell::default(),
            leaving: Cell::default(),
            steam: Cell::default(),
            watch: RefCell::default(),
            pointer: Cell::default(),
        }));
        me.build_foot();
        me.go_to_screen();
        me.dress();
        me.listen();
        me.push(Browse::home(&me));
        me.find_games();
        me.keep_time();
        me
    }

    pub fn win(&self) -> &gtk4::Window {
        &self.0.win
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }

    pub fn games(&self) -> Vec<Rc<Game>> {
        self.0.games.borrow().clone()
    }

    pub fn theme(&self) -> Rc<Theme> {
        self.0.theme.borrow().clone()
    }

    pub fn config(&self) -> Config {
        self.0.config.borrow().clone()
    }

    pub fn set_config(&self, change: impl FnOnce(&mut Config)) {
        change(&mut self.0.config.borrow_mut());
        self.0.config.borrow().save();
    }

    // ------------------------------------------------------------- start and end

    /// Opens over the desktop, which is seen until the animation covers it.
    pub fn start(&self) {
        let i = &self.0;
        i.body.set_opacity(0.0);
        i.win.present();
        glib::spawn_future_local(async {
            front::start().await;
        });
        let me = self.clone();
        let show = move || {
            me.0.body.set_opacity(1.0);
            me.0.win.remove_css_class("clear");
            me.enter();
        };
        if i.config.borrow().hello {
            i.veil.play(Clip::Hello, &self.theme(), show, || {});
        } else {
            show();
        }
    }

    /// Asked to open again while it was behind something. A window only gets in front of the others by itself
    /// when it appears.
    pub fn come_back(&self) {
        let win = &self.0.win;
        if self.0.leaving.get() || win.is_active() {
            return;
        }
        win.set_visible(false);
        win.present();
    }

    /// Goes back to the desktop.
    pub fn leave(&self) {
        let i = &self.0;
        if i.leaving.replace(true) {
            return;
        }
        self.close_panel();
        let win = i.win.clone();
        if !i.config.borrow().hello {
            return win.destroy();
        }
        let me = self.clone();
        let hide = move || {
            me.0.body.set_opacity(0.0);
            me.0.win.add_css_class("clear");
        };
        i.veil.play(Clip::Bye, &self.theme(), hide, move || win.destroy());
    }

    pub fn play(&self, game: &Rc<Game>) {
        let (me, game) = (self.clone(), game.clone());
        let open = move || {
            me.0.steam.set(false);
            me.push(Opening::new(&me, &game));
            game.play();
        };
        self.show_clip(Clip::Play, open);
    }

    /// The ones of the games, if they are wanted. `covered` changes what is under.
    pub fn show_clip(&self, clip: Clip, covered: impl FnOnce() + 'static) {
        if self.0.config.borrow().clips {
            self.0.veil.play(clip, &self.theme(), covered, || {});
        } else {
            covered();
        }
    }

    /// Some of them one after the other, without doing anything else, to see how they look.
    pub fn rehearse(&self, mut clips: Vec<Clip>) {
        if clips.is_empty() || self.0.leaving.get() {
            return;
        }
        let (me, now) = (self.clone(), clips.remove(0));
        self.0.veil.play(now, &self.theme(), || {}, move || {
            // Not inside of the end of the one before
            glib::idle_add_local_once(move || me.rehearse(clips));
        });
    }

    /// The screen in front has just come in sight.
    fn enter(&self) {
        let page = self.0.pages.borrow().last().cloned();
        if let Some(page) = page {
            page.enter();
        }
    }

    fn turn_pages(&self, forward: bool) {
        use gtk4::StackTransitionType as To;
        self.0.stack.set_transition_type(match (self.0.theme.borrow().motion.pages, forward) {
            (Pages::Fade, _) => To::Crossfade,
            (Pages::Slide, true) => To::SlideLeft,
            (Pages::Slide, false) => To::SlideRight,
            (Pages::Rise, true) => To::SlideUp,
            (Pages::Rise, false) => To::SlideDown,
            (Pages::None, _) => To::None,
        });
    }

    // ----------------------------------------------------------------- screens

    pub fn push(&self, page: Rc<dyn Page>) {
        let root = page.root();
        self.turn_pages(true);
        self.0.stack.add_child(&root);
        self.0.stack.set_visible_child(&root);
        self.0.pages.borrow_mut().push(page);
        self.enter();
        self.look_again();
    }

    /// To the one before. Says whether there was one.
    pub fn back(&self) -> bool {
        if self.0.pages.borrow().len() < 2 {
            return false;
        }
        let gone = self.0.pages.borrow_mut().pop();
        self.show_last(gone);
        true
    }

    /// Leaves only the first one.
    pub fn go_home(&self) {
        let gone: Vec<_> = self.0.pages.borrow_mut().drain(1..).collect();
        self.show_last(gone);
    }

    fn show_last(&self, gone: impl IntoIterator<Item = Rc<dyn Page>>) {
        self.turn_pages(false);
        if let Some(last) = self.0.pages.borrow().last() {
            self.0.stack.set_visible_child(&last.root());
        }
        for page in gone {
            let stack = self.0.stack.clone();
            // When it is not seen any more
            let after = self.0.stack.transition_duration() as u64 + 70;
            glib::timeout_add_local_once(Duration::from_millis(after), move || stack.remove(&page.root()));
        }
        self.enter();
        self.look_again();
    }

    /// Another panel at the side, or none.
    pub fn open_panel(&self, page: Rc<dyn Page>, right: bool) {
        let i = &self.0;
        let root = page.root();
        root.add_css_class("side");
        i.side.set_child(Some(&root));
        i.side.set_halign(if right { gtk4::Align::End } else { gtk4::Align::Start });
        i.side.set_transition_type(if right { gtk4::RevealerTransitionType::SlideLeft } else { gtk4::RevealerTransitionType::SlideRight });
        i.side.set_reveal_child(true);
        i.shade.set_visible(true);
        *i.panel.borrow_mut() = Some(page);
        self.look_again();
    }

    pub fn close_panel(&self) {
        self.0.side.set_reveal_child(false);
        self.0.shade.set_visible(false);
        // It may be the one who asks for it
        let gone = self.0.panel.take();
        drop(gone);
        self.look_again();
    }

    /// The bars and what is behind say what there is in front.
    pub fn look_again(&self) {
        let i = &self.0;
        let page = i.pages.borrow().last().cloned();
        let front = i.panel.borrow().clone().or(page.clone());
        let (Some(page), Some(front)) = (page, front) else { return };
        i.title.set_text(&page.title());
        self.tell();
        i.backdrop.set_game(page.game().as_deref());
        crate::ui::clear(&i.hints);
        for (act, words) in front.hints() {
            i.hints.append(&self.hint(act, words));
        }
    }

    /// What is being done, for whoever puts the windows in order.
    fn tell(&self) {
        let i = &self.0;
        let opening = i.pages.borrow().last().is_some_and(|p| p.opening());
        let doing = if i.steam.get() { Doing::Steam } else if opening { Doing::Opening } else { Doing::Nothing };
        if i.win.title().as_deref() != Some(doing.title()) {
            i.win.set_title(Some(doing.title()));
        }
    }

    /// Lets the windows of Steam come to the front until this is back in it.
    pub fn show_steam(&self, address: &str) {
        self.0.steam.set(true);
        self.tell();
        crate::apps::run_command("steam", &[address]);
    }

    fn hint(&self, act: Act, words: &str) -> gtk4::Box {
        let row = hbox(0);
        row.add_css_class("hint");
        let (letter, class) = match act {
            Act::Ok => ("A", "a"),
            Act::Back => ("B", "b"),
            Act::Extra => ("X", "x"),
            Act::Star => ("Y", "y"),
            Act::Before | Act::After => ("LB RB", "long"),
            Act::Menu => ("☰", "long"),
            Act::Quick => ("⧉", "long"),
            _ => ("✚", "long"),
        };
        let l = text(letter, "button");
        l.add_css_class(class);
        l.set_xalign(0.5);
        l.set_valign(gtk4::Align::Center);
        row.append(&l);
        row.append(&text(words, "hint-name"));
        let me = self.clone();
        let click = gtk4::GestureClick::new();
        click.connect_released(move |_, _, _, _| me.act(act));
        row.add_controller(click);
        row
    }

    fn build_foot(&self) {
        let foot = &self.0.foot;
        foot.append(&self.hint(Act::Menu, "Menú"));
        foot.append(&self.hint(Act::Quick, "Acceso rápido"));
        let space = hbox(0);
        space.set_hexpand(true);
        foot.append(&space);
        foot.append(&self.0.hints);
    }

    pub fn say(&self, words: &str) {
        let i = &self.0;
        i.toast.set_text(words);
        i.toast.set_visible(true);
        let turn = i.said.get() + 1;
        i.said.set(turn);
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(3200), move || {
            if me.0.said.get() == turn {
                me.0.toast.set_visible(false);
            }
        });
    }

    // ------------------------------------------------------------------ orders

    fn act(&self, act: Act) {
        let i = &self.0;
        if i.leaving.get() {
            return;
        }
        if i.veil.is_playing() {
            // Whoever is in a hurry
            if matches!(act, Act::Ok | Act::Back | Act::Menu) {
                i.veil.finish();
            }
            return;
        }
        let panel = i.panel.borrow().clone();
        if let Some(panel) = panel {
            let done = panel.act(act);
            if !done && matches!(act, Act::Back | Act::Menu | Act::Quick) {
                self.close_panel();
            }
            return;
        }
        match act {
            Act::Menu => return self.open_panel(menu::Menu::new(self), false),
            Act::Quick => return self.open_panel(menu::Quick::new(self), true),
            _ => {}
        }
        let page = i.pages.borrow().last().cloned();
        let done = page.is_some_and(|p| p.act(act));
        if done {
            return self.look_again();
        }
        if act == Act::Back && !self.back() {
            self.open_panel(menu::Menu::new(self), false);
        }
    }

    fn listen(&self) {
        let win = &self.0.win;
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let me = self.clone();
            keys.connect_key_pressed(move |_, key, _, state| {
                if state.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SUPER_MASK) {
                    return glib::Propagation::Proceed;
                }
                match pad::from_key(key) {
                    Some(act) => {
                        me.act(act);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            });
        }
        win.add_controller(keys);
        {
            let me = self.clone();
            pad::listen(move |act| me.act(act));
        }
        {
            let me = self.clone();
            win.connect_is_active_notify(move |w| me.looked_at(w.is_active()));
        }
        let away = gtk4::GestureClick::new();
        {
            let me = self.clone();
            away.connect_released(move |_, _, _, _| me.close_panel());
        }
        self.0.shade.add_controller(away);
        // The pointer hides when it is not used
        let pointer = gtk4::EventControllerMotion::new();
        {
            let me = self.clone();
            let last = Cell::new((-1.0, -1.0));
            pointer.connect_motion(move |_, x, y| {
                if last.replace((x, y)) == (x, y) {
                    return;
                }
                let turn = me.0.pointer.get().wrapping_add(1);
                me.0.pointer.set(turn);
                me.0.win.set_cursor_from_name(None);
                let me = me.clone();
                glib::timeout_add_local_once(Duration::from_millis(2500), move || {
                    if me.0.pointer.get() == turn {
                        me.0.win.set_cursor_from_name(Some("none"));
                    }
                });
            });
        }
        win.add_controller(pointer);
        // A theme is installed by dropping it here
        let drop = gtk4::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        {
            let me = self.clone();
            drop.connect_drop(move |_, value, _, _| {
                let files = value.get::<gdk::FileList>().map(|l| l.files()).unwrap_or_default();
                for path in files.iter().filter_map(|f| f.path()) {
                    me.install_theme(&path);
                }
                !files.is_empty()
            });
        }
        win.add_controller(drop);
        {
            let me = self.clone();
            win.connect_scale_factor_notify(move |_| me.dress());
        }
        // The size is known when it is on the screen
        let me = self.clone();
        self.0.win.add_tick_callback(move |w, _| {
            let unit = super::unit(w.width() as f32, w.height() as f32);
            if w.width() > 10 && (unit - me.0.unit.get()).abs() > 0.002 {
                me.dress();
            }
            glib::ControlFlow::Break
        });
        let me = self.clone();
        win.connect_fullscreened_notify(move |w| {
            let me = me.clone();
            w.add_tick_callback(move |_, _| {
                me.dress();
                glib::ControlFlow::Break
            });
        });
    }

    /// While a game is in front nothing is listened to, drawn or kept.
    fn looked_at(&self, on: bool) {
        pad::set_listening(on);
        self.0.backdrop.set_awake(on);
        let turn = self.0.left.get().wrapping_add(1);
        self.0.left.set(turn);
        let me = self.clone();
        if on {
            self.0.steam.set(false);
            self.tell();
            // How long it has been played, and what was installed meanwhile
            if turn > 1 {
                self.find_games();
            }
            let page = self.0.pages.borrow().last().cloned();
            if let Some(page) = page {
                page.refresh();
            }
            return;
        }
        glib::timeout_add_local_once(Duration::from_secs(6), move || {
            if me.0.left.get() == turn {
                me.0.store.forget_all();
                crate::state::trim_heap();
                crate::state::release_code_soon();
            }
        });
    }

    fn find_games(&self) {
        let me = self.clone();
        crate::ui::background(games::find, move |found| {
            if me.0.games.borrow().iter().map(|g| &**g).eq(found.iter()) {
                return;
            }
            let first = me.0.games.borrow().is_empty();
            *me.0.games.borrow_mut() = found.into_iter().map(Rc::new).collect();
            me.refresh();
            // Covered by the animation they will enter when it uncovers them
            if first && !me.0.win.has_css_class("clear") {
                me.enter();
            }
        });
    }

    pub fn refresh(&self) {
        let pages = self.0.pages.borrow().clone();
        for page in pages {
            page.refresh();
        }
        self.look_again();
    }

    pub fn toggle_favorite(&self, game: &Game) {
        let mut now = false;
        self.set_config(|c| {
            now = !c.favorites.contains(&game.id);
            if now {
                c.favorites.push(game.id.clone());
            } else {
                c.favorites.retain(|f| *f != game.id);
            }
        });
        self.say(&if now { format!("{} está en tus favoritos", game.name) } else { format!("{} ya no está en tus favoritos", game.name) });
        self.refresh();
    }

    // ------------------------------------------------------------------- looks

    pub fn go_to_screen(&self) {
        let wanted = self.0.config.borrow().screen.clone();
        let monitors = WidgetExt::display(&self.0.win).monitors();
        let found = (0..monitors.n_items()).filter_map(|n| monitors.item(n).and_downcast::<gdk::Monitor>()).find(|m| m.connector().is_some_and(|c| c == wanted));
        match found {
            Some(m) => self.0.win.fullscreen_on_monitor(&m),
            None => self.0.win.fullscreen(),
        }
    }

    pub fn use_theme(&self, id: &str) {
        self.set_config(|c| c.theme = id.to_string());
        *self.0.theme.borrow_mut() = Rc::new(theme::get(id));
        self.dress();
        self.refresh();
    }

    pub fn install_theme(&self, from: &Path) {
        let (me, from) = (self.clone(), from.to_path_buf());
        self.say("Instalando el tema…");
        crate::ui::background(move || theme::install(&from), move |done| match done {
            Ok(t) => {
                me.use_theme(&t.id);
                me.say(&format!("Tema {} instalado", t.name));
            }
            Err(why) => me.say(&format!("No se pudo instalar: {why}")),
        });
    }

    fn dress(&self) {
        let i = &self.0;
        let (w, h) = (i.win.width() as f32, i.win.height() as f32);
        if w > 10.0 {
            i.unit.set(super::unit(w, h));
        } else if i.unit.get() == 0.0 {
            i.unit.set(1.0);
        }
        let theme = self.theme();
        // The pictures that the style asks for are beside it
        match theme.file("estilo.css") {
            Some(_) => {
                let bytes = theme.style(i.unit.get());
                let base = theme.folder.as_ref().map(|f| gio::File::for_path(f).uri().to_string()).unwrap_or_default();
                i.style.load_from_string(&with_base(&bytes, &base));
            }
            None => i.style.load_from_string(&theme.style(i.unit.get())),
        }
        for class in ["bar-top", "bar-bottom", "bar-none"] {
            i.win.remove_css_class(class);
        }
        // The clock goes at the end, or in the middle and big
        i.head.set_start_widget(None::<&gtk4::Widget>);
        i.head.set_center_widget(None::<&gtk4::Widget>);
        i.head.set_end_widget(None::<&gtk4::Widget>);
        if i.clock.parent().is_some_and(|p| p == i.status) {
            i.status.remove(&i.clock);
        }
        i.head.set_visible(theme.bar != Bar::None);
        i.head.set_start_widget(Some(&i.title));
        i.head.set_end_widget(Some(&i.status));
        match theme.bar {
            Bar::Bottom => {
                i.win.add_css_class("bar-bottom");
                i.head.set_valign(gtk4::Align::End);
                i.head.set_center_widget(Some(&i.clock));
            }
            bar => {
                i.win.add_css_class(if bar == Bar::Top { "bar-top" } else { "bar-none" });
                i.head.set_valign(gtk4::Align::Start);
                i.status.append(&i.clock);
            }
        }
        i.stack.set_transition_duration(theme.motion.pages_ms);
        i.side.set_transition_duration(theme.motion.panel_ms);
        i.backdrop.dress(&theme);
        self.watch(&theme);
    }

    /// Whoever is making a theme sees it change when saving, and the animations when they are left there.
    fn watch(&self, theme: &Theme) {
        let waiting: Rc<RefCell<Vec<String>>> = Rc::default();
        let folders = [Some(theme::folder()), theme.folder.clone()];
        let watch = |folder: std::path::PathBuf| {
            let monitor = gio::File::for_path(&folder).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()?;
            let (me, id, waiting, of_theme) = (self.clone(), theme.id.clone(), waiting.clone(), theme.folder.as_ref() == Some(&folder));
            monitor.connect_changed(move |_, file, other, _| {
                let names = [Some(file), other].into_iter().flatten().filter_map(|f| f.basename()).map(|n| n.to_string_lossy().into_owned());
                // In the other folder there is also what is saved from here
                let names: Vec<String> = names.filter(|n| of_theme || n.ends_with(".webp")).collect();
                if names.is_empty() {
                    return;
                }
                let first = waiting.borrow().is_empty();
                waiting.borrow_mut().extend(names);
                if first {
                    let (me, id, waiting) = (me.clone(), id.clone(), waiting.clone());
                    glib::timeout_add_local_once(Duration::from_millis(400), move || {
                        let names = waiting.take();
                        // A mistake in the middle of writing it does not change the theme
                        if me.theme().id != id || theme::get(&id).id != id {
                            return;
                        }
                        me.use_theme(&id);
                        let new = Clip::ALL.into_iter().filter(|c| names.iter().any(|n| n == c.file()) && me.theme().clip(c.file()).is_some()).collect::<Vec<_>>();
                        if !me.0.veil.is_playing() {
                            me.rehearse(new);
                        }
                    });
                }
            });
            Some(monitor)
        };
        *self.0.watch.borrow_mut() = folders.into_iter().flatten().filter_map(watch).collect();
    }

    fn keep_time(&self) {
        let me = self.clone();
        let battery = crate::sys_control::read_battery_fast().present.then(|| {
            let l = text("", "battery");
            self.0.status.prepend(&l);
            self.0.status.prepend(&sign("battery", "status-icon"));
            l
        });
        let tick = move || {
            me.0.clock.set_text(&chrono::Local::now().format("%-H:%M").to_string());
            if let Some(l) = &battery {
                let b = crate::sys_control::read_battery_fast();
                l.set_text(&format!("{} %{}", b.capacity, if b.ac_online { " ⚡" } else { "" }));
            }
        };
        tick();
        let win = self.0.win.downgrade();
        glib::timeout_add_seconds_local(5, move || {
            match win.upgrade() {
                Some(w) if w.is_active() => tick(),
                Some(_) => {}
                None => return glib::ControlFlow::Break,
            }
            glib::ControlFlow::Continue
        });
    }
}

/// The addresses of a theme are from its folder; given as text, the style would not know from where.
fn with_base(css: &str, base: &str) -> String {
    let mut parts = css.split("url(");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (to, rest) = part.split_once(')').unwrap_or((part, ""));
        let to = to.trim().trim_matches(['"', '\'']);
        out += &format!("url(\"{base}/{to}\"){rest}");
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn pictures_of_a_theme() {
        assert_eq!(super::with_base("a { background: url('b.png') red; } c {}", "file:///t"), "a { background: url(\"file:///t/b.png\") red; } c {}");
    }
}
