//! The panels at the sides: the menu at the left and, at the right, what is changed often.

use super::super::pad::Act;
use super::super::page::{text, Choices, Page};
use super::super::window::Tv;
use super::browse::Browse;
use super::settings::Settings;
use crate::sys_control as system;
use crate::ui::vbox;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

pub struct Menu {
    root: gtk4::Box,
    list: Choices,
}

fn panel(title: &str) -> (gtk4::Box, Choices) {
    let root = vbox(0);
    root.append(&text(title, "title"));
    let list = Choices::new(false);
    root.append(&list.root());
    (root, list)
}

impl Menu {
    pub fn new(tv: &Tv) -> Rc<Self> {
        let (root, list) = panel("Menú");
        // Each one closes the menu before doing its own
        let add = |icon: &str, name: &str, run: fn(&Tv)| {
            let tv = tv.clone();
            list.add(icon, name, "", move || {
                tv.close_panel();
                run(&tv);
            });
        };
        add("home", "Inicio", |tv| tv.go_home());
        add("library", "Biblioteca", |tv| {
            tv.go_home();
            tv.push(Browse::library(tv));
        });
        add("gear", "Configuración", |tv| {
            tv.go_home();
            tv.push(Settings::new(tv));
        });
        add("power", "Energía", |tv| tv.open_panel(Power::new(tv), false));
        add("exit", "Salir al escritorio", |tv| tv.leave());
        Rc::new(Self { root, list })
    }
}

impl Page for Menu {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        self.list.act(act)
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        vec![(Act::Ok, "Elegir"), (Act::Back, "Cerrar")]
    }
}

struct Power {
    root: gtk4::Box,
    list: Choices,
}

impl Power {
    fn new(tv: &Tv) -> Rc<Self> {
        let (root, list) = panel("Energía");
        let add = |icon: &str, name: &str, sure: bool, what: &'static str| {
            let (tv, asked, end) = (tv.clone(), Rc::new(Cell::new(false)), Rc::new(std::cell::RefCell::new(None::<gtk4::Label>)));
            let label = {
                let end = end.clone();
                list.add(icon, name, "", move || {
                    // With the controller in the hand it is easy to press it without meaning to
                    if sure && !asked.replace(true) {
                        if let Some(l) = &*end.borrow() {
                            l.set_text("Pulsa otra vez");
                        }
                        return;
                    }
                    tv.close_panel();
                    system::run_session_action(what);
                })
            };
            *end.borrow_mut() = Some(label);
        };
        add("moon", "Suspender", false, "suspend");
        add("undo", "Reiniciar", true, "reboot");
        add("power", "Apagar", true, "poweroff");
        add("exit", "Cerrar sesión", true, "logout");
        Rc::new(Self { root, list })
    }
}

impl Page for Power {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        self.list.act(act)
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        vec![(Act::Ok, "Elegir"), (Act::Back, "Cerrar")]
    }
}

/// Sound, light and power.
pub struct Quick {
    root: gtk4::Box,
    list: Choices,
}

fn bar(percent: u32) -> String {
    let full = (percent.min(100) as usize).div_ceil(10);
    format!("{}{}  {percent} %", "▰".repeat(full), "▱".repeat(10 - full))
}

impl Quick {
    pub fn new(_tv: &Tv) -> Rc<Self> {
        let (root, list) = panel("Acceso rápido");
        let slot = || Rc::new(std::cell::RefCell::new(None::<gtk4::Label>));
        let say = |slot: &Rc<std::cell::RefCell<Option<gtk4::Label>>>, words: &str| {
            if let Some(l) = &*slot.borrow() {
                l.set_text(words);
            }
        };

        let (volume, muted) = system::fetch_default_volume_fast();
        let (now, quiet, end) = (Rc::new(Cell::new(volume)), Rc::new(Cell::new(muted)), slot());
        let shown = |v: u32, quiet: bool| if quiet { "En silencio".to_string() } else { bar(v) };
        let label = {
            let end = end.clone();
            list.add_turn("volume", "Volumen", &shown(volume, muted), move |by| {
                if by == 0 || quiet.get() {
                    quiet.set(!quiet.get());
                    system::toggle_default_sink_mute();
                }
                if by != 0 {
                    now.set((now.get() as i32 + by * 5).clamp(0, 100) as u32);
                    system::set_sink_volume("@DEFAULT_SINK@", now.get());
                }
                say(&end, &shown(now.get(), quiet.get()));
            })
        };
        *end.borrow_mut() = Some(label);

        if let Some(light) = system::read_brightness_pct() {
            let (now, end) = (Rc::new(Cell::new(light)), slot());
            let label = {
                let end = end.clone();
                list.add_turn("sun", "Brillo", &bar(light), move |by| {
                    now.set((now.get() as i32 + by * 10).clamp(5, 100) as u32);
                    system::set_brightness_pct(now.get());
                    say(&end, &bar(now.get()));
                })
            };
            *end.borrow_mut() = Some(label);
        }

        // Asking for it takes a moment
        let end = slot();
        let state = Rc::new(std::cell::RefCell::new((String::new(), Vec::<String>::new())));
        let label = {
            let (end, state) = (end.clone(), state.clone());
            list.add_turn("battery", "Rendimiento", "", move |by| {
                let mut s = state.borrow_mut();
                if s.1.is_empty() {
                    return;
                }
                let at = s.1.iter().position(|p| *p == s.0).unwrap_or(0) as i32;
                let next = (at + if by == 0 { 1 } else { by }).rem_euclid(s.1.len() as i32) as usize;
                s.0 = s.1[next].clone();
                system::set_power_profile(&s.0);
                say(&end, profile_name(&s.0));
            })
        };
        *end.borrow_mut() = Some(label);
        crate::ui::background(system::fetch_power_snapshot, move |p| {
            say(&end, if p.profiles.is_empty() { "No disponible" } else { profile_name(&p.active_profile) });
            *state.borrow_mut() = (p.active_profile, p.profiles);
        });
        Rc::new(Self { root, list })
    }
}

fn profile_name(id: &str) -> &'static str {
    match id {
        "performance" => "Máximo",
        "power-saver" => "Ahorro",
        _ => "Equilibrado",
    }
}

impl Page for Quick {
    fn root(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn act(&self, act: Act) -> bool {
        self.list.act(act)
    }

    fn hints(&self) -> Vec<(Act, &'static str)> {
        vec![(Act::Left, "Cambiar"), (Act::Back, "Cerrar")]
    }
}
