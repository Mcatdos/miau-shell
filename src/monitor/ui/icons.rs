//! Icons at the size they are shown, read once.

use gtk4::prelude::*;
use gtk4::{cairo, gdk, gio, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const SIZE: i32 = 20;
const GENERIC: &str = "application-x-executable";

thread_local! {
    static READY: RefCell<HashMap<(Rc<str>, i32), Option<gdk::Texture>>> = RefCell::default();
}

/// Icon of an application, or the one of any program if it has none.
pub fn show(image: &gtk4::Image, icon: &Rc<str>) {
    show_sized(image, icon, SIZE);
}

pub fn show_sized(image: &gtk4::Image, icon: &Rc<str>, size: i32) {
    image.set_pixel_size(size);
    let key = (icon.clone(), size);
    let ready = READY.with_borrow(|r| r.get(&key).cloned());
    let texture = ready.unwrap_or_else(|| {
        let side = size * image.scale_factor().max(1);
        let texture = find(icon, size).or_else(|| find(GENERIC, size)).and_then(|path| read(&path, side));
        READY.with_borrow_mut(|r| r.insert(key, texture.clone()));
        texture
    });
    match texture {
        Some(texture) => image.set_paintable(Some(&texture)),
        None => image.set_icon_name(Some(GENERIC)),
    }
}

fn find(icon: &str, size: i32) -> Option<PathBuf> {
    if icon.starts_with('/') {
        return Some(PathBuf::from(icon)).filter(|p| p.is_file());
    }
    let theme = gtk4::IconTheme::for_display(&gdk::Display::default()?);
    // org.kde.dolphin may be just "dolphin" in some themes
    let name = [icon, icon.rsplit('.').next()?].into_iter().find(|n| !n.is_empty() && theme.has_icon(n))?;
    let flags = gtk4::IconLookupFlags::empty();
    theme.lookup_icon(name, &[], size, 1, gtk4::TextDirection::None, flags).file()?.path()
}

/// Draws the file once at its size. GTK reads PNG and SVG by itself; gdk-pixbuf would start a process
/// for each picture.
fn read(path: &Path, side: i32) -> Option<gdk::Texture> {
    let icon = gtk4::IconPaintable::for_file(&gio::File::for_path(path), side, 1);
    let snapshot = gtk4::Snapshot::new();
    icon.snapshot(&snapshot, side as f64, side as f64);
    let node = snapshot.to_node()?;
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, side, side).ok()?;
    node.draw(&cairo::Context::new(&surface).ok()?);
    surface.flush();
    let stride = surface.stride() as usize;
    let pixels = glib::Bytes::from_owned(surface.data().ok()?.to_vec());
    // Cairo stores each pixel as a native 32-bit number
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    Some(gdk::MemoryTexture::new(side, side, format, &pixels, stride).upcast())
}
