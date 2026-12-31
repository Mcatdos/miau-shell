//! What is downloaded from the page of miau-shell: it brings the rest, puts it in the place of the desktop of
//! Plasma and knows how to undo it.
//!
//! It does not need anything that a system may not have yet: it is one file without libraries. It draws its own
//! window (`window`, `view`, `paint`); `work` does everything, with the programs of the system (curl, tar,
//! pacman, systemctl). With an order, or without a screen, it goes in the terminal.

mod paint;
mod system;
mod terminal;
mod view;
mod window;
mod work;

use work::{Job, Plan};

const HELP: &str = "miau-instalador: pone miau-shell en lugar del escritorio de Plasma

Sin opciones abre su ventana. En la terminal:
  --sustituir   instala y reemplaza a Plasma, con todo
  --probar      solo la instala, sin tocar nada de KDE
  --quitar      desinstala miau-shell y devuelve Plasma (tu configuración se queda)
  --terminal    lo mismo que la ventana, preguntando
  --version";

fn main() {
    let word = std::env::args().nth(1).unwrap_or_default();
    let code = match word.as_str() {
        "--sustituir" => terminal::run(Job::Install(Plan::everything())),
        "--probar" => terminal::run(Job::Install(Plan::nothing())),
        "--quitar" => terminal::run(Job::Remove),
        "--terminal" => terminal::ask(),
        "--version" => {
            println!("miau-instalador {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "" => match window::open() {
            Ok(()) => 0,
            // Without Wayland, or without letters to write with
            Err(why) => {
                eprintln!("No pude abrir la ventana ({why}): sigo aquí.\n");
                terminal::ask()
            }
        },
        _ => {
            println!("{HELP}");
            i32::from(!matches!(word.as_str(), "--ayuda" | "--help" | "-h"))
        }
    };
    std::process::exit(code);
}
