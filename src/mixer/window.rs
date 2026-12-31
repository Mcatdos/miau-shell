//! The window of the mixer: a card for each program and each device, with its menu below, on the board.

use super::board::{Board, Color, Drawn, Hands};
use super::graph::{self, Cable, Node, Step, World};
use super::Leg;
use crate::audio_home::{self, Program, Side};
use crate::state::SharedState;
use crate::sys_control::{self, AudioDevice, AudioSnapshot};
use crate::ui;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

const CARD: i32 = 264;
const CLOSED: &str = "Cerrada · los recuerda";

/// One for each place where sound goes, so that a cable can be followed with the eyes.
const COLORS: [Color; 8] = [
    (0.22, 0.74, 0.97),
    (1.00, 0.47, 0.69),
    (0.29, 0.87, 0.50),
    (0.98, 0.75, 0.14),
    (0.65, 0.55, 0.98),
    (0.98, 0.55, 0.30),
    (0.18, 0.83, 0.75),
    (0.97, 0.44, 0.44),
];

struct Inner {
    app: gtk4::Application,
    state: SharedState,
    open: RefCell<Option<Rc<Window>>>,
}

#[derive(Clone)]
pub struct Mixer(Rc<Inner>);

impl Mixer {
    pub fn start(app: &gtk4::Application, state: &SharedState) -> Self {
        let me = Self(Rc::new(Inner { app: app.clone(), state: state.clone(), open: RefCell::default() }));
        let mixer = me.clone();
        audio_home::connect_changed(move |_| {
            let open = mixer.0.open.borrow().clone();
            if let Some(w) = open {
                w.look();
            }
        });
        me
    }

    pub fn open(&self) {
        let open = self.0.open.borrow().clone();
        if let Some(w) = open {
            return w.win.present();
        }
        let w = Window::build(&self.0.app, &self.0.state);
        let mixer = self.clone();
        w.win.connect_unrealize(move |_| {
            mixer.0.open.take();
            crate::state::trim_heap();
            crate::state::release_code_soon();
        });
        crate::state::draw_with_gpu(&w.win);
        w.win.present();
        self.0.open.replace(Some(w));
    }
}

struct Window {
    win: gtk4::Window,
    board: Rc<Board>,
    state: SharedState,
    sound: RefCell<Option<Rc<AudioSnapshot>>>,
    /// What is drawn.
    world: RefCell<World>,
    /// The menus that the user has opened or closed.
    menus: RefCell<HashMap<Node, bool>>,
    remembered: Cell<bool>,
    memory: gtk4::ToggleButton,
    /// A slider is being moved: nothing is built again meanwhile.
    touched: Cell<Option<Instant>>,
    me: std::rc::Weak<Window>,
}

/// What a card has besides its name.
#[derive(Default)]
struct Face {
    icon: String,
    detail: String,
    faint: bool,
    /// It takes the place of the name.
    title: Option<gtk4::Widget>,
    side: Option<gtk4::Widget>,
    volume: Option<gtk4::Box>,
    menu: Option<Menu>,
}

struct Menu {
    title: &'static str,
    /// What is on, in few words.
    summary: String,
    open: bool,
    rows: Vec<gtk4::Widget>,
}

fn name_of(key: &str) -> &str {
    key.split_once(':').map_or(key, |(_, name)| name)
}

