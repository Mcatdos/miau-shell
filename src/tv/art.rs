//! The pictures of the games, read in other threads and kept while they are being used.

use crate::photos::decode;
use crate::photos::pixels::Pixels;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

const WORKERS: usize = 2;
/// Bytes of them.
const KEEP: usize = 96 << 20;

type Key = (PathBuf, usize);

/// Instead of a size: small and blurred, to put it behind.
pub const BLURRED: usize = 0;

struct Ready {
    /// None if it could not be read.
    texture: Option<gdk::Texture>,
    since: Instant,
    used: u64,
}

#[derive(Default)]
struct Inner {
    ready: RefCell<HashMap<Key, Ready>>,
    waiting: RefCell<Vec<Key>>,
    working: Cell<usize>,
    turn: Cell<u64>,
    on_ready: RefCell<Vec<Rc<dyn Fn()>>>,
}

/// The average of its neighbors, three times: it cannot be told from a good blur.
fn blurred(p: &Pixels, radius: usize) -> Pixels {
    let mut now = p.clone();
    for _ in 0..3 {
        for across in [true, false] {
            let from = now.clone();
            let (along, lines) = if across { (p.w, p.h) } else { (p.h, p.w) };
            let index = |line: usize, k: usize| if across { (line * p.w + k) * 4 } else { (k * p.w + line) * 4 };
            for line in 0..lines {
                for k in 0..along {
                    let near = k.saturating_sub(radius)..(k + radius + 1).min(along);
                    let count = near.len() as u32;
                    let mut sum = [0u32; 4];
                    for n in near {
                        let i = index(line, n);
                        (0..4).for_each(|c| sum[c] += from.data[i + c] as u32);
                    }
                    let i = index(line, k);
                    (0..4).for_each(|c| now.data[i + c] = (sum[c] / count) as u8);
                }
            }
        }
    }
    now
}

#[derive(Clone, Default)]
pub struct Store(Rc<Inner>);

impl Store {
    /// The picture, no longer than `side`, and how much of it is seen: it comes in little by little. If it is
    /// not there yet it is read.
    pub fn get(&self, file: &Path, side: usize) -> Option<(gdk::Texture, f32)> {
        let i = &self.0;
        i.turn.set(i.turn.get() + 1);
        let key = (file.to_path_buf(), side);
        if let Some(found) = i.ready.borrow_mut().get_mut(&key) {
            found.used = i.turn.get();
            let seen = (found.since.elapsed().as_secs_f32() / 0.22).min(1.0);
            return found.texture.clone().map(|t| (t, seen));
        }
        {
            let mut waiting = i.waiting.borrow_mut();
            // The last one that was asked for goes first, and the oldest are forgotten
            waiting.retain(|k| *k != key);
            waiting.push(key);
            let extra = waiting.len().saturating_sub(90);
            waiting.drain(..extra);
        }
        self.work();
        None
    }

    pub fn connect_ready(&self, run: impl Fn() + 'static) {
        self.0.on_ready.borrow_mut().push(Rc::new(run));
    }

    /// Gives the memory back, for the game that is going to need it.
    pub fn forget_all(&self) {
        self.0.waiting.borrow_mut().clear();
        self.0.ready.borrow_mut().clear();
    }

    fn work(&self) {
        while self.0.working.get() < WORKERS {
            let Some(key) = self.0.waiting.borrow_mut().pop() else { return };
            self.0.working.set(self.0.working.get() + 1);
            let me = self.clone();
            glib::spawn_future_local(async move {
                let (file, side) = key.clone();
                // A damaged file may break its decoder
                let read = move || {
                    let made = || match side {
                        BLURRED => decode::small(&file, 160).map(|p| blurred(&p, 7)),
                        side => decode::small(&file, side),
                    };
                    std::panic::catch_unwind(made).ok().flatten()
                };
                let made = gio::spawn_blocking(read).await.ok().flatten();
                let texture = made.map(|p| p.into_texture().upcast());
                me.0.working.set(me.0.working.get() - 1);
                me.0.ready.borrow_mut().insert(key.clone(), Ready { texture, since: Instant::now(), used: me.0.turn.get() });
                // It may have been asked for again meanwhile
                me.0.waiting.borrow_mut().retain(|k| *k != key);
                me.make_room();
                for run in me.0.on_ready.borrow().clone() {
                    run();
                }
                me.work();
            });
        }
    }

    fn make_room(&self) {
        let weight = |r: &Ready| r.texture.as_ref().map_or(0, |t| t.width() as usize * t.height() as usize * 4);
        let mut ready = self.0.ready.borrow_mut();
        let mut total: usize = ready.values().map(weight).sum();
        while total > KEEP && ready.len() > 1 {
            let Some(oldest) = ready.iter().min_by_key(|(_, r)| r.used).map(|(k, _)| k.clone()) else { return };
            total -= ready.remove(&oldest).map_or(0, |r| weight(&r));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_keeps_the_light() {
        let mut p = Pixels::new(21, 9);
        p.data.chunks_exact_mut(4).enumerate().for_each(|(i, c)| c.copy_from_slice(&if i % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] }));
        let b = blurred(&p, 3);
        assert_eq!((b.w, b.h, b.at(10, 4)[3]), (21, 9, 255));
        assert!((100..155).contains(&b.at(10, 4)[0]));
    }
}
