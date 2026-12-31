//! The window: it speaks with the compositor, without libraries of the system.

use crate::paint::{Canvas, Fonts};
use crate::system;
use crate::view::{Do, View, HEIGHT, WIDTH};
use crate::work::{self, News};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::cursor_shape::v1::client::{wp_cursor_shape_device_v1, wp_cursor_shape_manager_v1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::decoration::zv1::client::{zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const LEFT: u32 = 272;
const ESCAPE: u32 = 1;
const TAB: u32 = 15;
const ENTERS: [u32; 3] = [28, 96, 57];
const SHIFTS: [u32; 2] = [42, 54];

struct Window {
    view: View,
    fonts: Fonts,
    shm: wl_shm::WlShm,
    surface: wl_surface::WlSurface,
    viewport: Option<wp_viewport::WpViewport>,
    shapes: Option<wp_cursor_shape_manager_v1::WpCursorShapeManagerV1>,
    cursor: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    /// One of each: with more, every key and click would count several times.
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    entered: u32,
    /// In parts of 120.
    scale: u32,
    ready: bool,
    /// Something changed since it was drawn.
    stale: bool,
    /// What the button was pressed on.
    pressed: Option<Do>,
    shift: bool,
    close: bool,
    tell: Teller,
}

/// The way from the other threads: the message, and something to wake up with.
#[derive(Clone)]
struct Teller {
    news: Sender<News>,
    wake: std::sync::Arc<UnixStream>,
}

impl Teller {
    fn tell(&self, news: News) {
        let _ = self.news.send(news);
        let _ = (&*self.wake).write(&[1]);
    }
}

pub fn open() -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|_| "no hay una sesión de Wayland")?;
    let fonts = Fonts::load().ok_or("no encontré las letras del sistema")?;
    let (globals, mut queue) = registry_queue_init::<Window>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let need = |what: &str| format!("al compositor le falta {what}");
    let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 4..=5, ()).map_err(|_| need("wl_compositor"))?;
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).map_err(|_| need("wl_shm"))?;
    let base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=1, ()).map_err(|_| need("xdg_wm_base"))?;
    let _seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 3..=5, ()).ok();
    let viewporter: Option<wp_viewporter::WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
    let scales: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
    let frames: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
    let shapes = globals.bind(&qh, 1..=1, ()).ok();

    let surface = compositor.create_surface(&qh, ());
    let viewport = viewporter.map(|v| v.get_viewport(&surface, &qh, ()));
    if let (Some(s), Some(_)) = (&scales, &viewport) {
        s.get_fractional_scale(&surface, &qh, ());
    }
    let shell = base.get_xdg_surface(&surface, &qh, ());
    let top = shell.get_toplevel(&qh, ());
    top.set_title("Instalar miau-shell".into());
    top.set_app_id("miau-instalador".into());
    top.set_min_size(WIDTH as i32, HEIGHT as i32);
    top.set_max_size(WIDTH as i32, HEIGHT as i32);
    if let Some(f) = &frames {
        f.get_toplevel_decoration(&top, &qh, ()).set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
    }
    surface.commit();

    let (mut woken, wake) = UnixStream::pair().map_err(|e| e.to_string())?;
    let _ = (woken.set_nonblocking(true), wake.set_nonblocking(true));
    let (news, heard): (Sender<News>, Receiver<News>) = channel();
    let tell = Teller { news, wake: std::sync::Arc::new(wake) };
    {
        let tell = tell.clone();
        std::thread::spawn(move || tell.tell(News::Latest(work::latest())));
    }
    let mut w = Window {
        view: View::new(),
        fonts,
        shm,
        surface,
        viewport,
        shapes,
        cursor: None,
        pointer: None,
        keyboard: None,
        entered: 0,
        scale: 120,
        ready: false,
        stale: true,
        pressed: None,
        shift: false,
        close: false,
        tell,
    };
    let began = Instant::now();
    while !w.close {
        queue.dispatch_pending(&mut w).map_err(|e| e.to_string())?;
        while let Ok(one) = heard.try_recv() {
            w.view.hear(one);
            w.stale = true;
        }
        w.view.time = began.elapsed().as_secs_f32();
        if w.ready && (w.stale || w.view.moves()) {
            w.stale = false;
            w.draw(&qh)?;
        }
        conn.flush().map_err(|e| e.to_string())?;
        let Some(guard) = queue.prepare_read() else { continue };
        // Only while something turns it wakes up by itself
        let frame = Timespec { tv_sec: 0, tv_nsec: 50_000_000 };
        let from = guard.connection_fd();
        let mut fds = [PollFd::new(&from, PollFlags::IN | PollFlags::ERR), PollFd::from_borrowed_fd(woken.as_fd(), PollFlags::IN)];
        let _ = poll(&mut fds, w.view.moves().then_some(&frame));
        let (to_read, awake) = (!fds[0].revents().is_empty(), !fds[1].revents().is_empty());
        if awake {
            let _ = woken.read(&mut [0; 256]);
        }
        if to_read {
            guard.read().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

impl Window {
    /// Each picture has its own memory, that goes when the compositor has finished with it.
    fn draw(&mut self, qh: &QueueHandle<Self>) -> Result<(), String> {
        let scale = if self.viewport.is_some() { self.scale as f32 / 120.0 } else { 1.0 };
        let (width, height) = ((WIDTH * scale).round() as usize, (HEIGHT * scale).round() as usize);
        let mut pixels = vec![0u8; width * height * 4];
        self.view.draw(&mut Canvas { pixels: &mut pixels, width, height, scale, fonts: &self.fonts });
        let memory = rustix::fs::memfd_create("miau-instalador", rustix::fs::MemfdFlags::CLOEXEC).map_err(|e| e.to_string())?;
        let mut memory = std::fs::File::from(memory);
        memory.write_all(&pixels).map_err(|e| e.to_string())?;
        let pool = self.shm.create_pool(memory.as_fd(), pixels.len() as i32, qh, ());
        let buffer = pool.create_buffer(0, width as i32, height as i32, width as i32 * 4, wl_shm::Format::Xrgb8888, qh, ());
        pool.destroy();
        if let Some(v) = &self.viewport {
            v.set_destination(WIDTH as i32, HEIGHT as i32);
        }
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface.damage_buffer(0, 0, width as i32, height as i32);
        self.surface.commit();
        Ok(())
    }

    fn act(&mut self, what: Do) {
        self.stale = true;
        match self.view.act(what) {
            Some(Do::Start(job)) => {
                self.view.start(job);
                let tell = self.tell.clone();
                std::thread::spawn(move || work::run(job, &|news| tell.tell(news)));
            }
            Some(Do::OpenShell) => {
                let program = system::place().join("miau-shell");
                let _ = Command::new("setsid").arg("-f").arg(program).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().and_then(|mut c| c.wait());
                self.close = true;
            }
            Some(Do::Close) => self.leave(),
            _ => {}
        }
    }

    /// Halfway through, something could be left undone.
    fn leave(&mut self) {
        self.close = !self.view.is_working();
    }

    fn point(&mut self, at: Option<(f32, f32)>) {
        let before = self.view.over();
        self.view.pointer = at;
        let now = self.view.over();
        if before != now {
            self.stale = true;
            self.show_cursor(now.is_some());
        }
    }

    fn show_cursor(&self, hand: bool) {
        use wp_cursor_shape_device_v1::Shape;
        if let Some(c) = &self.cursor {
            c.set_shape(self.entered, if hand { Shape::Pointer } else { Shape::Default });
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Window {
    fn event(w: &mut Self, _: &wl_pointer::WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { serial, surface_x, surface_y, .. } => {
                w.entered = serial;
                w.point(Some((surface_x as f32, surface_y as f32)));
                w.show_cursor(w.view.over().is_some());
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => w.point(Some((surface_x as f32, surface_y as f32))),
            wl_pointer::Event::Leave { .. } => w.point(None),
            wl_pointer::Event::Button { button: LEFT, state: WEnum::Value(state), .. } => {
                if state == wl_pointer::ButtonState::Pressed {
                    w.pressed = w.view.over();
                } else if let Some(what) = w.pressed.take().filter(|p| Some(*p) == w.view.over()) {
                    w.act(what);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Window {
    fn event(w: &mut Self, _: &wl_keyboard::WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let wl_keyboard::Event::Key { key, state: WEnum::Value(state), .. } = event else { return };
        let down = state == wl_keyboard::KeyState::Pressed;
        match key {
            k if SHIFTS.contains(&k) => w.shift = down,
            TAB if down => {
                w.view.tab(w.shift);
                w.stale = true;
            }
            ESCAPE if down => w.leave(),
            k if down && ENTERS.contains(&k) => {
                if let Some(what) = w.view.enter() {
                    w.act(what);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Window {
    fn event(w: &mut Self, seat: &wl_seat::WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event else { return };
        // They come and go, and it is said again each time that something changes
        match (has.contains(wl_seat::Capability::Pointer), w.pointer.is_some()) {
            (true, false) => {
                let pointer = seat.get_pointer(qh, ());
                w.cursor = w.shapes.as_ref().map(|s| s.get_pointer(&pointer, qh, ()));
                w.pointer = Some(pointer);
            }
            (false, true) => {
                w.cursor.take().inspect(|c| c.destroy());
                w.pointer.take().inspect(|p| p.release());
                w.point(None);
            }
            _ => {}
        }
        match (has.contains(wl_seat::Capability::Keyboard), w.keyboard.is_some()) {
            (true, false) => w.keyboard = Some(seat.get_keyboard(qh, ())),
            (false, true) => {
                w.keyboard.take().inspect(|k| k.release());
                w.shift = false;
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for Window {
    fn event(w: &mut Self, _: &wp_fractional_scale_v1::WpFractionalScaleV1, event: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            (w.scale, w.stale) = (scale.clamp(60, 600), true);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Window {
    fn event(w: &mut Self, s: &xdg_surface::XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_surface::Event::Configure { serial } = event {
            s.ack_configure(serial);
            (w.ready, w.stale) = (true, true);
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Window {
    fn event(w: &mut Self, _: &xdg_toplevel::XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_toplevel::Event::Close = event {
            w.leave();
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Window {
    fn event(_: &mut Self, base: &xdg_wm_base::XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for Window {
    fn event(_: &mut Self, buffer: &wl_buffer::WlBuffer, event: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Window {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Window: wl_compositor::WlCompositor);
delegate_noop!(Window: wl_shm_pool::WlShmPool);
delegate_noop!(Window: ignore wl_shm::WlShm);
delegate_noop!(Window: ignore wl_surface::WlSurface);
delegate_noop!(Window: wp_viewporter::WpViewporter);
delegate_noop!(Window: wp_viewport::WpViewport);
delegate_noop!(Window: wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(Window: wp_cursor_shape_manager_v1::WpCursorShapeManagerV1);
delegate_noop!(Window: wp_cursor_shape_device_v1::WpCursorShapeDeviceV1);
delegate_noop!(Window: zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(Window: ignore zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1);
