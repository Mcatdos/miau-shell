use crate::kwin_glass_bridge as kwin;
use gtk4::glib;
use gtk4::graphene;
use gtk4::gsk;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Configuration tuning how strongly a floating Liquid Glass panel squashes, tilts,
/// and glides like a soap bubble when dragged or popped in (matching desktop widgets!).
#[derive(Clone, Copy)]
pub struct BubblePhysicsTuning {
    pub lift_scale: f64,
    pub stretch_gain: f64,
    pub max_stretch: f64,
    pub tilt_gain: f64,
    pub max_tilt_deg: f64,
    pub release_inertia: f64,
    /// Comes in straight to its place in five frames, without bouncing.
    pub quick_entrance: bool,
}

impl BubblePhysicsTuning {
    /// Tuned for medium floating popups (Quick Panel, Clipboard History, Overflow Drawer, Context Menu).
    pub fn popup() -> Self {
        Self {
            lift_scale: 1.045,
            stretch_gain: 0.0058,
            max_stretch: 0.13,
            tilt_gain: 0.26,
            max_tilt_deg: 6.5,
            release_inertia: 2.4,
            quick_entrance: false,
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
    rot: f64,
    vsx: f64,
    vsy: f64,
    vrot: f64,
    w: f64,
    h: f64,
    start_x: f64,
    start_y: f64,
    holding: bool,
    engaged: bool,
    anim_running: bool,
    /// Identifies the live tick loop: a stopped one must not resume when a new one starts.
    anim_gen: u64,
    last_frame_us: i64,
    moved_by_user: bool,
    /// In the entrance of a panel that comes in quickly.
    hurried: bool,
    tuning: BubblePhysicsTuning,
}

/// Reusable VSync 60/120 FPS pure-GPU soap-bubble drag & pop-in controller for any
/// Liquid Glass panel inside a fullscreen `gtk4::Fixed` container!
/// Uses `Fixed::set_child_transform` -> ZERO CSS invalidation, ZERO layout reflow, 0% CPU when settled!
/// Callback receiving live frame geometry `(x, y, w, h, scale_x, scale_y, rot_deg)`.
pub type BubbleFrameCallback = Rc<dyn Fn(f64, f64, f64, f64, f64, f64, f64)>;

#[derive(Clone)]
pub struct BubbleDragHandle {
    fixed: gtk4::Fixed,
    panel: gtk4::Widget,
    pos: Rc<Cell<(f64, f64)>>,
    motion: Rc<RefCell<BubbleMotionState>>,
    on_frame_pos: Rc<RefCell<Option<BubbleFrameCallback>>>,
    on_settle: Rc<RefCell<Option<Rc<dyn Fn(f64, f64)>>>>,
    /// Window id in the KWin effect: with it, KWin moves the panel and nothing is redrawn here.
    win_id: Option<u32>,
    /// Where the content is drawn inside the window.
    drawn_at: Rc<Cell<(f64, f64)>>,
    /// KWin is moving the window in this animation.
    moved_by_kwin: Rc<Cell<bool>>,
    /// One pixel that changes on demand: KWin only looks at the shared memory when it has something
    /// to paint, so the first frame has to be asked for.
    pulse: gtk4::DrawingArea,
}

impl BubbleDragHandle {
    /// Attaches stationary-parent `GestureDrag` (Capture phase) onto `fixed` so dragging
    /// the handle region of `panel` gives exact desktop-widget soap-bubble physics (lift,
    /// directional tilt, squash & stretch, release glide inertia, and jelly landing bounce)!
    #[allow(clippy::too_many_arguments)]
    pub fn attach(
        fixed: &gtk4::Fixed,
        panel: &impl IsA<gtk4::Widget>,
        initial_pos: (f64, f64),
        win_id: Option<u32>,
        tuning: BubblePhysicsTuning,
        bounds_fn: impl Fn() -> (f64, f64) + 'static,
        hit_handle: impl Fn(f64, f64, f64, f64, f64, f64) -> bool + 'static,
        on_drag_start: Option<Rc<dyn Fn()>>,
        on_frame_pos: Option<BubbleFrameCallback>,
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
            rot: 0.0,
            vsx: 0.0,
            vsy: 0.0,
            vrot: 0.0,
            w: 360.0,
            h: 260.0,
            start_x: initial_pos.0,
            start_y: initial_pos.1,
            holding: false,
            engaged: false,
            anim_running: false,
            anim_gen: 0,
            last_frame_us: 0,
            moved_by_user: false,
            hurried: false,
            tuning,
        }));
        let on_frame_slot = Rc::new(RefCell::new(on_frame_pos));
        let on_settle_slot = Rc::new(RefCell::new(on_settle));

