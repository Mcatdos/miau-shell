use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Configuration tuning how strongly a floating Liquid Glass panel squashes, stretches,
/// and glides like a soap bubble when dragged or popped in.
///
/// NOTE: Deliberately keeps transforms axis-aligned 2D affine (`translate + scale`, NO `rotate`)
/// because GTK 4.24's Wayland `ext_background_effect_v1` clears `set_blur_region(nil)` whenever
/// a rotated transform is active, whereas `translate + scale` tracks KWin's live frosted glass
/// blur region with rounded corners at a locked 60/120 FPS!
#[derive(Clone, Copy)]
pub struct BubblePhysicsTuning {
    pub lift_scale: f64,
    pub stretch_gain: f64,
    pub max_stretch: f64,
    pub release_inertia: f64,
}

impl BubblePhysicsTuning {
    /// Tuned for large floating cards like the App Launcher (crisp, responsive, organic jelly).
    pub fn launcher() -> Self {
        Self {
            lift_scale: 1.024,
            stretch_gain: 0.0042,
            max_stretch: 0.072,
            release_inertia: 2.0,
        }
    }

    /// Tuned for medium floating popups (Quick Panel, Clipboard History, Overflow Drawer, Context Menu).
    pub fn popup() -> Self {
        Self {
            lift_scale: 1.032,
            stretch_gain: 0.0052,
            max_stretch: 0.095,
            release_inertia: 2.2,
        }
    }
}

struct BubbleMotionState {
    cur_x: f64,
    cur_y: f64,
    target_x: f64,
    target_y: f64,
    vel_x: f64,
    vel_y: f64,
    sx: f64,
    sy: f64,
    vsx: f64,
    vsy: f64,
    w: f64,
    h: f64,
    start_x: f64,
    start_y: f64,
    holding: bool,
    engaged: bool,
    anim_running: bool,
    last_frame_us: i64,
    moved_by_user: bool,
    tuning: BubblePhysicsTuning,
}

/// Reusable VSync 60/120 FPS pure-GPU soap-bubble drag & pop-in controller for any
/// Liquid Glass panel inside a fullscreen `gtk4::Fixed` container!
/// Uses axis-aligned `Fixed::set_child_transform` (`translate + scale`) ->
/// ZERO CSS invalidation, ZERO layout reflow, 100% continuous live KWin frosted blur, 0% idle CPU!
#[derive(Clone)]
pub struct BubbleDragHandle {
    fixed: gtk4::Fixed,
    panel: gtk4::Widget,
    pos: Rc<Cell<(f64, f64)>>,
    motion: Rc<RefCell<BubbleMotionState>>,
    on_settle: Rc<RefCell<Option<Rc<dyn Fn(f64, f64)>>>>,
}

impl BubbleDragHandle {
    /// Attaches stationary-parent `GestureDrag` (Capture phase) onto `fixed` so dragging
    /// the handle region of `panel` gives soap-bubble squash/stretch/inertia physics while
    /// keeping KWin's live `ext_background_effect_v1` frosted glass intact on every frame!
    #[allow(clippy::too_many_arguments)]
    pub fn attach(
        fixed: &gtk4::Fixed,
        panel: &impl IsA<gtk4::Widget>,
        initial_pos: (f64, f64),
        tuning: BubblePhysicsTuning,
        bounds_fn: impl Fn() -> (f64, f64) + 'static,
        hit_handle: impl Fn(f64, f64, f64, f64, f64, f64) -> bool + 'static,
        on_drag_start: Option<Rc<dyn Fn()>>,
        on_settle: Option<Rc<dyn Fn(f64, f64)>>,
    ) -> Self {
        let panel_w: gtk4::Widget = panel.clone().upcast();
        let pos = Rc::new(Cell::new(initial_pos));
        let motion = Rc::new(RefCell::new(BubbleMotionState {
            cur_x: initial_pos.0,
            cur_y: initial_pos.1,
            target_x: initial_pos.0,
            target_y: initial_pos.1,
            vel_x: 0.0,
            vel_y: 0.0,
            sx: 1.0,
            sy: 1.0,
            vsx: 0.0,
            vsy: 0.0,
            w: 360.0,
            h: 260.0,
            start_x: initial_pos.0,
            start_y: initial_pos.1,
            holding: false,
            engaged: false,
            anim_running: false,
            last_frame_us: 0,
            moved_by_user: false,
            tuning,
        }));
        let on_settle_slot = Rc::new(RefCell::new(on_settle));

        let handle = Self {
            fixed: fixed.clone(),
            panel: panel_w.clone(),
            pos: pos.clone(),
            motion: motion.clone(),
            on_settle: on_settle_slot.clone(),
        };

        let bounds_rc: Rc<dyn Fn() -> (f64, f64)> = Rc::new(bounds_fn);

        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);

