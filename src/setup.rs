//! Being the desktop: the service that starts the shell with the session, and Plasma's own out of the way.
//! And the window of the first time, where the user decides it.

use crate::liquid_glass::ShellConfig;
use crate::shortcuts::{give_keys, Keys};
use crate::state::SharedState;
use crate::ui;
use gtk4::prelude::*;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;

pub const SERVICE: &str = "miau-shell.service";
const PLASMA: &str = "plasma-plasmashell.service";
/// Arguments of the program that do the same without a window.
pub const REPLACE: &str = "--sustituir-plasma";
pub const GIVE_BACK: &str = "--devolver-plasma";
/// Followed by what else it takes the place of, with commas: "fotos,alt-tab,menus". For the installer.
pub const PREPARE: &str = "--preparar";
/// Everything of KDE as it was, before uninstalling.
pub const UNDO: &str = "--deshacer";

fn unit(program: &str) -> String {
    format!(
        "[Unit]
Description=miau-shell, el escritorio
After=graphical-session.target plasma-kwin_wayland.service
PartOf=graphical-session.target

[Service]
Type=simple
KillMode=process
ExecStart=\"{program}\"
# Quita la pantalla de carga de Plasma (antes lo hacía plasmashell); no la abre si ya no está
ExecStartPost=-/usr/bin/busctl --user --quiet --auto-start=no call org.kde.KSplash /KSplash org.kde.KSplash setStage s desktop
Restart=on-failure
RestartSec=2
StandardOutput=file:/tmp/miau-shell.log
StandardError=file:/tmp/miau-shell.log

[Install]
WantedBy=graphical-session.target
"
    )
}

fn unit_file() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("systemd/user").join(SERVICE)
}

fn systemctl(args: &[&str]) -> bool {
    Command::new("systemctl").arg("--user").args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// It starts with the session.
    pub ours: bool,
    /// The desktop of Plasma cannot start.
    pub plasma_out: bool,
}

pub fn now() -> Place {
    let masked = Command::new("systemctl").args(["--user", "is-enabled", PLASMA]).stderr(Stdio::null()).output();
    Place { ours: systemctl(&["--quiet", "is-enabled", SERVICE]), plasma_out: masked.is_ok_and(|o| o.stdout.starts_with(b"masked")) }
}

/// From now on this is the desktop. Nothing of Plasma is uninstalled: `give_back` undoes it.
pub fn replace() -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = unit_file();
    // One that the user has written, or that is already there, is kept
    if !file.exists() {
        let _ = file.parent().map(std::fs::create_dir_all);
        std::fs::write(&file, unit(&program.to_string_lossy())).map_err(|e| format!("No pude escribir {}: {e}", file.display()))?;
        systemctl(&["daemon-reload"]);
    }
    if !systemctl(&["enable", SERVICE]) {
        return Err("systemd no quiso activar el servicio".into());
    }
    // `mask` alone leaves it running until the next session
    if !systemctl(&["mask", "--now", PLASMA]) {
        return Err("No pude apagar el escritorio de Plasma".into());
    }
    Ok(())
}

pub fn give_back() -> Result<(), String> {
    if !systemctl(&["unmask", PLASMA]) {
        return Err("No pude devolver el escritorio de Plasma".into());
    }
    systemctl(&["disable", SERVICE]);
    Ok(())
}

/// The first configuration, with what the user has chosen in the installer. What is not chosen stays as it is.
fn prepare(what: &str) -> Result<(), String> {
    let mut c = ShellConfig::load();
    for one in what.split(',').filter(|w| !w.is_empty()) {
        match one {
            "fotos" => {
                crate::photos::install();
                crate::photos::set_usual(true);
            }
            "alt-tab" if !c.switcher_ours => {
                let _ = crate::switcher::turn_in(&mut c, true).join();
            }
            "alt-tab" => {}
            "menus" => c.global_menu = true,
            _ => return Err(format!("No sé qué es «{one}»")),
        }
    }
    // With a configuration there is no welcome: it has been answered already
    c.save();
    Ok(())
}