impl Window {
    fn build(app: &gtk4::Application, state: &SharedState) -> Rc<Self> {
        let win = gtk4::Window::builder().application(app).title("Mezclador").default_width(1180).default_height(680).build();
        win.add_css_class("settings");
        if !state.borrow().config.dark {
            win.add_css_class("light-glass-text");
        }
        let root = ui::vbox(0);
        root.add_css_class("p-panel");
        let (head, _) = ui::header("Mezclador", "Arrastra un cable de un punto a otro. Suelta su punta en el aire para quitarlo, o tócalo para su volumen");
        head.add_css_class("mix-head");
        let memory = gtk4::ToggleButton::new();
        memory.add_css_class("p-btn");
        memory.set_valign(gtk4::Align::Center);
        memory.set_tooltip_text(Some("Las que no están abiertas, con sus cables: al abrirse vuelven a ellos"));
        head.append(&memory);
        let channel = ui::text_button("Nuevo canal");
        channel.set_tooltip_text(Some("Para juntar varias apps y mandarlas a donde quieras"));
        head.append(&channel);
        let combined = ui::text_button("Nuevo micrófono");
        combined.set_tooltip_text(Some("Junta micrófonos y apps en uno solo, que ven Discord y las demás"));
        head.append(&combined);
        root.append(&head);
        let board = Board::new();
        let scroll = gtk4::ScrolledWindow::builder().vexpand(true).hexpand(true).child(&board.root).build();
        scroll.add_css_class("p-scroll");
        root.append(&scroll);
        win.set_child(Some(&root));

        let me = Rc::new_cyclic(|weak| Self {
            win,
            board,
            state: state.clone(),
            sound: RefCell::default(),
            world: RefCell::default(),
            menus: RefCell::default(),
            remembered: Cell::new(false),
            memory: memory.clone(),
            touched: Cell::new(None),
            me: weak.clone(),
        });
        me.board.set_hands(Rc::new(MyHands(Rc::downgrade(&me))));
        let weak = Rc::downgrade(&me);
        memory.connect_toggled(move |b| {
            if let Some(me) = weak.upgrade().filter(|me| me.remembered.replace(b.is_active()) != b.is_active()) {
                me.fill();
            }
        });
        for (b, side, name) in [(channel, Side::Out, "Canal"), (combined, Side::In, "Micrófono combinado")] {
            let weak = Rc::downgrade(&me);
            b.connect_clicked(move |_| {
                let n = super::buses(side).len() + 1;
                super::add(side, &format!("{name} {n}"), &[]);
                if let Some(me) = weak.upgrade() {
                    me.fill();
                }
            });
        }
        me.look();
        me
    }

    /// Asks how the sound is, and draws it if something is not where it was.
    fn look(&self) {
        let me = self.me.clone();
        ui::background(sys_control::fetch_audio_snapshot, move |new| {
            let Some(me) = me.upgrade() else { return };
            let busy = me.board.is_pulling() || me.touched.get().is_some_and(|t| t.elapsed() < Duration::from_millis(900));
            if busy {
                let later = me.me.clone();
                glib::timeout_add_local_once(Duration::from_secs(1), move || {
                    if let Some(me) = later.upgrade() {
                        me.look();
                    }
                });
                return;
            }
            let face = |s: &AudioSnapshot| {
                let names = |all: &[AudioDevice]| all.iter().map(|d| (d.name.clone(), d.is_default)).collect::<Vec<_>>();
                (names(&s.sinks), names(&s.sources), s.app_streams.iter().map(|a| a.index).collect::<Vec<_>>())
            };
            let same = me.sound.borrow().as_ref().is_some_and(|old| face(old) == face(&new)) && *me.world.borrow() == World::now();
            me.sound.replace(Some(Rc::new(new)));
            if !same {
                me.fill();
            }
        });
    }

    fn run(&self, steps: Vec<Step>) {
        graph::run(steps);
        self.fill();
    }

    fn touch(&self) {
        self.touched.set(Some(Instant::now()));
    }

    // -------------------------------------------------------------- the board

