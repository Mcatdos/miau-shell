//! What is seen in the window, and what each place of it does. It is drawn again whole each time.

use crate::paint::{Canvas, Color, Rect, Shape, WHITE};
use crate::system;
use crate::terminal::goodbye;
use crate::work::{Job, News, Plan, Step};

pub const WIDTH: f32 = 700.0;
pub const HEIGHT: f32 = 590.0;

const BACK: Color = Color(0x1c121d, 1.0);
const PINK: Color = Color(0xff78b0, 1.0);
const DARK: Color = Color(0x2a1020, 1.0);
const GOOD: Color = Color(0x7ee2a8, 1.0);
const WARN: Color = Color(0xffc46b, 1.0);
const BAD: Color = Color(0xff7b7b, 1.0);
const DIM: Color = Color(0xffffff, 0.62);
const EDGE: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Toggle(usize),
    Start(Job),
    /// Asks before removing.
    WantRemove,
    Back,
    OpenShell,
    Close,
}

enum Screen {
    Start,
    Sure,
    Working(Job),
    Done(Job),
    Failed(Job, String),
}

struct Line {
    step: Step,
    /// `None`: still waiting. `Some(false)`: now.
    done: Option<bool>,
}

pub struct View {
    screen: Screen,
    plan: Plan,
    /// The version that is installed.
    installed: Option<String>,
    is_ours: bool,
    latest: Option<Option<String>>,
    lines: Vec<Line>,
    detail: String,
    progress: Option<f32>,
    warnings: Vec<String>,
    /// Where things are, for the mouse and the keyboard.
    places: Vec<(Rect, Do)>,
    pub pointer: Option<(f32, f32)>,
    /// The one chosen with Tab.
    focus: Option<usize>,
    /// Seconds since it opened, for what turns.
    pub time: f32,
}

type Option6 = (&'static str, &'static str, fn(&mut Plan) -> &mut bool);

/// What each one takes the place of.
const OPTIONS: [Option6; 6] = [
    ("Barra, cajón de apps, paneles, avisos y escritorio", "En lugar de plasmashell, con su propio administrador de tareas", |p| &mut p.desktop),
    ("Cristal con refracción", "Un efecto que se compila para tu KWin", |p| &mut p.glass),
    ("Fotos", "Abre las imágenes en lugar de Gwenview", |p| &mut p.photos),
    ("Alt + Tab con tu tema", "En lugar del de KDE", |p| &mut p.alt_tab),
    ("Herramientas para grabar y leer la pantalla", "En lugar de Spectacle: gpu-screen-recorder, tesseract, zbar…", |p| &mut p.tools),
    ("Menús de las apps en la barra", "Archivo, Editar… ya no salen dentro de cada ventana", |p| &mut p.menus),
];

impl View {
    pub fn new() -> Self {
        Self {
            screen: Screen::Start,
            plan: Plan::everything(),
            installed: system::installed(),
            is_ours: system::is_ours(),
            latest: None,
            lines: Vec::new(),
            detail: String::new(),
            progress: None,
            warnings: Vec::new(),
            places: Vec::new(),
            pointer: None,
            focus: None,
            time: 0.0,
        }
    }

    pub fn is_working(&self) -> bool {
        matches!(self.screen, Screen::Working(_))
    }

    /// Something is moving.
    pub fn moves(&self) -> bool {
        self.is_working()
    }

    pub fn start(&mut self, job: Job) {
        self.lines = job.steps().into_iter().map(|step| Line { step, done: None }).collect();
        (self.detail, self.progress, self.focus) = (String::new(), None, None);
        self.warnings.clear();
        self.screen = Screen::Working(job);
    }

    pub fn hear(&mut self, news: News) {
        match news {
            News::Latest(version) => self.latest = Some(version),
            News::Begin(step) => {
                (self.detail, self.progress) = (String::new(), None);
                for l in &mut self.lines {
                    if l.step == step {
                        l.done = Some(false);
                    } else if l.done == Some(false) {
                        l.done = Some(true);
                    }
                }
            }
            News::Detail(text) => self.detail = text,
            News::Progress(p) => self.progress = Some(p),
            News::Warning(text) => self.warnings.push(text),
            News::Done => self.end(None),
            News::Failed(why) => self.end(Some(why)),
        }
    }