fn undo() -> Result<(), String> {
    let mut c = ShellConfig::load();
    if c.switcher_ours {
        let _ = crate::switcher::turn_in(&mut c, false).join();
    }
    crate::switcher::uninstall();
    crate::photos::set_usual(false);
    crate::photos::uninstall();
    let context = gtk4::glib::MainContext::default();
    if c.capture_key_ours == Some(true) {
        context.block_on(give_keys(Keys::Capture, false));
    }
    if c.recording.keys_ours == Some(true) {
        context.block_on(give_keys(Keys::Record, false));
    }
    if c.tasks_ours == Some(true) {
        context.block_on(give_keys(Keys::Tasks, false));
    }
    crate::monitor::uninstall();
    // If it comes back, it asks for them again
    (c.capture_key_ours, c.recording.keys_ours, c.tasks_ours, c.global_menu) = (None, None, None, false);
    c.save();
    let _ = Command::new("wpctl").args(["settings", "linking.pause-playback", "true"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    give_back()
}

/// Without a window, for the installer. Returns the code to exit with.
pub fn from_terminal(word: &str, more: &str) -> i32 {
    let done = match word {
        PREPARE => prepare(more).map(|()| "Preparada."),
        UNDO => undo().map(|()| "Listo: todo lo de KDE quedó como estaba."),
        REPLACE => replace().map(|()| "Listo: miau-shell abrirá con tu sesión en lugar del escritorio de Plasma."),
        _ => give_back().map(|()| "Listo: en tu próxima sesión vuelve el escritorio de Plasma."),
    };
    match &done {
        Ok(text) => println!("{text}"),
        Err(why) => eprintln!("{why}"),
    }
    if word == REPLACE && now() == (Place { ours: true, plasma_out: true }) {
        systemctl(&["start", SERVICE]);
    }
    i32::from(done.is_err())
}

/// The first time that the shell is opened.
pub fn welcome(app: &gtk4::Application, state: &SharedState) {
    let win = gtk4::Window::builder().application(app).title("Bienvenida").default_width(560).resizable(false).build();
    win.add_css_class("settings");
    let root = ui::vbox(0);
    root.add_css_class("p-panel");
    root.add_css_class("welcome");
    root.append(&ui::label("Hola, soy miau-shell", "set-title"));
    let hello = "Una barra, un cajón de apps, un escritorio y paneles para todo, sobre KWin. ¿Cómo quieres usarla?";
    root.append(&ui::paragraph(hello, "p-text"));

    let chosen = Rc::new(std::cell::Cell::new(true));
    let options = ui::vbox(8);
    options.set_margin_top(18);
    let all = [
        (true, "En lugar del escritorio de Plasma", "Abre con tu sesión y Plasma se queda apagado. No se desinstala nada: en Ajustes → miau-shell se devuelve con un botón."),
        (false, "Solo probarla", "Se abre encima de lo que tienes, y al cerrar la sesión se va."),
    ];
    let mut cards: Vec<gtk4::Button> = Vec::new();
    for (replace, name, detail) in all {
        let content = ui::vbox(2);
        content.append(&ui::label(name, "p-name"));
        let detail = ui::paragraph(detail, "p-detail");
        detail.set_max_width_chars(64);
        content.append(&detail);
        let b = ui::row_button(&content);
        b.add_css_class("welcome-card");
        if replace {
            b.add_css_class("ctl-chosen");
        }
        options.append(&b);
        cards.push(b);
    }
    for (i, b) in cards.iter().enumerate() {
        let (chosen, other) = (chosen.clone(), cards[1 - i].downgrade());
        b.connect_clicked(move |b| {
            chosen.set(i == 0);
            b.add_css_class("ctl-chosen");
            if let Some(o) = other.upgrade() {
                o.remove_css_class("ctl-chosen");
            }
        });
    }
    root.append(&options);

    let news = ui::row(None, "Avisarme de las versiones nuevas", "Le pregunta a su repositorio en GitHub cada 6 horas");
    news.set_margin_top(14);
    let sw = gtk4::Switch::new();
    sw.set_valign(gtk4::Align::Center);
    sw.set_active(state.borrow().config.look_for_updates);
    news.append(&sw);
    root.append(&news);
    let trouble = ui::paragraph("", "p-detail");
    trouble.set_visible(false);
    root.append(&trouble);
    let go = ui::text_button("Empezar");
    go.add_css_class("p-btn-main");
    go.set_halign(gtk4::Align::End);
    go.set_margin_top(18);
    root.append(&go);
    win.set_child(Some(&root));
    let (state, weak) = (state.clone(), win.downgrade());
    go.connect_clicked(move |b| {
        {
            let mut s = state.borrow_mut();
            s.config.look_for_updates = sw.is_active();
            s.config.save();
        }
        let Some(win) = weak.upgrade() else { return };
        if !chosen.get() {
            return win.close();
        }
        b.set_sensitive(false);
        let (b, trouble) = (b.clone(), trouble.clone());
        ui::background(replace, move |done| match done {
            Ok(()) => win.close(),
            Err(why) => {
                trouble.set_text(&why);
                trouble.set_visible(true);
                b.set_sensitive(true);
            }
        });
    });
    win.present();
}