    fn fill(&self) {
        let Some(sound) = self.sound.borrow().clone() else { return };
        let world = World::now();
        let b = &self.board;
        b.clear();
        let real = |all: &[AudioDevice], side: Side| {
            let ready = audio_home::ready(side);
            all.iter().filter(|d| !super::is_ours(&d.name) && (ready.contains(&d.name) || d.is_default)).cloned().collect::<Vec<_>>()
        };
        let (outs, mics) = (real(&sound.sinks, Side::Out), real(&sound.sources, Side::In));
        let cables = world.cables();
        let is_there = |n: &Node| match n {
            Node::Out(d) => outs.iter().any(|o| o.name == *d),
            Node::Mic(d) => mics.iter().any(|m| m.name == *d),
            _ => true,
        };
        // The ones with several cables are always there: the user has made them
        let hidden = |p: &Program| !p.running && !p.want.as_deref().is_some_and(super::is_own);
        let count = world.sounding.iter().chain(&world.listening).filter(|p| hidden(p)).count();
        self.memory.set_label(&format!("Otras recordadas ({count})"));
        self.memory.set_visible(count > 0);
        // Always in the same order, whichever started to sound first
        let shown = |all: &'_ [Program]| {
            let mut all: Vec<Program> = all.iter().filter(|p| self.remembered.get() || !hidden(p)).cloned().collect();
            all.sort_by_cached_key(|p| (!p.running, name_of(&p.key).to_lowercase()));
            all
        };
        let (sounding, listening) = (shown(&world.sounding), shown(&world.listening));
        // The devices that some cable of the ones in sight goes to, although they are not connected
        let seen = |n: &Node| match n {
            Node::App(k) => sounding.iter().any(|p| p.key == *k),
            Node::Listener(k) => listening.iter().any(|p| p.key == *k),
            _ => true,
        };
        let mut away: Vec<Node> = Vec::new();
        for c in cables.iter().filter(|c| seen(&c.from) && seen(&c.to)) {
            for n in [&c.from, &c.to] {
                if !is_there(n) && !away.contains(n) {
                    away.push(n.clone());
                }
            }
        }

        // Each place where sound goes has its color
        let mut targets: Vec<Node> = outs.iter().map(|d| Node::Out(d.name.clone())).collect();
        targets.extend(away.iter().filter(|n| matches!(n, Node::Out(_))).cloned());
        targets.extend(world.buses.iter().filter(|b| b.own.is_none()).map(|b| if b.side == Side::Out { Node::Channel(b.node()) } else { Node::Combined(b.node()) }));
        targets.extend(world.listening.iter().map(|p| Node::Listener(p.key.clone())));
        let color = |n: &Node| COLORS[targets.iter().position(|t| t == n).unwrap_or(0) % COLORS.len()];
        let ctx = Context { world: &world, sound: &sound, outs: &outs, mics: &mics, cables: &cables, color: &color };

        let [left, middle, right] = &b.columns;
        let title = |column: &gtk4::Box, text: &str| column.append(&ui::label(text, "set-section"));
        title(left, "Apps que suenan");
        if sounding.is_empty() {
            left.append(&hint("Cuando una app suene, aparece aquí."));
        }
        let few = sounding.iter().filter(|p| p.running).count() <= 2;
        for p in &sounding {
            left.append(&self.app_card(&ctx, p, few));
        }
        title(left, "Micrófonos");
        for d in &mics {
            left.append(&self.device_card(&Node::Mic(d.name.clone()), d));
        }
        for n in away.iter().filter(|n| matches!(n, Node::Mic(_))) {
            left.append(&self.away_card(n));
        }
        let mixers: Vec<_> = world.buses.iter().filter(|b| b.own.is_none()).collect();
        if !mixers.is_empty() {
            title(middle, "Mezclas");
        }
        for m in mixers {
            middle.append(&self.mixer_card(&ctx, m));
        }
        title(right, "Salidas");
        for d in &outs {
            right.append(&self.device_card(&Node::Out(d.name.clone()), d));
        }
        for n in away.iter().filter(|n| matches!(n, Node::Out(_))) {
            right.append(&self.away_card(n));
        }
        title(right, "Apps que escuchan");
        if listening.is_empty() {
            right.append(&hint("Discord, OBS… cuando usen un micrófono."));
        }
        for p in &listening {
            right.append(&self.listener_card(&ctx, p));
        }

