//! Screenshots. The screen freezes, the user drags over the part that matters, and it is already copied
//! and saved. KWin gives the pictures.

use crate::notifications::{Notice, NotificationCenter};
use crate::osd::Osd;
use crate::recorder::{self, Recorder, What};
use crate::state::{draw_with_gpu, trim_heap, SharedState};
use crate::ui;
use chrono::Local;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Smaller than this it was a click, not a drag.
const LEAST: f64 = 6.0;
/// Width of the picture in the notification.
const PREVIEW: u32 = 300;

/// What to do with the chosen part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Picture,
    /// Copy the words in it.
    Text,
    /// Copy what a QR or bar code says.
    Code,
    /// Record it from now on.
    Film,
}

/// What to take, when nothing has to be chosen by dragging.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whole {
    /// The one with this name.
    Screen(String),
    Workspace,
    /// The next one the user clicks on.
    Window,
}

/// Pixels as KWin gives them.
pub struct Pixels {
    width: usize,
    height: usize,
    stride: usize,
    /// Blue goes first.
    bgr: bool,
    data: Vec<u8>,
}

/// In pixels of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

impl Pixels {
    fn new(width: usize, height: usize, stride: usize, format: u32, mut data: Vec<u8>) -> Option<Self> {
        // Formats of Qt: 4 to 6 are BGRA in memory, 16 to 18 RGBA
        if !matches!(format, 4..=6 | 16..=18) || width == 0 || height == 0 || stride < width * 4 {
            return None;
        }
        // In these the fourth byte means nothing, and usually comes as "transparent"
        if matches!(format, 4 | 16) {
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        (data.len() >= stride * (height - 1) + width * 4).then_some(Self { width, height, stride, bgr: format <= 6, data })
    }

    fn texture(self: &Arc<Self>) -> gdk::Texture {
        let format = if self.bgr { gdk::MemoryFormat::B8g8r8a8Premultiplied } else { gdk::MemoryFormat::R8g8b8a8Premultiplied };
        // The same memory, not a copy: it is several megabytes
        let bytes = glib::Bytes::from_owned(Shared(self.clone()));
        gdk::MemoryTexture::new(self.width as i32, self.height as i32, format, &bytes, self.stride).upcast()
    }

    fn whole(&self) -> Area {
        Area { x: 0, y: 0, w: self.width, h: self.height }
    }

    /// A part of it, with its transparency if it has any (the corners of a window).
    fn cut(&self, a: Area) -> image::DynamicImage {
        let pixels = || {
            (a.y..a.y + a.h).flat_map(|row| {
                let start = row * self.stride + a.x * 4;
                self.data[start..start + a.w * 4].chunks_exact(4)
            })
        };
        let color = |p: &[u8]| if self.bgr { [p[2], p[1], p[0]] } else { [p[0], p[1], p[2]] };
        const SIZE: &str = "as many pixels as it says";
        if pixels().all(|p| p[3] == 255) {
            let mut rgb = Vec::with_capacity(a.w * a.h * 3);
            pixels().for_each(|p| rgb.extend(color(p)));
            return image::RgbImage::from_raw(a.w as u32, a.h as u32, rgb).expect(SIZE).into();
        }
        let mut rgba = Vec::with_capacity(a.w * a.h * 4);
        for p in pixels() {
            let alpha = p[3];
            // KWin has already multiplied the colors by the alpha
            let plain = |c: u8| if alpha == 0 { 0 } else { (c as u32 * 255 / alpha as u32).min(255) as u8 };
            rgba.extend(color(p).map(plain));
            rgba.push(alpha);
        }
        image::RgbaImage::from_raw(a.w as u32, a.h as u32, rgba).expect(SIZE).into()
    }
}

/// Lets GTK draw the picture straight from where KWin left it.
struct Shared(Arc<Pixels>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0.data
    }
}

