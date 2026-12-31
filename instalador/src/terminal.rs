//! The same without a window.

use crate::system;
use crate::work::{self, Job, News, Plan};
use std::cell::Cell;
use std::io::{BufRead, IsTerminal, Write};

/// Returns the code to exit with.
pub fn run(job: Job) -> i32 {
    let (failed, percent) = (Cell::new(false), Cell::new(0));
    let live = std::io::stdout().is_terminal();
    work::run(job, &|news| match news {
        News::Latest(_) => {}
        News::Begin(step) => println!("\x1b[1;35m::\x1b[0m {}", step.name()),
        News::Progress(p) => percent.set((p * 100.0) as i32),
        // Many in a row, for a line that is written again
        News::Detail(text) if live && percent.get() > 0 && text.ends_with("MB") => {
            print!("\r   {text}  ");
            let _ = std::io::stdout().flush();
            if percent.get() == 100 {
                println!();
            }
        }
        News::Detail(text) if text.ends_with("MB") => {}
        News::Detail(text) => println!("   {text}"),
        News::Warning(text) => println!("\x1b[1;33m::\x1b[0m {text}"),
        News::Done => println!("\x1b[1;32m::\x1b[0m {}", goodbye(job)),
        News::Failed(why) => {
            eprintln!("\x1b[1;31m::\x1b[0m {why}");
            failed.set(true);
        }
    });
    i32::from(failed.get())
}

pub fn goodbye(job: Job) -> &'static str {
    match job {
        Job::Install(p) if p.desktop => "Listo: miau-shell ya es tu escritorio.",
        Job::Install(_) => "Listo: miau-shell está instalada.",
        Job::Update => "Listo: miau-shell está al día.",
        Job::Remove => "Listo: Plasma vuelve a ser tu escritorio.",
    }
}

pub fn ask() -> i32 {
    if !std::io::stdin().is_terminal() {
        eprintln!("Ábrelo en una terminal, o con --sustituir, --probar o --quitar.");
        return 1;
    }
    let options: &[(&str, Job)] = if system::installed().is_some() {
        &[("Actualizarla o repararla", Job::Update), ("Quitarla y devolver Plasma", Job::Remove)]
    } else {
        &[("Instalarla en lugar del escritorio de Plasma", Job::Install(Plan::everything())), ("Solo instalarla", Job::Install(Plan::nothing()))]
    };
    println!("miau-shell\n");
    for (i, (name, _)) in options.iter().enumerate() {
        println!("  {}) {name}", i + 1);
    }
    print!("\nElige 1 o 2 (Enter: nada): ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let _ = std::io::stdin().lock().read_line(&mut answer);
    match answer.trim().parse::<usize>().ok().and_then(|n| options.get(n.checked_sub(1)?)) {
        Some((_, job)) => run(*job),
        None => 0,
    }
}