    fn end(&mut self, why: Option<String>) {
        let Screen::Working(job) = self.screen else { return };
        self.focus = None;
        self.installed = system::installed();
        self.is_ours = system::is_ours();
        self.screen = match why {
            None => Screen::Done(job),
            Some(why) => Screen::Failed(job, why),
        };
    }

    // --------------------------------------------------------------- what the user does

    pub fn over(&self) -> Option<Do> {
        let (x, y) = self.pointer?;
        self.places.iter().rev().find(|(r, _)| r.has(x, y)).map(|(_, what)| *what)
    }

    pub fn tab(&mut self, back: bool) {
        let n = self.places.len();
        if n > 0 {
            self.focus = Some(match (self.focus, back) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
            });
        }
    }

    /// What Enter does: the chosen one, or the main button, which is always the last.
    pub fn enter(&self) -> Option<Do> {
        self.focus.and_then(|i| self.places.get(i)).or(self.places.last()).map(|(_, what)| *what)
    }

    /// What does not leave this window. The rest comes back, for whoever has it.
    pub fn act(&mut self, what: Do) -> Option<Do> {
        match what {
            Do::Toggle(i) => {
                let one = (OPTIONS[i].2)(&mut self.plan);
                *one = !*one;
            }
            Do::WantRemove => (self.screen, self.focus) = (Screen::Sure, None),
            Do::Back => (self.screen, self.focus) = (Screen::Start, None),
            other => return Some(other),
        }
        None
    }

    // --------------------------------------------------------------- drawing

    pub fn draw(&mut self, c: &mut Canvas) {
        self.places.clear();
        c.clear(BACK);
        // A light behind the cat
        for i in 0..14 {
            let r = 60.0 + i as f32 * 14.0;
            c.round(Rect::new(76.0 - r, 66.0 - r, r * 2.0, r * 2.0), r, PINK.fade(0.012));
        }
        cat(c, 42.0, 32.0, 68.0);
        let title = match &self.screen {
            Screen::Start | Screen::Sure => "miau-shell".to_string(),
            Screen::Working(Job::Remove) => "Quitando miau-shell".into(),
            Screen::Working(Job::Update) => "Actualizando miau-shell".into(),
            Screen::Working(_) => "Instalando miau-shell".into(),
            Screen::Done(_) => "Listo".into(),
            Screen::Failed(..) => "No se pudo".into(),
        };
        c.text(132.0, 64.0, 27.0, true, WHITE, &title);
        let below = self.subtitle();
        c.text(132.0, 90.0, 14.0, false, DIM, &below);
        match &self.screen {
            Screen::Start if self.installed.is_some() => self.draw_installed(c),
            Screen::Start => self.draw_options(c),
            Screen::Sure => self.draw_sure(c),
            Screen::Working(_) => self.draw_steps(c),
            Screen::Done(job) => self.draw_done(c, *job),
            Screen::Failed(job, why) => {
                let (job, why) = (*job, why.clone());
                self.draw_failed(c, job, &why);
            }
        }
    }

    fn subtitle(&self) -> String {
        match &self.screen {
            Screen::Working(_) => "No cierres la sesión. Puede tardar unos minutos.".into(),
            Screen::Done(job) => goodbye(*job).trim_start_matches("Listo: ").to_string(),
            Screen::Failed(..) => "Lo que ya tenías sigue funcionando.".into(),
            _ => match (&self.installed, &self.latest) {
                (_, None) => "Buscando la última versión…".into(),
                (_, Some(None)) => "No hay internet, o GitHub no responde".into(),
                (None, Some(Some(v))) => format!("Versión {v} · para KDE Plasma en Arch y CachyOS"),
                (Some(have), Some(Some(v))) if !have.is_empty() && !is_newer(have, v) => format!("Tienes la {have}, la más nueva"),
                (Some(have), Some(Some(v))) if have.is_empty() => format!("La que tienes no abre · la última es la {v}"),
                (Some(have), Some(Some(v))) => format!("Tienes la {have} · ya está la {v}"),
            },
        }
    }

    fn state_of(&self, what: Do, r: Rect) -> (bool, bool) {
        let over = self.pointer.is_some_and(|(x, y)| r.has(x, y));
        let focus = self.focus.is_some_and(|i| i == self.places.len()) && !matches!(what, Do::Close if self.is_working());
        (over, focus)
    }

    /// Its right side is in `right`. Returns where the next one can end.
    fn button(&mut self, c: &mut Canvas, right: f32, text: &str, main: bool, what: Do) -> f32 {
        let w = c.fonts.width(true, 14.0, text) + 44.0;
        let r = Rect::new(right - w, HEIGHT - 66.0, w, 40.0);
        let (over, focus) = self.state_of(what, r);
        if focus {
            c.round(Rect::new(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0), 16.0, WHITE.fade(0.5));
            c.round(r, 13.0, BACK);
        }
        let (back, ink) = match (main, over) {
            (true, false) => (PINK, DARK),
            (true, true) => (Color(0xff97c3, 1.0), DARK),
            (false, _) => (WHITE.fade(if over { 0.18 } else { 0.1 }), WHITE),
        };
        c.round(r, 13.0, back);
        c.centered(r.x + w / 2.0, r.y + 25.0, 14.0, true, ink, text);
        self.places.push((r, what));
        r.x - 10.0
    }

    fn draw_options(&mut self, c: &mut Canvas) {
        c.text(EDGE, 140.0, 14.0, true, WHITE.fade(0.86), "Qué reemplaza de KDE");
        let mut y = 154.0;
        for (i, (name, detail, field)) in OPTIONS.iter().enumerate() {
            let on = *field(&mut self.plan);
            let r = Rect::new(EDGE, y, WIDTH - EDGE * 2.0, 54.0);
            let (over, focus) = self.state_of(Do::Toggle(i), r);
            c.round(r, 14.0, WHITE.fade(if focus { 0.2 } else if over { 0.11 } else { 0.06 }));
            c.text(r.x + 18.0, y + 24.0, 14.0, true, WHITE.fade(if on { 1.0 } else { 0.7 }), name);
            c.text(r.x + 18.0, y + 42.0, 12.5, false, DIM, detail);
            switch(c, r.x + r.w - 60.0, y + 15.0, on);
            self.places.push((r, Do::Toggle(i)));
            y += 60.0;
        }
        c.text(EDGE, HEIGHT - 50.0, 12.5, false, DIM, "Plasma se queda apagado, no se borra: aquí mismo se devuelve.");
        c.text(EDGE, HEIGHT - 32.0, 12.5, false, DIM, "Te va a pedir tu contraseña una vez.");
        self.button(c, WIDTH - EDGE, "Instalar", true, Do::Start(Job::Install(self.plan)));
    }

    fn draw_installed(&mut self, c: &mut Canvas) {
        let newer = matches!((&self.installed, &self.latest), (Some(have), Some(Some(v))) if is_newer(have, v));
        let place = system::place();
        let home = system::home();
        let place = place.strip_prefix(&home).map_or_else(|_| place.display().to_string(), |p| format!("~/{}", p.display()));
        let facts = [
            ("Tu escritorio", if self.is_ours { "miau-shell; el de Plasma está apagado" } else { "El de Plasma; miau-shell está instalada aparte" }.to_string()),
            ("Cristal en KWin", if system::has_effect("miau_liquid_glass") { "Instalado" } else { "No instalado: se pone en Ajustes, en Cristal" }.to_string()),
            ("Carpeta", place),
        ];
        let mut y = 134.0;
        for (name, value) in facts {
            c.round(Rect::new(EDGE, y, WIDTH - EDGE * 2.0, 54.0), 14.0, WHITE.fade(0.06));
            c.text(EDGE + 18.0, y + 24.0, 14.0, true, WHITE, name);
            let value = c.fonts.cut(12.5, &value, WIDTH - EDGE * 2.0 - 36.0);
            c.text(EDGE + 18.0, y + 42.0, 12.5, false, DIM, &value);
            y += 60.0;
        }
        let note = "Con el botón rosa se baja otra vez y conserva toda tu configuración. Quitarla devuelve el escritorio de Plasma, sus atajos y su Alt + Tab.";
        paragraph(c, EDGE + 2.0, y + 22.0, 13.0, DIM, note, WIDTH - EDGE * 2.0);
        // The main one goes last, for Enter; the other one is on the other side
        let quit = "Quitar miau-shell…";
        let w = c.fonts.width(true, 14.0, quit) + 44.0;
        self.button(c, EDGE + w, quit, false, Do::WantRemove);
        if !self.is_ours {
            let right = WIDTH - EDGE - c.fonts.width(true, 14.0, if newer { "Actualizar" } else { "Reparar" }) - 54.0;
            self.button(c, right, "Que sea mi escritorio", false, Do::Start(Job::Install(Plan::everything())));
        }
        self.button(c, WIDTH - EDGE, if newer { "Actualizar" } else { "Reparar" }, true, Do::Start(Job::Update));
    }

    fn draw_sure(&mut self, c: &mut Canvas) {
        c.text(EDGE, 160.0, 18.0, true, WHITE, "¿Quitar miau-shell?");
        let what = [
            "Vuelve el escritorio de Plasma, ahora mismo.",
            "Vuelven los atajos de KDE, su Alt + Tab, su Monitor del sistema y las imágenes.",
            "Se borran el programa y el efecto de cristal de KWin (te pide tu contraseña).",
            "Tu configuración se queda en ~/.config/miau-shell, por si vuelves.",
            "Los programas que instaló pacman también se quedan.",
        ];
        let mut y = 196.0;
        for line in what {
            c.round(Rect::new(EDGE + 2.0, y - 8.0, 6.0, 6.0), 3.0, PINK);
            c.text(EDGE + 20.0, y, 14.0, false, WHITE.fade(0.86), line);
            y += 30.0;
        }
        let left = self.button(c, WIDTH - EDGE, "Quitar", false, Do::Start(Job::Remove));
        self.button(c, left, "Cancelar", true, Do::Back);
    }

    fn draw_steps(&mut self, c: &mut Canvas) {
        let mut y = 150.0;
        for i in 0..self.lines.len() {
            let (step, done) = (self.lines[i].step, self.lines[i].done);
            let ink = if done.is_none() { WHITE.fade(0.42) } else { WHITE };
            match done {
                None => ring(c, EDGE + 12.0, y, 9.0, 0.0, 1.0, WHITE.fade(0.25)),
                Some(false) => {
                    ring(c, EDGE + 12.0, y, 9.0, 0.0, 1.0, WHITE.fade(0.14));
                    ring(c, EDGE + 12.0, y, 9.0, self.time * 1.1, 0.28, PINK);
                }
                Some(true) => tick(c, EDGE + 12.0, y, GOOD),
            }
            c.text(EDGE + 38.0, y + 5.0, 15.0, done == Some(false), ink, step.name());
            if done == Some(false) {
                let detail = c.fonts.cut(12.5, &self.detail, WIDTH - EDGE * 2.0 - 40.0);
                c.text(EDGE + 38.0, y + 25.0, 12.5, false, DIM, &detail);
                if let Some(p) = self.progress {
                    let w = WIDTH - EDGE * 2.0 - 38.0;
                    c.round(Rect::new(EDGE + 38.0, y + 36.0, w, 6.0), 3.0, WHITE.fade(0.12));
                    c.round(Rect::new(EDGE + 38.0, y + 36.0, (w * p).max(6.0), 6.0), 3.0, PINK);
                }
            }
            y += if done == Some(false) { 66.0 } else { 44.0 };
        }
    }

    fn draw_warnings(&self, c: &mut Canvas, mut y: f32) {
        for text in &self.warnings {
            c.round(Rect::new(EDGE + 2.0, y - 9.0, 7.0, 7.0), 3.5, WARN);
            y = paragraph(c, EDGE + 20.0, y, 13.0, WHITE.fade(0.8), text, WIDTH - EDGE * 2.0 - 20.0) + 8.0;
        }
    }

    fn draw_done(&mut self, c: &mut Canvas, job: Job) {
        let desktop = matches!(job, Job::Install(p) if p.desktop);
        let tips: &[(&str, &str)] = match job {
            Job::Install(_) => &[
                ("Win", "Abre el cajón de apps"),
                ("Win + Mayús + S", "Captura una parte de la pantalla"),
                ("Win + R", "Graba la pantalla, y otra vez para terminar"),
                ("Clic derecho en la barra", "Sus opciones, y los Ajustes de miau-shell"),
            ],
            Job::Update => &[("Tu configuración", "Sigue igual"), ("La versión anterior", "Queda al lado, como miau-shell.anterior")],
            Job::Remove => &[("Tu configuración", "Sigue en ~/.config/miau-shell"), ("Para volver", "Abre otra vez este instalador")],
        };
        let mut y = 134.0;
        for (name, detail) in tips {
            c.round(Rect::new(EDGE, y, WIDTH - EDGE * 2.0, 54.0), 14.0, WHITE.fade(0.06));
            c.text(EDGE + 18.0, y + 24.0, 14.0, true, WHITE, name);
            c.text(EDGE + 18.0, y + 42.0, 12.5, false, DIM, detail);
            y += 60.0;
        }
        self.draw_warnings(c, y + 24.0);
        if matches!(job, Job::Install(_)) && !desktop {
            let left = self.button(c, WIDTH - EDGE, "Abrir miau-shell", true, Do::OpenShell);
            self.button(c, left, "Cerrar", false, Do::Close);
        } else {
            self.button(c, WIDTH - EDGE, "Cerrar", true, Do::Close);
        }
    }

    fn draw_failed(&mut self, c: &mut Canvas, job: Job, why: &str) {
        c.round(Rect::new(EDGE, 136.0, WIDTH - EDGE * 2.0, 130.0), 16.0, BAD.fade(0.13));
        paragraph(c, EDGE + 20.0, 168.0, 14.5, WHITE, why, WIDTH - EDGE * 2.0 - 40.0);
        self.draw_warnings(c, 300.0);
        let left = WIDTH - EDGE - c.fonts.width(true, 14.0, "Intentar otra vez") - 54.0;
        self.button(c, left, "Cerrar", false, Do::Close);
        self.button(c, WIDTH - EDGE, "Intentar otra vez", true, Do::Start(job));
    }
}

