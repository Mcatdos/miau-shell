//! Game mode: what is done with the rest while a game fills the screen.

use super::rows::Sheet;
use super::{Settings, Then};
use crate::games::{self, GameConfig, Report, Rule};
use std::collections::BTreeSet;
use std::rc::Rc;

/// In the order of the list.
const RULES: [(Option<Rule>, &str); 3] = [(None, "Automático"), (Some(Rule::Leave), "No tocar"), (Some(Rule::Game), "Es un juego")];

fn set(me: &Rc<Settings>, how: impl FnOnce(&mut GameConfig)) {
    me.change(Then::Nothing, |c| how(&mut c.games));
    games::look_again();
}

pub fn fill(sheet: &Sheet) {
    let c = sheet.ui.state.borrow().config.games.clone();
    let last = games::report();
    let g = sheet.group("Cuando un juego llena la pantalla");
    g.toggle("Modo juego", "Le deja al juego el equipo, y al salir de él o cambiar de ventana todo vuelve a como estaba", c.on, |me, on| {
        set(me, |c| c.on = on);
        me.refill();
    });
    if c.on {
        let detail = "Se quedan quietas hasta que salgas del juego. Apagado, solo usan el procesador que sobre";
        g.toggle("Pausar lo que no estés usando", detail, c.pause, |me, on| set(me, |c| c.pause = on));
        g.toggle("Soltar memoria", "Comprime la de las apps en segundo plano si al equipo le falta", c.memory, |me, on| set(me, |c| c.memory = on));
    }
    if let Some((now, r)) = &last {
        let g = sheet.group(if *now { "Ahora mismo" } else { "La última vez" });
        g.button(&r.game, &told(r), "Actualizar", |me| me.refill());
    }
    if !c.on {
        return;
    }
    sheet.note(
        "Nunca se tocan las de chat y llamadas, música, grabación, 3D y edición, las terminales, lo que esté sonando, trabajando o a la vista en otra \
         pantalla. Los navegadores y las descargas solo se frenan.",
    );
    let names: BTreeSet<String> = {
        let st = sheet.ui.state.borrow();
        let open = st.open_windows.iter().filter(|w| !w.app_id.is_empty());
        let open = open.map(|w| st.find_app_for_window(&w.app_id).map_or_else(|| w.app_id.clone(), |a| a.name.clone()));
        open.chain(c.rules.keys().cloned()).collect()
    };
    let g = sheet.group("Apps abiertas");
    for name in names {
        let now = RULES.iter().position(|(r, _)| *r == c.rules.get(&name).copied()).unwrap_or(0);
        let detail = last.as_ref().and_then(|(_, r)| done_with(r, &name)).unwrap_or_default();
        let app = name.clone();
        g.list(&name, &detail, &RULES.map(|(_, name)| name), now, move |me, i| {
            set(me, |c| {
                match RULES[i].0 {
                    Some(rule) => c.rules.insert(app.clone(), rule),
                    None => c.rules.remove(&app),
                };
            });
        });
    }
}

fn told(r: &Report) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 app {one}")),
        n => Some(format!("{n} apps {many}")),
    };
    let more = r.after.saturating_sub(r.before) >> 20;
    let parts = [
        count(r.paused.len(), "en pausa", "en pausa"),
        count(r.slowed.len(), "frenada", "frenadas"),
        (more >= 50).then(|| format!("{more} MB más libres")),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    if parts.is_empty() { "No hubo nada que frenar".into() } else { parts.join(" · ") }
}

fn done_with(r: &Report, name: &str) -> Option<String> {
    let has = |all: &[String]| all.iter().any(|n| n == name);
    if has(&r.paused) {
        return Some("En pausa durante el juego".into());
    }
    if has(&r.slowed) {
        return Some("Frenada durante el juego".into());
    }
    r.left.iter().find(|(n, _)| n == name).map(|(_, why)| format!("No se tocó: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_it_is_told() {
        let mut r = Report { paused: vec!["A".into(), "B".into()], slowed: vec!["C".into()], before: 1 << 30, after: 2 << 30, ..Report::default() };
        assert_eq!(told(&r), "2 apps en pausa · 1 app frenada · 1024 MB más libres");
        r.left.push(("D".into(), "protegida"));
        assert_eq!(done_with(&r, "D").as_deref(), Some("No se tocó: protegida"));
        assert_eq!(told(&Report::default()), "No hubo nada que frenar");
    }
}
