//! The ways of laying out the games. Each one says where they go and what each direction does.

mod cross;
mod row;
mod wall;
mod wheel;

use super::pad::Act;
use super::stage::{Paint, Scene};
use super::theme::{Bar, Look, Theme, ViewKind};

/// Free space at the sides.
pub const EDGE: f32 = 48.0;

/// What the bars of the window take at the top and at the bottom.
pub fn bars(theme: &Theme) -> (f32, f32) {
    match theme.bar {
        Bar::Top => (64.0, 56.0),
        Bar::Bottom => (18.0, 152.0),
        Bar::None => (18.0, 56.0),
    }
}

pub trait View {
    /// Says whether something changed. `width` is the one of the screen, as the ones of `Paint`.
    fn act(&self, s: &mut Scene, act: Act, look: &Look, width: f32) -> bool;
    fn draw(&self, p: &Paint, s: &Scene);
}

pub fn of(kind: ViewKind) -> &'static dyn View {
    match kind {
        ViewKind::Row => &row::Row,
        ViewKind::Cross => &cross::Cross,
        ViewKind::Wall => &wall::Wall,
        ViewKind::Wheel => &wheel::Wheel,
    }
}
