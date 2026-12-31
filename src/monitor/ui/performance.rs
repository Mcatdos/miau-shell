//! Every part of the computer: a small chart of each on the left, and the chosen one on the right.

use super::inspector::percent;
use super::widgets::{choices, clear, hbox, label, page, scrolled, set_text, vbox, Facts, GaugeList};
use super::{Core, Page};
use crate::monitor::charts::{draw_chart, draw_parts, Color, CPU, DISK, GPU, HEAT, MEMORY, NET};
use crate::monitor::sysinfo::{format_bytes, format_rate, format_uptime, SensorKind, SystemSnapshot};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
enum Part {
    Cpu,
    Memory,
    Gpu,
    Disk(String),
    Net(String),
    Heat,
    Battery,
}

impl Part {
    /// The parts this computer has, in the order they are shown.
    fn all(s: &SystemSnapshot) -> Vec<Self> {
        let mut parts = vec![Self::Cpu, Self::Memory];
        if s.gpu.available {
            parts.push(Self::Gpu);
        }
        // For Linux an empty card reader is also a disk
        let used = |name: &str, read: u64| {
            let device = format!("/dev/{name}");
            !name.starts_with("zram") && (read > 100 << 20 || s.mounts.iter().any(|m| m.device.starts_with(&device)))
        };
        parts.extend(s.disks.iter().filter(|d| used(&d.name, d.read_total)).map(|d| Self::Disk(d.name.clone())));
        let real = |name: &str| !["veth", "docker", "br-", "virbr", "waydroid", "tun", "vnet"].iter().any(|v| name.starts_with(v));
        parts.extend(s.net_ifaces.iter().filter(|n| n.state == "up" && real(&n.name)).map(|n| Self::Net(n.name.clone())));
        if !s.sensors.is_empty() {
            parts.push(Self::Heat);
        }
        if s.battery.present {
            parts.push(Self::Battery);
        }
        parts
    }

    fn name(&self) -> String {
        match self {
            Self::Cpu => "Procesador".into(),
            Self::Memory => "Memoria".into(),
            Self::Gpu => "Gráficos".into(),
            Self::Disk(name) => format!("Disco {name}"),
            Self::Net(name) if name.starts_with("wl") => "Wifi".into(),
            Self::Net(name) if name.starts_with('e') => "Cable de red".into(),
            Self::Net(name) => format!("Red {name}"),
            Self::Heat => "Temperatura".into(),
            Self::Battery => "Batería".into(),
        }
    }

    /// Histories in its chart.
    fn curves(&self) -> Vec<(String, Color)> {
        match self {
            Self::Cpu => vec![("cpu".into(), CPU), ("cpu-sys".into(), NET)],
            Self::Memory => vec![("mem".into(), MEMORY), ("swap".into(), DISK)],
            Self::Gpu => vec![("gpu".into(), GPU)],
            Self::Disk(name) => vec![(format!("disk-active:{name}"), DISK)],
            Self::Net(name) => vec![(format!("net-down:{name}"), NET), (format!("net-up:{name}"), CPU)],
            Self::Heat => vec![("temp".into(), HEAT)],
            Self::Battery => vec![("battery".into(), GPU)],
        }
    }

    fn brief(&self, s: &SystemSnapshot) -> String {
        match self {
            Self::Cpu => format!("{:.0} %  ·  {:.1} GHz", s.cpu.total_pct, s.cpu.avg_freq_mhz / 1000.0),
            Self::Memory => format!("{} de {}", format_bytes(s.mem.used_bytes), format_bytes(s.mem.total_bytes)),
            Self::Gpu => format!("{:.0} %", s.gpu.busy_pct),
            Self::Disk(name) => {
                s.disks.iter().find(|d| d.name == *name).map_or_else(String::new, |d| format!("{:.0} % ocupado", d.active_pct))
            }
            Self::Net(name) => s.net_ifaces.iter().find(|n| n.name == *name).map_or_else(String::new, |n| {
                format!("↓ {}  ↑ {}", format_rate(n.rx_bytes_sec), format_rate(n.tx_bytes_sec))
            }),
            Self::Heat => s.primary_temp_c.map_or_else(String::new, |t| format!("{t:.0} °C")),
            Self::Battery => format!("{} %", s.battery.capacity_pct),
        }
    }
}

