//! The animations that go over everything: a WebP (or GIF, or PNG) whose transparency lets through what is
//! under it. On the first frame that covers everything, what is under can be changed without anybody seeing it.

use super::stage::{cover, rect};
use super::theme::Theme;
use crate::photos::decode;
use crate::photos::motion::{moves, Frame, Player, Turn};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clip {
    /// When it starts, over the desktop.
    Hello,
    /// When a game is opened.
    Play,
    /// When a game is closed and this is in front again. We have none.
    Back,
    /// When it goes, showing the desktop again.
    Bye,
}

impl Clip {
    pub const ALL: [Self; 4] = [Self::Hello, Self::Play, Self::Back, Self::Bye];

    pub fn file(self) -> &'static str {
        match self {
            Clip::Hello => "inicio.webp",
            Clip::Play => "juego.webp",
            Clip::Back => "regreso.webp",
            Clip::Bye => "salida.webp",
        }
    }

    /// The one of the user, the one of the theme or ours.
    fn data(self, theme: &Theme) -> Option<Vec<u8>> {
        theme.clip(self.file()).and_then(|f| std::fs::read(f).ok()).or_else(|| {
            let ours = match self {
                Clip::Hello => &include_bytes!("clips/inicio.webp")[..],
                Clip::Play => include_bytes!("clips/juego.webp"),
                Clip::Back => return None,
                Clip::Bye => include_bytes!("clips/salida.webp"),
            };
            Some(ours.to_vec())
        })
    }
}

/// An animation that repeats, for whoever draws it.
pub struct Loop {
    /// None if it is a picture that does not move.
    player: Option<Player>,
    until: f64,
    time: f64,
    pub shown: Option<gdk::Texture>,
}

impl Loop {
    /// None if there is no such file.
    pub fn open(theme: &Theme, name: &str) -> Option<Self> {
        let file = theme.clip(name)?;
        if std::fs::read(&file).is_ok_and(|d| moves(&d)) {
            return Some(Self { player: Some(Player::new(&file)), until: 0.0, time: 0.0, shown: None });
        }
        let still = decode::small(&file, 1024)?.into_texture().upcast();
        Some(Self { player: None, until: 0.0, time: 0.0, shown: Some(still) })
    }

    pub fn moves(&self) -> bool {
        self.player.is_some()
    }

    /// Says whether there is another picture to draw.
    pub fn advance(&mut self, gone: f64) -> bool {
        self.time += gone.min(0.1);
        if self.time < self.until {
            return false;
        }
        match self.player.as_mut().map(|p| p.next()) {
            Some(Turn::Ready(f)) => {
                self.until = self.until.max(self.time - 0.1) + f.lasts.as_secs_f64();
                self.shown = Some(f.texture);
                true
            }
            _ => false,
        }
    }
}

/// One of them in a widget, that only moves while it is mapped.
pub fn looping(theme: &Theme, name: &str) -> Option<gtk4::Picture> {
    let own = Loop::open(theme, name)?;
    let picture = gtk4::Picture::for_paintable(&own.shown.clone().unwrap_or_else(|| gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_static(&[0; 4]), 4).upcast()));
    picture.set_content_fit(gtk4::ContentFit::Contain);
    picture.set_can_shrink(true);
    if own.moves() {
        let own = Rc::new(RefCell::new(own));
        picture.connect_map(move |p| {
            let (own, last) = (own.clone(), Cell::new(0));
            p.add_tick_callback(move |p, clock| {
                if !p.is_mapped() {
                    return glib::ControlFlow::Break;
                }
                let now = clock.frame_time();
                let gone = match last.replace(now) {
                    0 => 0.0,
                    last => (now - last) as f64 / 1e6,
                };
                let mut own = own.borrow_mut();
                if own.advance(gone) {
                    p.set_paintable(own.shown.as_ref());
                }
                glib::ControlFlow::Continue
            });
        });
    }
    Some(picture)
}

type Once = Box<dyn FnOnce()>;

struct Playing {
    player: Player,
    /// When the frame that is being shown ends, in seconds since it started.
    until: f64,
    time: f64,
    started: bool,
    /// Without a frame for all this time, it is over.
    waiting: f64,
    covered: Option<Once>,
    done: Option<Once>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Veil {
        pub(super) playing: RefCell<Option<Playing>>,
        pub shown: RefCell<Option<gdk::Texture>>,
        pub last: Cell<i64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Veil {
        const NAME: &'static str = "MiauTvVeil";
        type Type = super::Veil;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Veil {}

    impl WidgetImpl for Veil {
        fn snapshot(&self, to: &gtk4::Snapshot) {
            let me = self.obj();
            let all = rect(0.0, 0.0, me.width() as f32, me.height() as f32);
            if let Some(t) = &*self.shown.borrow() {
                to.push_clip(&all);
                to.append_scaled_texture(t, gsk::ScalingFilter::Linear, &cover(t, &all));
                to.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct Veil(ObjectSubclass<imp::Veil>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Veil {
    pub fn new() -> Self {
        let me: Self = glib::Object::new();
        me.set_can_target(false);
        me
    }

    pub fn is_playing(&self) -> bool {
        self.imp().playing.borrow().is_some()
    }

    /// `covered` runs when nothing of what is under is seen, or at the end if it never covers everything;
    /// `done`, when it is over.
    pub fn play(&self, clip: Clip, theme: &Theme, covered: impl FnOnce() + 'static, done: impl FnOnce() + 'static) {
        self.finish();
        let Some(data) = clip.data(theme) else {
            covered();
            return done();
        };
        let player = Player::once(data);
        *self.imp().playing.borrow_mut() =
            Some(Playing { player, until: 0.0, time: 0.0, started: false, waiting: 0.0, covered: Some(Box::new(covered)), done: Some(Box::new(done)) });
        self.imp().last.set(0);
        self.add_tick_callback(|me, clock| {
            let now = clock.frame_time();
            let gone = match me.imp().last.replace(now) {
                0 => 0.0,
                last => (now - last) as f64 / 1e6,
            };
            me.advance(gone)
        });
    }

    /// Straight to the end, for who does not want to wait.
    pub fn finish(&self) {
        let was = self.imp().playing.take();
        *self.imp().shown.borrow_mut() = None;
        self.queue_draw();
        if let Some(p) = was {
            for run in [p.covered, p.done].into_iter().flatten() {
                run();
            }
        }
    }

    fn advance(&self, gone: f64) -> glib::ControlFlow {
        let i = self.imp();
        let mut covered = None;
        let mut over = false;
        {
            let mut playing = i.playing.borrow_mut();
            let Some(p) = playing.as_mut() else { return glib::ControlFlow::Break };
            if p.started {
                // A long frame does not make it jump
                p.time += gone.min(0.05);
            }
            while !p.started || p.time >= p.until {
                match p.player.next() {
                    Turn::Ready(Frame { texture, lasts }) => {
                        p.started = true;
                        p.waiting = 0.0;
                        p.until += lasts.as_secs_f64();
                        if texture.format() == gdk::MemoryFormat::R8g8b8x8 {
                            covered = covered.or(p.covered.take());
                        }
                        *i.shown.borrow_mut() = Some(texture);
                        self.queue_draw();
                    }
                    Turn::NotYet => {
                        // The clock waits for it
                        p.time = p.time.min(p.until);
                        p.waiting += gone;
                        over = p.waiting > 1.5;
                        break;
                    }
                    Turn::Never => {
                        over = true;
                        break;
                    }
                }
            }
        }
        if let Some(run) = covered {
            run();
        }
        if over {
            self.finish();
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }
}