        // Begin: check if pointer landed inside the panel's drag handle.
        // CRITICAL: drop `RefMut` BEFORE calling `g.set_state(Denied)`, because GTK4
        // synchronously emits `drag-end` inside `gtk_gesture_set_state(Denied)`!
        {
            let m_b = motion.clone();
            let pos_b = pos.clone();
            let panel_b = panel_w.clone();
            drag.connect_drag_begin(move |g, x, y| {
                let (cx, cy) = pos_b.get();
                let pw = (panel_b.width().max(120)) as f64;
                let ph = (panel_b.height().max(80)) as f64;
                let should_deny = if hit_handle(x, y, cx, cy, pw, ph) {
                    if let Ok(mut st) = m_b.try_borrow_mut() {
                        st.w = pw;
                        st.h = ph;
                        st.start_x = st.cur_x;
                        st.start_y = st.cur_y;
                        st.holding = true;
                        st.engaged = false;
                    }
                    false
                } else {
                    if let Ok(mut st) = m_b.try_borrow_mut() {
                        st.holding = false;
                        st.engaged = false;
                    }
                    true
                };
                if should_deny {
                    g.set_state(gtk4::EventSequenceState::Denied);
                }
            });
        }

        // Update: engage after 6px threshold -> claim gesture (AFTER dropping RefMut!),
        // apply lift pop impulse, and start VSync loop!
        {
            let h_u = handle.clone();
            let bounds_u = bounds_rc.clone();
            let on_start_u = on_drag_start;
            drag.connect_drag_update(move |g, ox, oy| {
                let should_start_loop;
                let trigger_start_cb;
                let should_claim;
                {
                    let Ok(mut st) = h_u.motion.try_borrow_mut() else {
                        return;
                    };
                    if !st.holding {
                        return;
                    }
                    if !st.engaged {
                        if ox.hypot(oy) < 6.0 {
                            return;
                        }
                        st.engaged = true;
                        st.moved_by_user = true;
                        // Gentle soap-bubble lift pop!
                        st.vsx += 0.026;
                        st.vsy += 0.026;
                        should_claim = true;
                        trigger_start_cb = true;
                    } else {
                        should_claim = false;
                        trigger_start_cb = false;
                    }

                    let pw = (h_u.panel.width().max(120)) as f64;
                    let ph = (h_u.panel.height().max(80)) as f64;
                    st.w = pw;
                    st.h = ph;
                    let (sw, sh) = bounds_u();
                    let max_x = (sw - pw - 8.0).max(8.0);
                    let max_y = (sh - ph - 8.0).max(8.0);
                    st.target_x = (st.start_x + ox).clamp(8.0, max_x);
                    st.target_y = (st.start_y + oy).clamp(8.0, max_y);
                    should_start_loop = !st.anim_running;
                }

                if should_claim {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                }
                if trigger_start_cb {
                    if let Some(ref cb) = on_start_u {
                        cb();
                    }
                }
                if should_start_loop {
                    h_u.ensure_tick_loop();
                }
            });
        }

        // End: release with subtle soap-bubble glide inertia + landing squash-and-bounce!
        {
            let h_e = handle.clone();
            let bounds_e = bounds_rc;
            drag.connect_drag_end(move |_, _, _| {
                let Ok(mut st) = h_e.motion.try_borrow_mut() else {
                    return;
                };
                if !st.engaged {
                    st.holding = false;
                    return;
                }
                st.holding = false;
                let (sw, sh) = bounds_e();
                let max_x = (sw - st.w - 8.0).max(8.0);
                let max_y = (sh - st.h - 8.0).max(8.0);
                let inertia = st.tuning.release_inertia;
                st.target_x = (st.cur_x + st.vel_x * inertia).clamp(8.0, max_x);
                st.target_y = (st.cur_y + st.vel_y * inertia).clamp(8.0, max_y);
                // Landing squash impulse for organic jelly settle
                st.vsx -= 0.018;
                st.vsy += 0.018;
            });
        }

