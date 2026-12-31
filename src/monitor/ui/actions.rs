//! What can be done to a process or an application, and the notice that says how it went.

use super::widgets::{button, hbox, label, MenuItem};
use super::Core;
use crate::monitor::apps::holds_the_session;
use crate::monitor::sysinfo::{adjust_process_nice, is_alive, send_signal, ProcessInfo};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// Notice at the bottom of the window, with something to do about it at most.
pub struct Toast {
    pub root: gtk4::Revealer,
    text: gtk4::Label,
    action: gtk4::Button,
    run: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    shown: Rc<Cell<u32>>,
}

impl Toast {
    pub fn new() -> Self {
        let line = hbox(14);
        line.add_css_class("toast");
        let text = label("", "");
        text.set_wrap(true);
        text.set_max_width_chars(70);
        let action = button("", "btn-danger");
        line.append(&text);
        line.append(&action);
        let root = gtk4::Revealer::new();
        root.set_child(Some(&line));
        root.set_transition_duration(140);
        root.set_transition_type(gtk4::RevealerTransitionType::Crossfade);
        root.set_halign(gtk4::Align::Center);
        root.set_valign(gtk4::Align::End);
        root.set_can_target(false);
        let run: Rc<RefCell<Option<Box<dyn Fn()>>>> = Rc::default();
        action.connect_clicked({
            let (run, root) = (run.clone(), root.clone());
            move |_| {
                root.set_reveal_child(false);
                root.set_can_target(false);
                let run = run.borrow_mut().take();
                if let Some(run) = run {
                    run();
                }
            }
        });
        Self { root, text, action, run, shown: Rc::default() }
    }

    pub fn say(&self, text: &str) {
        self.show(text, None);
    }

    pub fn offer(&self, text: &str, action: &str, run: impl Fn() + 'static) {
        self.show(text, Some((action, Box::new(run))));
    }

    fn show(&self, text: &str, action: Option<(&str, Box<dyn Fn()>)>) {
        self.text.set_text(text);
        // On one line while it is short
        self.text.set_width_chars(text.chars().count().min(56) as i32);
        self.action.set_visible(action.is_some());
        let seconds = if action.is_some() { 9 } else { 4 };
        *self.run.borrow_mut() = action.map(|(name, run)| {
            self.action.set_label(name);
            run
        });
        self.root.set_can_target(true);
        self.root.set_reveal_child(true);
        let turn = self.shown.get().wrapping_add(1);
        self.shown.set(turn);
        let (root, shown) = (self.root.clone(), self.shown.clone());
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            if shown.get() == turn {
                root.set_reveal_child(false);
                root.set_can_target(false);
            }
        });
    }
}

/// One process, or all the ones of an application.
#[derive(Clone)]
pub struct Target {
    pub name: String,
    /// The first one started the others.
    pub processes: Vec<ProcessInfo>,
}

impl Target {
    /// The ones not started by another of them: when they end, they close the rest in order.
    fn roots(&self) -> impl Iterator<Item = &ProcessInfo> {
        self.processes.iter().filter(|p| !self.processes.iter().any(|other| other.pid == p.ppid))
    }
}

impl Core {
    pub fn say(&self, text: &str) {
        self.toast.say(text);
    }

