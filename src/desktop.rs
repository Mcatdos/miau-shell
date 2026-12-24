use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::desktop_icons::{item, DesktopIcons};
use crate::glass_panel::GlassSurface;
use crate::notifications::NotificationCenter;
use crate::liquid_glass::{
    render_liquid_panel, render_liquid_panel_scaled, render_yoshuke_panel_scaled,
    DesktopWidgetConfig, DesktopWidgetKind, GlassEngine, GlassMaterial, Surface,
};
use crate::state::{
    image_buf_to_texture, make_app_icon, notify_layout_change, notify_visual_change,
    notify_widgets_change, rgb_buf_to_texture, schedule_config_save, trim_heap, SharedState,
};
use chrono::Local;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::fs;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

struct DesktopWidgetItem {
    id: String,
    w: f64,
    h: f64,
    radius: f32,
    is_note: bool,
    overlay: gtk4::Overlay,
    glass: GlassSurface,
    pos: Rc<RefCell<(f64, f64)>>,
    dragging_flag: Rc<Cell<bool>>,
}

struct BubbleDragState {
    widget_idx: usize,
    widget_id: String,
    w: f64,
    h: f64,
    radius: f32,
    overlay: gtk4::Overlay,
    glass: GlassSurface,
    pos: Rc<RefCell<(f64, f64)>>,
    dragging_flag: Rc<Cell<bool>>,
    start_x: f64,
    start_y: f64,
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
    holding: bool,
    engaged: bool,
    anim_running: bool,
    /// Identifies this drag, so the tick loop of a previous one stops instead of driving it too.
    serial: u64,
    last_frame_us: i64,
    last_glass_draw: Instant,
}

