//! Rows one under the other. The chosen game opens until it is wide, with its name under it.

use super::super::pad::Act;
use super::super::stage::{fade, lerp, rect, Paint, Scene, Side, Words};
use super::super::theme::{Look, Shape};
use super::{bars, View, EDGE};
use gtk4::prelude::*;

pub struct Row;

/// Under the cards: the name and the data.
const UNDER: f32 = 92.0;
const TITLE: f32 = 42.0;

impl View for Row {
    fn act(&self, s: &mut Scene, act: Act, _: &Look, _: f32) -> bool {
        match act {
            Act::Left => s.step(-1),
            Act::Right => s.step(1),
            Act::Up => s.step_group(-1),
            Act::Down => s.step_group(1),
            Act::Before => s.step(-5),
            Act::After => s.step(5),
            _ => false,
        }
    }

    fn draw(&self, p: &Paint, s: &Scene) {
        let look = p.look;
        let (h, text, muted) = (look.size, p.theme.colors.text.to_rgba(), p.theme.colors.muted.to_rgba());
        let (narrow, wide) = (h * look.shape.aspect(), h * Shape::Wide.aspect());
        let first = bars(p.theme).0 + 18.0;
        for (g, group) in s.groups.iter().enumerate() {
            let away = g as f32 - s.group_at as f32;
            let y = first + away * (TITLE + h + UNDER);
            if y > p.h || y < -(TITLE + h + UNDER) || group.games.is_empty() {
                continue;
            }
            // The ones above go away; the ones below wait
            let seen = if away < 0.0 { (1.0 + away * 1.6).max(0.0) } else { 1.0 - away.min(1.0) * 0.35 };
            p.to.push_opacity(seen as f64);
            p.words(Words { text: &group.name, at: (EDGE, y), size: 20.0, bold: true, color: fade(text, 0.92), side: Side::Left, most: 600.0 });
            let top = y + TITLE;
            let here = (1.0 - away.abs()).max(0.0);
            let at = s.items_at[g] as f32;
            // A bit of the one before is left in sight
            let peek = if group.games.len() > 1 { at.min(1.0) * (narrow * 0.45 + look.gap) } else { 0.0 };
            let mut x = EDGE + peek - at * (narrow + look.gap);
            let mut seen_ones = Vec::new();
            for i in 0..group.games.len() {
                let near = (1.0 - (at - i as f32).abs()).max(0.0) * here;
                let w = lerp(narrow, wide, near);
                if x > p.w {
                    break;
                }
                if x + w > 0.0 {
                    seen_ones.push((i, rect(x, top, w, h), near));
                }
                x += w + look.gap;
            }
            // What sticks out of the chosen one goes over its neighbors
            seen_ones.sort_by(|a, b| a.2.total_cmp(&b.2));
            for (i, area, near) in seen_ones {
                let (game, x) = (&group.games[i], area.x());
                p.card(game, area, near, (g, i));
                if near > 0.02 {
                    let under = top + h + 18.0;
                    p.words(Words { text: &game.name, at: (x + 2.0, under), size: 26.0, bold: true, color: fade(text, near), side: Side::Left, most: p.w - x - EDGE });
                    p.words(Words { text: &Paint::about(game), at: (x + 2.0, under + 36.0), size: 16.0, bold: false, color: fade(muted, near), side: Side::Left, most: p.w - x - EDGE });
                }
            }
            p.to.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv::stage::tests::scene;

    #[test]
    fn directions() {
        let (mut s, look) = (scene(&[3, 2]), Look::default());
        let mut go = |a| Row.act(&mut s, a, &look, 1280.0);
        assert!(go(Act::Right) && go(Act::Down) && go(Act::Right) && !go(Act::Right) && !go(Act::Down));
        assert!(!go(Act::Ok));
        assert_eq!((s.group, s.items), (1, vec![1, 1]));
    }
}
