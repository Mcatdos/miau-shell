//! Removes an object: fills the painted part with pieces of what is around it. It looks for the piece that
//! fits best at each point (PatchMatch), first in a small copy and then with more and more detail.

use super::pixels::{rows, Pixels};

/// Half of the side of a piece.
const HALF: isize = 3;
/// Pictures are not looked at in more detail than this; what is left is taken from the original.
const MOST: usize = 640;

struct Level {
    w: usize,
    h: usize,
    color: Vec<[f32; 3]>,
    /// How much of each pixel has to be filled.
    hole: Vec<bool>,
}

/// `mask` has the size of the picture. Returns the part that changed and where it goes.
pub fn remove(p: &Pixels, mask: &[bool]) -> Option<(usize, usize, Pixels)> {
    let (mut x0, mut y0, mut x1, mut y1) = (p.w, p.h, 0, 0);
    for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
        let (x, y) = (i % p.w, i / p.w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
    }
    if x0 >= x1 {
        return None;
    }
    // What there is to copy from: as much again on every side
    let around = |a: usize, b: usize, most: usize| {
        let more = ((b - a) * 5 / 4).max(48);
        (a.saturating_sub(more), (b + more).min(most))
    };
    let ((ax, bx), (ay, by)) = (around(x0, x1, p.w), around(y0, y1, p.h));
    let (w, h) = (bx - ax, by - ay);
    let part = p.part(ax, ay, w, h);
    let hole: Vec<bool> = (0..w * h).map(|i| mask[(ay + i / w) * p.w + ax + i % w]).collect();
    if hole.iter().all(|x| *x) {
        return None;
    }
    let small = part.shrunk(MOST);
    let shrink = small.w as f64 / w as f64;
    let mut levels = vec![level(&small, &hole, w, h)];
    while levels.last().is_some_and(|l| l.w.min(l.h) > 40 && levels.len() < 7) {
        let next = half(levels.last()?);
        // Without anything left to copy from, the level is useless
        if usable(&next).is_empty() {
            break;
        }
        levels.push(next);
    }
    let mut found: Option<(Vec<(u32, u32)>, usize, usize)> = None;
    for (depth, level) in levels.iter_mut().enumerate().rev() {
        let start = found.take();
        found = Some((fill(level, start, 2 + depth), level.w, level.h));
    }
    let (map, lw, lh) = found?;
    let mut out = part.clone();
    if shrink >= 0.999 {
        for (i, px) in out.data.as_chunks_mut::<4>().0.iter_mut().enumerate().filter(|(i, _)| hole[*i]) {
            let c = levels[0].color[i];
            *px = [c[0], c[1], c[2], 255.0].map(|v| (v + 0.5).clamp(0.0, 255.0) as u8);
        }
    } else {
        // The pieces found, with the detail of the original
        for i in (0..w * h).filter(|i| hole[*i]) {
            let (x, y) = (i % w, i / w);
            let (sx, sy) = (((x as f64 + 0.5) * shrink) as usize, ((y as f64 + 0.5) * shrink) as usize);
            let (sx, sy) = (sx.min(lw - 1), sy.min(lh - 1));
            let (fx, fy) = map[sy * lw + sx];
            let from = |s: usize, f: u32, v: usize, most: usize| (((f as f64 - s as f64) / shrink) + v as f64).clamp(0.0, most as f64 - 1.0) as usize;
            let (ox, oy) = (from(sx, fx, x, w), from(sy, fy, y, h));
            if !hole[oy * w + ox] {
                out.data[i * 4..i * 4 + 4].copy_from_slice(&part.at(ox, oy));
            } else {
                let c = levels[0].color[sy * lw + sx];
                out.data[i * 4..i * 4 + 3].copy_from_slice(&c.map(|v| v.clamp(0.0, 255.0) as u8));
            }
        }
    }
    soften(&mut out, &part, &hole);
    Some((ax, ay, out))
}