/// Fullscreen Wayland Background desktop surface: renders the wallpaper + draggable
/// Liquid Glass widgets, KDE Plasmoids, and app shortcuts + Liquid Glass right-click menu.
pub fn build_desktop(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gtk4::gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    notifs: NotificationCenter,
    on_toggle_launcher: Rc<dyn Fn()>,
    on_open_widgets: Rc<dyn Fn()>,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("MiauShell Desktop")
        .decorated(false)
        .build();
    win.set_hide_on_close(true);
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        if let Some(m) = monitor {
            win.set_monitor(Some(m));
        }
        // KWin 6 classifies layer-shell namespace "desktop" as WindowType::Desktop
        win.set_namespace(Some("desktop"));
        win.set_layer(Layer::Background);
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    // Dedicated transparent Layer::Bottom window for Desktop Widgets so they sit cleanly
    // ABOVE the Layer::Background wallpaper (allowing KWin's GPU shader to refract the
    // full-resolution wallpaper at 60/120 FPS!) and BELOW all normal application windows!
    let widgets_win = gtk4::Window::builder()
        .application(app)
        .title("MiauShell Widgets")
        .decorated(false)
        .build();
    widgets_win.set_hide_on_close(true);
    widgets_win.add_css_class("transparent-window");
    if gtk4_layer_shell::is_supported() {
        widgets_win.init_layer_shell();
        if let Some(m) = monitor {
            widgets_win.set_monitor(Some(m));
        }
        widgets_win.set_namespace(Some("miau-widgets"));
        widgets_win.set_layer(Layer::Bottom);
        widgets_win.set_anchor(Edge::Top, true);
        widgets_win.set_anchor(Edge::Bottom, true);
        widgets_win.set_anchor(Edge::Left, true);
        widgets_win.set_anchor(Edge::Right, true);
        widgets_win.set_exclusive_zone(-1);
        widgets_win.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    // 1. Fullscreen GPU-direct Wallpaper surface via gtk4::Picture (ZERO 4 MiB Cairo surface,
    //    ZERO 3 MiB duplicate copy — shares `BackdropPyramid.sharp`'s `glib::Bytes` directly!)
    let wall_pic = gtk4::Picture::new();
    wall_pic.set_hexpand(true);
    wall_pic.set_vexpand(true);
    wall_pic.set_can_shrink(true);
    wall_pic.set_content_fit(gtk4::ContentFit::Fill);
    let last_wall_ver = Rc::new(Cell::new(0u64));

    // 2. Draggable desktop widgets canvas (inside Layer::Bottom `widgets_win`)
    let canvas = gtk4::Fixed::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    // Files of the desktop folder. They live with the wallpaper: a widget that changes every second
    // redraws its whole window, and they would be drawn again with it
    let icons = DesktopIcons::new(state.clone(), ctx_menu.clone(), notifs);
    let ground = gtk4::Overlay::new();
    ground.set_child(Some(&wall_pic));
    ground.add_overlay(icons.layer());

    // 3. Left-click on empty desktop dismisses any open context menu
    let surfaces: [gtk4::Widget; 2] = [canvas.clone().upcast(), ground.clone().upcast()];
    for surface in &surfaces {
        let left_click = gtk4::GestureClick::new();
        left_click.set_button(1);
        let menu_h = ctx_menu.clone();
        left_click.connect_pressed(move |_, _, _, _| {
            menu_h.hide();
        });
        surface.add_controller(left_click);
    }

    // 4. Right-click desktop context menu (PlasmaShell style + Liquid Glass!)
    for surface in &surfaces {
        let right_click = gtk4::GestureClick::new();
        right_click.set_button(3);
        let menu_d = ctx_menu.clone();
        let win_p = win.clone();
        let st_p = state.clone();
        let cb_widgets = on_open_widgets.clone();
        let cb_settings = on_open_settings.clone();
        let cb_launcher = on_toggle_launcher.clone();
        let icons = icons.clone();
        right_click.connect_pressed(move |_, _, x, y| {
            let mut entries = vec![
                ContextMenuEntry::Header {
                    icon: "user-desktop".into(),
                    title: "Escritorio".into(),
                    subtitle: Some("MiauShell Liquid Glass".into()),
                },
                ContextMenuEntry::Separator,
            ];
            if icons.is_on() {
                for (icon, label, run) in [
                    ("folder-new", "Carpeta nueva", DesktopIcons::new_folder as fn(&DesktopIcons)),
                    ("edit-paste", "Pegar", DesktopIcons::paste),
                    ("view-grid", "Alinear a la cuadrícula", DesktopIcons::align_all),
                    ("folder-open", "Abrir la carpeta del escritorio", DesktopIcons::open_folder),
                ] {
                    let icons = icons.clone();
                    entries.push(item(icon, label, move || run(&icons)));
                }
                let icons = icons.clone();
                entries.push(ContextMenuEntry::Submenu {
                    icon: "view-sort".into(),
                    label: "Ordenar por…".into(),
                    on_click: Box::new(move || icons.sort_menu()),
                });
                entries.push(ContextMenuEntry::Separator);
            }
            entries.extend([
                ContextMenuEntry::Action {
                    icon: "list-add".into(),
                    label: "Agregar widgets (KDE / Apps / Cristal)...".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_widgets.clone();
                        Box::new(move || cb())
                    },
                },
                ContextMenuEntry::Action {
                    icon: "preferences-desktop-wallpaper".into(),
                    label: "Cambiar fondo de pantalla...".into(),
                    destructive: false,
                    on_click: {
                        let win_f = win_p.clone();
                        let st_f = st_p.clone();
                        Box::new(move || {
                            let dialog = gtk4::FileDialog::builder()
                                .title("Elegir fondo de pantalla")
                                .build();
                            let st2 = st_f.clone();
                            dialog.open(Some(&win_f), gtk4::gio::Cancellable::NONE, move |res| {
                                if let Ok(file) = res {
                                    if let Some(path) = file.path() {
                                        {
                                            let mut s = st2.borrow_mut();
                                            s.config.custom_wallpaper =
                                                Some(path.to_string_lossy().to_string());
                                            s.config.save();
                                            s.reload_wallpaper();
                                        }
                                        notify_visual_change(&st2);
                                    }
                                }
                            });
                        })
                    },
                },
            ]);
            if st_p.borrow().config.wallpaper_slides.is_some() {
                let st = st_p.clone();
                entries.push(item("media-skip-forward", "Siguiente fondo", move || crate::slides::next(&st)));
            }
            {
                let app = win_p.application();
                entries.push(item("video-display", "Pantallas…", move || {
                    if let Some(app) = &app {
                        app.activate_action("panel", Some(&"screens".to_variant()));
                    }
                }));
            }
            entries.extend([
                ContextMenuEntry::Action {
                    icon: "start-here-kde".into(),
                    label: "Abrir aplicaciones".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_launcher.clone();
                        Box::new(move || cb())
                    },
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "configure".into(),
                    label: "Configurar Cristal Líquido y Barra...".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_settings.clone();
                        Box::new(move || cb())
                    },
                },
                ContextMenuEntry::Action {
                    icon: "view-refresh".into(),
                    label: "Recargar tema de iconos KDE".into(),
                    destructive: false,
                    on_click: {
                        let st_r = st_p.clone();
                        Box::new(move || {
                            st_r.borrow_mut().reload_kde_icons();
                            notify_layout_change(&st_r);
                            notify_widgets_change(&st_r);
                        })
                    },
                },
            ]);
            menu_d.show_at(x as i32, y as i32, false, entries);
        });
        surface.add_controller(right_click);
    }

    // Rebuild all desktop widgets on canvas + registry for VSync GPU 60 FPS bubble drag physics!
    let widget_items: Rc<RefCell<Vec<DesktopWidgetItem>>> = Rc::new(RefCell::new(Vec::new()));
    // The window of the widgets covers the screen: outside of them, the pointer belongs to the icons
    let let_through: Rc<dyn Fn()> = {
        let (items, win) = (widget_items.clone(), widgets_win.clone());
        Rc::new(move || {
            let Some(surface) = win.surface() else {
                return;
            };
            let region = gtk4::cairo::Region::create();
            for it in items.borrow().iter() {
                let (x, y) = *it.pos.borrow();
                let _ = region.union_rectangle(&gtk4::cairo::RectangleInt::new(x as i32, y as i32, it.w as i32, it.h as i32));
            }
            surface.set_input_region(Some(&region));
        })
    };
    {
        let let_through = let_through.clone();
        widgets_win.connect_map(move |_| let_through());
    }
    let bubble_state: Rc<RefCell<Option<BubbleDragState>>> = Rc::new(RefCell::new(None));

    // Stationary GestureDrag on `canvas` (NEVER moves -> 1:1 smooth tracking, ZERO jitter!)
    // Uses native GPU `Fixed::set_child_transform` + VSync `add_tick_callback`:
    // ZERO CSS invalidation, ZERO re-layout, ZERO box-shadow blur re-raster -> locked 60 FPS!
    {
        let drag = gtk4::GestureDrag::new();
        drag.set_button(1);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);

        // Begin: hit-test widgets top-to-bottom without blocking buttons/close/notes until dragged >= 6px
        {
            let items_b = widget_items.clone();
            let bs_b = bubble_state.clone();
            let canvas_b = canvas.clone();
            let menu_b = ctx_menu.clone();
            let st_b = state.clone();
            let drag_serial = Cell::new(0u64);
            let through_b = let_through.clone();
            drag.connect_drag_begin(move |g, x, y| {
                menu_b.hide();
                // Commit any previous settling bubble cleanly before picking a new one
                let prev = bs_b.borrow_mut().take();
                if let Some(prev) = prev {
                    canvas_b.move_(&prev.overlay, prev.cur_x, prev.cur_y);
                    if prev.engaged {
                        // Its tick loop will not get to settle: save where it was left
                        crate::kwin_glass_bridge::update_desktop_widget_slot(
                            prev.widget_idx,
                            prev.cur_x as f32,
                            prev.cur_y as f32,
                            prev.w as f32,
                            prev.h as f32,
                            prev.radius,
                            1.0,
                            1.0,
                            0.0,
                        );
                        st_b.borrow_mut()
                            .move_desktop_widget(&prev.widget_id, prev.cur_x, prev.cur_y);
                    }
                    *prev.pos.borrow_mut() = (prev.cur_x, prev.cur_y);
                    through_b();
                    prev.overlay.remove_css_class("desktop-widget-bubble");
                    prev.dragging_flag.set(false);
                    prev.glass.queue_draw();
                }

                let items = items_b.borrow();
                let mut picked: Option<(usize, f64, f64, &DesktopWidgetItem)> = None;
                for (idx, it) in items.iter().enumerate().rev() {
                    let (px, py) = *it.pos.borrow();
                    if x >= px && x <= px + it.w && y >= py && y <= py + it.h {
                        // Don't hijack clicks on the top-right close button `×`
                        if x >= px + it.w - 34.0 && y <= py + 34.0 {
                            g.set_state(gtk4::EventSequenceState::Denied);
                            return;
                        }
                        // For Note widgets, let clicks in the text body edit text; drag from top bar (42px)
                        if it.is_note && y > py + 42.0 {
                            g.set_state(gtk4::EventSequenceState::Denied);
                            return;
                        }
                        picked = Some((idx, px, py, it));
                        break;
                    }
                }

                if let Some((idx, px, py, it)) = picked {
                    drag_serial.set(drag_serial.get().wrapping_add(1));
                    *bs_b.borrow_mut() = Some(BubbleDragState {
                        widget_idx: idx,
                        widget_id: it.id.clone(),
                        w: it.w,
                        h: it.h,
                        radius: it.radius,
                        overlay: it.overlay.clone(),
                        glass: it.glass.clone(),
                        pos: it.pos.clone(),
                        dragging_flag: it.dragging_flag.clone(),
                        start_x: px,
                        start_y: py,
                        cur_x: px,
                        cur_y: py,
                        target_x: px,
                        target_y: py,
                        vel_x: 0.0,
                        vel_y: 0.0,
                        sx: 1.0,
                        sy: 1.0,
                        rot: 0.0,
                        vsx: 0.0,
                        vsy: 0.0,
                        vrot: 0.0,
                        holding: true,
                        engaged: false,
                        anim_running: false,
                        serial: drag_serial.get(),
                        last_frame_us: 0,
                        last_glass_draw: Instant::now(),
                    });
                } else {
                    g.set_state(gtk4::EventSequenceState::Denied);
                }
            });
        }

        // Update: engage after 6px drag threshold -> claim gesture, lift bubble, start VSync GPU loop!
        {
            let bs_u = bubble_state.clone();
            let canvas_u = canvas.clone();
            let st_u = state.clone();
            let icons_u = icons.clone();
            let through_u = let_through.clone();
            drag.connect_drag_update(move |g, ox, oy| {
                let mut should_claim = false;
                let mut should_start_loop = false;
                let serial;
                {
                    let Ok(mut guard) = bs_u.try_borrow_mut() else {
                        return;
                    };
                    let Some(bs) = guard.as_mut() else {
                        return;
                    };
                    if !bs.engaged {
                        if ox.hypot(oy) < 6.0 {
                            return;
                        }
                        bs.engaged = true;
                        should_claim = true;
                        bs.dragging_flag.set(true);
                        bs.overlay.add_css_class("desktop-widget-bubble");
                        // Initial bubble-lift pop impulse!
                        bs.vsx = 0.032;
                        bs.vsy = 0.032;
                    }

                    let (sw, sh, dock_res) = {
                        let st = st_u.borrow();
                        (
                            st.screen_w as f64,
                            st.screen_h as f64,
                            st.dock_reserved_bottom as f64,
                        )
                    };
                    let max_x = (sw - bs.w - 8.0).max(8.0);
                    let max_y = (sh - dock_res.min(84.0) - bs.h - 6.0).max(8.0);
                    bs.target_x = (bs.start_x + ox).clamp(8.0, max_x);
                    bs.target_y = (bs.start_y + oy).clamp(8.0, max_y);

                    serial = bs.serial;
                    if !bs.anim_running {
                        bs.anim_running = true;
                        bs.last_frame_us = 0;
                        should_start_loop = true;
                    }
                }

                if should_claim {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                }

                if should_start_loop {
                    let bs_loop = bs_u.clone();
                    let st_loop = st_u.clone();
                    let icons_loop = icons_u.clone();
                    let through_loop = through_u.clone();
                    // VSync-locked frame clock callback -> silky 60/120 FPS with pure GPU GskTransform!
                    canvas_u.add_tick_callback(move |canvas_ref, clock| {
                        let mut finished_info: Option<(String, f64, f64)> = None;
                        {
                            let mut guard = bs_loop.borrow_mut();
                            let Some(bs) = guard.as_mut().filter(|b| b.serial == serial) else {
                                return glib::ControlFlow::Break;
                            };

                            let now_us = clock.frame_time();
                            let dt_scale = if bs.last_frame_us > 0 && now_us > bs.last_frame_us {
                                (((now_us - bs.last_frame_us) as f64) / 16_666.7).clamp(0.4, 2.2)
                            } else {
                                1.0
                            };
                            bs.last_frame_us = now_us;

                            // Smooth bubble follow + frame-rate-independent velocity
                            let base_follow: f64 = if bs.holding { 0.44 } else { 0.25 };
                            let follow = 1.0 - (1.0 - base_follow).powf(dt_scale);
                            let next_x = bs.cur_x + (bs.target_x - bs.cur_x) * follow;
                            let next_y = bs.cur_y + (bs.target_y - bs.cur_y) * follow;
                            let dx = (next_x - bs.cur_x) / dt_scale;
                            let dy = (next_y - bs.cur_y) / dt_scale;
                            bs.vel_x = bs.vel_x * 0.45 + dx * 0.55;
                            bs.vel_y = bs.vel_y * 0.45 + dy * 0.55;
                            bs.cur_x = next_x;
                            bs.cur_y = next_y;

                            // Volume-preserving soap-bubble squash & stretch + gentle directional tilt!
                            let (goal_sx, goal_sy, goal_rot) = if bs.holding {
                                let vx = bs.vel_x.abs();
                                let vy = bs.vel_y.abs();
                                let stretch_x = (vx * 0.0058 - vy * 0.0036).clamp(-0.10, 0.14);
                                let stretch_y = (vy * 0.0058 - vx * 0.0036).clamp(-0.10, 0.14);
                                let tilt = (bs.vel_x * 0.26).clamp(-6.5, 6.5);
                                (1.045 + stretch_x, 1.045 + stretch_y, tilt)
                            } else {
                                (1.0, 1.0, 0.0)
                            };

                            // Under-damped spring-damper for organic jelly bubble wobble!
                            let stiffness = if bs.holding { 0.28 } else { 0.23 };
                            let base_damp: f64 = if bs.holding { 0.68 } else { 0.72 };
                            let damping = base_damp.powf(dt_scale);
                            bs.vsx = (bs.vsx + (goal_sx - bs.sx) * stiffness * dt_scale) * damping;
                            bs.vsy = (bs.vsy + (goal_sy - bs.sy) * stiffness * dt_scale) * damping;
                            bs.vrot = (bs.vrot + (goal_rot - bs.rot) * stiffness * dt_scale) * damping;
                            bs.sx = (bs.sx + bs.vsx * dt_scale).clamp(0.86, 1.20);
                            bs.sy = (bs.sy + bs.vsy * dt_scale).clamp(0.86, 1.20);
                            bs.rot = (bs.rot + bs.vrot * dt_scale).clamp(-9.0, 9.0);

                            *bs.pos.borrow_mut() = (bs.cur_x, bs.cur_y);

                            // PURE GPU MATRIX TRANSFORM (ZERO layout, ZERO CSS cascade, ~0.02 ms/frame!)
                            // Note: GtkFixed::move_ sets the same child transform to translate(x, y),
                            // so we pass absolute (cur_x, cur_y) + center-pivot rotate/scale directly!
                            let tx = bs.cur_x as f32;
                            let ty = bs.cur_y as f32;
                            let hw = (bs.w * 0.5) as f32;
                            let hh = (bs.h * 0.5) as f32;
                            let xform = gtk4::gsk::Transform::new()
                                .translate(&gtk4::graphene::Point::new(tx + hw, ty + hh))
                                .rotate(bs.rot as f32)
                                .scale(bs.sx as f32, bs.sy as f32)
                                .translate(&gtk4::graphene::Point::new(-hw, -hh));
                            canvas_ref.set_child_transform(&bs.overlay, Some(&xform));

                            if crate::kwin_glass_bridge::is_kwin_gpu_active() {
                                // Real-time 60/120 FPS native KWin GPU refraction (150 ns SHM write, 0% CPU!)
                                crate::kwin_glass_bridge::update_desktop_widget_slot(
                                    bs.widget_idx,
                                    bs.cur_x as f32,
                                    bs.cur_y as f32,
                                    bs.w as f32,
                                    bs.h as f32,
                                    bs.radius,
                                    bs.sx as f32,
                                    bs.sy as f32,
                                    bs.rot as f32,
                                );
                            } else {
                                // Fallback: CPU refraction throttled to ~55ms at 0.35x scale
                                let now = Instant::now();
                                if now.duration_since(bs.last_glass_draw) >= Duration::from_millis(55)
                                {
                                    bs.last_glass_draw = now;
                                    bs.glass.queue_draw();
                                }
                            }

                            if !bs.holding {
                                let pos_settled = (bs.target_x - bs.cur_x).abs() < 0.35
                                    && (bs.target_y - bs.cur_y).abs() < 0.35;
                                let scale_settled = (bs.sx - 1.0).abs() < 0.0025
                                    && (bs.sy - 1.0).abs() < 0.0025
                                    && bs.vsx.abs() < 0.002
                                    && bs.vsy.abs() < 0.002
                                    && bs.rot.abs() < 0.08
                                    && bs.vrot.abs() < 0.08;
                                if pos_settled && scale_settled {
                                    bs.cur_x = bs.target_x;
                                    bs.cur_y = bs.target_y;
                                    *bs.pos.borrow_mut() = (bs.cur_x, bs.cur_y);
                                    canvas_ref.move_(&bs.overlay, bs.cur_x, bs.cur_y);
                                    crate::kwin_glass_bridge::update_desktop_widget_slot(
                                        bs.widget_idx,
                                        bs.cur_x as f32,
                                        bs.cur_y as f32,
                                        bs.w as f32,
                                        bs.h as f32,
                                        bs.radius,
                                        1.0,
                                        1.0,
                                        0.0,
                                    );
                                    bs.overlay.remove_css_class("desktop-widget-bubble");
                                    bs.dragging_flag.set(false);
                                    bs.glass.queue_draw();
                                    finished_info = Some((bs.widget_id.clone(), bs.cur_x, bs.cur_y));
                                }
                            }
                        }

                        if let Some((wid, nx, ny)) = finished_info {
                            *bs_loop.borrow_mut() = None;
                            st_loop.borrow_mut().move_desktop_widget(&wid, nx, ny);
                            icons_loop.arrange();
                            through_loop();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    });
                }
            });
        }

        // End: release with subtle bubble momentum + jelly bounce-back!
        {
            let bs_e = bubble_state.clone();
            let st_e = state.clone();
            drag.connect_drag_end(move |_, _, _| {
                let mut guard = bs_e.borrow_mut();
                let Some(bs) = guard.as_mut() else {
                    return;
                };
                if !bs.engaged {
                    *guard = None;
                    return;
                }
                bs.holding = false;
                let (sw, sh, dock_res) = {
                    let st = st_e.borrow();
                    (
                        st.screen_w as f64,
                        st.screen_h as f64,
                        st.dock_reserved_bottom as f64,
                    )
                };
                let max_x = (sw - bs.w - 8.0).max(8.0);
                let max_y = (sh - dock_res.min(84.0) - bs.h - 6.0).max(8.0);
                // Gentle bubble glide inertia on release
                bs.target_x = (bs.cur_x + bs.vel_x * 2.4).clamp(8.0, max_x);
                bs.target_y = (bs.cur_y + bs.vel_y * 2.4).clamp(8.0, max_y);
                // Subtle landing squash impulse for satisfying soap-bubble settle
                bs.vsx -= 0.022;
                bs.vsy += 0.022;
            });
        }

        canvas.add_controller(drag);
    }

    let rebuild_widgets: Rc<dyn Fn()> = {
        let state_w = state.clone();
        let icons_w = icons.clone();
        let through_w = let_through.clone();
        let canvas_c = canvas.clone();
        let items_c = widget_items.clone();
        let bs_c = bubble_state.clone();
        Rc::new(move || {
            *bs_c.borrow_mut() = None;
            for item in items_c.borrow_mut().drain(..) {
                canvas_c.remove(&item.overlay);
            }

            let widgets_list = state_w.borrow().config.desktop_widgets.clone();
            for wcfg in widgets_list {
                let item = build_single_desktop_widget(&wcfg, state_w.clone());
                canvas_c.put(&item.overlay, wcfg.x, wcfg.y);
                items_c.borrow_mut().push(item);
            }
            if state_w.borrow().config.desktop_enabled {
                publish_widget_rects(&items_c.borrow());
            }
            icons_w.arrange();
            through_w();
        })
    };

    rebuild_widgets();

    win.set_child(Some(&ground));
    widgets_win.set_child(Some(&canvas));

    // Register listeners
    {
        let wall_c = wall_pic.clone();
        let items_c = widget_items.clone();
        let win_c = win.clone();
        let wwin_c = widgets_win.clone();
        let st_c = state.clone();
        let lver_c = last_wall_ver;
        let rects_hidden = Cell::new(false);
        let icons_c = icons.clone();
        let on_vis = Rc::new(move || {
            let (dark, enabled, wver) = {
                let st = st_c.borrow();
                (st.config.dark, st.config.desktop_enabled, st.wallpaper_version)
            };
            win_c.set_visible(enabled);
            wwin_c.set_visible(enabled);
            icons_c.sync();
            if !enabled {
                wall_c.set_paintable(gtk4::gdk::Paintable::NONE);
                lver_c.set(0);
                crate::kwin_glass_bridge::set_desktop_widget_rects(&[]);
                rects_hidden.set(true);
                trim_heap();
                return;
            }
            if rects_hidden.replace(false) {
                publish_widget_rects(&items_c.borrow());
            }
            if dark {
                win_c.remove_css_class("light-glass-text");
                wwin_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
                wwin_c.add_css_class("light-glass-text");
            }
            if lver_c.get() != wver {
                let tex = st_c.borrow().backdrop.sharp.to_texture();
                wall_c.set_paintable(Some(&tex));
                lver_c.set(wver);
            }
            for it in items_c.borrow().iter() {
                if crate::kwin_glass_bridge::is_kwin_gpu_active() {
                    it.glass.clear_cache();
                }
                it.glass.queue_draw();
            }
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        let rebuild_again = rebuild_widgets.clone();
        st.on_widgets_change.push(rebuild_widgets);
        st.on_layout_change.push(Rc::new(move || icons.sync()));
        // The one of the weather asks again
        st.on_weather_change.push(rebuild_again);

        let win_m = win.clone();
        let wwin_m = widgets_win.clone();
        let st_m = state.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                let enabled = st_m.borrow().config.desktop_enabled;
                win_m.set_visible(false);
                wwin_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                wwin_m.set_monitor(Some(mon));
                if enabled {
                    win_m.present();
                    wwin_m.present();
                }
            }
        }));
    }

    if state.borrow().config.desktop_enabled {
        widgets_win.present();
    }

    win
}