struct Card {
    part: Part,
    button: gtk4::Button,
    area: gtk4::DrawingArea,
    brief: gtk4::Label,
}

/// What is on the right for the chosen part, and how to bring it up to date.
type Update = Box<dyn Fn(&SystemSnapshot)>;

struct State {
    core: Rc<Core>,
    list: gtk4::Box,
    view: gtk4::Box,
    cards: RefCell<Vec<Card>>,
    chosen: RefCell<Part>,
    by_core: Cell<bool>,
    update: RefCell<Option<Update>>,
}

pub struct PerformancePage {
    root: gtk4::Box,
    state: Rc<State>,
}

impl PerformancePage {
    pub fn new(core: &Rc<Core>) -> Self {
        let (root, _) = page("Rendimiento");
        let list = vbox(4);
        list.set_size_request(236, -1);
        let list_scroll = scrolled(&list);
        let view = vbox(16);
        view.add_css_class("part");
        let view_scroll = scrolled(&view);
        view_scroll.set_hexpand(true);
        let body = hbox(16);
        body.append(&list_scroll);
        body.append(&view_scroll);
        root.append(&body);
        let state = Rc::new(State {
            core: core.clone(),
            list,
            view,
            cards: RefCell::default(),
            chosen: RefCell::new(Part::Cpu),
            by_core: Cell::new(false),
            update: RefCell::default(),
        });
        Self { root, state }
    }
}

impl Page for PerformancePage {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn refresh(&self) {
        let s = self.state.core.snapshot();
        if s.mem.total_bytes > 0 {
            self.state.refresh(&s);
        }
    }
}

impl State {
    fn refresh(self: &Rc<Self>, s: &SystemSnapshot) {
        let parts = Part::all(s);
        let same = self.cards.borrow().iter().map(|c| &c.part).eq(parts.iter());
        if !same {
            self.make_cards(parts);
        }
        for card in self.cards.borrow().iter() {
            set_text(&card.brief, &card.part.brief(s));
            card.area.queue_draw();
        }
        if self.update.borrow().is_none() {
            self.open();
        }
        if let Some(update) = self.update.borrow().as_ref() {
            update(s);
        }
    }

    fn make_cards(self: &Rc<Self>, parts: Vec<Part>) {
        clear(&self.list);
        if !parts.contains(&self.chosen.borrow()) {
            *self.chosen.borrow_mut() = Part::Cpu;
            *self.update.borrow_mut() = None;
        }
        let cards = parts
            .into_iter()
            .map(|part| {
                let line = hbox(12);
                let area = self.chart(&part.curves(), scale_of(&part));
                area.set_content_width(68);
                area.set_content_height(42);
                area.set_hexpand(false);
                let texts = vbox(1);
                texts.set_valign(gtk4::Align::Center);
                texts.append(&label(&part.name(), "card-name"));
                let brief = label("", "card-brief");
                brief.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                texts.append(&brief);
                line.append(&area);
                line.append(&texts);
                let button = gtk4::Button::new();
                button.set_child(Some(&line));
                button.add_css_class("card");
                if part == *self.chosen.borrow() {
                    button.add_css_class("card-on");
                }
                button.connect_clicked({
                    let (state, part) = (self.clone(), part.clone());
                    move |_| {
                        *state.chosen.borrow_mut() = part.clone();
                        for card in state.cards.borrow().iter() {
                            if card.part == part {
                                card.button.add_css_class("card-on");
                            } else {
                                card.button.remove_css_class("card-on");
                            }
                        }
                        state.open();
                        state.refresh(&state.core.snapshot());
                    }
                });
                self.list.append(&button);
                Card { part, button, area, brief }
            })
            .collect();
        *self.cards.borrow_mut() = cards;
    }