        let running = |n: &Node| match n {
            Node::App(k) => world.sounding.iter().any(|p| p.key == *k && p.running),
            Node::Listener(k) => world.listening.iter().any(|p| p.key == *k && p.running),
            n => is_there(n),
        };
        let drawn = cables
            .iter()
            .filter(|c| seen(&c.from) && seen(&c.to))
            .map(|c| Drawn { live: running(&c.from) && running(&c.to), color: color(&c.to), cable: c.clone() })
            .collect();
        b.set_cables(drawn);
        self.world.replace(world);
    }

    /// A card with its ports: on the left what it takes, on the right what it gives.
    fn card(&self, node: &Node, name: &str, face: Face, (takes, gives): (bool, bool)) -> gtk4::Box {
        let card = ui::vbox(6);
        card.add_css_class("mix-node");
        card.set_size_request(CARD, -1);
        if face.faint {
            card.add_css_class("mix-closed");
        }
        let head = ui::hbox(10);
        let icon = crate::icons::make_themed_icon(&face.icon, 26);
        icon.set_valign(gtk4::Align::Center);
        head.append(&icon);
        let text = ui::vbox(0);
        text.set_hexpand(true);
        text.set_valign(gtk4::Align::Center);
        match &face.title {
            Some(own) => text.append(own),
            None => {
                let name = ui::label(name, "p-name");
                name.set_max_width_chars(18);
                name.set_tooltip_text(Some(&name.text()));
                text.append(&name);
            }
        }
        if !face.detail.is_empty() {
            let detail = ui::label(&face.detail, "p-detail");
            detail.set_max_width_chars(20);
            text.append(&detail);
        }
        head.append(&text);
        if let Some(side) = &face.side {
            head.append(side);
        }
        card.append(&head);
        if let Some(v) = &face.volume {
            card.append(v);
        }
        if let Some(menu) = face.menu {
            self.add_menu(node, &card, menu);
        }
        let row = ui::hbox(2);
        if takes {
            row.append(&self.board.port(node, true));
        }
        row.append(&card);
        if gives {
            row.append(&self.board.port(node, false));
        }
        row
    }

    fn add_menu(&self, node: &Node, card: &gtk4::Box, menu: Menu) {
        let open = self.menus.borrow().get(node).copied().unwrap_or(menu.open);
        let line = ui::hbox(8);
        let title = ui::label(menu.title, "p-detail");
        line.append(&title);
        let summary = ui::label(&menu.summary, "mix-summary");
        summary.set_hexpand(true);
        summary.set_xalign(1.0);
        summary.set_max_width_chars(16);
        line.append(&summary);
        let arrow = ui::icon(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }, 14);
        line.append(&arrow);
        let toggle = ui::row_button(&line);
        toggle.add_css_class("mix-menu");
        card.append(&toggle);
        let list = ui::vbox(1);
        for r in &menu.rows {
            list.append(r);
        }
        list.set_visible(open);
        card.append(&list);
        let (me, node) = (self.me.clone(), node.clone());
        toggle.connect_clicked(move |_| {
            let open = !list.is_visible();
            list.set_visible(open);
            arrow.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            if let Some(me) = me.upgrade() {
                me.menus.borrow_mut().insert(node.clone(), open);
                me.board.redraw();
                // Again when everything is in its new place
                glib::idle_add_local_once(move || me.board.redraw());
            }
        });
    }

    /// Something of a menu that can be on or off, with the volume of its cable if it has one.
    fn option(&self, name: &str, color: Option<Color>, on: bool, leg: Option<(String, Leg)>, run: impl Fn(&Window) + 'static) -> gtk4::Widget {
        let line = ui::hbox(8);
        let dot = gtk4::DrawingArea::new();
        dot.set_content_width(12);
        dot.set_content_height(12);
        dot.set_valign(gtk4::Align::Center);
        dot.set_draw_func(move |w, cr, _, _| {
            let ink = w.color();
            let (r, g, b) = color.unwrap_or((ink.red() as f64, ink.green() as f64, ink.blue() as f64));
            cr.arc(6.0, 6.0, 4.4, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(r, g, b, if on { 1.0 } else { 0.55 });
            cr.set_line_width(1.6);
            let _ = if on { cr.fill() } else { cr.stroke() };
        });
        line.append(&dot);
        let label = ui::label(name, "mix-option");
        label.set_hexpand(true);
        label.set_max_width_chars(20);
        label.set_tooltip_text(Some(name));
        line.append(&label);
        if on {
            line.append(&ui::check());
        }
        let b = ui::row_button(&line);
        b.add_css_class("mix-row");
        let me = self.me.clone();
        b.connect_clicked(move |_| {
            // The card is about to be another one
            let me = me.clone();
            if let Some(me) = me.upgrade() {
                run(&me);
            }
        });
        let Some((bus, leg)) = leg.filter(|_| on) else { return b.upcast() };
        let both = ui::vbox(0);
        both.append(&b);
        both.append(&self.leg_volume(bus, leg));
        both.upcast()
    }

    fn leg_volume(&self, bus: String, leg: Leg) -> gtk4::Box {
        let (me, other) = (self.me.clone(), self.me.clone());
        let (b, d) = ((bus.clone(), bus), (leg.device.clone(), leg.device));
        let volume = move |v: u32| {
            super::change_leg(&b.0, &d.0, |l| l.volume = v);
            if let Some(me) = me.upgrade() {
                me.touch();
                me.recolor();
            }
        };
        let mute = move || {
            super::change_leg(&b.1, &d.1, |l| l.muted = !l.muted);
            if let Some(me) = other.upgrade() {
                me.recolor();
            }
        };
        let v = ui::volume(leg.volume, leg.muted, false, volume, mute);
        v.add_css_class("mix-volume");
        v
    }

    /// The thickness of a cable is its volume: draws them again without touching the cards.
    fn recolor(&self) {
        let world = World::now();
        let new = world.cables();
        self.board.refresh_legs(&new);
        self.world.replace(world);
    }

    // -------------------------------------------------------------- the cards

    /// The row of a menu that puts or takes away the cable between two nodes.
    fn cable_option(&self, ctx: &Context, name: &str, from: Node, to: Node) -> gtk4::Widget {
        let cable = ctx.cables.iter().find(|c| c.from == from && c.to == to);
        let on = cable.is_some_and(|c| !c.follows);
        let color = Some((ctx.color)(&to));
        self.option(name, color, on, cable.and_then(|c| c.leg.clone()), move |me| {
            let w = World::now();
            let there = w.cables().into_iter().find(|c| c.from == from && c.to == to && !c.follows);
            let steps = match &there {
                Some(c) => w.disconnect(c),
                None => w.connect(&from, &to).unwrap_or_default(),
            };
            me.run(steps);
        })
    }

    fn follow_option(&self, name: &str, side: Side, p: &Program) -> gtk4::Widget {
        let key = p.key.clone();
        self.option(name, None, p.want.is_none(), None, move |me| me.run(World::now().follow(side, &key)))
    }

    fn icon_of(&self, name: &str, fallback: &str) -> String {
        let st = self.state.borrow();
        let wanted = name.to_lowercase();
        let app = st.find_app_for_window(&wanted).or_else(|| st.apps.iter().find(|a| !a.is_setting() && a.name_lower == wanted));
        app.map_or(fallback.to_string(), |a| a.icon.clone())
    }

    fn app_card(&self, ctx: &Context, p: &Program, few: bool) -> gtk4::Box {
        let node = Node::App(p.key.clone());
        let streams: Vec<_> = ctx.sound.app_streams.iter().filter(|a| a.key == p.key).cloned().collect();
        let name = streams.first().map_or(name_of(&p.key).to_string(), |a| a.app_name.clone());
        let given = streams.first().map(|a| a.icon_name.clone()).unwrap_or_default();
        let volume = streams.first().map(|first| {
            let ids: Vec<u32> = streams.iter().map(|a| a.index).collect();
            let (me, others) = (self.me.clone(), ids.clone());
            let set = move |v| {
                ids.iter().for_each(|id| sys_control::set_app_volume(*id, v));
                me.upgrade().inspect(|me| me.touch());
            };
            let mute = move || others.iter().for_each(|id| sys_control::toggle_app_mute(*id));
            small(ui::volume(first.volume_pct, first.muted, false, set, mute))
        });
        let mut rows = vec![self.follow_option("La que esté en uso", Side::Out, p)];
        for d in ctx.outs {
            let to = Node::Out(d.name.clone());
            rows.push(self.cable_option(ctx, &d.description, node.clone(), to));
        }
        let mine: Vec<&Cable> = ctx.cables.iter().filter(|c| c.from == node && matches!(c.to, Node::Out(_) | Node::Channel(_))).collect();
        // The ones that are not connected now, to be able to take them out
        for c in mine.iter().filter(|c| matches!(&c.to, Node::Out(d) if !ctx.outs.iter().any(|o| o.name == *d))) {
            rows.push(self.cable_option(ctx, &format!("{} (sin conectar)", ctx.label(&c.to)), node.clone(), c.to.clone()));
        }
        for b in ctx.world.buses.iter().filter(|b| b.side == Side::Out && b.own.is_none()) {
            let to = Node::Channel(b.node());
            rows.push(self.cable_option(ctx, &b.name, node.clone(), to));
        }
        let summary = match mine.as_slice() {
            [] => "Ninguna: no suena".to_string(),
            [one] => ctx.label(&one.to),
            many => format!("{} salidas", many.len()),
        };
        let face = Face {
            icon: self.icon_of(&name, if given.is_empty() { "audio-x-generic" } else { &given }),
            detail: if p.running { String::new() } else { CLOSED.into() },
            faint: !p.running,
            volume,
            menu: Some(Menu { title: "Salidas", summary, open: few && p.running, rows }),
            ..Face::default()
        };
        self.card(&node, &name, face, (false, true))
    }

    fn listener_card(&self, ctx: &Context, p: &Program) -> gtk4::Box {
        let node = Node::Listener(p.key.clone());
        let mut rows = vec![self.follow_option("El que esté en uso", Side::In, p)];
        for d in ctx.mics {
            rows.push(self.cable_option(ctx, &d.description, Node::Mic(d.name.clone()), node.clone()));
        }
        for b in ctx.world.buses.iter().filter(|b| b.side == Side::In && b.own.is_none()) {
            rows.push(self.cable_option(ctx, &b.name, Node::Combined(b.node()), node.clone()));
        }
        let mine: Vec<&Cable> = ctx.cables.iter().filter(|c| c.to == node).collect();
        for c in mine.iter().filter(|c| matches!(c.from, Node::App(_) | Node::Channel(_))) {
            rows.push(self.cable_option(ctx, &format!("Lo que suena en {}", ctx.label(&c.from)), c.from.clone(), node.clone()));
        }
        let summary = match mine.as_slice() {
            [] => "Nada".to_string(),
            [one] => ctx.label(&one.from),
            many => format!("{} entradas", many.len()),
        };
        let name = name_of(&p.key).to_string();
        let face = Face {
            icon: self.icon_of(&name, "audio-input-microphone"),
            detail: if p.running { String::new() } else { CLOSED.into() },
            faint: !p.running,
            menu: Some(Menu { title: "Escucha", summary, open: false, rows }),
            ..Face::default()
        };
        self.card(&node, &name, face, (true, false))
    }

    fn device_card(&self, node: &Node, d: &AudioDevice) -> gtk4::Box {
        let microphone = matches!(node, Node::Mic(_));
        let side = if microphone { Side::In } else { Side::Out };
        let (a, b, me) = (d.name.clone(), d.name.clone(), self.me.clone());
        let set = move |v| {
            if microphone { sys_control::set_source_volume(&a, v) } else { sys_control::set_sink_volume(&a, v) }
            me.upgrade().inspect(|me| me.touch());
        };
        let mute = move || if microphone { sys_control::toggle_source_mute(&b) } else { sys_control::toggle_sink_mute(&b) };
        let main = ui::text_button(if d.is_default { "En uso" } else { "Usar" });
        main.set_tooltip_text(Some("La que usan las apps sin cables propios"));
        if d.is_default {
            main.add_css_class("p-btn-main");
        }
        let (me, name) = (self.me.clone(), d.name.clone());
        main.connect_clicked(move |_| {
            audio_home::choose_main(side, &name);
            if let Some(me) = me.upgrade() {
                me.fill();
            }
        });
        let port = d.port_desc.clone().filter(|p| !d.description.contains(p.as_str())).unwrap_or_default();
        let face = Face {
            icon: d.icon_name.clone(),
            detail: port,
            side: Some(main.upcast()),
            volume: Some(small(ui::volume(d.volume_pct, d.muted, microphone, set, mute))),
            ..Face::default()
        };
        self.card(node, &d.description, face, (!microphone, microphone))
    }

    fn away_card(&self, node: &Node) -> gtk4::Box {
        let (Node::Out(d) | Node::Mic(d)) = node else { return ui::hbox(0) };
        let microphone = matches!(node, Node::Mic(_));
        let name = audio_home::view(if microphone { Side::In } else { Side::Out }).label(d);
        let icon = if microphone { "audio-input-microphone" } else { "audio-speakers" };
        let face = Face { icon: icon.into(), detail: "Sin conectar: vuelve solo".into(), faint: true, ..Face::default() };
        self.card(node, &name, face, (!microphone, microphone))
    }

    /// One that the user has made: what goes in comes out.
    fn mixer_card(&self, ctx: &Context, bus: &super::Bus) -> gtk4::Box {
        let id = bus.node();
        let out = bus.side == Side::Out;
        let node = if out { Node::Channel(id.clone()) } else { Node::Combined(id.clone()) };
        let name = gtk4::Entry::new();
        name.add_css_class("p-entry");
        name.set_text(&bus.name);
        name.set_max_length(28);
        name.set_width_chars(8);
        name.set_hexpand(true);
        let save = {
            let id = id.clone();
            move |n: &gtk4::Entry| {
                let text = n.text().trim().to_string();
                if !text.is_empty() && super::name_of(&id).is_some_and(|now| now != text) {
                    super::rename(&id, &text);
                }
            }
        };
        name.connect_activate(save.clone());
        let focus = gtk4::EventControllerFocus::new();
        let field = name.downgrade();
        focus.connect_leave(move |_| {
            field.upgrade().inspect(&save);
        });
        name.add_controller(focus);
        let delete = ui::icon_button("edit-delete-symbolic", "Quitar esta mezcla");
        let (me, gone) = (self.me.clone(), id.clone());
        delete.connect_clicked(move |_| {
            super::remove(&gone);
            if let Some(me) = me.upgrade() {
                me.fill();
            }
        });
        let mut rows = Vec::new();
        if out {
            for d in ctx.outs {
                let to = Node::Out(d.name.clone());
                rows.push(self.cable_option(ctx, &d.description, node.clone(), to));
            }
        } else {
            for d in ctx.mics {
                rows.push(self.cable_option(ctx, &d.description, Node::Mic(d.name.clone()), node.clone()));
            }
            // The whole of an output has no cable: only its place here
            for d in ctx.outs {
                let heard = format!("{}.monitor", d.name);
                let leg = bus.leg(&heard).cloned();
                let bus = id.clone();
                let on = leg.is_some();
                rows.push(self.option(&format!("Todo lo de {}", d.description), Some((ctx.color)(&node)), on, leg.map(|l| (id.clone(), l)), move |me| {
                    let step = if on { Step::Unplug(bus.clone(), heard.clone()) } else { Step::Plug(bus.clone(), heard.clone()) };
                    me.run(vec![step]);
                }));
            }
        }
        let face = Face {
            icon: if out { "audio-card" } else { "audio-input-microphone" }.into(),
            detail: if out { "Canal" } else { "Micrófono combinado" }.into(),
            title: Some(name.upcast()),
            side: Some(delete.upcast()),
            menu: Some(Menu { title: if out { "Salidas" } else { "Junta" }, summary: format!("{}", bus.legs.len()), open: true, rows }),
            ..Face::default()
        };
        self.card(&node, &bus.name, face, (true, true))
    }

    /// The volume of a cable, and how to take it out.
    fn cable_menu(&self, cable: &Cable, x: f64, y: f64) {
        let pop = gtk4::Popover::new();
        pop.add_css_class("mix-pop");
        pop.set_parent(&self.board.root);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let body = ui::vbox(8);
        body.set_size_request(270, -1);
        let world = World::now();
        let label = |n: &Node| label_of(&world, n);
        body.append(&ui::label(&format!("{} → {}", label(&cable.from), label(&cable.to)), "p-name"));
        match &cable.leg {
            Some((bus, leg)) => body.append(&self.leg_volume(bus.clone(), leg.clone())),
            None if cable.follows => body.append(&ui::label("Sigue al dispositivo que esté en uso", "p-detail")),
            None => body.append(&ui::label("Con un solo cable, el volumen es el de la app", "p-detail")),
        }
        let out = ui::text_button("Desconectar");
        let (me, cable, weak) = (self.me.clone(), cable.clone(), pop.downgrade());
        out.connect_clicked(move |_| {
            weak.upgrade().inspect(|p| p.popdown());
            if let Some(me) = me.upgrade() {
                me.run(World::now().disconnect(&cable));
            }
        });
        body.append(&out);
        pop.set_child(Some(&body));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
    }
}