/// Fullscreen Wayland Background wallpaper-only surface for any secondary monitor.
/// Each monitor has its own independent wallpaper and right-click menu to change it!
pub fn build_secondary_desktop(
    app: &gtk4::Application,
    state: SharedState,
    monitor: &gtk4::gdk::Monitor,
    connector: String,
    ctx_menu: GlassContextMenu,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title(&format!("MiauShell Desktop ({connector})"))
        .decorated(false)
        .build();
    win.set_hide_on_close(true);
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        win.set_monitor(Some(monitor));
        win.set_namespace(Some("desktop"));
        win.set_layer(Layer::Background);
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::None);
    }

    let mon_geom = monitor.geometry();
    let mon_w = mon_geom.width().max(640) as u32;
    let mon_h = mon_geom.height().max(480) as u32;

    // GPU-direct gtk4::Picture: ZERO 4 MiB Cairo surface, and when using the same wallpaper
    // as the primary monitor it shares `st.backdrop.sharp`'s glib::Bytes -> 0.0 MiB extra RAM!
    let wall_pic = gtk4::Picture::new();
    wall_pic.set_hexpand(true);
    wall_pic.set_vexpand(true);
    wall_pic.set_can_shrink(true);
    wall_pic.set_content_fit(gtk4::ContentFit::Cover);
    let last_wall_ver = Rc::new(Cell::new(0u64));

    // Right-click on secondary monitor wallpaper -> change this monitor's independent wallpaper!
    {
        let rc = gtk4::GestureClick::new();
        rc.set_button(3);
        let menu_d = ctx_menu.clone();
        let win_p = win.clone();
        let st_p = state.clone();
        let conn_p = connector.clone();
        let cb_settings = on_open_settings.clone();
        rc.connect_pressed(move |_, _, x, y| {
            let entries = vec![
                ContextMenuEntry::Header {
                    icon: "video-display".into(),
                    title: format!("Pantalla {conn_p}"),
                    subtitle: Some("Fondo independiente — MiauShell".into()),
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "preferences-desktop-wallpaper".into(),
                    label: format!("Cambiar fondo de {conn_p}..."),
                    destructive: false,
                    on_click: {
                        let wf = win_p.clone();
                        let sf = st_p.clone();
                        let cf = conn_p.clone();
                        Box::new(move || {
                            let dialog = gtk4::FileDialog::builder()
                                .title(&format!("Elegir fondo para {cf}"))
                                .build();
                            let s2 = sf.clone();
                            let c2 = cf.clone();
                            dialog.open(Some(&wf), gtk4::gio::Cancellable::NONE, move |res| {
                                if let Ok(file) = res {
                                    if let Some(path) = file.path() {
                                        s2.borrow_mut().set_monitor_wallpaper(
                                            &c2,
                                            Some(path.to_string_lossy().to_string()),
                                        );
                                        notify_visual_change(&s2);
                                    }
                                }
                            });
                        })
                    },
                },
                ContextMenuEntry::Action {
                    icon: "view-refresh".into(),
                    label: "Usar mismo fondo que pantalla principal".into(),
                    destructive: false,
                    on_click: {
                        let sf = st_p.clone();
                        let cf = conn_p.clone();
                        Box::new(move || {
                            sf.borrow_mut().set_monitor_wallpaper(&cf, None);
                            notify_visual_change(&sf);
                        })
                    },
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "configure".into(),
                    label: "Configurar pantallas y segunda barra...".into(),
                    destructive: false,
                    on_click: {
                        let cb = cb_settings.clone();
                        Box::new(move || cb())
                    },
                },
            ];
            menu_d.show_at(x as i32, y as i32, false, entries);
        });
        wall_pic.add_controller(rc);
    }

    win.set_child(Some(&wall_pic));

    // Update texture ONLY when wallpaper_version changes, and free texture if hidden / promoted to primary!
    {
        let wall_c = wall_pic.clone();
        let win_c = win.clone();
        let st_c = state.clone();
        let conn_c = connector.clone();
        let lver_c = last_wall_ver;
        let on_vis = Rc::new(move || {
            let (enabled, is_primary, wver, custom_override) = {
                let s = st_c.borrow();
                let ov = s
                    .config
                    .monitor_wallpapers
                    .get(&conn_c)
                    .filter(|p| !p.is_empty())
                    .cloned();
                (
                    s.config.desktop_enabled,
                    s.primary_connector.as_deref() == Some(conn_c.as_str()),
                    s.wallpaper_version,
                    ov,
                )
            };
            let show = enabled && !is_primary && crate::state::connector_is_live(&conn_c);
            if show {
                if lver_c.get() != wver {
                    let tex = if let Some(custom_p) = custom_override {
                        // Independent wallpaper: load sharp RGB only (no wasted soft/blur pyramid!)
                        let (sharp, _) =
                            crate::wallpaper::load_sharp_for_screen(mon_w, mon_h, Some(&custom_p));
                        rgb_buf_to_texture(sharp)
                    } else {
                        // Same wallpaper as primary: ZERO-COPY share of primary sharp glib::Bytes!
                        st_c.borrow().backdrop.sharp.to_texture()
                    };
                    wall_c.set_paintable(Some(&tex));
                    lver_c.set(wver);
                    trim_heap();
                }
                if !win_c.is_visible() {
                    win_c.present();
                }
            } else {
                win_c.set_visible(false);
                if lver_c.get() != 0 {
                    wall_c.set_paintable(gtk4::gdk::Paintable::NONE);
                    lver_c.set(0);
                    trim_heap();
                }
            }
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis.clone());
        st.on_secondary_change.push(on_vis);
    }

    win
}