    fn chart(&self, curves: &[(String, Color)], scale: Scale) -> gtk4::DrawingArea {
        let area = gtk4::DrawingArea::new();
        area.set_hexpand(true);
        let (core, curves) = (self.core.clone(), curves.to_vec());
        area.set_draw_func(move |_, cr, w, h| {
            let history = core.history.borrow();
            let series: Vec<_> = curves.iter().map(|(key, color)| (history.of(key), *color)).collect();
            let top = series.iter().flat_map(|(data, _)| data.iter()).copied().fold(0.0, f64::max);
            draw_chart(cr, w as f64, h as f64, &series, scale.max(top));
        });
        area
    }

    /// Builds the right side for the chosen part.
    fn open(self: &Rc<Self>) {
        clear(&self.view);
        let part = self.chosen.borrow().clone();
        let head = hbox(12);
        let title = label(&part.name(), "part-name");
        title.set_hexpand(true);
        let model = label("", "part-model");
        model.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        head.append(&title);
        head.append(&model);
        self.view.append(&head);
        let update = match &part {
            Part::Cpu => self.open_cpu(model),
            Part::Memory => self.open_memory(model),
            Part::Gpu => self.open_gpu(model),
            Part::Disk(name) => self.open_disk(model, name.clone()),
            Part::Net(name) => self.open_net(model, name.clone()),
            Part::Heat => self.open_heat(),
            Part::Battery => self.open_battery(model),
        };
        *self.update.borrow_mut() = Some(update);
    }

    /// Big chart with what it measures and the top of its scale over it.
    fn big_chart(&self, what: &str, height: i32, curves: &[(String, Color)], scale: Scale) -> (gtk4::DrawingArea, gtk4::Label) {
        let box_ = vbox(4);
        let line = hbox(8);
        let left = label(what, "chart-note");
        left.set_hexpand(true);
        let right = label("", "chart-note");
        line.append(&left);
        line.append(&right);
        let area = self.chart(curves, scale);
        area.set_content_height(height);
        box_.append(&line);
        box_.append(&area);
        let line = hbox(8);
        let past = label("hace un minuto", "chart-note");
        past.set_hexpand(true);
        line.append(&past);
        line.append(&label("ahora", "chart-note"));
        box_.append(&line);
        self.view.append(&box_);
        (area, right)
    }