fn is_newer(than: &str, version: &str) -> bool {
    let numbers = |v: &str| v.split('.').map_while(|n| n.parse::<u32>().ok()).collect::<Vec<_>>();
    numbers(version) > numbers(than)
}

/// Returns where the next line would go.
fn paragraph(c: &mut Canvas, x: f32, mut y: f32, size: f32, ink: Color, text: &str, width: f32) -> f32 {
    for line in c.fonts.wrap(size, text, width) {
        c.text(x, y, size, false, ink, &line);
        y += (size * 1.5).round();
    }
    y
}

fn switch(c: &mut Canvas, x: f32, y: f32, on: bool) {
    c.round(Rect::new(x, y, 42.0, 24.0), 12.0, if on { PINK } else { WHITE.fade(0.18) });
    c.round(Rect::new(if on { x + 21.0 } else { x + 3.0 }, y + 3.0, 18.0, 18.0), 9.0, WHITE);
}

fn tick(c: &mut Canvas, x: f32, y: f32, ink: Color) {
    c.round(Rect::new(x - 10.0, y - 10.0, 20.0, 20.0), 10.0, ink.fade(0.2));
    c.stroke(&[(x - 4.5, y + 0.5), (x - 1.2, y + 3.8), (x + 4.8, y - 3.4)], 2.2, ink);
}