        fixed.add_controller(drag);
        handle
    }

    pub fn pos(&self) -> (f64, f64) {
        self.pos.get()
    }

    pub fn was_moved_by_user(&self) -> bool {
        self.motion.borrow().moved_by_user
    }

    /// Immediately places the panel at `(x, y)` without animation (e.g. before hidden reset).
    #[allow(dead_code)]
    pub fn snap_to(&self, x: f64, y: f64) {
        {
            let mut st = self.motion.borrow_mut();
            st.cur_x = x;
            st.cur_y = y;
            st.target_x = x;
            st.target_y = y;
            st.vel_x = 0.0;
            st.vel_y = 0.0;
            st.sx = 1.0;
            st.sy = 1.0;
            st.vsx = 0.0;
            st.vsy = 0.0;
            st.holding = false;
            st.engaged = false;
            st.moved_by_user = false;
        }
        self.pos.set((x, y));
        self.fixed.move_(&self.panel, x, y);
    }

    /// Smoothly glides the panel to `(nx, ny)` with soap-bubble physics (e.g. "Centrar" button!).
    pub fn glide_to(&self, nx: f64, ny: f64, w: f64, h: f64) {
        let start_loop = {
            let mut st = self.motion.borrow_mut();
            st.w = w.max(80.0);
            st.h = h.max(60.0);
            st.target_x = nx;
            st.target_y = ny;
            st.holding = false;
            st.engaged = false;
            st.vsx += 0.016;
            st.vsy -= 0.012;
            !st.anim_running
        };
        if start_loop {
            self.ensure_tick_loop();
        }
    }

    /// Plays a silky VSync soap-bubble pop-in entrance ending cleanly at `(x, y)`!
    pub fn pop_in_at(&self, x: f64, y: f64, w: f64, h: f64) {
        let start_loop = {
            let mut st = self.motion.borrow_mut();
            st.w = w.max(80.0);
            st.h = h.max(60.0);
            st.cur_x = x;
            st.cur_y = y + 14.0;
            st.target_x = x;
            st.target_y = y;
            st.vel_x = 0.0;
            st.vel_y = 0.0;
            st.sx = 0.92;
            st.sy = 0.88;
            st.vsx = 0.024;
            st.vsy = 0.032;
            st.holding = false;
            st.engaged = false;
            st.moved_by_user = false;
            !st.anim_running
        };
        self.pos.set((x, y));
        self.apply_transform(x, y + 14.0, w.max(80.0), h.max(60.0), 0.92, 0.88);
        if start_loop {
            self.ensure_tick_loop();
        }
    }

    fn apply_transform(&self, tx: f64, ty: f64, w: f64, h: f64, sx: f64, sy: f64) {
        let hw = (w * 0.5) as f32;
        let hh = (h * 0.5) as f32;
        // Strictly axis-aligned 2D affine (translate + scale, NO rotate) so KWin's
        // live `ext_background_effect_v1` frosted glass blur region tracks every frame!
        let xform = gsk::Transform::new()
            .translate(&graphene::Point::new(tx as f32 + hw, ty as f32 + hh))
            .scale(sx as f32, sy as f32)
            .translate(&graphene::Point::new(-hw, -hh));
        self.fixed.set_child_transform(&self.panel, Some(&xform));
    }

    fn ensure_tick_loop(&self) {
        {
            let mut st = self.motion.borrow_mut();
            if st.anim_running {
                return;
            }
            st.anim_running = true;
            st.last_frame_us = 0;
        }

        let motion_l = self.motion.clone();
        let pos_l = self.pos.clone();
        let panel_l = self.panel.clone();
        let settle_l = self.on_settle.clone();

        self.fixed.add_tick_callback(move |fixed_ref, clock| {
            enum FrameAction {
                Stop,
                Transform(gsk::Transform),
                Settled(f64, f64, bool),
            }

            let action = {
                let Ok(mut st) = motion_l.try_borrow_mut() else {
                    return glib::ControlFlow::Continue;
                };
                if !st.anim_running {
                    FrameAction::Stop
                } else {
                    // Refresh actual size once GTK finishes layout
                    let rw = panel_l.width();
                    let rh = panel_l.height();
                    if rw > 40 && rh > 40 {
                        st.w = rw as f64;
                        st.h = rh as f64;
                    }

                    let now_us = clock.frame_time();
                    let dt_scale = if st.last_frame_us > 0 && now_us > st.last_frame_us {
                        (((now_us - st.last_frame_us) as f64) / 16_666.7).clamp(0.4, 2.2)
                    } else {
                        1.0
                    };
                    st.last_frame_us = now_us;

                    // Smooth bubble follow + frame-rate-independent velocity
                    let base_follow: f64 = if st.holding { 0.45 } else { 0.28 };
                    let follow = 1.0 - (1.0 - base_follow).powf(dt_scale);
                    let next_x = st.cur_x + (st.target_x - st.cur_x) * follow;
                    let next_y = st.cur_y + (st.target_y - st.cur_y) * follow;
                    let dx = (next_x - st.cur_x) / dt_scale;
                    let dy = (next_y - st.cur_y) / dt_scale;
                    st.vel_x = st.vel_x * 0.45 + dx * 0.55;
                    st.vel_y = st.vel_y * 0.45 + dy * 0.55;
                    st.cur_x = next_x;
                    st.cur_y = next_y;

                    // Volume-preserving soap-bubble squash & stretch (axis-aligned -> live KWin blur!)
                    let t = st.tuning;
                    let (goal_sx, goal_sy) = if st.holding {
                        let vx = st.vel_x.abs();
                        let vy = st.vel_y.abs();
                        let stretch_x = (vx * t.stretch_gain - vy * t.stretch_gain * 0.62)
                            .clamp(-t.max_stretch * 0.8, t.max_stretch);
                        let stretch_y = (vy * t.stretch_gain - vx * t.stretch_gain * 0.62)
                            .clamp(-t.max_stretch * 0.8, t.max_stretch);
                        (t.lift_scale + stretch_x, t.lift_scale + stretch_y)
                    } else {
                        (1.0, 1.0)
                    };

                    // Under-damped spring-damper for organic soap-bubble elasticity
                    let stiffness = if st.holding { 0.28 } else { 0.25 };
                    let base_damp: f64 = if st.holding { 0.68 } else { 0.70 };
                    let damping = base_damp.powf(dt_scale);
                    st.vsx = (st.vsx + (goal_sx - st.sx) * stiffness * dt_scale) * damping;
                    st.vsy = (st.vsy + (goal_sy - st.sy) * stiffness * dt_scale) * damping;
                    st.sx = (st.sx + st.vsx * dt_scale).clamp(0.84, 1.16);
                    st.sy = (st.sy + st.vsy * dt_scale).clamp(0.84, 1.16);

                    pos_l.set((st.cur_x, st.cur_y));

                    let pos_settled = !st.holding
                        && (st.target_x - st.cur_x).abs() < 0.35
                        && (st.target_y - st.cur_y).abs() < 0.35;
                    let scale_settled = !st.holding
                        && (st.sx - 1.0).abs() < 0.0025
                        && (st.sy - 1.0).abs() < 0.0025
                        && st.vsx.abs() < 0.002
                        && st.vsy.abs() < 0.002;

                    if pos_settled && scale_settled {
                        st.cur_x = st.target_x;
                        st.cur_y = st.target_y;
                        st.sx = 1.0;
                        st.sy = 1.0;
                        st.vsx = 0.0;
                        st.vsy = 0.0;
                        st.anim_running = false;
                        pos_l.set((st.cur_x, st.cur_y));
                        let was_drag = st.engaged;
                        st.engaged = false;
                        FrameAction::Settled(st.cur_x, st.cur_y, was_drag)
                    } else {
                        let hw = (st.w * 0.5) as f32;
                        let hh = (st.h * 0.5) as f32;
                        let xform = gsk::Transform::new()
                            .translate(&graphene::Point::new(
                                st.cur_x as f32 + hw,
                                st.cur_y as f32 + hh,
                            ))
                            .scale(st.sx as f32, st.sy as f32)
                            .translate(&graphene::Point::new(-hw, -hh));
                        FrameAction::Transform(xform)
                    }
                }
            };

            match action {
                FrameAction::Stop => glib::ControlFlow::Break,
                FrameAction::Transform(xform) => {
                    fixed_ref.set_child_transform(&panel_l, Some(&xform));
                    glib::ControlFlow::Continue
                }
                FrameAction::Settled(nx, ny, was_drag) => {
                    fixed_ref.move_(&panel_l, nx, ny);
                    if was_drag {
                        if let Some(cb) = settle_l.borrow().as_ref().cloned() {
                            cb(nx, ny);
                        }
                    }
                    glib::ControlFlow::Break
                }
            }
        });
    }
}
