use crate::wallpaper::RgbBuf;
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use std::collections::HashMap;
use std::io::Read;

/// Captures a live window thumbnail directly from KWin 6 via
/// `org.kde.KWin.ScreenShot2.CaptureWindow(handle, options, pipe)` over a UNIX pipe
/// (~4–8 ms, ZERO child processes!) and downscales it immediately off-thread to fit
/// `(max_w, max_h)` so the full-resolution raw frame is freed before returning (~75 KiB).
pub fn capture_window_thumbnail(uuid: &str, max_w: u32, max_h: u32) -> Option<RgbBuf> {
    if uuid.is_empty() || max_w < 8 || max_h < 8 {
        return None;
    }
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;

    // Both ends are close-on-exec: a child spawned meanwhile by another thread must not inherit the
    // write end, or the reader below would never see EOF
    let (read_end, write_end) = std::io::pipe().ok()?;

    let fd_list = gio::UnixFDList::new();
    let fd_idx = fd_list.append(&write_end).ok()?;
    drop(write_end);

    // Drain pipe concurrently so >64 KiB raw frames never block KWin's write end.
    let reader_handle = std::thread::spawn(move || {
        let mut r = read_end;
        let mut buf = Vec::with_capacity(256 * 1024);
        let _ = r.read_to_end(&mut buf);
        buf
    });

    let mut opts: HashMap<&str, glib::Variant> = HashMap::new();
    opts.insert("include-cursor", false.to_variant());
    opts.insert("include-decoration", true.to_variant());
    // Its shadow would come out as a black frame: the thumbnail has no transparency
    opts.insert("include-shadow", false.to_variant());
    opts.insert("native-resolution", false.to_variant());

    let params = (uuid, opts, glib::variant::Handle(fd_idx)).to_variant();

    let call_res = conn.call_with_unix_fd_list_sync(
        Some("org.kde.KWin"),
        "/org/kde/KWin/ScreenShot2",
        "org.kde.KWin.ScreenShot2",
        "CaptureWindow",
        Some(&params),
        None,
        gio::DBusCallFlags::NONE,
        900,
        Some(&fd_list),
        gio::Cancellable::NONE,
    );

    drop(fd_list);

    let (reply, _) = match call_res {
        Ok(r) => r,
        Err(_) => {
            let _ = reader_handle.join();
            return None;
        }
    };

    let raw = reader_handle.join().ok()?;

    let dict_val = reply.child_value(0);
    let dict = glib::VariantDict::new(Some(&dict_val));
    let cap_w = dict.lookup::<u32>("width").ok().flatten().unwrap_or(0);
    let cap_h = dict.lookup::<u32>("height").ok().flatten().unwrap_or(0);
    let stride = dict
        .lookup::<u32>("stride")
        .ok()
        .flatten()
        .unwrap_or(cap_w * 4) as usize;
    let format = dict.lookup::<u32>("format").ok().flatten().unwrap_or(18);

    let expected = stride.saturating_mul(cap_h as usize);
    if cap_w < 4 || cap_h < 4 || stride < (cap_w as usize) * 4 || raw.len() < expected {
        return None;
    }

    // Preserve aspect ratio while fitting inside (max_w, max_h)
    let sx = max_w as f32 / cap_w as f32;
    let sy = max_h as f32 / cap_h as f32;
    let scale = sx.min(sy).min(1.0);
    let dst_w = ((cap_w as f32 * scale).round() as u32).clamp(8, max_w);
    let dst_h = ((cap_h as f32 * scale).round() as u32).clamp(8, max_h);

    // Qt6 QImage::Format:
    // 4 = RGB32, 5 = ARGB32, 6 = ARGB32_Premultiplied -> [B, G, R, A]
    // 16 = RGBX8888, 17 = RGBA8888, 18 = RGBA8888_Premultiplied -> [R, G, B, A]
    let is_bgra = matches!(format, 4..=6);
    let mut out = RgbBuf::new(dst_w, dst_h);

    // Fast 2x2 area-averaged downscale directly from raw RGBA/BGRA -> tiny RGB thumbnail!
    let step_x = cap_w as f32 / dst_w as f32;
    let step_y = cap_h as f32 / dst_h as f32;
    let max_sx = (cap_w - 1) as usize;
    let max_sy = (cap_h - 1) as usize;

    for dy in 0..dst_h {
        let fy0 = (dy as f32 + 0.25) * step_y;
        let fy1 = (dy as f32 + 0.75) * step_y;
        let y0 = (fy0 as usize).min(max_sy);
        let y1 = (fy1 as usize).min(max_sy);
        let r0 = y0 * stride;
        let r1 = y1 * stride;
        let dst_row = (dy * dst_w * 3) as usize;

        for dx in 0..dst_w {
            let fx0 = (dx as f32 + 0.25) * step_x;
            let fx1 = (dx as f32 + 0.75) * step_x;
            let x0 = (fx0 as usize).min(max_sx) * 4;
            let x1 = (fx1 as usize).min(max_sx) * 4;

            let p00 = r0 + x0;
            let p10 = r0 + x1;
            let p01 = r1 + x0;
            let p11 = r1 + x1;

            let (c0, c1, c2) = if is_bgra {
                (2, 1, 0)
            } else {
                (0, 1, 2)
            };

            let r = (raw[p00 + c0] as u32
                + raw[p10 + c0] as u32
                + raw[p01 + c0] as u32
                + raw[p11 + c0] as u32)
                >> 2;
            let g = (raw[p00 + c1] as u32
                + raw[p10 + c1] as u32
                + raw[p01 + c1] as u32
                + raw[p11 + c1] as u32)
                >> 2;
            let b = (raw[p00 + c2] as u32
                + raw[p10 + c2] as u32
                + raw[p01 + c2] as u32
                + raw[p11 + c2] as u32)
                >> 2;

            let di = dst_row + (dx as usize) * 3;
            out.data[di] = r as u8;
            out.data[di + 1] = g as u8;
            out.data[di + 2] = b as u8;
        }
    }

    Some(out)
}