    fn open_cpu(self: &Rc<Self>, model: gtk4::Label) -> Update {
        let by_core = self.by_core.get();
        let switch = choices(&["Todo junto", "Por núcleo"], usize::from(by_core), {
            let state = self.clone();
            move |i| {
                state.by_core.set(i == 1);
                state.open();
                state.refresh(&state.core.snapshot());
            }
        });
        switch.set_halign(gtk4::Align::Start);
        self.view.append(&switch);
        let mut areas = Vec::new();
        let mut names = Vec::new();
        if by_core {
            let grid = gtk4::Grid::new();
            grid.set_column_homogeneous(true);
            grid.set_column_spacing(10);
            grid.set_row_spacing(10);
            let count = self.core.snapshot().cpu.cores.len();
            let columns = if count > 12 { 6 } else { 4 };
            for i in 0..count {
                let cell = vbox(3);
                let name = label("", "chart-note");
                let area = self.chart(&[(format!("core{i}"), CPU)], Scale::Percent);
                area.set_content_height(84);
                cell.append(&name);
                cell.append(&area);
                grid.attach(&cell, (i % columns) as i32, (i / columns) as i32, 1, 1);
                areas.push(area);
                names.push(name);
            }
            self.view.append(&grid);
        } else {
            let (area, top) = self.big_chart("Uso  ·  en rosa, lo que gasta Linux", 230, &Part::Cpu.curves(), Scale::Percent);
            top.set_text("100 %");
            areas.push(area);
        }
        let facts = Facts::new(
            &["Uso", "Velocidad", "Temperatura", "Procesos", "Programas", "Linux", "Esperando al disco", "Carga (1, 5 y 15 min)", "Núcleos", "Encendido", "Linux instalado", "Ventilador"],
            5,
        );
        self.view.append(&facts.root);
        Box::new(move |s| {
            set_text(&model, &s.cpu.model);
            for area in &areas {
                area.queue_draw();
            }
            for (i, (name, core)) in names.iter().zip(&s.cpu.cores).enumerate() {
                set_text(name, &format!("Núcleo {}  ·  {:.0} %  ·  {:.1} GHz", i + 1, core.usage_pct, core.freq_mhz / 1000.0));
            }
            let load = s.cpu.load_avg;
            facts.set(&[
                percent(s.cpu.total_pct),
                format!("{:.2} GHz", s.cpu.avg_freq_mhz / 1000.0),
                s.primary_temp_c.map_or("—".into(), |t| format!("{t:.0} °C")),
                s.cpu.total_tasks.to_string(),
                percent(s.cpu.user_pct),
                percent(s.cpu.sys_pct),
                percent(s.cpu.iowait_pct),
                format!("{:.1}  {:.1}  {:.1}", load.0, load.1, load.2),
                s.cpu.cores.len().to_string(),
                format_uptime(s.cpu.uptime_secs),
                s.kernel.clone(),
                s.primary_fan_rpm.map_or("—".into(), |r| format!("{r} rpm")),
            ]);
        })
    }

