//! "Impresoras": the ones of CUPS and what they have to print.

use super::rows::{buttons, Sheet};
use super::Settings;
use crate::ui;
use std::process::{Command, Stdio};
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Printer {
    name: String,
    idle: bool,
    off: bool,
    jobs: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Printers {
    running: bool,
    installed: bool,
    list: Vec<Printer>,
    usual: String,
}

fn ask() -> Printers {
    if !crate::tools::has("lpstat") {
        return Printers::default();
    }
    let out = |args: &[&str]| {
        let o = Command::new("lpstat").args(args).env("LC_ALL", "C").stdin(Stdio::null()).output().ok();
        o.map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned())).unwrap_or_default()
    };
    // Asking anything else would wait for a service that is not there
    let running = out(&["-r"]).1.contains("is running");
    if !running {
        return Printers { installed: true, ..Printers::default() };
    }
    read(&out(&["-d", "-p"]).1, &out(&["-o"]).1)
}

fn read(state: &str, jobs: &str) -> Printers {
    let mut p = Printers { running: true, installed: true, ..Printers::default() };
    for line in state.lines() {
        if let Some(usual) = line.strip_prefix("system default destination: ") {
            p.usual = usual.trim().into();
        } else if let Some((name, rest)) = line.strip_prefix("printer ").and_then(|l| l.split_once(' ')) {
            // "HP-3" of the printer "HP": its own name may have dashes too
            let mine = |j: &&str| j.split_whitespace().next().and_then(|id| id.rsplit_once('-')).is_some_and(|(of, _)| of == name);
            p.list.push(Printer { name: name.into(), idle: rest.starts_with("is idle"), off: rest.starts_with("disabled"), jobs: jobs.lines().filter(mine).count() });
        }
    }
    p
}

impl Settings {
    fn read_printers(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        ui::background(ask, move |new| {
            let Some(me) = me.upgrade() else { return };
            let same = me.printers.borrow().as_deref() == Some(&new);
            me.printers.replace(Some(Rc::new(new)));
            if !same {
                me.refill();
            }
        });
    }

    fn printing(self: &Rc<Self>, program: &str, args: &[&str]) {
        let (me, program) = (Rc::downgrade(self), program.to_string());
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let work = move || Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        ui::background(work, move |ok| {
            if let Some(me) = me.upgrade() {
                if !ok {
                    me.say("No se pudo");
                }
                me.read_printers();
            }
        });
    }
}

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    if sheet.searching() {
        return;
    }
    ui.read_printers();
    let Some(now) = ui.printers.borrow().clone() else {
        return sheet.note("Un momento…");
    };
    let g = sheet.group("");
    if !now.installed {
        g.button("No se puede imprimir todavía", "Falta CUPS, que es lo que habla con las impresoras", "Instalar", |_| {
            crate::apps::run_command("konsole", &["-e", "sudo", "pacman", "-S", "cups", "cups-pdf"]);
        });
        return;
    }
    if !now.running {
        let detail = "CUPS está apagado: así no gasta nada. Te pedirá tu contraseña";
        g.button("El servicio de impresión", detail, "Encender", |me| me.printing("pkexec", &["systemctl", "enable", "--now", "cups.socket", "cups.service"]));
        return;
    }
    for p in &now.list {
        let usual = p.name == now.usual;
        let state = match (p.off, p.idle, p.jobs) {
            (true, ..) => "Detenida".to_string(),
            (_, true, 0) => "Lista".into(),
            (_, _, 0) => "Imprimiendo".into(),
            (_, _, 1) => "1 documento en espera".into(),
            (_, _, n) => format!("{n} documentos en espera"),
        };
        let detail = if usual { format!("{state} · la de siempre") } else { state };
        let mut options: Vec<(&str, Box<dyn Fn(&Rc<Settings>)>)> = Vec::new();
        let name = p.name.clone();
        if p.jobs > 0 {
            let name = name.clone();
            options.push(("Cancelar todo", Box::new(move |me| me.printing("cancel", &["-a", &name]))));
        }
        if p.off {
            let name = name.clone();
            options.push(("Reanudar", Box::new(move |me| me.printing("cupsenable", &[&name]))));
        }
        if !usual {
            options.push(("Usar siempre", Box::new(move |me| me.printing("lpoptions", &["-d", &name]))));
        }
        g.row(&p.name.replace('_', " "), &detail, &buttons(ui, options));
    }
    if now.list.is_empty() {
        sheet.note("Todavía no hay ninguna.");
    }
    let g = sheet.group("Más");
    g.button("Agregar o configurar", "La página de CUPS, en tu navegador", "Abrir", |_| crate::apps::open_uri("http://localhost:631/admin"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cups_says() {
        let state = "system default destination: HP-Casa\nprinter HP-Casa is idle.  enabled since Mon\nprinter PDF disabled since Tue -\n\tPaused\n";
        let p = read(state, "HP-Casa-12  miau  1024  Mon\nHP-Casa-13  miau  1024  Mon\nPDF-4 miau 1 Tue\n");
        assert_eq!(p.usual, "HP-Casa");
        assert_eq!(p.list.iter().map(|p| (p.name.as_str(), p.idle, p.off, p.jobs)).collect::<Vec<_>>(), [("HP-Casa", true, false, 2), ("PDF", false, true, 1)]);
    }
}
