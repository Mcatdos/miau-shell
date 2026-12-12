use crate::apps::{pick_default_pinned, scan_applications, DesktopApp};
use crate::liquid_glass::{DispMapCache, ShellConfig};
use crate::wallpaper::{BackdropPyramid, ImageBuf};
use gtk4::gdk;
use gtk4::glib;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

pub type SharedState = Rc<RefCell<AppState>>;

pub struct AppState {
    pub config: ShellConfig,
    pub backdrop: BackdropPyramid,
    pub screen_w: u32,
    pub screen_h: u32,
    pub apps: Vec<DesktopApp>,
    pub disp_cache: DispMapCache,
    pub on_change: Vec<Rc<dyn Fn()>>,
    pub on_pins_change: Vec<Rc<dyn Fn()>>,
}

impl AppState {
    pub fn new(screen_w: u32, screen_h: u32) -> SharedState {
        let mut config = ShellConfig::load();
        let apps = scan_applications();
        if config.pinned_apps.is_empty() {
            config.pinned_apps = pick_default_pinned(&apps);
            config.save();
        }
        let backdrop = BackdropPyramid::load_for_screen(
            screen_w,
            screen_h,
            config.custom_wallpaper.as_deref(),
        );
        Rc::new(RefCell::new(Self {
            config,
            backdrop,
            screen_w,
            screen_h,
            apps,
            disp_cache: DispMapCache::default(),
            on_change: Vec::new(),
            on_pins_change: Vec::new(),
        }))
    }

    pub fn reload_wallpaper(&mut self) {
        self.backdrop = BackdropPyramid::load_for_screen(
            self.screen_w,
            self.screen_h,
            self.config.custom_wallpaper.as_deref(),
        );
    }

    pub fn app_by_id(&self, id: &str) -> Option<&DesktopApp> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn toggle_pin(&mut self, id: &str) -> bool {
        if let Some(pos) = self.config.pinned_apps.iter().position(|p| p == id) {
            self.config.pinned_apps.remove(pos);
            self.config.save();
            false
        } else {
            self.config.pinned_apps.push(id.to_string());
            self.config.save();
            true
        }
    }
}

pub fn notify_visual_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_change.clone();
    for cb in callbacks {
        cb();
    }
}

pub fn notify_pins_change(state: &SharedState) {
    let callbacks: Vec<Rc<dyn Fn()>> = state.borrow().on_pins_change.clone();
    for cb in callbacks {
        cb();
    }
    notify_visual_change(state);
}

/// Converts an RGBA8 `ImageBuf` into a `gdk::MemoryTexture` for crisp GTK4 rendering.
pub fn image_buf_to_texture(buf: &ImageBuf) -> gdk::MemoryTexture {
    let bytes = glib::Bytes::from(&buf.data);
    gdk::MemoryTexture::new(
        buf.w as i32,
        buf.h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        (buf.w * 4) as usize,
    )
}

/// Builds a `gtk4::Image` from either an absolute icon path or a freedesktop icon theme name.
pub fn make_app_icon(icon_name: &str, pixel_size: i32) -> gtk4::Image {
    let img = if !icon_name.is_empty() && Path::new(icon_name).is_file() {
        gtk4::Image::from_file(icon_name)
    } else if !icon_name.is_empty() {
        gtk4::Image::from_icon_name(icon_name)
    } else {
        gtk4::Image::from_icon_name("application-x-executable")
    };
    img.set_pixel_size(pixel_size);
    img
}
