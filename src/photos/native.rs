//! The decoders that the system already has, several times faster than the ones written in Rust: the ones
//! of JPEG, WebP and HEIF/AVIF. They are looked for when they are needed, so nothing is asked of who
//! builds or installs this; without them everything still opens, only later.

use super::pixels::Pixels;
use gtk4::{cairo, glib};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

extern "C" {
    fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Declares the functions of a library, and `get()` with all of them or with nothing.
macro_rules! library {
    ($module:ident, $file:literal, { $($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)* }) => {
        #[allow(non_snake_case)]
        mod $module {
            use super::*;
            pub struct Library { $(pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?),* }

            pub fn get() -> Option<&'static Library> {
                static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
                LIBRARY.get_or_init(|| unsafe {
                    // Now, and only for us
                    let from = dlopen(concat!($file, "\0").as_ptr().cast(), 2);
                    if from.is_null() {
                        return None;
                    }
                    Some(Library { $($name: {
                        let at = dlsym(from, concat!(stringify!($name), "\0").as_ptr().cast());
                        if at.is_null() {
                            return None;
                        }
                        std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(at)
                    }),* })
                }).as_ref()
            }
        }
    };
}

// -------------------------------------------------------------------- JPEG

#[repr(C)]
#[derive(Clone, Copy)]
struct Part {
    of: c_int,
    whole: c_int,
}

library!(turbo, "libturbojpeg.so.0", {
    tj3InitVersion: fn(c_int, c_int) -> *mut c_void;
    tj3Destroy: fn(*mut c_void);
    tj3DecompressHeader: fn(*mut c_void, *const u8, usize) -> c_int;
    tj3GetErrorCode: fn(*mut c_void) -> c_int;
    tj3Get: fn(*mut c_void, c_int) -> c_int;
    tj3Set: fn(*mut c_void, c_int, c_int) -> c_int;
    tj3SetScalingFactor: fn(*mut c_void, Part) -> c_int;
    tj3Decompress8: fn(*mut c_void, *const u8, usize, *mut u8, c_int, c_int) -> c_int;
    tj3Compress8: fn(*mut c_void, *const u8, c_int, c_int, c_int, c_int, *mut *mut u8, *mut usize) -> c_int;
    tj3Free: fn(*mut c_void);
});

const TURBO_VERSION: c_int = 3_000_000;
const RGBA: c_int = 7;
const RGBX: c_int = 2;

