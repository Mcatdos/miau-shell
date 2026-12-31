//! The window: navigation on the left, one page at a time on the right, and the thread that reads the
//! state of the computer.

mod actions;
mod details;
mod icons;
mod inspector;
mod performance;
mod processes;
mod services;
mod table;
mod widgets;

use crate::monitor::charts::{draw_cat_emblem, HISTORY_LEN};
use crate::monitor::sysinfo::{SystemCollector, SystemSnapshot};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use widgets::{hbox, icon_button, label, set_text, vbox};

/// What the user chose, kept from one time to the next.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub page: usize,
    pub refresh_ms: u64,
    pub narrow_menu: bool,
    pub panel: bool,
    /// Column and whether from most to least.
    pub sort: (usize, bool),
    pub details_sort: (usize, bool),
    pub tree: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { page: 0, refresh_ms: 1000, narrow_menu: false, panel: true, sort: (1, true), details_sort: (4, true), tree: false }
    }
}

impl Settings {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("miau-shell/tareas.json"))
    }

    fn load() -> Self {
        // The other one is from when it was a program apart
        let before = dirs::config_dir().map(|c| c.join("miaunitor/ajustes.json"));
        let text = [Self::path(), before].into_iter().flatten().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save(&self) {
        let (Some(path), Ok(text)) = (Self::path(), serde_json::to_string_pretty(self)) else {
            return;
        };
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, text);
    }
}

/// The last minute of everything that has a chart.
#[derive(Default)]
pub struct History(HashMap<String, VecDeque<f64>>);

impl History {
    fn push(&mut self, key: impl Into<String>, value: f64) {
        push(self.0.entry(key.into()).or_default(), value);
    }

    pub fn of(&self, key: &str) -> &VecDeque<f64> {
        static NOTHING: VecDeque<f64> = VecDeque::new();
        self.0.get(key).unwrap_or(&NOTHING)
    }

    fn record(&mut self, s: &SystemSnapshot) {
        self.push("cpu", s.cpu.total_pct);
        self.push("cpu-sys", s.cpu.sys_pct);
        for (i, core) in s.cpu.cores.iter().enumerate() {
            self.push(format!("core{i}"), core.usage_pct);
        }
        self.push("mem", s.mem.used_pct);
        self.push("swap", s.mem.swap_pct);
        self.push("gpu", s.gpu.busy_pct);
        self.push("temp", s.primary_temp_c.unwrap_or(0.0));
        self.push("battery", s.battery.power_watts);
        for d in &s.disks {
            self.push(format!("disk-active:{}", d.name), d.active_pct);
            self.push(format!("disk-read:{}", d.name), d.read_bytes_sec);
            self.push(format!("disk-write:{}", d.name), d.write_bytes_sec);
        }
        for n in &s.net_ifaces {
            self.push(format!("net-down:{}", n.name), n.rx_bytes_sec);
            self.push(format!("net-up:{}", n.name), n.tx_bytes_sec);
        }
    }
}

pub fn push(values: &mut VecDeque<f64>, value: f64) {
    while values.len() >= HISTORY_LEN {
        values.pop_front();
    }
    values.push_back(value);
}

/// What the thread has to read, and how often.
#[derive(Clone, Copy, PartialEq)]
struct Wanted {
    every: Duration,
    processes: bool,
    paused: bool,
}

/// What every page shares.
pub struct Core {
    pub window: gtk4::ApplicationWindow,
    pub now: RefCell<Rc<SystemSnapshot>>,
    pub history: RefCell<History>,
    pub settings: RefCell<Settings>,
    toast: actions::Toast,
    paused: Cell<bool>,
    hidden: Cell<bool>,
    reader: Sender<Wanted>,
}

impl Core {
    pub fn snapshot(&self) -> Rc<SystemSnapshot> {
        self.now.borrow().clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.borrow_mut();
        change(&mut settings);
        settings.save();
    }

    /// Tells the thread what is on screen: nothing else is worth reading.
    fn ask(&self) {
        let settings = self.settings.borrow();
        let hidden = self.hidden.get();
        let _ = self.reader.send(Wanted {
            every: Duration::from_millis(settings.refresh_ms.clamp(250, 10_000).max(if hidden { 2000 } else { 0 })),
            processes: !hidden && matches!(settings.page, PROCESSES | DETAILS),
            paused: self.paused.get(),
        });
    }
}

const PROCESSES: usize = 0;
const DETAILS: usize = 2;

pub trait Page {
    fn root(&self) -> gtk4::Widget;
    /// There is new data, and this page is the one on screen.
    fn refresh(&self);
    /// It has just come to the screen.
    fn enter(&self) {}
    /// Ctrl+F.
    fn find(&self) {}
}

type Deliver = Rc<dyn Fn(SystemSnapshot)>;