        let handle = Self {
            fixed: fixed.clone(),
            panel: panel_w.clone(),
            pos: pos.clone(),
            motion: motion.clone(),
            on_frame_pos: on_frame_slot,
            on_settle: on_settle_slot,
            win_id,
            drawn_at: Rc::new(Cell::new(initial_pos)),
            moved_by_kwin: Rc::new(Cell::new(false)),
            pulse: pulse_pixel(fixed),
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
                        st.hurried = false;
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
                        // Identical desktop-widget soap-bubble lift pop!
                        st.vsx += 0.032;
                        st.vsy += 0.032;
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
                // Landing squash impulse for satisfying soap-bubble settle
                st.vsx -= 0.022;
                st.vsy += 0.022;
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

    /// Stops any active drag/animation cleanly (call on window `hide`).
    pub fn cancel_anim(&self) {
        let pos_now = {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            st.anim_running = false;
            st.holding = false;
            st.engaged = false;
            st.cur_x = st.target_x;
            st.cur_y = st.target_y;
            st.sx = 1.0;
            st.sy = 1.0;
            st.rot = 0.0;
            st.vsx = 0.0;
            st.vsy = 0.0;
            st.vrot = 0.0;
            (st.cur_x, st.cur_y)
        };
        self.pos.set(pos_now);
        self.release();
        self.draw_at(pos_now.0, pos_now.1);
    }

    /// Draws the content at `(x, y)` inside the window.
    fn draw_at(&self, x: f64, y: f64) {
        self.fixed.move_(&self.panel, x, y);
        if self.drawn_at.replace((x, y)) != (x, y) && self.moved_by_kwin.get() {
            if let Some(id) = self.win_id {
                kwin::content_moves_to(id, (x, y));
            }
        }
    }

    /// The window is where it is drawn again: KWin has nothing to move.
    fn release(&self) {
        if self.moved_by_kwin.replace(false) {
            if let Some(id) = self.win_id {
                kwin::stop_moving(id);
            }
        }
    }

    /// Immediately places the panel at `(x, y)` without animation (e.g. before hidden reset).
    #[allow(dead_code)]
    pub fn snap_to(&self, x: f64, y: f64) {
        {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            st.cur_x = x;
            st.cur_y = y;
            st.target_x = x;
            st.target_y = y;
            st.vel_x = 0.0;
            st.vel_y = 0.0;
            st.sx = 1.0;
            st.sy = 1.0;
            st.rot = 0.0;
            st.vsx = 0.0;
            st.vsy = 0.0;
            st.vrot = 0.0;
            st.holding = false;
            st.engaged = false;
            st.anim_running = false;
            st.moved_by_user = false;
        }
        self.pos.set((x, y));
        self.release();
        self.draw_at(x, y);
    }

    /// The user put it where it is: later changes of size keep it there.
    pub fn set_moved_by_user(&self) {
        self.motion.borrow_mut().moved_by_user = true;
    }

    /// New size and resting place for a panel whose content changed. It jumps there at once, so the
    /// edge that rests on the taskbar never moves; an entrance in progress continues from it.
    pub fn reshape(&self, x: f64, y: f64, w: f64, h: f64) {
        let (cx, cy, sx, sy, rot) = {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            if st.holding {
                return;
            }
            st.cur_x += x - st.target_x;
            st.cur_y += y - st.target_y;
            (st.target_x, st.target_y) = (x, y);
            (st.w, st.h) = (w, h);
            if !st.anim_running {
                (st.cur_x, st.cur_y) = (x, y);
            }
            (st.cur_x, st.cur_y, st.sx, st.sy, st.rot)
        };
        self.pos.set((cx, cy));
        if self.moved_by_kwin.get() || (sx, sy, rot) == (1.0, 1.0, 0.0) {
            self.draw_at(x, y);
        } else {
            self.apply_transform(cx, cy, w, h, sx, sy, rot);
        }
        if let Some(cb) = self.on_frame_pos.borrow().as_ref().cloned() {
            cb(cx, cy, w, h, sx, sy, rot);
        }
    }

    /// Like `reshape`, forgetting where the user had dragged it.
    pub fn settle_at(&self, x: f64, y: f64, w: f64, h: f64) {
        self.motion.borrow_mut().moved_by_user = false;
        self.reshape(x, y, w, h);
    }

    /// Smoothly glides the panel to `(nx, ny)` with soap-bubble physics (e.g. "Centrar" button!).
    pub fn glide_to(&self, nx: f64, ny: f64, w: f64, h: f64) {
        let start_loop = {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            st.w = w.max(80.0);
            st.h = h.max(60.0);
            st.target_x = nx;
            st.target_y = ny;
            st.holding = false;
            st.engaged = false;
            st.hurried = false;
            st.vsx += 0.016;
            st.vsy -= 0.012;
            !st.anim_running
        };
        if start_loop {
            self.ensure_tick_loop();
        }
    }

    /// Plays a silky VSync soap-bubble pop-in entrance ending cleanly at `(x, y)`!
    /// Uses axis-aligned `translate + scale` (`rot = 0`) so KWin's live blur stays active on frame 1!
    pub fn pop_in_at(&self, x: f64, y: f64, w: f64, h: f64) {
        let (start_loop, (drop, sx, sy)) = {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            st.hurried = st.tuning.quick_entrance;
            let from = if st.hurried { (6.0, 0.97, 0.96) } else { (14.0, 0.92, 0.88) };
            st.w = w.max(80.0);
            st.h = h.max(60.0);
            st.cur_x = x;
            st.cur_y = y + from.0;
            st.target_x = x;
            st.target_y = y;
            st.vel_x = 0.0;
            st.vel_y = 0.0;
            (st.sx, st.sy) = (from.1, from.2);
            st.rot = 0.0;
            st.vsx = 0.024;
            st.vsy = 0.032;
            st.vrot = 0.0;
            st.holding = false;
            st.engaged = false;
            st.moved_by_user = false;
            (!st.anim_running, from)
        };
        self.pos.set((x, y));
        let w_s = w.max(80.0);
        let h_s = h.max(60.0);
        if self.win_id.is_some() && kwin::can_move_windows() {
            // Drawn once at its final place; KWin does the entrance
            self.release();
            self.draw_at(x, y);
        } else {
            self.apply_transform(x, y + drop, w_s, h_s, sx, sy, 0.0);
        }
        if let Some(cb) = self.on_frame_pos.borrow().as_ref().cloned() {
            cb(x, y + drop, w_s, h_s, sx, sy, 0.0);
        }
        if start_loop {
            self.ensure_tick_loop();
        }
    }

    fn apply_transform(&self, tx: f64, ty: f64, w: f64, h: f64, sx: f64, sy: f64, rot: f64) {
        let hw = (w * 0.5) as f32;
        let hh = (h * 0.5) as f32;
        let mut xform =
            gsk::Transform::new().translate(&graphene::Point::new(tx as f32 + hw, ty as f32 + hh));
        if rot.abs() > 0.01 {
            xform = xform.rotate(rot as f32);
        }
        xform = xform
            .scale(sx as f32, sy as f32)
            .translate(&graphene::Point::new(-hw, -hh));
        self.fixed.set_child_transform(&self.panel, Some(&xform));
    }

    fn ensure_tick_loop(&self) {
        let gen = {
            let Ok(mut st) = self.motion.try_borrow_mut() else {
                return;
            };
            if st.anim_running {
                return;
            }
            st.anim_running = true;
            st.anim_gen = st.anim_gen.wrapping_add(1);
            st.last_frame_us = 0;
            st.anim_gen
        };

        if let Some(id) = self.win_id.filter(|_| kwin::can_move_windows()) {
            if !self.moved_by_kwin.replace(true) {
                kwin::start_moving(id, self.drawn_at.get());
                self.pulse.queue_draw();
            }
        }

        let me = self.clone();
        let motion_l = self.motion.clone();
        let pos_l = self.pos.clone();
        let panel_l = self.panel.clone();
        let frame_l = self.on_frame_pos.clone();
        let settle_l = self.on_settle.clone();

        self.fixed.add_tick_callback(move |fixed_ref, clock| {
            enum FrameAction {
                Stop,
                Transform(gsk::Transform, f64, f64, f64, f64, f64, f64, f64),
                Settled(f64, f64, f64, f64, bool),
            }

            let action = {
                let Ok(mut st) = motion_l.try_borrow_mut() else {
                    return glib::ControlFlow::Continue;
                };
                if !st.anim_running || st.anim_gen != gen {
                    FrameAction::Stop
                } else {
                    // The size asked for, if there is one: after changing the content, the real one is
                    // still the old one until the next layout
                    let (rw, rh) = match panel_l.size_request() {
                        (w, h) if w > 0 && h > 0 => (w, h),
                        _ => (panel_l.width(), panel_l.height()),
                    };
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

                    // Smooth bubble follow + frame-rate-independent velocity (exact desktop-widget feel!)
                    let base_follow: f64 = match () {
                        _ if st.holding => 0.44,
                        _ if st.hurried => 0.45,
                        _ => 0.25,
                    };
                    let follow = 1.0 - (1.0 - base_follow).powf(dt_scale);
                    let next_x = st.cur_x + (st.target_x - st.cur_x) * follow;
                    let next_y = st.cur_y + (st.target_y - st.cur_y) * follow;
                    let dx = (next_x - st.cur_x) / dt_scale;
                    let dy = (next_y - st.cur_y) / dt_scale;
                    st.vel_x = st.vel_x * 0.45 + dx * 0.55;
                    st.vel_y = st.vel_y * 0.45 + dy * 0.55;
                    st.cur_x = next_x;
                    st.cur_y = next_y;

                    // Volume-preserving soap-bubble squash & stretch + directional tilt (identical to desktop widgets!)
                    let t = st.tuning;
                    let (goal_sx, goal_sy, goal_rot) = if st.holding {
                        let vx = st.vel_x.abs();
                        let vy = st.vel_y.abs();
                        let stretch_x = (vx * t.stretch_gain - vy * t.stretch_gain * 0.62)
                            .clamp(-t.max_stretch * 0.8, t.max_stretch);
                        let stretch_y = (vy * t.stretch_gain - vx * t.stretch_gain * 0.62)
                            .clamp(-t.max_stretch * 0.8, t.max_stretch);
                        let tilt = (st.vel_x * t.tilt_gain).clamp(-t.max_tilt_deg, t.max_tilt_deg);
                        (t.lift_scale + stretch_x, t.lift_scale + stretch_y, tilt)
                    } else {
                        (1.0, 1.0, 0.0)
                    };

                    // Under-damped spring-damper for organic jelly bubble wobble!
                    let stiffness = match () {
                        _ if st.holding => 0.28,
                        _ if st.hurried => 0.0,
                        _ => 0.23,
                    };
                    let base_damp: f64 = if st.holding { 0.68 } else { 0.72 };
                    let damping = base_damp.powf(dt_scale);
                    if st.hurried {
                        st.sx += (1.0 - st.sx) * follow;
                        st.sy += (1.0 - st.sy) * follow;
                        (st.vsx, st.vsy) = (0.0, 0.0);
                    }
                    st.vsx = (st.vsx + (goal_sx - st.sx) * stiffness * dt_scale) * damping;
                    st.vsy = (st.vsy + (goal_sy - st.sy) * stiffness * dt_scale) * damping;
                    st.vrot = (st.vrot + (goal_rot - st.rot) * stiffness * dt_scale) * damping;
                    st.sx = (st.sx + st.vsx * dt_scale).clamp(0.86, 1.20);
                    st.sy = (st.sy + st.vsy * dt_scale).clamp(0.86, 1.20);
                    st.rot = (st.rot + st.vrot * dt_scale).clamp(-9.0, 9.0);

                    pos_l.set((st.cur_x, st.cur_y));

                    let pos_settled = !st.holding
                        && (st.target_x - st.cur_x).abs() < 0.35
                        && (st.target_y - st.cur_y).abs() < 0.35;
                    let scale_settled = !st.holding
                        && (st.sx - 1.0).abs() < 0.0025
                        && (st.sy - 1.0).abs() < 0.0025
                        && st.vsx.abs() < 0.002
                        && st.vsy.abs() < 0.002
                        && st.rot.abs() < 0.08
                        && st.vrot.abs() < 0.08;

                    if pos_settled && scale_settled {
                        st.cur_x = st.target_x;
                        st.cur_y = st.target_y;
                        st.sx = 1.0;
                        st.sy = 1.0;
                        st.rot = 0.0;
                        st.vsx = 0.0;
                        st.vsy = 0.0;
                        st.vrot = 0.0;
                        st.anim_running = false;
                        pos_l.set((st.cur_x, st.cur_y));
                        let was_drag = st.engaged;
                        st.engaged = false;
                        FrameAction::Settled(st.cur_x, st.cur_y, st.w, st.h, was_drag)
                    } else {
                        let hw = (st.w * 0.5) as f32;
                        let hh = (st.h * 0.5) as f32;
                        let mut xform = gsk::Transform::new().translate(&graphene::Point::new(
                            st.cur_x as f32 + hw,
                            st.cur_y as f32 + hh,
                        ));
                        // Omit rotate when ~0 (pop-in / vertical glide) so axis-aligned KWin blur stays on!
                        if st.rot.abs() > 0.01 {
                            xform = xform.rotate(st.rot as f32);
                        }
                        xform = xform
                            .scale(st.sx as f32, st.sy as f32)
                            .translate(&graphene::Point::new(-hw, -hh));
                        FrameAction::Transform(
                            xform, st.cur_x, st.cur_y, st.w, st.h, st.sx, st.sy, st.rot,
                        )
                    }
                }
            };

            match action {
                FrameAction::Stop => glib::ControlFlow::Break,
                FrameAction::Transform(xform, cx, cy, w, h, sx, sy, rot) => {
                    if !me.moved_by_kwin.get() {
                        fixed_ref.set_child_transform(&panel_l, Some(&xform));
                    }
                    if let Some(cb) = frame_l.borrow().as_ref().cloned() {
                        cb(cx, cy, w, h, sx, sy, rot);
                    }
                    glib::ControlFlow::Continue
                }
                FrameAction::Settled(nx, ny, w, h, was_drag) => {
                    if let Some(cb) = frame_l.borrow().as_ref().cloned() {
                        cb(nx, ny, w, h, 1.0, 1.0, 0.0);
                    }
                    me.draw_at(nx, ny);
                    if me.moved_by_kwin.get() {
                        // Let the drawing at the new place arrive before KWin lets go
                        let me = me.clone();
                        glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
                            let still = {
                                let st = me.motion.borrow();
                                !st.anim_running && st.anim_gen == gen
                            };
                            if still {
                                me.release();
                            }
                        });
                    }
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

fn pulse_pixel(fixed: &gtk4::Fixed) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.set_content_width(1);
    area.set_content_height(1);
    area.set_can_target(false);
    let odd = Cell::new(false);
    area.set_draw_func(move |_, cr, _, _| {
        odd.set(!odd.get());
        cr.set_source_rgba(0.0, 0.0, 0.0, if odd.get() { 0.004 } else { 0.012 });
        let _ = cr.paint();
    });
    fixed.put(&area, 0.0, 0.0);
    area
}