/// Tells the KWin effect where to refract the wallpaper behind each widget.
fn publish_widget_rects(items: &[DesktopWidgetItem]) {
    let rects: Vec<_> = items
        .iter()
        .map(|it| {
            let (x, y) = *it.pos.borrow();
            crate::kwin_glass_bridge::MiauGlassRect {
                win_id: crate::kwin_glass_bridge::WIN_WIDGETS,
                surface_idx: 3,
                x: x as f32,
                y: y as f32,
                w: it.w as f32,
                h: it.h as f32,
                radius: it.radius,
                scale_x: 1.0,
                scale_y: 1.0,
                rot_deg: 0.0,
                alpha: 1.0,
                pad0: 0.0,
            }
        })
        .collect();
    crate::kwin_glass_bridge::set_desktop_widget_rects(&rects);
}

fn build_single_desktop_widget(
    cfg: &DesktopWidgetConfig,
    state: SharedState,
) -> DesktopWidgetItem {
    let overlay = gtk4::Overlay::new();
    overlay.add_css_class("desktop-widget-card");
    overlay.set_size_request(cfg.w, cfg.h);

    let pos = Rc::new(RefCell::new((cfg.x, cfg.y)));
    let dragging_flag = Rc::new(Cell::new(false));

    // GPU-direct Liquid Glass bubble background sampling exact (x, y) on the desktop wallpaper!
    // Uses `GlassSurface` (`WidgetImpl::snapshot` -> direct GPU texture quad, ZERO Cairo!)
    // and 0.35x fast scale during drag -> 60 FPS locked while bending the background, 1.0x crisp on settle!
    let glass = GlassSurface::new();
    glass.set_size_request(cfg.w, cfg.h);

    {
        let st_v = state.clone();
        let pos_v = pos.clone();
        let drag_v = dragging_flag.clone();
        let st_d = state.clone();
        let pos_d = pos.clone();
        let drag_d = dragging_flag.clone();
        let radius = if matches!(cfg.kind, DesktopWidgetKind::AppShortcut { .. }) {
            (cfg.w.min(cfg.h) as f32 * 0.36).clamp(28.0, 40.0)
        } else {
            (cfg.w.min(cfg.h) as f32 * 0.32).clamp(32.0, 46.0)
        };
        let key_of = |ver: u64, px: f64, py: f64, is_drag: bool, kwin_gpu: bool| -> u64 {
            let mut h = ver.wrapping_mul(0x9e3779b97f4a7c15);
            h ^= (px.round() as i32 as u64).wrapping_mul(0xbf58476d1ce4e5b9);
            h = h.rotate_left(17) ^ (py.round() as i32 as u64).wrapping_mul(0x94d049bb133111eb);
            h ^ (if is_drag { 1 } else { 0 }) ^ (if kwin_gpu { 2 } else { 0 })
        };
        glass.set_renderer(
            move || {
                let (px, py) = *pos_v.borrow();
                key_of(
                    st_v.borrow().visual_version,
                    px,
                    py,
                    drag_v.get(),
                    crate::kwin_glass_bridge::is_kwin_gpu_active(),
                )
            },
            move |width, height| {
                let (px, py) = *pos_d.borrow();
                let is_drag = drag_d.get();
                let kwin_gpu = crate::kwin_glass_bridge::is_kwin_gpu_active();
                let ver = st_d.borrow().visual_version;
                let k = key_of(ver, px, py, is_drag, kwin_gpu);
                if kwin_gpu {
                    // KWin's GPU shader refracts the full-res wallpaper behind this widget at 60/120 FPS!
                    return (k, None);
                }
                let tex = render_widget_glass(&st_d, px, py, width, height, radius, is_drag);
                (k, Some(tex))
            },
        );
    }

    // Content container with generous concentric padding inside the rounded bubble edges
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    content.set_margin_top(13);
    content.set_margin_bottom(13);
    content.set_margin_start(18);
    content.set_margin_end(18);

    // Top mini-bar with subtle close button
    let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let drag_lbl = gtk4::Label::new(Some(widget_header_label(&cfg.kind)));
    drag_lbl.add_css_class("desktop-widget-header");
    drag_lbl.set_halign(gtk4::Align::Start);
    drag_lbl.set_hexpand(true);
    top_row.append(&drag_lbl);

    let remove_btn = gtk4::Button::with_label("×");
    remove_btn.add_css_class("desktop-widget-close");
    // When the last window closes the keyboard comes here: Enter must not remove a widget
    remove_btn.set_focusable(false);
    remove_btn.set_tooltip_text(Some("Quitar del escritorio"));
    {
        let st_r = state.clone();
        let wid = cfg.id.clone();
        remove_btn.connect_clicked(move |_| {
            st_r.borrow_mut().remove_desktop_widget(&wid);
            notify_widgets_change(&st_r);
        });
    }
    top_row.append(&remove_btn);
    content.append(&top_row);

    // Body according to widget kind
    match &cfg.kind {
        DesktopWidgetKind::Clock => {
            let time_l = gtk4::Label::new(None);
            time_l.add_css_class("widget-clock-time");
            time_l.set_halign(gtk4::Align::Start);
            let date_l = gtk4::Label::new(None);
            date_l.add_css_class("widget-clock-date");
            date_l.set_halign(gtk4::Align::Start);
            content.append(&time_l);
            content.append(&date_l);

            let tl_w = time_l.downgrade();
            let dl_w = date_l.downgrade();
            let update_clock = move || -> bool {
                let (Some(tl), Some(dl)) = (tl_w.upgrade(), dl_w.upgrade()) else {
                    return false;
                };
                let now = Local::now();
                tl.set_text(&now.format("%H:%M").to_string());
                dl.set_text(&crate::calendar::long_date(now.date_naive()));
                true
            };
            update_clock();
            glib::timeout_add_seconds_local(1, move || {
                if update_clock() {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }

        DesktopWidgetKind::Weather => {
            let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            let icon = gtk4::Image::new();
            let degrees = gtk4::Label::new(None);
            degrees.add_css_class("widget-clock-time");
            line.append(&icon);
            line.append(&degrees);
            let words = gtk4::Label::new(Some("Consultando el clima…"));
            words.add_css_class("widget-clock-date");
            words.set_halign(gtk4::Align::Start);
            words.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            content.append(&line);
            content.append(&words);
            let (icon, degrees, words) = (icon.downgrade(), degrees.downgrade(), words.downgrade());
            let st = state.clone();
            let update = move || {
                let (icon, degrees, words) = (icon.clone(), degrees.clone(), words.clone());
                let alive = words.upgrade().is_some();
                let city = st.borrow().config.weather_city.clone();
                glib::spawn_future_local(async move {
                    let weather = match &city {
                        Some(c) => crate::weather::read(c.clone()).await,
                        None => None,
                    };
                    let (Some(icon), Some(degrees), Some(words)) = (icon.upgrade(), degrees.upgrade(), words.upgrade()) else {
                        return;
                    };
                    match (city, weather) {
                        (Some(c), Some(w)) => {
                            crate::icons::set_icon(&icon, w.icon(), 44);
                            degrees.set_text(&format!("{}°", w.now));
                            words.set_text(&format!("{} · {}", c.name, w.words()));
                        }
                        (None, _) => words.set_text("Elige tu ciudad en el calendario"),
                        (_, None) => words.set_text("Sin conexión con el clima"),
                    }
                });
                alive
            };
            update();
            glib::timeout_add_seconds_local(15 * 60, move || if update() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
        }

        DesktopWidgetKind::SystemMonitor => {
            let cpu_l = gtk4::Label::new(Some("CPU: --%"));
            cpu_l.add_css_class("widget-stat");
            cpu_l.set_halign(gtk4::Align::Start);
            let ram_l = gtk4::Label::new(Some("RAM: --"));
            ram_l.add_css_class("widget-stat");
            ram_l.set_halign(gtk4::Align::Start);
            let bat_l = gtk4::Label::new(Some("Batería: --"));
            bat_l.add_css_class("widget-stat");
            bat_l.set_halign(gtk4::Align::Start);
            content.append(&cpu_l);
            content.append(&ram_l);
            content.append(&bat_l);

            let prev_cpu = Rc::new(RefCell::new(read_cpu_totals()));
            let cpu_w = cpu_l.downgrade();
            let ram_w = ram_l.downgrade();
            let bat_w = bat_l.downgrade();
            let update_sys = move || -> bool {
                let (Some(cpu_l), Some(ram_l), Some(bat_l)) =
                    (cpu_w.upgrade(), ram_w.upgrade(), bat_w.upgrade())
                else {
                    return false;
                };
                let cur = read_cpu_totals();
                let old = *prev_cpu.borrow();
                *prev_cpu.borrow_mut() = cur;
                let dt = cur.0.saturating_sub(old.0);
                let di = cur.1.saturating_sub(old.1);
                let pct = if dt > 0 {
                    ((dt - di) as f32 / dt as f32 * 100.0).round() as u32
                } else {
                    0
                };
                cpu_l.set_text(&format!("CPU: {pct}%"));
                ram_l.set_text(&format!("RAM: {}", read_ram_summary()));
                bat_l.set_text(&format!("Batería: {}", read_battery_summary()));
                true
            };
            update_sys();
            glib::timeout_add_seconds_local(2, move || {
                if update_sys() {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }

        DesktopWidgetKind::MediaPlayer => {
            let track_l = gtk4::Label::new(Some("Sin reproducción"));
            track_l.add_css_class("widget-media-title");
            track_l.set_halign(gtk4::Align::Start);
            track_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            let artist_l = gtk4::Label::new(Some(""));
            artist_l.add_css_class("widget-media-artist");
            artist_l.set_halign(gtk4::Align::Start);
            artist_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let controls = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            controls.set_margin_top(4);
            let prev_b = gtk4::Button::from_icon_name("media-skip-backward-symbolic");
            let play_b = gtk4::Button::from_icon_name("media-playback-start-symbolic");
            let next_b = gtk4::Button::from_icon_name("media-skip-forward-symbolic");
            for b in [&prev_b, &play_b, &next_b] {
                b.add_css_class("launcher-pill-btn");
            }
            prev_b.connect_clicked(|_| run_playerctl("previous"));
            play_b.connect_clicked(|_| run_playerctl("play-pause"));
            next_b.connect_clicked(|_| run_playerctl("next"));
            controls.append(&prev_b);
            controls.append(&play_b);
            controls.append(&next_b);

            content.append(&track_l);
            content.append(&artist_l);
            content.append(&controls);

            let tl_w = track_l.downgrade();
            let al_w = artist_l.downgrade();
            let media_busy = Rc::new(Cell::new(false));
            let trigger_media_poll = move || -> bool {
                if tl_w.upgrade().is_none() || al_w.upgrade().is_none() {
                    return false;
                }
                if media_busy.get() {
                    return true;
                }
                media_busy.set(true);
                let busy_c = media_busy.clone();
                let tl_c = tl_w.clone();
                let al_c = al_w.clone();
                let (tx, rx) = std::sync::mpsc::channel::<Option<(String, String)>>();
                std::thread::spawn(move || {
                    let res = Command::new("playerctl")
                        .args(["metadata", "--format", "{{title}}\n{{artist}}"])
                        .stdin(Stdio::null())
                        .stderr(Stdio::null())
                        .output()
                        .ok()
                        .and_then(|o| {
                            if !o.status.success() {
                                return None;
                            }
                            let s = String::from_utf8_lossy(&o.stdout);
                            let mut lines = s.lines();
                            let t = lines.next().unwrap_or("").trim().to_string();
                            let a = lines.next().unwrap_or("").trim().to_string();
                            if t.is_empty() { None } else { Some((t, a)) }
                        });
                    let _ = tx.send(res);
                });
                glib::timeout_add_local(Duration::from_millis(40), move || match rx.try_recv() {
                    Ok(res) => {
                        busy_c.set(false);
                        if let (Some(tl), Some(al)) = (tl_c.upgrade(), al_c.upgrade()) {
                            if let Some((t, a)) = res {
                                tl.set_text(&t);
                                al.set_text(&a);
                            } else {
                                tl.set_text("Sin reproducción");
                                al.set_text("Inicia música o video");
                            }
                        }
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(_) => {
                        busy_c.set(false);
                        glib::ControlFlow::Break
                    }
                });
                true
            };
            trigger_media_poll();
            glib::timeout_add_seconds_local(2, move || {
                if trigger_media_poll() {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
        }

        DesktopWidgetKind::Note { text } => {
            let tv = gtk4::TextView::new();
            tv.add_css_class("widget-note-view");
            tv.set_wrap_mode(gtk4::WrapMode::WordChar);
            tv.set_vexpand(true);
            tv.buffer().set_text(text);
            let st_n = state.clone();
            let wid = cfg.id.clone();
            tv.buffer().connect_changed(move |buf| {
                let t = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
                st_n.borrow_mut().update_note_widget(&wid, t);
                schedule_config_save(&st_n);
            });
            let sc = gtk4::ScrolledWindow::builder()
                .vexpand(true)
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .child(&tv)
                .build();
            content.append(&sc);
        }

        DesktopWidgetKind::KdePlasmoid {
            plugin_id,
            title,
            icon,
        } => {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            row.set_valign(gtk4::Align::Center);
            row.set_vexpand(true);
            let img = make_app_icon(icon, 42);
            row.append(&img);

            let info_col = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            info_col.set_valign(gtk4::Align::Center);
            info_col.set_hexpand(true);
            let lbl = gtk4::Label::new(Some(title));
            lbl.add_css_class("widget-media-title");
            lbl.set_halign(gtk4::Align::Start);
            lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            info_col.append(&lbl);

            let open_btn = gtk4::Button::with_label("Abrir widget KDE");
            open_btn.add_css_class("launcher-pill-btn");
            open_btn.set_halign(gtk4::Align::Start);
            let pid = plugin_id.clone();
            open_btn.connect_clicked(move |_| {
                let p = pid.clone();
                std::thread::spawn(move || {
                    let ok = crate::state::user_command("systemd-run")
                        .args([
                            "--user",
                            "--scope",
                            "--quiet",
                            "--collect",
                            "--",
                            "sh",
                            "-c",
                            "setsid -f plasmawindowed \"$1\" >/dev/null 2>&1",
                            "_",
                            &p,
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    if !ok {
                        let _ = crate::state::user_command("sh")
                            .args([
                                "-c",
                                "setsid -f plasmawindowed \"$1\" >/dev/null 2>&1",
                                "_",
                                &p,
                            ])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                });
            });
            info_col.append(&open_btn);
            row.append(&info_col);
            content.append(&row);
        }

        DesktopWidgetKind::AppShortcut { app_id } => {
            let app_opt = state.borrow().app_by_id(app_id).cloned();
            if let Some(app_entry) = app_opt {
                let btn = gtk4::Button::new();
                btn.add_css_class("flat");
                btn.set_vexpand(true);
                let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                bx.set_halign(gtk4::Align::Center);
                bx.set_valign(gtk4::Align::Center);
                bx.append(&make_app_icon(&app_entry.icon, 44));
                let l = gtk4::Label::new(Some(&app_entry.name));
                l.add_css_class("app-tile-label");
                l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                l.set_max_width_chars(12);
                bx.append(&l);
                btn.set_child(Some(&bx));
                btn.connect_clicked(move |_| {
                    app_entry.launch();
                });
                content.append(&btn);
            } else {
                content.append(&gtk4::Label::new(Some(app_id)));
            }
        }
    }

    overlay.set_child(Some(&glass));
    overlay.add_overlay(&content);

    let widget_radius = if matches!(cfg.kind, DesktopWidgetKind::AppShortcut { .. }) {
        (cfg.w.min(cfg.h) as f32 * 0.36).clamp(28.0, 40.0)
    } else {
        (cfg.w.min(cfg.h) as f32 * 0.32).clamp(32.0, 46.0)
    };
    DesktopWidgetItem {
        id: cfg.id.clone(),
        w: cfg.w as f64,
        h: cfg.h as f64,
        radius: widget_radius,
        is_note: matches!(cfg.kind, DesktopWidgetKind::Note { .. }),
        overlay,
        glass,
        pos,
        dragging_flag,
    }
}

fn render_widget_glass(
    st_d: &SharedState,
    px: f64,
    py: f64,
    width: i32,
    height: i32,
    radius: f32,
    is_drag: bool,
) -> gtk4::gdk::MemoryTexture {
    let mut st = st_d.borrow_mut();
    let engine = st.config.glass_engine;
    let enabled = st.config.enabled;
    let dark = st.config.dark;
    let yosh = st.config.yoshuke.clone();
    let lg_type = st.config.type_for(Surface::Widgets).cloned();
    let veil = st.config.veil_rgba(GlassMaterial::Thin);
    let backdrop = st.backdrop.clone();
    let rendered = if enabled && engine == GlassEngine::Yoshuke123 {
        render_yoshuke_panel_scaled(
            &backdrop,
            px as f32,
            py as f32,
            width as u32,
            height as u32,
            radius,
            &yosh,
            veil,
            dark,
            1.0,
            if is_drag { 0.35 } else { 1.0 },
            &mut st.disp_cache,
        )
    } else if is_drag {
        render_liquid_panel_scaled(
            &backdrop,
            px as f32,
            py as f32,
            width as u32,
            height as u32,
            radius,
            lg_type.as_ref(),
            veil,
            1.0,
            0.35,
            &mut st.disp_cache,
        )
    } else {
        render_liquid_panel(
            &backdrop,
            px as f32,
            py as f32,
            width as u32,
            height as u32,
            radius,
            lg_type.as_ref(),
            veil,
            &mut st.disp_cache,
        )
    };
    drop(st);
    image_buf_to_texture(rendered)
}

fn widget_header_label(kind: &DesktopWidgetKind) -> &'static str {
    match kind {
        DesktopWidgetKind::Clock => "Reloj",
        DesktopWidgetKind::Weather => "Clima",
        DesktopWidgetKind::SystemMonitor => "Sistema",
        DesktopWidgetKind::MediaPlayer => "Multimedia",
        DesktopWidgetKind::Note { .. } => "Nota",
        DesktopWidgetKind::KdePlasmoid { .. } => "Widget KDE",
        DesktopWidgetKind::AppShortcut { .. } => "App",
    }
}

/// Interactive Widgets Gallery window: add native Liquid Glass widgets, KDE Plasmoids,
/// or any installed App shortcut onto the desktop!
pub fn build_widgets_gallery(app: &gtk4::Application, state: SharedState) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("Galería de Widgets — MiauShell")
        .default_width(600)
        .default_height(560)
        .build();

    win.connect_close_request(|w| {
        w.destroy();
        trim_heap();
        glib::Propagation::Stop
    });

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let title = gtk4::Label::new(Some("Widgets del Escritorio"));
    title.add_css_class("settings-title");
    title.set_halign(gtk4::Align::Start);
    root.append(&title);

    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);
    let switcher = gtk4::StackSwitcher::new();
    switcher.set_stack(Some(&stack));
    root.append(&switcher);

    // Tab 1: Native Liquid Glass Widgets
    let native_box = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    native_box.set_margin_top(10);
    let native_items: [(&str, &str, &str, DesktopWidgetKind, i32, i32); 5] = [
        (
            "Reloj Cristal Líquido",
            "Hora y fecha grande arrastrable sobre el escritorio",
            "preferences-system-time",
            DesktopWidgetKind::Clock,
            240,
            112,
        ),
        (
            "Clima",
            "Temperatura y cielo de tu ciudad (se elige en el calendario)",
            "weather-few-clouds",
            DesktopWidgetKind::Weather,
            260,
            126,
        ),
        (
            "Monitor del sistema",
            "CPU, memoria RAM y batería en tiempo real",
            "utilities-system-monitor",
            DesktopWidgetKind::SystemMonitor,
            240,
            126,
        ),
        (
            "Reproductor multimedia",
            "Controla música y video (MPRIS / playerctl)",
            "media-playback-start",
            DesktopWidgetKind::MediaPlayer,
            260,
            132,
        ),
        (
            "Nota rápida adhesiva",
            "Escribe notas persistentes con fondo de cristal",
            "knotes",
            DesktopWidgetKind::Note {
                text: "Escribe aquí tus notas...".into(),
            },
            250,
            160,
        ),
    ];

    for (name, desc, icon, kind, w, h) in native_items {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        row.set_margin_top(4);
        row.set_margin_bottom(4);
        row.append(&make_app_icon(icon, 36));
        let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        col.set_hexpand(true);
        let nl = gtk4::Label::new(Some(name));
        nl.set_halign(gtk4::Align::Start);
        nl.add_css_class("settings-sub");
        let dl = gtk4::Label::new(Some(desc));
        dl.set_halign(gtk4::Align::Start);
        dl.add_css_class("settings-subtext");
        col.append(&nl);
        col.append(&dl);
        row.append(&col);

        let add_b = gtk4::Button::with_label("＋ Agregar");
        add_b.add_css_class("chip-btn");
        let st_c = state.clone();
        let kind_c = kind.clone();
        add_b.connect_clicked(move |_| {
            st_c.borrow_mut()
                .add_desktop_widget(kind_c.clone(), w, h);
            notify_widgets_change(&st_c);
        });
        row.append(&add_b);
        native_box.append(&row);
    }
    stack.add_titled(&native_box, Some("native"), "Cristal Líquido");

    // Tab 2: KDE Plasmoids
    let kde_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    kde_tab.set_margin_top(8);
    let kde_search = gtk4::SearchEntry::new();
    kde_search.set_placeholder_text(Some("Buscar widgets de KDE Plasma (reloj, notas, CPU, clima...)"));
    kde_tab.append(&kde_search);

    let kde_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let kde_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&kde_list)
        .build();
    kde_tab.append(&kde_scroll);

    // Load KDE plasmoids lazily only while the Widgets Gallery is open (freed on close!)
    let cached_plasmoids = Rc::new(crate::plasmoids::scan_kde_plasmoids());

    let fill_kde = {
        let st_k = state.clone();
        let list_k = kde_list.clone();
        let pl_k = cached_plasmoids.clone();
        Rc::new(move |query: &str| {
            while let Some(c) = list_k.first_child() {
                list_k.remove(&c);
            }
            let q = query.trim().to_lowercase();
            for p in pl_k.iter() {
                if !q.is_empty()
                    && !p.name.to_lowercase().contains(&q)
                    && !p.plugin_id.to_lowercase().contains(&q)
                    && !p.description.to_lowercase().contains(&q)
                {
                    continue;
                }
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.set_margin_top(3);
                row.set_margin_bottom(3);
                row.append(&make_app_icon(&p.icon, 32));

                let col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                col.set_hexpand(true);
                let nl = gtk4::Label::new(Some(&p.name));
                nl.set_halign(gtk4::Align::Start);
                let dl = gtk4::Label::new(Some(&p.description));
                dl.set_halign(gtk4::Align::Start);
                dl.add_css_class("settings-subtext");
                dl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                col.append(&nl);
                col.append(&dl);
                row.append(&col);

                let open_now = gtk4::Button::with_label("Abrir");
                open_now.add_css_class("link-btn");
                let p_run = p.clone();
                open_now.connect_clicked(move |_| p_run.launch());
                row.append(&open_now);

                let pin_desk = gtk4::Button::with_label("＋ Escritorio");
                pin_desk.add_css_class("chip-btn");
                let st_a = st_k.clone();
                let p_add = p.clone();
                pin_desk.connect_clicked(move |_| {
                    st_a.borrow_mut().add_desktop_widget(
                        DesktopWidgetKind::KdePlasmoid {
                            plugin_id: p_add.plugin_id.clone(),
                            title: p_add.name.clone(),
                            icon: p_add.icon.clone(),
                        },
                        250,
                        108,
                    );
                    notify_widgets_change(&st_a);
                });
                row.append(&pin_desk);
                list_k.append(&row);
            }
        })
    };
    fill_kde("");
    {
        let fk = fill_kde.clone();
        kde_search.connect_search_changed(move |e| fk(&e.text()));
    }
    stack.add_titled(&kde_tab, Some("kde"), "Widgets de KDE");

    // Tab 3: App Shortcuts on Desktop
    let apps_tab = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    apps_tab.set_margin_top(8);
    let app_search = gtk4::SearchEntry::new();
    app_search.set_placeholder_text(Some("Buscar cualquier app para poner en el escritorio..."));
    apps_tab.append(&app_search);

    let apps_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let apps_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&apps_list)
        .build();
    apps_tab.append(&apps_scroll);

    let fill_apps = {
        let st_a = state.clone();
        let list_a = apps_list.clone();
        Rc::new(move |query: &str| {
            while let Some(c) = list_a.first_child() {
                list_a.remove(&c);
            }
            let s = st_a.borrow();
            let mut found = crate::app_search::search(&s.apps, query);
            found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            for a in found.iter().take(60).map(|(_, i)| &s.apps[*i]) {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.append(&make_app_icon(&a.icon, 30));
                let nl = gtk4::Label::new(Some(&a.name));
                nl.set_halign(gtk4::Align::Start);
                nl.set_hexpand(true);
                row.append(&nl);

                let add_b = gtk4::Button::with_label("＋ Escritorio");
                add_b.add_css_class("chip-btn");
                let st_p = st_a.clone();
                let aid = a.id.clone();
                add_b.connect_clicked(move |_| {
                    st_p.borrow_mut().add_desktop_widget(
                        DesktopWidgetKind::AppShortcut {
                            app_id: aid.clone(),
                        },
                        112,
                        118,
                    );
                    notify_widgets_change(&st_p);
                });
                row.append(&add_b);
                list_a.append(&row);
            }
        })
    };
    fill_apps("");
    {
        let fa = fill_apps.clone();
        app_search.connect_search_changed(move |e| fa(&e.text()));
    }
    stack.add_titled(&apps_tab, Some("apps"), "Otras Apps");

    root.append(&stack);
    win.set_child(Some(&root));
    win
}

// ------------------------------------------------------------------ system stats helpers

fn read_cpu_totals() -> (u64, u64) {
    use std::io::BufRead;
    if let Ok(file) = fs::File::open("/proc/stat") {
        let mut line = String::new();
        let mut reader = std::io::BufReader::new(file);
        if reader.read_line(&mut line).is_ok() {
            let nums: Vec<u64> = line
                .split_whitespace()
                .skip(1)
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 4 {
                let total: u64 = nums.iter().sum();
                let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
                return (total, idle);
            }
        }
    }
    (0, 0)
}

fn read_ram_summary() -> String {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return "--".into();
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    if total_kb == 0 {
        return "--".into();
    }
    let used_gb = (total_kb.saturating_sub(avail_kb)) as f64 / (1024.0 * 1024.0);
    let total_gb = total_kb as f64 / (1024.0 * 1024.0);
    format!("{used_gb:.1} / {total_gb:.1} GiB")
}

fn read_battery_summary() -> String {
    let dir = std::path::Path::new("/sys/class/power_supply");
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("BAT") {
                let cap = fs::read_to_string(e.path().join("capacity"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let status = fs::read_to_string(e.path().join("status"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !cap.is_empty() {
                    let st_es = match status.as_str() {
                        "Charging" => "cargando",
                        "Discharging" => "batería",
                        "Full" => "completa",
                        _ => "",
                    };
                    return if st_es.is_empty() {
                        format!("{cap}%")
                    } else {
                        format!("{cap}% ({st_es})")
                    };
                }
            }
        }
    }
    "AC".into()
}

fn run_playerctl(cmd: &str) {
    let arg = cmd.to_string();
    std::thread::spawn(move || {
        let _ = Command::new("playerctl")
            .arg(&arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}