struct Turbo(&'static turbo::Library, *mut c_void);

impl Turbo {
    fn new(kind: c_int) -> Option<Self> {
        let l = turbo::get()?;
        let handle = unsafe { (l.tj3InitVersion)(kind, TURBO_VERSION) };
        (!handle.is_null()).then_some(Self(l, handle))
    }
}

impl Drop for Turbo {
    fn drop(&mut self) {
        unsafe { (self.0.tj3Destroy)(self.1) };
    }
}

/// A JPEG as it is in the file, without turning it. With `least`, at the smallest of a half, a quarter or
/// an eighth whose longest side is not under it. Says the size of the whole one, too.
pub fn jpeg(data: &[u8], least: Option<usize>) -> Option<(Pixels, (usize, usize))> {
    let t = Turbo::new(1)?;
    let (l, handle) = (t.0, t.1);
    unsafe {
        if (l.tj3DecompressHeader)(handle, data.as_ptr(), data.len()) != 0 {
            return None;
        }
        let (w, h) = ((l.tj3Get)(handle, 5), (l.tj3Get)(handle, 6));
        // Printed colors go the slow way
        let color = (l.tj3Get)(handle, 8);
        if w <= 0 || h <= 0 || (l.tj3Get)(handle, 7) != 8 || !(0..=2).contains(&color) {
            return None;
        }
        let part = least.and_then(|least| [8, 4, 2].into_iter().find(|k| (w.max(h) as usize).div_ceil(*k as usize) >= least)).unwrap_or(1);
        if part > 1 && (l.tj3SetScalingFactor)(handle, Part { of: 1, whole: part }) != 0 {
            return None;
        }
        let side = |v: c_int| (v as usize).div_ceil(part as usize);
        let (sw, sh) = (side(w), side(h));
        let size = sw.checked_mul(sh)?.checked_mul(4).filter(|s| *s < 2 << 30)?;
        // With zeros: what a damaged file does not fill must not be anything else
        let mut out = vec![0u8; size];
        let done = (l.tj3Decompress8)(handle, data.as_ptr(), data.len(), out.as_mut_ptr(), (sw * 4) as c_int, RGBA);
        // A photo cut in half is still worth seeing: that is only a warning
        if done != 0 && (l.tj3GetErrorCode)(handle) != 0 {
            return None;
        }
        Some((Pixels { w: sw, h: sh, data: out }, (w as usize, h as usize)))
    }
}

/// `sharp` keeps the color of each pixel, for drawings and screenshots.
pub fn to_jpeg(rgbx: &[u8], (w, h): (usize, usize), quality: u8, sharp: bool) -> Option<Vec<u8>> {
    if rgbx.len() < w * h * 4 || w == 0 || h == 0 || w.max(h) > 65_500 {
        return None;
    }
    let t = Turbo::new(0)?;
    let (l, handle) = (t.0, t.1);
    unsafe {
        for (what, value) in [(3, quality.clamp(1, 100) as c_int), (4, if sharp { 0 } else { 2 }), (12, 1)] {
            if (l.tj3Set)(handle, what, value) != 0 {
                return None;
            }
        }
        let (mut out, mut size) = (null_mut::<u8>(), 0usize);
        let done = (l.tj3Compress8)(handle, rgbx.as_ptr(), w as c_int, (w * 4) as c_int, h as c_int, RGBX, &mut out, &mut size);
        let data = (done == 0 && !out.is_null()).then(|| std::slice::from_raw_parts(out, size).to_vec());
        (l.tj3Free)(out.cast());
        data
    }
}

// -------------------------------------------------------------------- WebP

library!(webp, "libwebp.so.7", {
    WebPGetInfo: fn(*const u8, usize, *mut c_int, *mut c_int) -> c_int;
    WebPDecodeRGBAInto: fn(*const u8, usize, *mut u8, usize, c_int) -> *mut u8;
    WebPEncodeRGBA: fn(*const u8, c_int, c_int, c_int, f32, *mut *mut u8) -> usize;
    WebPFree: fn(*mut c_void);
});

library!(demux, "libwebpdemux.so.2", {
    WebPAnimDecoderOptionsInitInternal: fn(*mut AnimOptions, c_int) -> c_int;
    WebPAnimDecoderNewInternal: fn(*const WebPData, *const AnimOptions, c_int) -> *mut c_void;
    WebPAnimDecoderGetInfo: fn(*const c_void, *mut AnimInfo) -> c_int;
    WebPAnimDecoderGetNext: fn(*mut c_void, *mut *mut u8, *mut c_int) -> c_int;
    WebPAnimDecoderReset: fn(*mut c_void);
    WebPAnimDecoderDelete: fn(*mut c_void);
});

#[repr(C)]
struct WebPData {
    bytes: *const u8,
    size: usize,
}

#[repr(C)]
#[derive(Default)]
struct AnimOptions {
    colors: c_int,
    threads: c_int,
    spare: [u32; 7],
}

#[repr(C)]
#[derive(Default)]
struct AnimInfo {
    w: u32,
    h: u32,
    loops: u32,
    ground: u32,
    frames: u32,
    spare: [u32; 4],
}

const DEMUX_VERSION: c_int = 0x0107;

/// One without animation.
pub fn webp(data: &[u8]) -> Option<Pixels> {
    let l = webp::get()?;
    let (mut w, mut h) = (0, 0);
    unsafe {
        if (l.WebPGetInfo)(data.as_ptr(), data.len(), &mut w, &mut h) == 0 || w <= 0 || h <= 0 {
            return None;
        }
        let size = w as usize * h as usize * 4;
        let mut out = vec![0u8; size];
        let done = (l.WebPDecodeRGBAInto)(data.as_ptr(), data.len(), out.as_mut_ptr(), size, w * 4);
        (!done.is_null()).then_some(Pixels { w: w as usize, h: h as usize, data: out })
    }
}

pub fn to_webp(p: &Pixels, quality: u8) -> Option<Vec<u8>> {
    let l = webp::get()?;
    if p.w.max(p.h) > 16_383 || p.data.len() < p.w * p.h * 4 {
        return None;
    }
    let mut out = null_mut::<u8>();
    unsafe {
        let size = (l.WebPEncodeRGBA)(p.data.as_ptr(), p.w as c_int, p.h as c_int, (p.w * 4) as c_int, quality as f32, &mut out);
        let data = (size > 0 && !out.is_null()).then(|| std::slice::from_raw_parts(out, size).to_vec());
        (l.WebPFree)(out.cast());
        data
    }
}

/// The frames of an animated WebP, each one finished.
pub struct WebPFrames {
    library: &'static demux::Library,
    decoder: *mut c_void,
    pub w: usize,
    pub h: usize,
    /// When the last one that was given ends.
    until: c_int,
    /// What it reads from.
    _data: Box<[u8]>,
}

// Safety: it is used by whoever has it, one at a time
unsafe impl Send for WebPFrames {}

impl WebPFrames {
    pub fn new(data: Vec<u8>) -> Option<Self> {
        let library = demux::get()?;
        let data = data.into_boxed_slice();
        unsafe {
            let mut options = AnimOptions::default();
            if (library.WebPAnimDecoderOptionsInitInternal)(&mut options, DEMUX_VERSION) == 0 {
                return None;
            }
            // RGBA without multiplying
            (options.colors, options.threads) = (1, 1);
            let from = WebPData { bytes: data.as_ptr(), size: data.len() };
            let decoder = (library.WebPAnimDecoderNewInternal)(&from, &options, DEMUX_VERSION);
            if decoder.is_null() {
                return None;
            }
            let mut me = Self { library, decoder, w: 0, h: 0, until: 0, _data: data };
            let mut info = AnimInfo::default();
            if (library.WebPAnimDecoderGetInfo)(decoder, &mut info) == 0 || info.frames < 2 {
                return None;
            }
            (me.w, me.h) = (info.w as usize, info.h as usize);
            Some(me)
        }
    }

    pub fn start_over(&mut self) {
        unsafe { (self.library.WebPAnimDecoderReset)(self.decoder) };
        self.until = 0;
    }

    /// The pixels and how many thousandths of a second they last.
    pub fn next_frame(&mut self) -> Option<(&[u8], u32)> {
        let (mut pixels, mut until) = (null_mut::<u8>(), 0);
        unsafe {
            if (self.library.WebPAnimDecoderGetNext)(self.decoder, &mut pixels, &mut until) == 0 || pixels.is_null() {
                return None;
            }
            let lasts = (until - self.until).max(0) as u32;
            self.until = until;
            Some((std::slice::from_raw_parts(pixels, self.w * self.h * 4), lasts))
        }
    }
}

impl Drop for WebPFrames {
    fn drop(&mut self) {
        unsafe { (self.library.WebPAnimDecoderDelete)(self.decoder) };
    }
}

// ----------------------------------------------------------- HEIF and AVIF

#[repr(C)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

library!(heif_library, "libheif.so.1", {
    heif_context_alloc: fn() -> *mut c_void;
    heif_context_free: fn(*mut c_void);
    heif_context_read_from_memory_without_copy: fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError;
    heif_context_get_primary_image_handle: fn(*mut c_void, *mut *mut c_void) -> HeifError;
    heif_image_handle_release: fn(*const c_void);
    heif_image_handle_has_alpha_channel: fn(*const c_void) -> c_int;
    heif_image_handle_get_width: fn(*const c_void) -> c_int;
    heif_image_handle_get_height: fn(*const c_void) -> c_int;
    heif_image_handle_get_raw_color_profile_size: fn(*const c_void) -> usize;
    heif_image_handle_get_raw_color_profile: fn(*const c_void, *mut c_void) -> HeifError;
    heif_decode_image: fn(*const c_void, *mut *mut c_void, c_int, c_int, *const c_void) -> HeifError;
    heif_image_get_plane_readonly: fn(*const c_void, c_int, *mut c_int) -> *const u8;
    heif_image_get_width: fn(*const c_void, c_int) -> c_int;
    heif_image_get_height: fn(*const c_void, c_int) -> c_int;
    heif_image_release: fn(*const c_void);
});

/// HEIC and AVIF, already straight, with their color profile if they have one.
pub fn heif(data: &[u8]) -> Option<(Pixels, Option<Vec<u8>>)> {
    with_heif(data, |l, handle| unsafe {
        let mut image = null_mut();
        // Red, green, blue and transparency, one after another
        if (l.heif_decode_image)(handle, &mut image, 1, 11, null()).code != 0 || image.is_null() {
            return None;
        }
        let (w, h) = ((l.heif_image_get_width)(image, 10), (l.heif_image_get_height)(image, 10));
        let mut step = 0;
        let from = (l.heif_image_get_plane_readonly)(image, 10, &mut step);
        let pixels = (!from.is_null() && w > 0 && h > 0 && step >= w * 4).then(|| {
            let (w, h, step) = (w as usize, h as usize, step as usize);
            let mut out = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                out.extend_from_slice(std::slice::from_raw_parts(from.add(y * step), w * 4));
            }
            if (l.heif_image_handle_has_alpha_channel)(handle) == 0 {
                out.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            }
            Pixels { w, h, data: out }
        });
        (l.heif_image_release)(image);
        let mut profile = vec![0u8; (l.heif_image_handle_get_raw_color_profile_size)(handle).min(16 << 20)];
        let has = !profile.is_empty() && (l.heif_image_handle_get_raw_color_profile)(handle, profile.as_mut_ptr().cast()).code == 0;
        Some((pixels?, has.then_some(profile)))
    })
}