/// Mixes the border, not to leave a line around.
fn soften(out: &mut Pixels, before: &Pixels, hole: &[bool]) {
    let (w, h) = (out.w, out.h);
    let copy = out.clone();
    for i in 0..w * h {
        let (x, y) = (i % w, i / w);
        if !hole[i] || x == 0 || y == 0 || x + 1 == w || y + 1 == h {
            continue;
        }
        if [i - 1, i + 1, i - w, i + w].iter().any(|n| !hole[*n]) {
            for c in 0..3 {
                let around: u32 = [i - 1, i + 1, i - w, i + w].iter().map(|n| if hole[*n] { copy.data[n * 4 + c] } else { before.data[n * 4 + c] } as u32).sum();
                out.data[i * 4 + c] = ((copy.data[i * 4 + c] as u32 * 2 + around / 2) / 4) as u8;
            }
        }
    }
}

fn level(small: &Pixels, hole: &[bool], w: usize, h: usize) -> Level {
    let color = small.data.as_chunks::<4>().0.iter().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let mut covered = vec![false; small.w * small.h];
    for (i, _) in hole.iter().enumerate().filter(|(_, m)| **m) {
        let (x, y) = ((i % w) * small.w / w, (i / w) * small.h / h);
        covered[y * small.w + x] = true;
    }
    Level { w: small.w, h: small.h, color, hole: covered }
}

fn half(from: &Level) -> Level {
    let (w, h) = (from.w.div_ceil(2), from.h.div_ceil(2));
    let mut out = Level { w, h, color: Vec::with_capacity(w * h), hole: Vec::with_capacity(w * h) };
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut good, mut count) = ([0.0f32; 3], 0.0f32, 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (xx, yy) = (x * 2 + dx, y * 2 + dy);
                if xx < from.w && yy < from.h {
                    count += 1;
                    let i = yy * from.w + xx;
                    if !from.hole[i] {
                        for c in 0..3 {
                            sum[c] += from.color[i][c];
                        }
                        good += 1.0;
                    }
                }
            }
            out.hole.push(good < count as f32);
            out.color.push(if good > 0.0 { sum.map(|v| v / good) } else { [128.0; 3] });
        }
    }
    out
}

/// Centers of the pieces that are complete: inside and without anything to fill.
fn usable(l: &Level) -> Vec<(u32, u32)> {
    // Counting with sums, instead of looking at every pixel of every piece
    let (w, h) = (l.w, l.h);
    let mut sums = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        for x in 0..w {
            sums[(y + 1) * (w + 1) + x + 1] =
                sums[y * (w + 1) + x + 1] + sums[(y + 1) * (w + 1) + x] - sums[y * (w + 1) + x] + l.hole[y * w + x] as u32;
        }
    }
    let r = HALF as usize;
    let mut out = Vec::new();
    for y in r..h.saturating_sub(r) {
        for x in r..w.saturating_sub(r) {
            let (a, b, c, d) = (y - r, y + r + 1, x - r, x + r + 1);
            if sums[b * (w + 1) + d] + sums[a * (w + 1) + c] == sums[a * (w + 1) + d] + sums[b * (w + 1) + c] {
                out.push((x as u32, y as u32));
            }
        }
    }
    out
}