/// Asks KWin for a picture. `args` go before its options.
fn ask(method: &str, args: &[glib::Variant], wait: i32) -> Option<Pixels> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let (mut from, to) = std::io::pipe().ok()?;
    let handles = gio::UnixFDList::new();
    let handle = handles.append(&to).ok()?;
    drop(to);
    // Read at the same time: it is much bigger than what fits in a pipe
    let reader = std::thread::spawn(move || {
        let mut data = Vec::new();
        let _ = from.read_to_end(&mut data);
        data
    });
    let options: HashMap<&str, glib::Variant> = HashMap::from([
        ("include-cursor", false.to_variant()),
        ("include-decoration", true.to_variant()),
        ("include-shadow", false.to_variant()),
        ("native-resolution", true.to_variant()),
        // KWin leaves out the windows of whoever asks, and the wallpaper and the taskbar are ours
        ("hide-caller-windows", false.to_variant()),
    ]);
    let mut all = args.to_vec();
    all.extend([options.to_variant(), glib::variant::Handle(handle).to_variant()]);
    let reply = bus.call_with_unix_fd_list_sync(
        Some("org.kde.KWin"),
        "/org/kde/KWin/ScreenShot2",
        "org.kde.KWin.ScreenShot2",
        method,
        Some(&glib::Variant::tuple_from_iter(all)),
        None,
        gio::DBusCallFlags::NONE,
        wait,
        Some(&handles),
        gio::Cancellable::NONE,
    );
    // Without this the reader would wait forever
    drop(handles);
    let data = reader.join().ok()?;
    let about = glib::VariantDict::new(Some(&reply.ok()?.0.child_value(0)));
    let n = |key: &str| about.lookup::<u32>(key).ok().flatten().map(|v| v as usize);
    Pixels::new(n("width")?, n("height")?, n("stride")?, n("format")? as u32, data)
}

fn take(what: &Whole) -> Option<Pixels> {
    match what {
        Whole::Screen(name) => ask("CaptureScreen", &[name.to_variant()], 4000),
        Whole::Workspace => ask("CaptureWorkspace", &[], 4000),
        // The user takes the time needed to choose it
        Whole::Window => ask("CaptureInteractive", &[0u32.to_variant()], i32::MAX),
    }
}

mod imp {
    use super::*;
    use gtk4::subclass::prelude::*;