/// A part of a circle, from `start` turns.
fn ring(c: &mut Canvas, x: f32, y: f32, r: f32, start: f32, part: f32, ink: Color) {
    let n = (32.0 * part).ceil() as usize;
    let points: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = (start + part * i as f32 / n as f32) * std::f32::consts::TAU;
            (x + r * a.sin(), y - r * a.cos())
        })
        .collect();
    c.stroke(&points, 2.4, ink);
}

/// The one of the icons of the shell, in a square of this size.
fn cat(c: &mut Canvas, x: f32, y: f32, size: f32) {
    c.round(Rect::new(x, y, size, size), size * 0.26, PINK);
    // The drawing goes from 41 to 87, and from 31 to 83
    let k = size * 0.66 / 52.0;
    let at = |px: f32, py: f32| (x + size / 2.0 + (px - 64.0) * k, y + size / 2.0 + (py - 57.5) * k);
    let head = Shape::default();
    let (ax, ay) = at(41.7, 61.0);
    let head = head
        .to(ax, ay)
        .curve(at(40.4, 50.0), at(40.3, 38.0), at(41.0, 32.6))
        .curve(at(41.3, 30.1), at(43.6, 29.6), at(45.3, 31.1));
    let (bx, by) = at(55.1, 40.4);
    let head = head.line(bx, by).curve(at(60.6, 38.8), at(67.4, 38.8), at(72.9, 40.4));
    let (dx, dy) = at(82.7, 31.1);
    let head = head
        .line(dx, dy)
        .curve(at(84.4, 29.6), at(86.7, 30.1), at(87.0, 32.6))
        .curve(at(87.7, 38.0), at(87.6, 50.0), at(86.3, 61.0))
        .curve(at(86.0, 75.0), at(77.0, 83.0), at(64.0, 83.0))
        .curve(at(51.0, 83.0), at(42.0, 75.0), at(41.7, 61.0));
    c.fill(head, WHITE);
    for eye in [54.5, 73.5] {
        let (ex, ey) = at(eye - 3.0, 54.7);
        c.round(Rect::new(ex, ey, 6.0 * k, 9.6 * k), 3.0 * k, DARK);
    }
    c.stroke(&[at(58.7, 70.2), at(60.2, 72.2), at(62.4, 72.0), at(64.0, 69.8), at(65.6, 72.0), at(67.8, 72.2), at(69.3, 70.2)], 1.7 * k, DARK);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_start() -> View {
        View { installed: None, is_ours: false, ..View::new() }
    }

    #[test]
    fn versions() {
        assert!(is_newer("0.44.0", "0.45.0") && is_newer("0.9.0", "0.10.0") && is_newer("", "0.1"));
        assert!(!is_newer("0.45.0", "0.45.0") && !is_newer("0.45.0", "0.44.0"));
    }

    #[test]
    fn steps_advance() {
        let mut v = at_start();
        v.start(Job::Install(Plan::everything()));
        assert!(v.is_working() && v.lines.len() == 6);
        v.hear(News::Begin(Step::Look));
        v.hear(News::Begin(Step::Download));
        v.hear(News::Progress(0.5));
        assert_eq!((v.lines[0].done, v.lines[1].done, v.lines[2].done, v.progress), (Some(true), Some(false), None, Some(0.5)));
        v.hear(News::Failed("no".into()));
        assert!(matches!(&v.screen, Screen::Failed(Job::Install(_), why) if why == "no"));
    }

    #[test]
    fn the_keyboard_goes_around() {
        let mut v = at_start();
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        v.places = vec![(r, Do::Toggle(0)), (Rect::new(20.0, 0.0, 10.0, 10.0), Do::Close)];
        assert_eq!(v.enter(), Some(Do::Close));
        v.tab(false);
        assert_eq!(v.enter(), Some(Do::Toggle(0)));
        v.tab(true);
        assert_eq!(v.enter(), Some(Do::Close));
        v.pointer = Some((5.0, 5.0));
        assert_eq!(v.over(), Some(Do::Toggle(0)));
        assert_eq!(v.act(Do::Toggle(0)), None);
        assert!(!v.plan.desktop);
    }
}