    /// Asks it to close, and offers to force it if it does not.
    pub fn end(self: &Rc<Self>, target: &Target) {
        let (core, goal) = (self.clone(), target.clone());
        self.confirm_if_vital(target, "Finalizar", move || {
            let sent = core.signal(goal.roots(), libc::SIGTERM);
            if let Err(why) = sent {
                core.say(&format!("No se pudo finalizar {}: {why}", goal.name));
                return;
            }
            core.say(&format!("Cerrando {}…", goal.name));
            let (core, goal) = (core.clone(), goal.clone());
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                let left: Vec<_> = goal.processes.iter().filter(|p| is_alive(p.pid, p.start_time)).cloned().collect();
                if left.is_empty() {
                    core.say(&format!("{} se cerró", goal.name));
                } else {
                    let rest = Target { processes: left, ..goal.clone() };
                    let text = format!("{} sigue abierto", goal.name);
                    let owner = core.clone();
                    core.toast.offer(&text, "Forzar cierre", move || owner.kill_now(&rest));
                }
            });
        });
    }

    pub fn kill(self: &Rc<Self>, target: &Target) {
        let (core, goal) = (self.clone(), target.clone());
        self.confirm_if_vital(target, "Forzar cierre", move || core.kill_now(&goal));
    }

    fn kill_now(&self, target: &Target) {
        match self.signal(target.processes.iter(), libc::SIGKILL) {
            Ok(()) => self.say(&format!("{} se cerró a la fuerza", target.name)),
            Err(why) => self.say(&format!("No se pudo cerrar {}: {why}", target.name)),
        }
    }

    fn signal<'a>(&self, processes: impl Iterator<Item = &'a ProcessInfo>, signal: i32) -> Result<(), String> {
        let mut failure = None;
        let mut done = false;
        for p in processes {
            match send_signal(p.pid, p.start_time, signal) {
                Ok(()) => done = true,
                Err(e) => failure = Some(e),
            }
        }
        match failure {
            Some(e) if !done => Err(explain(e)),
            _ => Ok(()),
        }
    }

    fn confirm_if_vital(&self, target: &Target, action: &str, go: impl Fn() + 'static) {
        if !target.processes.iter().any(|p| holds_the_session(&p.name)) {
            go();
            return;
        }
        let question = gtk4::AlertDialog::builder()
            .modal(true)
            .message(format!("¿{action} «{}»?", target.name))
            .detail("El escritorio depende de este proceso. Podrías perder la sesión y lo que no hayas guardado.")
            .buttons(["Cancelar", action])
            .cancel_button(0)
            .default_button(0)
            .build();
        question.choose(Some(&self.window), gtk4::gio::Cancellable::NONE, move |answer| {
            if answer == Ok(1) {
                go();
            }
        });
    }

    fn change_priority(&self, target: &Target, by: i32) {
        let results: Vec<_> = target.processes.iter().map(|p| adjust_process_nice(p.pid, p.start_time, by)).collect();
        match results.into_iter().find_map(|r| r.ok()) {
            Some(nice) => self.say(&format!("Prioridad de {}: {}", target.name, priority(nice))),
            None if by < 0 => self.say("Subir la prioridad de un proceso necesita permisos de administrador"),
            None => self.say(&format!("No se pudo cambiar la prioridad de {}", target.name)),
        }
    }

    /// Everything that can be done to it.
    pub fn menu(self: &Rc<Self>, target: &Target) -> Vec<MenuItem> {
        let act = |run: fn(&Rc<Core>, &Target)| {
            let (core, target) = (self.clone(), target.clone());
            move || run(&core, &target)
        };
        let paused = target.processes.iter().all(|p| matches!(p.state, 'T' | 't'));
        let mut items = vec![
            MenuItem::new("Finalizar", act(Core::end)),
            MenuItem::danger("Forzar cierre", act(Core::kill)),
            MenuItem::new("", || {}),
        ];
        items.push(if paused {
            MenuItem::new("Reanudar", act(|core, t| core.pause(t, false)))
        } else {
            MenuItem::new("Pausar", act(|core, t| core.pause(t, true)))
        });
        items.push(MenuItem::new("Dar más prioridad", act(|core, t| core.change_priority(t, -5))));
        items.push(MenuItem::new("Dar menos prioridad", act(|core, t| core.change_priority(t, 5))));
        items.push(MenuItem::new("", || {}));
        items.push(MenuItem::new("Abrir su carpeta", act(|core, t| core.open_folder(t))));
        items.push(MenuItem::new("Copiar su comando", act(|core, t| {
            if let Some(p) = t.processes.first() {
                core.window.clipboard().set_text(&p.cmdline);
                core.say("Comando copiado");
            }
        })));
        items
    }

    fn pause(self: &Rc<Self>, target: &Target, pause: bool) {
        let (core, goal) = (self.clone(), target.clone());
        let go = move || {
            let signal = if pause { libc::SIGSTOP } else { libc::SIGCONT };
            match core.signal(goal.processes.iter(), signal) {
                Ok(()) => core.say(&format!("{} {}", goal.name, if pause { "está en pausa" } else { "sigue" })),
                Err(why) => core.say(&format!("No se pudo: {why}")),
            }
        };
        if pause {
            // The desktop would freeze, with no way to resume it
            self.confirm_if_vital(target, "Pausar", go);
        } else {
            go();
        }
    }

    fn open_folder(&self, target: &Target) {
        let program = target.processes.first().and_then(|p| std::fs::read_link(format!("/proc/{}/exe", p.pid)).ok());
        match program.as_deref().and_then(Path::parent) {
            Some(folder) => {
                let file = gtk4::gio::File::for_path(folder);
                gtk4::FileLauncher::new(Some(&file)).launch(Some(&self.window), gtk4::gio::Cancellable::NONE, |_| {});
            }
            None => self.say("Su carpeta no se puede ver sin permisos de administrador"),
        }
    }
}

fn explain(error: String) -> String {
    if error.contains("os error 1)") {
        "es del sistema y necesita permisos de administrador".into()
    } else {
        error
    }
}

pub fn priority(nice: i32) -> String {
    let name = match nice {
        ..=-10 => "muy alta",
        -9..=-1 => "alta",
        0 => "normal",
        1..=9 => "baja",
        _ => "muy baja",
    };
    if nice == 0 { name.into() } else { format!("{name} ({nice})") }
}