    /// The frozen screen, darker outside of what has been chosen.
    #[derive(Default)]
    pub struct Frozen {
        pub picture: RefCell<Option<gdk::Texture>>,
        pub chosen: Cell<Option<graphene::Rect>>,
        pub accent: Cell<Option<gdk::RGBA>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Frozen {
        const NAME: &'static str = "MiauFrozenScreen";
        type Type = super::Frozen;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Frozen {}

    impl WidgetImpl for Frozen {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let (w, h) = (self.obj().width() as f32, self.obj().height() as f32);
            let rect = graphene::Rect::new;
            if let Some(p) = self.picture.borrow().as_ref() {
                snapshot.append_texture(p, &rect(0.0, 0.0, w, h));
            }
            let dark = gdk::RGBA::new(0.0, 0.0, 0.0, 0.42);
            let Some(c) = self.chosen.get() else {
                snapshot.append_color(&dark, &rect(0.0, 0.0, w, h));
                return;
            };
            let (left, top, right, bottom) = (c.x(), c.y(), c.x() + c.width(), c.y() + c.height());
            for side in [
                rect(0.0, 0.0, w, top),
                rect(0.0, bottom, w, (h - bottom).max(0.0)),
                rect(0.0, top, left, c.height()),
                rect(right, top, (w - right).max(0.0), c.height()),
            ] {
                snapshot.append_color(&dark, &side);
            }
            let edge = self.accent.get().unwrap_or(gdk::RGBA::WHITE);
            let frame = gtk4::gsk::RoundedRect::from_rect(rect(left - 2.0, top - 2.0, c.width() + 4.0, c.height() + 4.0), 0.0);
            snapshot.append_border(&frame, &[2.0; 4], &[edge; 4]);
        }
    }
}

glib::wrapper! {
    pub struct Frozen(ObjectSubclass<imp::Frozen>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Frozen {
    fn new(picture: gdk::Texture, accent: gdk::RGBA) -> Self {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let me: Self = glib::Object::new();
        me.imp().picture.replace(Some(picture));
        me.imp().accent.set(Some(accent));
        me.set_hexpand(true);
        me.set_vexpand(true);
        me
    }

    fn choose(&self, area: Option<graphene::Rect>) {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        self.imp().chosen.set(area);
        self.queue_draw();
    }
}

struct Inner {
    app: gtk4::Application,
    state: SharedState,
    notifs: NotificationCenter,
    osd: Osd,
    recorder: Recorder,
    /// While the user chooses.
    windows: RefCell<Vec<gtk4::Window>>,
    busy: Cell<bool>,
    purpose: Cell<Purpose>,
    /// Whether there is something to read text with.
    reads: Cell<bool>,
}

#[derive(Clone)]
pub struct Capture(Rc<Inner>);

impl Capture {
    pub fn new(app: &gtk4::Application, state: SharedState, notifs: NotificationCenter, osd: Osd, recorder: Recorder) -> Self {
        Self(Rc::new(Inner {
            app: app.clone(),
            state,
            notifs,
            osd,
            recorder,
            windows: RefCell::default(),
            busy: Cell::new(false),
            purpose: Cell::new(Purpose::Picture),
            reads: Cell::new(false),
        }))
    }

    /// Freezes the screens for the user to choose a part. Again, it cancels.
    pub fn choose(&self, purpose: Purpose) {
        if !self.0.windows.borrow().is_empty() {
            return self.close();
        }
        if self.0.busy.replace(true) {
            return;
        }
        self.0.purpose.set(purpose);
        let monitors = monitors();
        let names: Vec<String> = monitors.iter().map(|(_, n)| n.clone()).collect();
        let me = self.clone();
        glib::spawn_future_local(async move {
            // All at once: menus that are open now must be in the picture
            let (taken, reads) = gio::spawn_blocking(move || {
                let threads: Vec<_> = names.into_iter().map(|n| std::thread::spawn(move || take(&Whole::Screen(n)))).collect();
                let taken = threads.into_iter().map(|t| t.join().ok().flatten()).collect::<Vec<_>>();
                (taken, crate::tools::missing_for_text().is_none())
            })
            .await
            .unwrap_or_default();
            me.0.busy.set(false);
            me.0.reads.set(reads);
            let mut any = false;
            for ((monitor, name), pixels) in monitors.into_iter().zip(taken) {
                if let Some(p) = pixels {
                    me.freeze(&monitor, name, Arc::new(p));
                    any = true;
                }
            }
            if !any {
                me.failed();
            }
        });
    }

    /// Takes something whole.
    pub fn take(&self, what: Whole) {
        if self.0.busy.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let by_hand = what == Whole::Window;
            let taken = gio::spawn_blocking(move || take(&what)).await.ok().flatten();
            me.0.busy.set(false);
            match taken {
                Some(p) => {
                    let area = p.whole();
                    me.deliver(Arc::new(p), area, Purpose::Picture);
                }
                // Esc while choosing the window
                None if by_hand => {}
                None => me.failed(),
            }
        });
    }

    fn failed(&self) {
        let notice = Notice {
            app_name: "Capturas".into(),
            icon: "dialog-warning".into(),
            summary: "KWin no dejó tomar la captura".into(),
            transient: true,
            ..Default::default()
        };
        self.0.notifs.tell(notice, |_| {});
    }

    fn close(&self) {
        for w in self.0.windows.borrow_mut().drain(..) {
            w.destroy();
        }
        // The pictures are several megabytes each
        glib::timeout_add_local_once(Duration::from_millis(400), trim_heap);
        crate::state::release_code_soon();
    }

    fn freeze(&self, monitor: &gdk::Monitor, name: String, pixels: Arc<Pixels>) {
        let win = gtk4::Window::builder().application(&self.0.app).title("MiauShell Captura").decorated(false).build();
        win.add_css_class("transparent-window");
        if gtk4_layer_shell::is_supported() {
            win.init_layer_shell();
            win.set_monitor(Some(monitor));
            win.set_namespace(Some("miau-capture"));
            win.set_layer(Layer::Overlay);
            for side in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                win.set_anchor(side, true);
            }
            win.set_exclusive_zone(-1);
            win.set_keyboard_mode(KeyboardMode::Exclusive);
        }
        let accent = self.0.state.borrow().config.theme.accent.to_rgba();
        let frozen = Frozen::new(pixels.texture(), accent);
        frozen.set_cursor_from_name(Some("crosshair"));
        let layers = gtk4::Overlay::new();
        layers.set_child(Some(&frozen));

        let (bar, hint) = self.toolbar(&name);
        let place = monitor.clone();
        layers.add_overlay(&bar);
        // Follows the corner of what is being chosen
        let size = gtk4::Label::new(None);
        size.add_css_class("shot-size");
        size.set_halign(gtk4::Align::Start);
        size.set_valign(gtk4::Align::Start);
        size.set_can_target(false);
        size.set_visible(false);
        layers.add_overlay(&size);
        win.set_child(Some(&layers));

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        let area = |from: (f64, f64), by: (f64, f64), w: &Frozen| {
            let (right, bottom) = (w.width() as f64, w.height() as f64);
            let (x0, x1) = (from.0.clamp(0.0, right), (from.0 + by.0).clamp(0.0, right));
            let (y0, y1) = (from.1.clamp(0.0, bottom), (from.1 + by.1).clamp(0.0, bottom));
            graphene::Rect::new(x0.min(x1) as f32, y0.min(y1) as f32, (x1 - x0).abs() as f32, (y1 - y0).abs() as f32)
        };
        // Weak: the frozen screen holds the gesture, and would never be freed with its picture
        {
            let (frozen, size, bar, pixels) = (frozen.downgrade(), size.downgrade(), bar.downgrade(), pixels.clone());
            drag.connect_drag_update(move |g, dx, dy| {
                let (Some(from), Some(frozen), Some(size), Some(bar)) =
                    (g.start_point(), frozen.upgrade(), size.upgrade(), bar.upgrade())
                else {
                    return;
                };
                let a = area(from, (dx, dy), &frozen);
                frozen.choose(Some(a));
                // It may be over the part the user wants
                bar.set_visible(false);
                let real = to_pixels(&a, (frozen.width(), frozen.height()), &pixels);
                size.set_text(&format!("{} × {}", real.w, real.h));
                size.set_margin_start((a.x() as i32).clamp(4, (frozen.width() - 100).max(4)));
                let above = a.y() as i32 - 30;
                size.set_margin_top(if above >= 4 { above } else { a.y() as i32 + 8 });
                size.set_visible(true);
            });
        }
        {
            let (me, frozen) = (self.clone(), frozen.downgrade());
            let (bar, size, hint) = (bar.downgrade(), size.downgrade(), hint.downgrade());
            drag.connect_drag_end(move |g, dx, dy| {
                let (Some(frozen), Some(bar), Some(size), Some(hint)) =
                    (frozen.upgrade(), bar.upgrade(), size.upgrade(), hint.upgrade())
                else {
                    return;
                };
                if let Some(from) = g.start_point().filter(|_| dx.abs() >= LEAST && dy.abs() >= LEAST) {
                    let a = area(from, (dx, dy), &frozen);
                    let real = to_pixels(&a, (frozen.width(), frozen.height()), &pixels);
                    let purpose = me.0.purpose.get();
                    me.close();
                    if purpose == Purpose::Film {
                        me.film(recorder::region_of(&place, a.x(), a.y(), a.width(), a.height()));
                    } else {
                        me.deliver(pixels.clone(), real, purpose);
                    }
                } else {
                    frozen.choose(None);
                    bar.set_visible(true);
                    size.set_visible(false);
                    hint.set_text(explain(me.0.purpose.get()));
                }
            });
        }
        frozen.add_controller(drag);
        let right = gtk4::GestureClick::new();
        right.set_button(3);
        {
            let me = self.clone();
            right.connect_pressed(move |_, _, _, _| me.close());
        }
        frozen.add_controller(right);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let me = self.clone();
            keys.connect_key_pressed(move |_, key, _, _| {
                match key {
                    gdk::Key::Escape => me.close(),
                    gdk::Key::Return | gdk::Key::KP_Enter => me.from_toolbar(Whole::Screen(name.clone())),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            });
        }
        win.add_controller(keys);
        self.0.windows.borrow_mut().push(win.clone());
        draw_with_gpu(&win);
        win.present();
    }

