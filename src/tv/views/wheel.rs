//! A wheel of titles at the left, and the chosen one in big at the right.

use super::super::pad::Act;
use super::super::stage::{fade, lerp, rect, Paint, Scene, Side, Words};
use super::super::theme::Look;
use super::{bars, View};
use gtk4::prelude::*;

pub struct Wheel;

const STEP: f32 = 84.0;

impl View for Wheel {
    fn act(&self, s: &mut Scene, act: Act, _: &Look, _: f32) -> bool {
        match act {
            Act::Up => s.step(-1),
            Act::Down => s.step(1),
            Act::Left | Act::Before => s.step_group(-1),
            Act::Right | Act::After => s.step_group(1),
            _ => false,
        }
    }

    fn draw(&self, p: &Paint, s: &Scene) {
        let (look, c) = (p.look, &p.theme.colors);
        let Some(group) = s.groups.get(s.group) else { return };
        let (top, foot) = bars(p.theme);
        let middle = top + (p.h - top - foot) / 2.0 + 6.0;
        let at = s.items_at[s.group] as f32;

        // The big one
        let h = look.size.min((p.w * 0.52) / look.shape.aspect());
        let w = h * look.shape.aspect();
        let (x, y) = (p.w - w - 70.0, middle - h / 2.0 - 36.0);
        let near = at.round() as usize;
        if let Some(game) = group.games.get(near) {
            // It turns like a page between one and the next
            let whole = 1.0 - (at - near as f32).abs() * 2.0;
            let whole = (whole * 1.35).clamp(0.0, 1.0);
            let squeeze = lerp(0.72, 1.0, whole);
            p.to.push_opacity(whole as f64);
            p.card(game, rect(x + w * (1.0 - squeeze) / 2.0, y, w * squeeze, h), 1.0, (s.group, near));
            p.words(Words { text: &game.name, at: (x + w / 2.0, y + h + 30.0), size: 30.0, bold: true, color: c.text.to_rgba(), side: Side::Middle, most: w });
            p.words(Words { text: &Paint::about(game), at: (x + w / 2.0, y + h + 74.0), size: 16.0, bold: false, color: c.muted.to_rgba(), side: Side::Middle, most: w });
            p.to.pop();
        }

        // The wheel, as seen from one side
        let room = (x - 90.0).max(120.0);
        for (i, game) in group.games.iter().enumerate() {
            let from = i as f32 - at;
            if from.abs() > 5.5 {
                continue;
            }
            let chosen = (1.0 - from.abs()).max(0.0);
            let turn = from * 0.20;
            let (cx, cy) = (40.0 + 150.0 * (turn.cos() - 0.45), middle + turn.sin() * STEP * 5.0);
            let size = lerp(21.0, 34.0, chosen) * turn.cos();
            let color = if chosen > 0.5 { c.focus } else { c.text }.to_rgba();
            let seen = (1.0 - from.abs() / 5.5).powf(0.8) * lerp(0.6, 1.0, chosen);
            if chosen > 0.01 {
                p.to.append_linear_gradient(
                    &rect(0.0, middle - 32.0, room + 60.0, 64.0),
                    &gtk4::graphene::Point::new(0.0, 0.0),
                    &gtk4::graphene::Point::new(room + 60.0, 0.0),
                    &[gtk4::gsk::ColorStop::new(0.0, fade(c.accent.to_rgba(), 0.55 * chosen)), gtk4::gsk::ColorStop::new(1.0, fade(c.accent.to_rgba(), 0.0))],
                );
            }
            p.words(Words { text: &game.name, at: (cx, cy - size * 0.68), size, bold: chosen > 0.5, color: fade(color, seen), side: Side::Left, most: room });
        }

        // Which group, and that there are others
        let name = format!("◂  {}  ▸", group.name);
        p.words(Words { text: &name, at: (p.w - 70.0 - w / 2.0, top + 28.0), size: 20.0, bold: true, color: c.accent.to_rgba(), side: Side::Middle, most: w });
    }
}