/// Fills one level. Returns where each pixel of it was copied from.
fn fill(l: &mut Level, start: Option<(Vec<(u32, u32)>, usize, usize)>, rounds: usize) -> Vec<(u32, u32)> {
    let (w, h) = (l.w, l.h);
    let places = usable(l);
    let mut map: Vec<(u32, u32)> = (0..w * h).map(|i| ((i % w) as u32, (i / w) as u32)).collect();
    if places.is_empty() {
        return map;
    }
    let mut good = vec![false; w * h];
    for (x, y) in &places {
        good[*y as usize * w + *x as usize] = true;
    }
    // Every piece that touches the hole
    let mut wanted = vec![false; w * h];
    for i in (0..w * h).filter(|i| l.hole[*i]) {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        for yy in (y - HALF).max(0)..=(y + HALF).min(h as isize - 1) {
            for xx in (x - HALF).max(0)..=(x + HALF).min(w as isize - 1) {
                wanted[yy as usize * w + xx as usize] = true;
            }
        }
    }
    let mut dice = 0x9E37_79B9u32;
    for i in (0..w * h).filter(|i| wanted[*i]) {
        let (x, y) = (i % w, i / w);
        let known = start.as_ref().and_then(|(m, mw, mh)| {
            let (sx, sy) = ((x / 2).min(mw - 1), (y / 2).min(mh - 1));
            let (fx, fy) = m[sy * mw + sx];
            let (fx, fy) = (fx as usize * 2 + x % 2, fy as usize * 2 + y % 2);
            (fx < w && fy < h && good[fy * w + fx]).then_some((fx as u32, fy as u32))
        });
        map[i] = known.unwrap_or_else(|| places[roll(&mut dice) as usize % places.len()]);
    }
    if start.is_none() {
        // The first guess comes from the border inwards
        spread(l);
    } else {
        vote(l, &map, &wanted);
    }
    for round in 0..rounds {
        for turn in 0..3 {
            search(l, &mut map, &wanted, &good, turn % 2 == 1, (round * 3 + turn) as u32);
        }
        vote(l, &map, &wanted);
    }
    map
}

fn roll(dice: &mut u32) -> u32 {
    *dice ^= *dice << 13;
    *dice ^= *dice >> 17;
    *dice ^= *dice << 5;
    *dice
}

/// The average of the neighbours, from outside to inside.
fn spread(l: &mut Level) {
    let (w, h) = (l.w as isize, l.h as isize);
    let mut left = l.hole.clone();
    loop {
        let mut ready = Vec::new();
        for i in 0..left.len() {
            if !left[i] {
                continue;
            }
            let (x, y) = (i as isize % w, i as isize / w);
            let (mut sum, mut n) = ([0.0f32; 3], 0.0);
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (1, -1), (-1, 1)] {
                let (xx, yy) = (x + dx, y + dy);
                if xx >= 0 && yy >= 0 && xx < w && yy < h && !left[(yy * w + xx) as usize] {
                    for c in 0..3 {
                        sum[c] += l.color[(yy * w + xx) as usize][c];
                    }
                    n += 1.0;
                }
            }
            if n > 0.0 {
                ready.push((i, sum.map(|v| v / n)));
            }
        }
        if ready.is_empty() {
            return;
        }
        for (i, c) in ready {
            l.color[i] = c;
            left[i] = false;
        }
    }
}

/// How different two pieces are, giving up as soon as it is more than `best`.
fn apart(l: &Level, (ax, ay): (isize, isize), (bx, by): (isize, isize), best: f32) -> f32 {
    let (w, h) = (l.w as isize, l.h as isize);
    let mut sum = 0.0;
    for dy in -HALF..=HALF {
        for dx in -HALF..=HALF {
            let (x, y) = (ax + dx, ay + dy);
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            let i = (y * w + x) as usize;
            let (a, b) = (l.color[i], l.color[((by + dy) * w + bx + dx) as usize]);
            // What is known for sure counts more
            let trust = if l.hole[i] { 1.0 } else { 3.0 };
            sum += trust * ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2));
        }
        if sum >= best {
            return sum;
        }
    }
    sum
}

