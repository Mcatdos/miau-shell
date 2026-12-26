//! A cross: the groups from side to side, and the games of the chosen one up and down.

use super::super::pad::Act;
use super::super::stage::{fade, lerp, rect, Paint, Scene, Side, Words};
use super::super::theme::Look;
use super::View;
use crate::photos::icons;
use gtk4::gdk;
use gtk4::prelude::*;

pub struct Cross;

/// Where the two bars meet.
const X: f32 = 330.0;
const Y: f32 = 190.0;
const APART: f32 = 170.0;

impl View for Cross {
    fn act(&self, s: &mut Scene, act: Act, _: &Look, _: f32) -> bool {
        match act {
            Act::Left => s.step_group(-1),
            Act::Right => s.step_group(1),
            Act::Up => s.step(-1),
            Act::Down => s.step(1),
            Act::Before => s.step(-6),
            Act::After => s.step(6),
            _ => false,
        }
    }

    fn draw(&self, p: &Paint, s: &Scene) {
        let (look, c) = (p.look, &p.theme.colors);
        let (text, muted) = (c.text.to_rgba(), c.muted.to_rgba());
        for (g, group) in s.groups.iter().enumerate() {
            let away = g as f32 - s.group_at as f32;
            let near = (1.0 - away.abs()).max(0.0);
            let x = X + away * APART;
            let side = lerp(46.0, 74.0, near);
            icons::draw(p.to, group.icon, &rect(x - side / 2.0, Y - side / 2.0, side, side), &fade(text, lerp(0.45, 1.0, near)));
            if near > 0.02 {
                p.words(Words { text: &group.name, at: (x, Y + 44.0), size: 17.0, bold: true, color: fade(text, near), side: Side::Middle, most: 240.0 });
            }
            if near <= 0.02 {
                continue;
            }
            let (h, step) = (look.size, look.size + look.gap);
            let at = s.items_at[g] as f32;
            for (i, game) in group.games.iter().enumerate() {
                let from = i as f32 - at;
                let chosen = (1.0 - from.abs()).max(0.0);
                // The ones before the chosen one jump over the groups
                let below = Y + 100.0 + from * step + 40.0 * from.clamp(0.0, 1.0);
                let above = Y - 60.0 + from * step;
                let y = if from >= 0.0 { below } else { lerp(below, above, (-from).min(1.0)) };
                if y > p.h || y + h * 1.6 < 0.0 {
                    continue;
                }
                let k = lerp(0.72, 1.45, chosen);
                let (cw, ch) = (h * look.shape.aspect() * k, h * k);
                let seen = near * if from < 0.0 { lerp(1.0, 0.35, (-from).min(1.0)) } else { lerp(1.0, 0.75, from.min(1.0)) };
                p.to.push_opacity(seen as f64);
                p.card(game, rect(x - h * look.shape.aspect() * 0.36, y, cw, ch), chosen, (g, i));
                let tx = x - h * look.shape.aspect() * 0.36 + cw + 28.0;
                let size = lerp(19.0, 30.0, chosen);
                p.words(Words { text: &game.name, at: (tx, y + ch / 2.0 - size * lerp(0.65, 1.0, chosen)), size, bold: false, color: text, side: Side::Left, most: (p.w - tx - 40.0).max(60.0) });
                if chosen > 0.05 {
                    p.words(Words { text: &Paint::about(game), at: (tx, y + ch / 2.0 + 12.0), size: 16.0, bold: false, color: fade(muted, chosen), side: Side::Left, most: (p.w - tx - 40.0).max(60.0) });
                    p.to.append_color(&fade(gdk::RGBA::WHITE, 0.35 * chosen), &rect(tx, y + ch / 2.0 + 7.0, 300.0 * chosen, 1.0));
                }
                p.to.pop();
            }
        }
    }
}