    fn open_memory(&self, model: gtk4::Label) -> Update {
        let (area, top) = self.big_chart("En uso  ·  en amarillo, la swap", 200, &Part::Memory.curves(), Scale::Percent);
        top.set_text("100 %");
        let parts: Rc<Cell<[f64; 2]>> = Rc::default();
        let bar = gtk4::DrawingArea::new();
        bar.set_content_height(26);
        bar.set_draw_func({
            let parts = parts.clone();
            move |_, cr, w, h| {
                let [used, cached] = parts.get();
                draw_parts(cr, w as f64, h as f64, &[(used, MEMORY), (cached, CPU)]);
            }
        });
        let composition = vbox(4);
        composition.append(&label("Reparto  ·  violeta en uso, azul archivos recientes, lo demás vacío", "chart-note"));
        composition.append(&bar);
        self.view.append(&composition);
        let facts = Facts::new(&["En uso", "Disponible", "Archivos recientes", "Swap en uso", "Swap libre"], 5);
        self.view.append(&facts.root);
        let swaps = GaugeList::new("bar-mem");
        self.view.append(&label("Memoria de reserva (swap)", "part-section"));
        self.view.append(&swaps.root);
        let compressed = label("", "hint");
        compressed.set_wrap(true);
        self.view.append(&compressed);
        self.view.append(&label("En qué se va la memoria en uso", "part-section"));
        let uses = GaugeList::new("bar-mem");
        self.view.append(&uses.root);
        let folders_title = label("Carpetas que viven en la memoria", "part-section");
        self.view.append(&folders_title);
        let folders = GaugeList::new("bar-disk");
        self.view.append(&folders.root);
        let folders_note = label("Lo que se guarda ahí ocupa memoria, o swap si lleva rato sin usarse. Se vacían al reiniciar.", "hint");
        folders_note.set_wrap(true);
        self.view.append(&folders_note);
        Box::new(move |s| {
            let m = &s.mem;
            let total = m.total_bytes.max(1) as f64;
            let cached = m.available_bytes.min(m.cached_bytes + m.buffers_bytes);
            set_text(&model, &format_bytes(m.total_bytes));
            parts.set([m.used_bytes as f64 / total, cached as f64 / total]);
            bar.queue_draw();
            area.queue_draw();
            facts.set(&[
                format!("{} ({:.0} %)", format_bytes(m.used_bytes), m.used_pct),
                format_bytes(m.available_bytes),
                format_bytes(m.cached_bytes + m.buffers_bytes),
                format!("{} ({:.0} %)", format_bytes(m.swap_used_bytes), m.swap_pct),
                format_bytes(m.swap_avail_bytes),
            ]);
            let items: Vec<_> = m
                .swap_devices
                .iter()
                .map(|d| {
                    let full = d.used_bytes as f64 / d.size_bytes.max(1) as f64;
                    let name = if d.name.contains("zram") { "Comprimida en la memoria (zram)".into() } else { format!("En el disco ({})", d.name) };
                    (name, format!("{} de {}", format_bytes(d.used_bytes), format_bytes(d.size_bytes)), full, full > 0.9)
                })
                .collect();
            swaps.set(&items);
            let z = &m.zram;
            let mut notes = Vec::new();
            if z.present {
                notes.push(format!(
                    "zram guarda {} en solo {} de memoria ({:.1} veces menos, con {}).",
                    format_bytes(z.orig_bytes),
                    format_bytes(z.mem_used_bytes),
                    z.ratio,
                    z.algorithm
                ));
            }
            if m.zswap.enabled {
                notes.push(format!("zswap también está activo ({}, hasta el {} % de la memoria).", m.zswap.compressor, m.zswap.max_pool_pct));
            }
            if m.swap_devices.is_empty() {
                notes.push("Este equipo no tiene swap.".into());
            }
            set_text(&compressed, &notes.join(" "));
            let mut parts = vec![("Programas abiertos", m.programs_bytes)];
            if z.present || m.zswap.enabled {
                parts.push(("Memoria comprimida: lo que los programas llevan rato sin usar", m.compressed_bytes()));
            }
            parts.push(("Archivos temporales y memoria compartida entre programas", m.shared_bytes));
            parts.push(("Linux y sus controladores", m.system_bytes()));
            let items: Vec<_> = parts
                .into_iter()
                .map(|(name, bytes)| {
                    let part = bytes as f64 / total;
                    (name.into(), format!("{}  ·  {:.0} %", format_bytes(bytes), part * 100.0), part, false)
                })
                .collect();
            uses.set(&items);
            let items: Vec<_> = s
                .mounts
                .iter()
                .filter(|m| m.fs_type == "tmpfs")
                .map(|m| (m, m.total_bytes.saturating_sub(m.avail_bytes)))
                .filter(|(m, used)| m.mount_point == "/tmp" || *used > 16 << 20)
                .map(|(m, used)| {
                    let value = format!("{} de {} como máximo", format_bytes(used), format_bytes(m.total_bytes));
                    (m.mount_point.clone(), value, m.used_pct / 100.0, m.used_pct >= 90.0)
                })
                .collect();
            folders_title.set_visible(!items.is_empty());
            folders_note.set_visible(!items.is_empty());
            folders.set(&items);
        })
    }

    fn open_gpu(&self, model: gtk4::Label) -> Update {
        let (area, top) = self.big_chart("Uso", 230, &Part::Gpu.curves(), Scale::Percent);
        top.set_text("100 %");
        let facts = Facts::new(&["Uso", "Velocidad", "Mínima", "Máxima"], 5);
        self.view.append(&facts.root);
        Box::new(move |s| {
            let g = &s.gpu;
            set_text(&model, &g.name);
            area.queue_draw();
            let mhz = |f: u32| if f == 0 { "—".into() } else { format!("{f} MHz") };
            facts.set(&[percent(g.busy_pct), mhz(g.cur_freq_mhz), mhz(g.min_freq_mhz), mhz(g.max_freq_mhz)]);
        })
    }