    /// Closes everything and takes something whole, once the windows are gone.
    fn from_toolbar(&self, what: Whole) {
        self.close();
        if self.0.purpose.get() == Purpose::Film {
            return match what {
                Whole::Screen(name) => self.film(What::Screen(name)),
                Whole::Window => self.film(What::Window),
                Whole::Workspace => {}
            };
        }
        let me = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(180), move || me.take(what));
    }

    /// Records it, once the frozen screen is gone.
    fn film(&self, what: What) {
        let recorder = self.0.recorder.clone();
        glib::timeout_add_local_once(Duration::from_millis(250), move || recorder.start(what));
    }

    fn toolbar(&self, screen: &str) -> (gtk4::Box, gtk4::Label) {
        let root = ui::vbox(6);
        root.add_css_class("shot-bar");
        root.set_halign(gtk4::Align::Center);
        root.set_valign(gtk4::Align::Start);
        root.set_margin_top(22);
        let row = ui::hbox(4);
        let hint = gtk4::Label::new(Some(match self.0.purpose.get() {
            Purpose::Film => "Arrastra para grabar una parte · Enter graba toda la pantalla · Esc para salir",
            _ => "Arrastra para elegir · Enter toma toda la pantalla · Esc para salir",
        }));
        hint.add_css_class("p-detail");
        let button = |icon: &str, text: &str| {
            let b = gtk4::Button::new();
            b.add_css_class("p-choice");
            let inner = ui::vbox(4);
            inner.append(&ui::icon(icon, 18));
            inner.append(&gtk4::Label::new(Some(text)));
            b.set_child(Some(&inner));
            b
        };
        let mut purposes = vec![(Purpose::Picture, button("select-rectangular-symbolic", "Región"))];
        let wholes = [
            ("window-symbolic", "Ventana", Whole::Window),
            ("view-fullscreen-symbolic", "Pantalla", Whole::Screen(screen.to_string())),
            ("video-display-symbolic", "Todo", Whole::Workspace),
        ];
        if self.0.reads.get() {
            purposes.push((Purpose::Text, button("edit-find-symbolic", "Texto")));
        }
        if crate::tools::has("zbarimg") {
            purposes.push((Purpose::Code, button("view-barcode-qr", "QR")));
        }
        if recorder::available() && self.0.recorder.status().is_none() {
            purposes.push((Purpose::Film, button("media-record-symbolic", "Grabar")));
        }
        let mut everything = None;
        for (i, (purpose, b)) in purposes.iter().enumerate() {
            if *purpose == self.0.purpose.get() {
                b.add_css_class("p-choice-on");
            }
            row.append(b);
            if i == 0 {
                for (icon, text, what) in &wholes {
                    let b = button(icon, text);
                    let (me, run) = (self.clone(), what.clone());
                    b.connect_clicked(move |_| me.from_toolbar(run.clone()));
                    row.append(&b);
                    if *what == Whole::Workspace {
                        // One recording is one screen
                        b.set_visible(self.0.purpose.get() != Purpose::Film);
                        everything = Some(b.downgrade());
                    }
                }
            }
        }
        let weak: Vec<_> = purposes.iter().map(|(p, b)| (*p, b.downgrade())).collect();
        for (purpose, b) in &purposes {
            let (me, purpose, all, hint, everything) = (self.clone(), *purpose, weak.clone(), hint.clone(), everything.clone());
            b.connect_clicked(move |_| {
                me.0.purpose.set(purpose);
                for (p, b) in all.iter().filter_map(|(p, b)| Some((p, b.upgrade()?))) {
                    if *p == purpose {
                        b.add_css_class("p-choice-on");
                    } else {
                        b.remove_css_class("p-choice-on");
                    }
                }
                hint.set_text(explain(purpose));
                if let Some(b) = everything.as_ref().and_then(|b| b.upgrade()) {
                    b.set_visible(purpose != Purpose::Film);
                }
            });
        }
        let close = ui::icon_button("window-close-symbolic", "Salir");
        let me = self.clone();
        close.connect_clicked(move |_| {
            let me = me.clone();
            // Later: the button is inside of what goes away
            glib::idle_add_local_once(move || me.close());
        });
        row.append(&close);
        root.append(&row);
        root.append(&hint);
        (root, hint)
    }

    /// Copies and saves the chosen part, or reads it.
    fn deliver(&self, pixels: Arc<Pixels>, area: Area, purpose: Purpose) {
        if area.w == 0 || area.h == 0 {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let folder = folder();
            let done = gio::spawn_blocking(move || {
                let picture = pixels.cut(area);
                drop(pixels);
                if purpose != Purpose::Picture {
                    let file = glib::user_runtime_dir().join(format!("miau-shell-leer-{}.png", std::process::id()));
                    picture.save(&file).ok()?;
                    let text = crate::tools::read_file(&file, purpose);
                    let _ = std::fs::remove_file(&file);
                    return Some(Done::Read(text));
                }
                let mut png = Vec::new();
                picture.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
                let name = format!("Captura de pantalla_{}", Local::now().format("%Y%m%d_%H%M%S"));
                let file = crate::tools::free_name(&folder, &name, "png");
                let saved = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, &png));
                let small = picture.resize(PREVIEW, 170, image::imageops::FilterType::Triangle).into_rgba8();
                copy_picture(png);
                Some(Done::Saved { file: saved.is_ok().then_some(file), small })
            })
            .await;
            trim_heap();
            match done {
                Ok(Some(Done::Saved { file, small })) => me.tell(file, small),
                Ok(Some(Done::Read(text))) => crate::tools::tell_text(&me.0.notifs, purpose, text),
                _ => me.failed(),
            }
        });
    }

    fn tell(&self, file: Option<PathBuf>, small: image::RgbaImage) {
        let mut notice = Notice {
            app_name: "Capturas".into(),
            icon: "camera-photo".into(),
            preview: Some(crate::tools::to_texture(small).upcast()),
            ..Default::default()
        };
        let Some(file) = file else {
            notice.summary = "Captura copiada".into();
            notice.body = "No se pudo guardar en el disco".into();
            notice.transient = true;
            self.0.notifs.tell(notice, |_| {});
            return;
        };
        notice.summary = "Captura copiada y guardada".into();
        crate::tools::tell_file(&self.0.notifs, &self.0.osd, notice, file, crate::tools::FileKind::Picture);
    }
}