struct Context<'a> {
    world: &'a World,
    sound: &'a AudioSnapshot,
    outs: &'a [AudioDevice],
    mics: &'a [AudioDevice],
    cables: &'a [Cable],
    color: &'a dyn Fn(&Node) -> Color,
}

impl Context<'_> {
    fn label(&self, n: &Node) -> String {
        label_of(self.world, n)
    }
}

fn label_of(world: &World, n: &Node) -> String {
    match n {
        Node::App(k) | Node::Listener(k) => name_of(k).to_string(),
        Node::Out(d) => audio_home::view(Side::Out).label(d),
        Node::Mic(d) => audio_home::view(Side::In).label(d),
        Node::Channel(b) | Node::Combined(b) => world.buses.iter().find(|x| x.node() == *b).map(|x| x.name.clone()).unwrap_or_default(),
    }
}

fn small(volume: gtk4::Box) -> gtk4::Box {
    volume.add_css_class("mix-volume");
    volume
}

fn hint(text: &str) -> gtk4::Label {
    let l = ui::paragraph(text, "p-detail");
    l.set_max_width_chars(30);
    l
}

struct MyHands(std::rc::Weak<Window>);

impl Hands for MyHands {
    fn can_go(&self, from: &Node, to: &Node) -> bool {
        World::now().connect(from, to).is_some()
    }

    fn plugged(&self, from: &Node, to: &Node, old: Option<&Cable>) {
        let Some(me) = self.0.upgrade() else { return };
        graph::run(World::now().connect(from, to).unwrap_or_default());
        if let Some(old) = old {
            // It may be another copy now, in the same place
            let w = World::now();
            let there = w.cables().into_iter().find(|c| c.from == old.from && c.to == old.to);
            graph::run(there.map(|c| w.disconnect(&c)).unwrap_or_default());
        }
        me.fill();
    }

    fn unplugged(&self, cable: &Cable) {
        if let Some(me) = self.0.upgrade() {
            me.run(World::now().disconnect(cable));
        }
    }

    fn clicked(&self, cable: &Cable, x: f64, y: f64) {
        if let Some(me) = self.0.upgrade() {
            me.cable_menu(cable, x, y);
        }
    }
}