    fn open_disk(&self, model: gtk4::Label, name: String) -> Update {
        let (busy, top) = self.big_chart("Tiempo ocupado", 150, &Part::Disk(name.clone()).curves(), Scale::Percent);
        top.set_text("100 %");
        let speeds = [(format!("disk-read:{name}"), CPU), (format!("disk-write:{name}"), NET)];
        let (speed, speed_top) = self.big_chart("Velocidad  ·  azul lectura, rosa escritura", 120, &speeds, Scale::Rate(1e6));
        let facts = Facts::new(&["Ocupado", "Lectura", "Escritura", "Operaciones por segundo", "Leído desde el inicio", "Escrito desde el inicio"], 3);
        self.view.append(&facts.root);
        let space_title = label("Espacio", "part-section");
        self.view.append(&space_title);
        let space = GaugeList::new("bar-disk");
        self.view.append(&space.root);
        let core = self.core.clone();
        Box::new(move |s| {
            busy.queue_draw();
            speed.queue_draw();
            let history = core.history.borrow();
            let top = speeds.iter().flat_map(|(key, _)| history.of(key).iter()).copied().fold(0.0, f64::max);
            set_text(&speed_top, &format_rate(Scale::Rate(1e6).max(top)));
            set_text(&model, &format!("/dev/{name}"));
            if let Some(d) = s.disks.iter().find(|d| d.name == name) {
                facts.set(&[
                    percent(d.active_pct),
                    format_rate(d.read_bytes_sec),
                    format_rate(d.write_bytes_sec),
                    format!("{:.0}", d.iops),
                    format_bytes(d.read_total),
                    format_bytes(d.write_total),
                ]);
            }
            // The same partition may be in several places (btrfs)
            let mut seen = std::collections::HashSet::new();
            let device = format!("/dev/{name}");
            let items: Vec<_> = s
                .mounts
                .iter()
                .filter(|m| m.device.starts_with(&device) && seen.insert(&m.device))
                .map(|m| {
                    let value = format!("{} libres de {}", format_bytes(m.avail_bytes), format_bytes(m.total_bytes));
                    (format!("{}  ({})", m.mount_point, m.fs_type), value, m.used_pct / 100.0, m.used_pct >= 90.0)
                })
                .collect();
            space_title.set_visible(!items.is_empty());
            space.set(&items);
        })
    }

    fn open_net(&self, model: gtk4::Label, name: String) -> Update {
        let curves = Part::Net(name.clone()).curves();
        let (area, chart_top) = self.big_chart("Velocidad  ·  rosa bajada, azul subida", 230, &curves, Scale::Rate(1e4));
        let facts = Facts::new(&["Bajada", "Subida", "Dirección", "Bajado desde el inicio", "Subido desde el inicio"], 3);
        self.view.append(&facts.root);
        let core = self.core.clone();
        Box::new(move |s| {
            area.queue_draw();
            let history = core.history.borrow();
            let top = curves.iter().flat_map(|(key, _)| history.of(key).iter()).copied().fold(0.0, f64::max);
            set_text(&chart_top, &format_rate(Scale::Rate(1e4).max(top)));
            set_text(&model, &name);
            if let Some(n) = s.net_ifaces.iter().find(|n| n.name == name) {
                facts.set(&[
                    format_rate(n.rx_bytes_sec),
                    format_rate(n.tx_bytes_sec),
                    if n.ipv4.is_empty() { "—".into() } else { n.ipv4.clone() },
                    format_bytes(n.rx_total),
                    format_bytes(n.tx_total),
                ]);
            }
        })
    }