enum Done {
    Saved { file: Option<PathBuf>, small: image::RgbaImage },
    Read(Option<String>),
}

fn monitors() -> Vec<(gdk::Monitor, String)> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .filter_map(|m| {
            let name = m.connector()?.to_string();
            Some((m, name))
        })
        .collect()
}

fn explain(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Picture => "Arrastra para elegir qué parte quieres · Esc para salir",
        Purpose::Text => "Arrastra sobre las palabras que quieres copiar",
        Purpose::Code => "Arrastra alrededor del código",
        Purpose::Film => "Arrastra para grabar una parte, o elige Ventana o Pantalla",
    }
}

/// The same folder Spectacle uses, so that all of them are together.
fn folder() -> PathBuf {
    let pictures = glib::user_special_dir(glib::UserDirectory::Pictures).unwrap_or_else(|| dirs::home_dir().unwrap_or_default());
    pictures.join("Capturas de pantalla")
}

/// From where it was drawn to the pixels of the picture: on a screen with scaling there are more.
fn to_pixels(a: &graphene::Rect, shown: (i32, i32), p: &Pixels) -> Area {
    let (sx, sy) = (p.width as f64 / shown.0.max(1) as f64, p.height as f64 / shown.1.max(1) as f64);
    let at = |v: f32, s: f64, most: usize| ((v as f64 * s).round().max(0.0) as usize).min(most);
    let (x0, y0) = (at(a.x(), sx, p.width), at(a.y(), sy, p.height));
    let (x1, y1) = (at(a.x() + a.width(), sx, p.width), at(a.y() + a.height(), sy, p.height));
    Area { x: x0, y: y0, w: x1.saturating_sub(x0), h: y1.saturating_sub(y0) }
}