thread_local! {
    static DELIVER: RefCell<Option<Deliver>> = const { RefCell::new(None) };
}

fn start_reader() -> Sender<Wanted> {
    let (sender, orders) = channel::<Wanted>();
    std::thread::spawn(move || {
        let Ok(mut wanted) = orders.recv() else {
            return;
        };
        let mut collector = SystemCollector::new();
        let mut next = Instant::now();
        let mut last_processes: Option<Instant> = None;
        loop {
            let order = if wanted.paused {
                orders.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                orders.recv_timeout(next.saturating_duration_since(Instant::now()))
            };
            match order {
                Ok(new) => {
                    if new.processes && !wanted.processes || wanted.paused && !new.paused {
                        next = Instant::now();
                    }
                    wanted = new;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let snapshot = collector.collect(wanted.processes);
            next = Instant::now() + wanted.every;
            if wanted.processes {
                // Use is the difference between two readings: the second one comes sooner
                if last_processes.replace(Instant::now()).is_none() {
                    next = Instant::now() + Duration::from_millis(400);
                }
            }
            glib::idle_add_once(move || {
                let deliver = DELIVER.with_borrow(|d| d.clone());
                if let Some(deliver) = deliver {
                    deliver(snapshot);
                }
            });
        }
    });
    sender
}

/// Goes to a page.
pub type Go = Rc<dyn Fn(usize)>;

/// Opens the window, on this page or on the last one that was seen.
pub fn build(app: &gtk4::Application, page: Option<usize>) -> Go {
    crate::icons::apply_kde_icon_theme();
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Administrador de tareas")
        .default_width(1120)
        .default_height(700)
        .icon_name("miaunitor")
        .build();
    window.add_css_class("miaunitor");

    let core = Rc::new(Core {
        window: window.clone(),
        now: RefCell::new(Rc::new(SystemSnapshot::default())),
        history: RefCell::default(),
        settings: RefCell::new(Settings::load()),
        toast: actions::Toast::new(),
        paused: Cell::new(false),
        hidden: Cell::new(false),
        reader: start_reader(),
    });

    let processes = Rc::new(processes::ProcessesPage::new(&core));
    let details = Rc::new(details::DetailsPage::new(&core));
    let pages: Rc<Vec<(&str, &str, Rc<dyn Page>)>> = Rc::new(vec![
        ("Procesos", "view-app-grid-symbolic", processes),
        ("Rendimiento", "utilities-system-monitor-symbolic", Rc::new(performance::PerformancePage::new(&core))),
        ("Detalles", "view-list-details-symbolic", details),
        ("Servicios", "preferences-system-symbolic", Rc::new(services::ServicesPage::new(&core))),
    ]);

    let stack = gtk4::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    let side = vbox(4);
    side.add_css_class("side");

    // The cat, with the name when there is room for it
    let phase = Rc::new(Cell::new(0.0f64));
    let cat = gtk4::DrawingArea::new();
    cat.set_content_width(40);
    cat.set_content_height(40);
    cat.set_draw_func({
        let (core, phase) = (core.clone(), phase.clone());
        move |_, cr, w, h| draw_cat_emblem(cr, w.min(h) as f64, core.now.borrow().cpu.total_pct, phase.get())
    });
    let brand = hbox(10);
    brand.add_css_class("brand");
    let brand_name = label("Miaunitor", "brand-name");
    brand.append(&cat);
    brand.append(&brand_name);
    side.append(&brand);

    let mut wide_only: Vec<gtk4::Widget> = vec![brand_name.upcast()];
    let mut tabs = Vec::new();
    for (name, icon, page) in pages.iter() {
        stack.add_named(&page.root(), Some(name));
        let line = hbox(12);
        let image = gtk4::Image::from_icon_name(icon);
        image.set_pixel_size(18);
        let text = label(name, "");
        line.append(&image);
        line.append(&text);
        let tab = gtk4::Button::new();
        tab.set_child(Some(&line));
        tab.add_css_class("tab");
        tab.set_tooltip_text(Some(name));
        side.append(&tab);
        wide_only.push(text.upcast());
        tabs.push(tab);
    }
    let tabs = Rc::new(tabs);

    let go: Go = {
        let (core, stack, pages, tabs) = (core.clone(), stack.clone(), pages.clone(), tabs.clone());
        Rc::new(move |to| {
            let to = to.min(pages.len() - 1);
            core.change(|s| s.page = to);
            for (i, tab) in tabs.iter().enumerate() {
                if i == to {
                    tab.add_css_class("tab-on");
                } else {
                    tab.remove_css_class("tab-on");
                }
            }
            stack.set_visible_child_name(pages[to].0);
            core.ask();
            pages[to].2.enter();
            pages[to].2.refresh();
        })
    };
    for (i, tab) in tabs.iter().enumerate() {
        let go = go.clone();
        tab.connect_clicked(move |_| go(i));
    }

    let gap = vbox(0);
    gap.set_vexpand(true);
    side.append(&gap);
    let summary = label("", "side-note");
    side.append(&summary);
    wide_only.push(summary.clone().upcast());

    // Speed, pause and size of this menu
    let foot = gtk4::FlowBox::new();
    foot.set_selection_mode(gtk4::SelectionMode::None);
    foot.set_max_children_per_line(3);
    foot.add_css_class("side-foot");
    let speed = icon_button("speedometer-symbolic", "Cada cuánto se actualiza");
    speed.connect_clicked({
        let core = core.clone();
        move |b| {
            let now = core.settings.borrow().refresh_ms;
            let options = [("Cada medio segundo", 500), ("Cada segundo", 1000), ("Cada 2 segundos", 2000), ("Cada 5 segundos", 5000)];
            let items = options.map(|(text, ms)| {
                let core = core.clone();
                let mark = if ms == now { "✓  " } else { "     " };
                widgets::MenuItem::new(&format!("{mark}{text}"), move || {
                    core.change(|s| s.refresh_ms = ms);
                    core.ask();
                })
            });
            widgets::show_menu(b.upcast_ref(), 0.0, 0.0, items.into());
        }
    });
    let pause = icon_button("media-playback-pause-symbolic", "Pausar");
    pause.connect_clicked({
        let core = core.clone();
        move |b| {
            let paused = !core.paused.get();
            core.paused.set(paused);
            core.ask();
            b.set_icon_name(if paused { "media-playback-start-symbolic" } else { "media-playback-pause-symbolic" });
            b.set_tooltip_text(Some(if paused { "Seguir" } else { "Pausar" }));
        }
    });
    let fold = icon_button("sidebar-collapse-symbolic", "Menú grande o pequeño");
    let shape: Rc<dyn Fn(bool)> = {
        let (side, foot) = (side.clone(), foot.clone());
        Rc::new(move |narrow| {
            foot.set_max_children_per_line(if narrow { 1 } else { 3 });
            for w in &wide_only {
                w.set_visible(!narrow);
            }
            if narrow {
                side.add_css_class("side-narrow");
            } else {
                side.remove_css_class("side-narrow");
            }
        })
    };
    shape(core.settings.borrow().narrow_menu);
    fold.connect_clicked({
        let core = core.clone();
        move |_| {
            core.change(|s| s.narrow_menu = !s.narrow_menu);
            shape(core.settings.borrow().narrow_menu);
        }
    });
    for b in [&fold, &pause, &speed] {
        foot.insert(b, -1);
    }
    side.append(&foot);

    let content = hbox(0);
    content.append(&side);
    content.append(&stack);
    let over = gtk4::Overlay::new();
    over.set_child(Some(&content));
    over.add_overlay(&core.toast.root);
    window.set_child(Some(&over));

    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed({
        let (core, pages, go) = (core.clone(), pages.clone(), go.clone());
        move |_, key, _, state| {
            let control = state.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                gdk::Key::f if control => pages[core.settings.borrow().page].2.find(),
                gdk::Key::_1 if control => go(0),
                gdk::Key::_2 if control => go(1),
                gdk::Key::_3 if control => go(2),
                gdk::Key::_4 if control => go(3),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }
    });
    window.add_controller(keys);

    let deliver: Deliver = {
        let core = core.clone();
        let trims = Cell::new(0u32);
        Rc::new(move |snapshot| {
            core.history.borrow_mut().record(&snapshot);
            *core.now.borrow_mut() = Rc::new(snapshot);
            if core.hidden.get() {
                return;
            }
            let s = core.snapshot();
            phase.set((phase.get() + 0.13) % 1.0);
            cat.queue_draw();
            set_text(
                &summary,
                &format!(
                    "{}\n{} procesos\nEncendido {}",
                    s.hostname,
                    s.cpu.total_tasks,
                    crate::monitor::sysinfo::format_uptime(s.cpu.uptime_secs)
                ),
            );
            pages[core.settings.borrow().page].2.refresh();
            trims.set(trims.get() + 1);
            if trims.get() % 30 == 3 {
                crate::state::trim_heap();
            }
        })
    };
    DELIVER.with_borrow_mut(|d| *d = Some(deliver));

    // Minimized or on another desktop: only the charts go on, with little work
    window.connect_suspended_notify({
        let core = core.clone();
        move |w| {
            core.hidden.set(w.is_suspended());
            core.ask();
        }
    });

    let first = page.unwrap_or(core.settings.borrow().page);
    go(first);
    window.present();
    // Not in the search box: typing there has to be on purpose
    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    go
}