/// Improves where each piece comes from, with what its neighbours found and a few random tries.
fn search(l: &Level, map: &mut [(u32, u32)], wanted: &[bool], good: &[bool], back: bool, seed: u32) {
    let (w, h) = (l.w, l.h);
    let before = map.to_vec();
    let l = &*l;
    rows(map, w, |y, line| {
        let mut dice = (y as u32 + 1).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B) | 1;
        for n in 0..w {
            let x = if back { w - 1 - n } else { n };
            if !wanted[y * w + x] {
                continue;
            }
            let here = (x as isize, y as isize);
            let mut best = line[x];
            let mut cost = apart(l, here, (best.0 as isize, best.1 as isize), f32::MAX);
            let tries = |place: (isize, isize), best: &mut (u32, u32), cost: &mut f32| {
                let (px, py) = place;
                if px < 0 || py < 0 || px >= w as isize || py >= h as isize || !good[py as usize * w + px as usize] {
                    return;
                }
                let c = apart(l, here, place, *cost);
                if c < *cost {
                    (*best, *cost) = ((px as u32, py as u32), c);
                }
            };
            let step: isize = if back { 1 } else { -1 };
            let side = x as isize + step;
            if side >= 0 && side < w as isize && wanted[y * w + side as usize] {
                let (fx, fy) = line[side as usize];
                tries((fx as isize - step, fy as isize), &mut best, &mut cost);
            }
            // The other rows are being changed by other threads: as they were
            for up in [-1isize, 1] {
                let row = y as isize + up;
                if row >= 0 && row < h as isize && wanted[row as usize * w + x] {
                    let (fx, fy) = before[row as usize * w + x];
                    tries((fx as isize, fy as isize - up), &mut best, &mut cost);
                }
            }
            let mut reach = w.max(h) as isize;
            while reach >= 1 {
                let mut off = || roll(&mut dice) as isize % (reach * 2 + 1) - reach;
                let place = (best.0 as isize + off(), best.1 as isize + off());
                tries(place, &mut best, &mut cost);
                reach /= 2;
            }
            line[x] = best;
        }
    });
}

/// Each pixel of the hole becomes the average of what the pieces over it say.
fn vote(l: &mut Level, map: &[(u32, u32)], wanted: &[bool]) {
    let (w, h) = (l.w, l.h);
    let before = Level { w, h, color: l.color.clone(), hole: l.hole.clone() };
    rows(&mut l.color, w, |y, line| {
        for (x, to) in line.iter_mut().enumerate().filter(|(x, _)| before.hole[y * w + *x]) {
            let (mut sum, mut total) = ([0.0f32; 3], 0.0f32);
            for dy in -HALF..=HALF {
                for dx in -HALF..=HALF {
                    let (cx, cy) = (x as isize + dx, y as isize + dy);
                    if cx < 0 || cy < 0 || cx >= w as isize || cy >= h as isize || !wanted[cy as usize * w + cx as usize] {
                        continue;
                    }
                    let (fx, fy) = map[cy as usize * w + cx as usize];
                    let (px, py) = (fx as isize - dx, fy as isize - dy);
                    if px < 0 || py < 0 || px >= w as isize || py >= h as isize {
                        continue;
                    }
                    let i = py as usize * w + px as usize;
                    if before.hole[i] {
                        continue;
                    }
                    // The pieces centered here know more about here
                    let k = 1.0 / (1.0 + (dx * dx + dy * dy) as f32);
                    for c in 0..3 {
                        sum[c] += before.color[i][c] * k;
                    }
                    total += k;
                }
            }
            if total > 0.0 {
                *to = sum.map(|v| v / total);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_on_stripes_goes_away() {
        let (w, h) = (120, 90);
        let stripe = |x: usize| if x / 6 % 2 == 0 { [210, 60, 50, 255] } else { [40, 90, 200, 255] };
        let mut p = Pixels::new(w, h);
        for (i, px) in p.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = stripe(i % w);
        }
        let mut mask = vec![false; w * h];
        for y in 35..55 {
            for x in 50..72 {
                mask[y * w + x] = true;
                let i = (y * w + x) * 4;
                p.data[i..i + 3].copy_from_slice(&[10, 240, 10]);
            }
        }
        let (x0, y0, part) = remove(&p, &mask).unwrap();
        p.paste(&part, x0, y0);
        let wrong = (0..w * h)
            .filter(|i| mask[*i])
            .filter(|i| {
                let (a, b) = (p.at(i % w, i / w), stripe(i % w));
                (0..3).map(|c| a[c].abs_diff(b[c]) as u32).sum::<u32>() > 160
            })
            .count();
        assert!(wrong < 22 * 20 / 8, "{wrong} mal");
        assert!(remove(&p, &vec![false; w * h]).is_none());
        assert!(remove(&p, &vec![true; w * h]).is_none());
    }
}