pub fn size_of_heif(data: &[u8]) -> Option<(u32, u32)> {
    with_heif(data, |l, handle| unsafe {
        let (w, h) = ((l.heif_image_handle_get_width)(handle), (l.heif_image_handle_get_height)(handle));
        (w > 0 && h > 0).then_some((w as u32, h as u32))
    })
}

fn with_heif<T>(data: &[u8], run: impl FnOnce(&heif_library::Library, *mut c_void) -> Option<T>) -> Option<T> {
    let l = heif_library::get()?;
    unsafe {
        let context = (l.heif_context_alloc)();
        if context.is_null() {
            return None;
        }
        let mut handle = null_mut();
        let read = (l.heif_context_read_from_memory_without_copy)(context, data.as_ptr().cast(), data.len(), null()).code == 0
            && (l.heif_context_get_primary_image_handle)(context, &mut handle).code == 0
            && !handle.is_null();
        let out = if read { run(l, handle) } else { None };
        if !handle.is_null() {
            (l.heif_image_handle_release)(handle);
        }
        (l.heif_context_free)(context);
        out
    }
}

/// Whether this file is of the family of HEIF, and moves.
pub fn is_heif(data: &[u8]) -> Option<bool> {
    let brand = data.get(4..12)?.strip_prefix(b"ftyp")?;
    match brand {
        b"avif" | b"heic" | b"heix" | b"mif1" | b"heim" | b"heis" | b"mif2" => Some(false),
        b"avis" | b"hevc" | b"msf1" | b"hevx" => Some(true),
        _ => None,
    }
}