    fn open_heat(&self) -> Update {
        let (area, top) = self.big_chart("Procesador", 170, &Part::Heat.curves(), Scale::Fixed(105.0));
        top.set_text("105 °C");
        self.view.append(&label("Sensores", "part-section"));
        let sensors = GaugeList::new("bar-heat");
        self.view.append(&sensors.root);
        Box::new(move |s| {
            area.queue_draw();
            let items: Vec<_> = s
                .sensors
                .iter()
                .map(|r| {
                    let name = sensor_name(&r.chip, &r.label);
                    match r.kind {
                        SensorKind::Temp { celsius, crit } => {
                            let limit = crit.filter(|c| *c > 40.0).unwrap_or(100.0);
                            let value = crit.map_or(format!("{celsius:.0} °C"), |c| format!("{celsius:.0} °C  (máx. {c:.0})"));
                            (name, value, celsius / limit, celsius >= 85.0)
                        }
                        SensorKind::Fan { rpm, max_rpm } => {
                            let limit = max_rpm.unwrap_or(5500).max(1000);
                            (name, format!("{rpm} rpm"), rpm as f64 / limit as f64, false)
                        }
                        SensorKind::Power { watts } => (name, format!("{watts:.1} W"), watts / 65.0, false),
                    }
                })
                .collect();
            sensors.set(&items);
        })
    }

    fn open_battery(&self, model: gtk4::Label) -> Update {
        let (area, top) = self.big_chart("Potencia que entra o sale", 170, &Part::Battery.curves(), Scale::Fixed(65.0));
        top.set_text("65 W");
        let gauges = GaugeList::new("bar-gpu");
        self.view.append(&gauges.root);
        let facts = Facts::new(&["Estado", "Potencia", "Voltaje", "Corriente", "Ciclos de carga"], 5);
        self.view.append(&facts.root);
        Box::new(move |s| {
            let b = &s.battery;
            area.queue_draw();
            set_text(&model, &b.model);
            let (charge, health) = (b.capacity_pct as f64 / 100.0, b.health_pct / 100.0);
            gauges.set(&[
                ("Carga".into(), format!("{} %", b.capacity_pct), charge, charge < 0.15),
                ("Salud: cuánto guarda respecto a cuando era nueva".into(), format!("{:.0} %", b.health_pct), health, health < 0.5),
            ]);
            let state = match b.status.as_str() {
                "Charging" => "Cargando",
                "Discharging" => "En uso",
                "Full" => "Llena",
                "Not charging" => "Conectada, sin cargar",
                _ => "—",
            };
            facts.set(&[
                state.into(),
                format!("{:.1} W", b.power_watts),
                format!("{:.2} V", b.voltage_v),
                format!("{:.2} A", b.current_a),
                b.cycles.to_string(),
            ]);
        })
    }
}

/// Sensors have the names of their chips.
fn sensor_name(chip: &str, label: &str) -> String {
    if let Some(n) = label.strip_prefix("Core ").and_then(|n| n.parse::<u32>().ok()) {
        return format!("Núcleo {}", n + 1);
    }
    if label.starts_with("Package id") || label == "Tctl" {
        return "Procesador entero".into();
    }
    let place = match chip {
        c if c.starts_with("pch") => "Chipset de la placa",
        c if c.starts_with("iwlwifi") || c.contains("phy") => "Wifi",
        c if c.starts_with("nvme") || c == "drivetemp" => "Disco",
        c if c.starts_with("BAT") => "Batería",
        "acpitz" => "Placa",
        "dell_smm" | "dell_ddv" => "Equipo (Dell)",
        "amdgpu" | "i915" | "xe" => "Gráficos",
        other => other,
    };
    // "Temp 1" adds nothing if it is the only one, but nothing tells which it is either
    format!("{place}  ·  {label}")
}

/// What the top of a chart is worth.
#[derive(Clone, Copy)]
enum Scale {
    Percent,
    Fixed(f64),
    /// The highest value of the last minute, and never less than this.
    Rate(f64),
}

impl Scale {
    fn max(self, top: f64) -> f64 {
        match self {
            Self::Percent => 100.0,
            Self::Fixed(max) => max,
            Self::Rate(least) => (top * 1.15).max(least),
        }
    }
}

fn scale_of(part: &Part) -> Scale {
    match part {
        Part::Net(_) => Scale::Rate(1e4),
        Part::Heat => Scale::Fixed(105.0),
        Part::Battery => Scale::Fixed(65.0),
        _ => Scale::Percent,
    }
}
