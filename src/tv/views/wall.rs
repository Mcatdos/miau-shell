//! A wall of cards with the groups above, that slides to keep the chosen one in the middle.

use super::super::pad::Act;
use super::super::stage::{fade, rect, Paint, Scene, Side, Words};
use super::super::theme::Look;
use super::{bars, View, EDGE};
use gtk4::prelude::*;

pub struct Wall;

/// Height of the names of the groups.
const TABS: f32 = 58.0;

fn columns(look: &Look, width: f32) -> usize {
    let w = look.size * look.shape.aspect();
    (((width - 2.0 * EDGE + look.gap) / (w + look.gap)) as usize).max(1)
}

impl View for Wall {
    fn act(&self, s: &mut Scene, act: Act, look: &Look, width: f32) -> bool {
        let across = columns(look, width);
        let now = s.items.get(s.group).copied().unwrap_or(0);
        match act {
            Act::Left => !now.is_multiple_of(across) && s.step(-1),
            Act::Right => now % across + 1 < across && s.step(1),
            Act::Up => now >= across && s.step(-(across as isize)),
            // To the last one, if the last row is short
            Act::Down => now / across < s.count().saturating_sub(1) / across && s.step(across as isize),
            Act::Before | Act::After => {
                let done = s.step_group(if act == Act::Before { -1 } else { 1 });
                if done {
                    // Another wall, that starts where it starts
                    s.scroll = 0.0;
                    s.group_at = s.group as f64;
                }
                done
            }
            _ => false,
        }
    }

    fn draw(&self, p: &Paint, s: &Scene) {
        let look = p.look;
        let Some(group) = s.groups.get(s.group) else { return };
        let (w, h) = (look.size * look.shape.aspect(), look.size);
        let across = columns(look, p.w);
        let label = if look.names { 34.0 } else { 0.0 };
        let step = h + look.gap + label;
        let left = (p.w - across as f32 * (w + look.gap) + look.gap) / 2.0;
        let (top, foot) = bars(p.theme);
        let first = top + TABS + 16.0;
        // What is free between the bars
        let room = p.h - first - foot;
        let row = s.items[s.group] / across;
        let rows = group.games.len().div_ceil(across);
        let most = (rows as f32 * step - room).max(0.0);
        let goal = (row as f32 * step - (room - step) / 2.0).clamp(0.0, most);
        s.scroll_to.set(goal as f64);
        let scroll = s.scroll as f32;

        // Below the names, and going away before reaching them
        p.to.push_mask(gtk4::gsk::MaskMode::Alpha);
        let clear = gtk4::gdk::RGBA::TRANSPARENT;
        let full = gtk4::gdk::RGBA::BLACK;
        let from = first - 34.0;
        p.to.append_linear_gradient(
            &rect(0.0, from, p.w, p.h - from),
            &gtk4::graphene::Point::new(0.0, from),
            &gtk4::graphene::Point::new(0.0, p.h),
            &[
                gtk4::gsk::ColorStop::new(0.0, if scroll > 1.0 { clear } else { full }),
                gtk4::gsk::ColorStop::new(26.0 / (p.h - from), full),
                gtk4::gsk::ColorStop::new(1.0, full),
            ],
        );
        p.to.pop();
        let place = |i: usize| rect(left + (i % across) as f32 * (w + look.gap), first + (i / across) as f32 * step - scroll, w, h);
        // The chosen one goes over the others
        let mut order: Vec<usize> = (0..group.games.len()).filter(|i| (place(*i).y() + h > 0.0) && place(*i).y() < p.h).collect();
        order.sort_by(|a, b| s.lit(s.group, *a).total_cmp(&s.lit(s.group, *b)));
        for i in order {
            let area = place(i);
            let lit = s.lit(s.group, i) as f32;
            p.card(&group.games[i], area, lit, (s.group, i));
            if look.names {
                let color = if lit > 0.5 { p.theme.colors.text } else { p.theme.colors.muted }.to_rgba();
                p.words(Words { text: &group.games[i].name, at: (area.x() + w / 2.0, area.y() + h + 8.0), size: 14.0, bold: lit > 0.5, color, side: Side::Middle, most: w });
            }
        }
        p.to.pop();
        self.tabs(p, s);
    }
}

impl Wall {
    fn tabs(&self, p: &Paint, s: &Scene) {
        let c = &p.theme.colors;
        let y = bars(p.theme).0 + 14.0;
        let each = 210.0f32.min((p.w - 2.0 * EDGE) / s.groups.len().max(1) as f32);
        let from = p.w / 2.0 - each * (s.groups.len() as f32 - 1.0) / 2.0;
        for (g, group) in s.groups.iter().enumerate() {
            let near = (1.0 - (s.group_at as f32 - g as f32).abs()).max(0.0);
            let x = from + g as f32 * each;
            let text = format!("{}  {}", group.name, group.games.len());
            let color = if near > 0.5 { c.text } else { c.muted }.to_rgba();
            p.words(Words { text: &text, at: (x, y), size: 17.0, bold: near > 0.5, color, side: Side::Middle, most: each - 12.0 });
            if near > 0.02 {
                p.to.append_color(&fade(c.accent.to_rgba(), near), &rect(x - 34.0 * near, y + 30.0, 68.0 * near, 3.0));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv::stage::tests::scene;

    #[test]
    fn the_last_row_is_short() {
        let look = Look { size: 300.0, gap: 20.0, ..Default::default() };
        // 200 wide: five of them in 1280
        assert_eq!(columns(&look, 1280.0), 5);
        let mut s = scene(&[7, 3]);
        let mut go = |a| Wall.act(&mut s, a, &look, 1280.0);
        assert!(!go(Act::Left) && !go(Act::Up));
        for _ in 0..4 {
            assert!(go(Act::Right));
        }
        assert!(!go(Act::Right), "it does not jump to the next row");
        assert!(go(Act::Down) && !go(Act::Down));
        assert!(go(Act::After) && !go(Act::Down));
        assert_eq!((s.group, s.items), (1, vec![6, 0]));
    }
}