/// GTK only copies from the window that has the keyboard, and there is none by then.
fn copy_picture(png: Vec<u8>) {
    let child = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(&png);
        }
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4 × 3, where each pixel says where it is.
    fn small(format: u32) -> Pixels {
        let mut data = Vec::new();
        for y in 0..3u8 {
            for x in 0..4u8 {
                data.extend(if format <= 6 { [30, y * 10, x * 10, 255] } else { [x * 10, y * 10, 30, 255] });
            }
            // Padding at the end of each row
            data.extend([9; 8]);
        }
        Pixels::new(4, 3, 24, format, data).unwrap()
    }

    #[test]
    fn the_right_part_with_the_right_colors() {
        for format in [4, 17] {
            let cut = small(format).cut(Area { x: 1, y: 2, w: 2, h: 1 });
            assert_eq!(cut.color(), image::ColorType::Rgb8);
            assert_eq!(cut.into_rgb8().into_raw(), [10, 20, 30, 20, 20, 30]);
        }
    }

    #[test]
    fn see_through_corners_stay() {
        let p = Pixels::new(1, 1, 4, 18, vec![50, 50, 50, 100]).unwrap();
        assert_eq!(p.cut(p.whole()).into_rgba8().into_raw(), [127, 127, 127, 100]);
    }

    #[test]
    fn screens_are_never_see_through() {
        for format in [4, 16] {
            let p = Pixels::new(1, 1, 4, format, vec![10, 20, 30, 0]).unwrap();
            assert_eq!(p.cut(p.whole()).color(), image::ColorType::Rgb8);
        }
    }

    #[test]
    fn incomplete_answers_are_rejected() {
        assert!(Pixels::new(4, 3, 24, 17, vec![0; 20]).is_none());
        assert!(Pixels::new(4, 3, 8, 17, vec![0; 200]).is_none());
        assert!(Pixels::new(4, 3, 24, 99, vec![0; 200]).is_none());
    }

    #[test]
    fn screens_with_scaling() {
        let p = small(17);
        // Shown at half its size
        let a = to_pixels(&graphene::Rect::new(0.5, 0.0, 1.0, 1.5), (2, 1), &p);
        assert_eq!(a, Area { x: 1, y: 0, w: 2, h: 3 });
    }
}
