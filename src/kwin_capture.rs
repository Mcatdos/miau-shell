use crate::wallpaper::{BackdropPyramid, RgbBuf};
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::fd::{FromRawFd, OwnedFd};

extern "C" {
    fn pipe(fds: *mut i32) -> i32;
}

/// Captures an exact screen area directly from KWin 6 via `org.kde.KWin.ScreenShot2.CaptureArea`
/// over a UNIX pipe in ~4-10 ms — ZERO child processes (no `spectacle`!), ZERO 466 MiB RAM spike!
/// Returns a 3-byte `RgbBuf` containing the real open windows at `(x, y, w, h)`.
pub fn capture_area_rgb(x: i32, y: i32, w: u32, h: u32) -> Option<RgbBuf> {
    if w < 4 || h < 4 {
        return None;
    }
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;

    let mut fds = [-1i32; 2];
    if unsafe { pipe(fds.as_mut_ptr()) } != 0 {
        return None;
    }
    let read_file = unsafe { File::from_raw_fd(fds[0]) };
    let write_owned = unsafe { OwnedFd::from_raw_fd(fds[1]) };

    // Dup write end into UnixFDList, then drop our local write_owned immediately so EOF arrives cleanly
    let fd_list = gio::UnixFDList::new();
    let fd_idx = fd_list.append(&write_owned).ok()?;
    drop(write_owned);

    // Drain the pipe concurrently on a short-lived thread so >64 KiB raw images NEVER fill the pipe buffer!
    let est_bytes = (w as usize) * (h as usize) * 4;
    let reader_handle = std::thread::spawn(move || {
        let mut r = read_file;
        let mut buf = Vec::with_capacity(est_bytes);
        let _ = r.read_to_end(&mut buf);
        buf
    });

    let mut opts: HashMap<&str, glib::Variant> = HashMap::new();
    opts.insert("include-cursor", false.to_variant());
    opts.insert("native-resolution", false.to_variant());

    let params = (x, y, w, h, opts, glib::variant::Handle(fd_idx)).to_variant();

    let call_res = conn.call_with_unix_fd_list_sync(
        Some("org.kde.KWin"),
        "/org/kde/KWin/ScreenShot2",
        "org.kde.KWin.ScreenShot2",
        "CaptureArea",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        800,
        Some(&fd_list),
        gio::Cancellable::NONE,
    );

    // Drop fd_list so KWin holds the only write end; reader_handle finishes as soon as KWin closes its end.
    drop(fd_list);

    let (reply, _) = match call_res {
        Ok(r) => r,
        Err(_) => {
            let _ = reader_handle.join();
            return None;
        }
    };

    let raw = reader_handle.join().ok()?;

    // Parse reply dict: (a{sv}) containing width, height, stride, format
    let dict_val = reply.child_value(0);
    let dict = glib::VariantDict::new(Some(&dict_val));
    let cap_w = dict.lookup::<u32>("width").ok().flatten().unwrap_or(w);
    let cap_h = dict.lookup::<u32>("height").ok().flatten().unwrap_or(h);
    let stride = dict
        .lookup::<u32>("stride")
        .ok()
        .flatten()
        .unwrap_or(cap_w * 4) as usize;
    let format = dict.lookup::<u32>("format").ok().flatten().unwrap_or(16);

    let expected = stride * (cap_h as usize);
    if cap_w < 2 || cap_h < 2 || stride < (cap_w as usize) * 4 || raw.len() < expected {
        return None;
    }

    // Qt6 QImage::Format:
    // 16 = RGBX8888, 17 = RGBA8888, 18 = RGBA8888_Premultiplied -> [R, G, B, X/A]
    // 4 = RGB32, 5 = ARGB32, 6 = ARGB32_Premultiplied (little-endian) -> [B, G, R, A]
    let is_bgra = matches!(format, 4 | 5 | 6);
    let mut rgb = RgbBuf::new(cap_w, cap_h);
    let w_px = cap_w as usize;
    let src_row_bytes = w_px * 4;
    let dst_row_bytes = w_px * 3;
    if is_bgra {
        for row in 0..(cap_h as usize) {
            let src = &raw[row * stride..row * stride + src_row_bytes];
            let dst = &mut rgb.data[row * dst_row_bytes..(row + 1) * dst_row_bytes];
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(3)) {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
            }
        }
    } else {
        for row in 0..(cap_h as usize) {
            let src = &raw[row * stride..row * stride + src_row_bytes];
            let dst = &mut rgb.data[row * dst_row_bytes..(row + 1) * dst_row_bytes];
            for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(3)) {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
            }
        }
    }
    Some(rgb)
}

/// Captures a screen region and builds a ready-to-refract `BackdropPyramid` in ~5-12 ms.
pub fn capture_area_pyramid(x: i32, y: i32, w: u32, h: u32) -> Option<BackdropPyramid> {
    let sharp = capture_area_rgb(x, y, w, h)?;
    Some(BackdropPyramid::from_sharp(sharp, "KWin Live".into()))
}