// --------------------------------------------------------------------- SVG

#[repr(C)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// A number and its unit.
type Length = [f64; 2];

library!(rsvg, "librsvg-2.so.2", {
    rsvg_handle_new_from_data: fn(*const u8, usize, *mut *mut c_void) -> *mut c_void;
    rsvg_handle_get_intrinsic_size_in_pixels: fn(*mut c_void, *mut f64, *mut f64) -> c_int;
    rsvg_handle_get_intrinsic_dimensions: fn(*mut c_void, *mut c_int, *mut Length, *mut c_int, *mut Length, *mut c_int, *mut Area);
    rsvg_handle_render_document: fn(*mut c_void, *mut cairo::ffi::cairo_t, *const Area, *mut *mut c_void) -> c_int;
});

/// A drawing with its longest side as asked, and what it says it measures.
pub fn svg(data: &[u8], side: usize) -> Option<(Pixels, (usize, usize))> {
    let l = rsvg::get()?;
    // Safety: the handle is an object like any other, and goes away with `handle`. Nobody reads the errors
    unsafe {
        let raw = (l.rsvg_handle_new_from_data)(data.as_ptr(), data.len(), null_mut());
        if raw.is_null() {
            return None;
        }
        let _handle: glib::Object = glib::translate::from_glib_full(raw as *mut glib::gobject_ffi::GObject);
        let (mut w, mut h) = (0.0, 0.0);
        if (l.rsvg_handle_get_intrinsic_size_in_pixels)(raw, &mut w, &mut h) == 0 {
            // It only says its proportion
            let (mut has_w, mut has_h, mut has_area) = (0, 0, 0);
            let (mut lw, mut lh, mut area) = ([0.0; 2], [0.0; 2], Area { x: 0.0, y: 0.0, w: 0.0, h: 0.0 });
            (l.rsvg_handle_get_intrinsic_dimensions)(raw, &mut has_w, &mut lw, &mut has_h, &mut lh, &mut has_area, &mut area);
            (w, h) = if has_area != 0 { (area.w, area.h) } else { (0.0, 0.0) };
        }
        if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
            return None;
        }
        let k = side as f64 / w.max(h);
        let size = |v: f64| (v * k).round().max(1.0);
        let area = Area { x: 0.0, y: 0.0, w: size(w), h: size(h) };
        let mut done = 0;
        let out = super::shape::painted(area.w as usize, area.h as usize, |cr| {
            done = (l.rsvg_handle_render_document)(raw, cr.to_raw_none(), &area, null_mut());
        })?;
        (done != 0).then_some((out, (w.round().max(1.0) as usize, h.round().max(1.0) as usize)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_system_knows_comes_back_the_same() {
        let mut p = Pixels::new(48, 32);
        p.data.as_chunks_mut::<4>().0.iter_mut().for_each(|px| *px = [200, 40, 90, 255]);
        let near = |a: &Pixels| a.data.iter().zip(&p.data).all(|(a, b)| a.abs_diff(*b) < 10);
        // Each library is there or it is not
        if turbo::get().is_some() {
            let (back, size) = jpeg(&to_jpeg(&p.data, (48, 32), 92, true).unwrap(), None).unwrap();
            assert!(size == (48, 32) && near(&back));
            assert!(to_jpeg(&p.data[..8], (48, 32), 92, true).is_none());
        }
        if webp::get().is_some() {
            assert!(near(&webp(&to_webp(&p, 92).unwrap()).unwrap()));
            assert!(webp(b"RIFFxxxxWEBP").is_none());
        }
        if rsvg::get().is_some() {
            let drawing = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="20" height="10" fill="#c8285a"/></svg>"##;
            let (back, size) = svg(drawing, 40).unwrap();
            assert_eq!((back.w, back.h, size, back.at(20, 10)), (40, 20, (20, 10), [200, 40, 90, 255]));
            assert!(svg(b"<html", 40).is_none());
        }
        assert!(heif(b"nothing").is_none() && is_heif(b"\0\0\0\x18ftypavif") == Some(false) && is_heif(b"GIF89a").is_none());
    }
}
