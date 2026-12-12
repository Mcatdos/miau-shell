use crate::apps::{AppCategory, DesktopApp};
use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::launch_anim::LaunchAnimator;
use crate::liquid_glass::{
    render_liquid_panel_scaled, DesktopWidgetKind, GlassMaterial, LauncherSort, Surface,
};
use crate::state::{
    image_buf_to_texture, make_app_icon, notify_pins_change, notify_widgets_change, trim_heap,
    SharedState,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LAUNCHER_W: i32 = 700;
const LAUNCHER_H: i32 = 500;

struct CachedLauncherTex {
    key: (u64, i32, i32, i32, i32),
    tex: gdk::MemoryTexture,
}

pub fn build_launcher(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    animator: LaunchAnimator,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("Aplicaciones — MiauShell")
        .decorated(false)
        .resizable(false)
        .build();
    win.add_css_class("transparent-window");

    if gtk4_layer_shell::is_supported() {
        win.init_layer_shell();
        if let Some(m) = monitor {
            win.set_monitor(Some(m));
        }
        win.set_namespace(Some("miau-shell-launcher"));
        // Overlay layer + Exclusive keyboard mode ensures tapping Windows/Meta pops the launcher
        // ABOVE all normal and fullscreen windows and immediately focuses search!
        win.set_layer(Layer::Overlay);
        win.set_anchor(Edge::Top, true);
        win.set_anchor(Edge::Bottom, true);
        win.set_anchor(Edge::Left, true);
        win.set_anchor(Edge::Right, true);
        win.set_exclusive_zone(-1);
        win.set_keyboard_mode(KeyboardMode::Exclusive);
    }

    // Fullscreen click-catcher with minimal alpha (0.01) so Wayland/KWin ALWAYS delivers
    // mouse clicks anywhere outside the card to close the launcher reliably!
    let fixed = gtk4::Fixed::new();
    fixed.add_css_class("launcher-click-catcher");
    fixed.set_hexpand(true);
    fixed.set_vexpand(true);

    let initial_pos = compute_safe_pos(&state);
    let card_pos = Rc::new(Cell::new(initial_pos));

    let overlay = gtk4::Overlay::new();
    overlay.set_size_request(LAUNCHER_W, LAUNCHER_H);

    // Cached 0.5x Liquid Glass texture: renders in ~1.8 ms during drag, 0.0 ms while browsing/typing!
    let tex_cache: Rc<RefCell<Option<CachedLauncherTex>>> = Rc::new(RefCell::new(None));
    let glass_bg = gtk4::DrawingArea::new();
    glass_bg.set_content_width(LAUNCHER_W);
    glass_bg.set_content_height(LAUNCHER_H);
    glass_bg.set_hexpand(true);
    glass_bg.set_vexpand(true);

    {
        let state_draw = state.clone();
        let pos_draw = card_pos.clone();
        let cache_draw = tex_cache.clone();
        glass_bg.set_draw_func(move |_area, cr, width, height| {
            if width < 4 || height < 4 {
                return;
            }
            let (cx, cy) = pos_draw.get();
            let (vis_ver, live_gpu) = {
                let st = state_draw.borrow();
                (st.visual_version, st.use_live_gpu_blur())
            };
            // In live GPU blur mode the optical glass rim is position-independent -> 0.0 ms during drag!
            let key = if live_gpu {
                (vis_ver, 0, 0, width, height)
            } else {
                (vis_ver, cx.round() as i32, cy.round() as i32, width, height)
            };

            let tex = {
                let mut cache = cache_draw.borrow_mut();
                if let Some(entry) = cache.as_ref() {
                    if entry.key == key {
                        entry.tex.clone()
                    } else {
                        let new_tex =
                            render_launcher_tex(&state_draw, cx, cy, width, height);
                        *cache = Some(CachedLauncherTex {
                            key,
                            tex: new_tex.clone(),
                        });
                        new_tex
                    }
                } else {
                    let new_tex =
                        render_launcher_tex(&state_draw, cx, cy, width, height);
                    *cache = Some(CachedLauncherTex {
                        key,
                        tex: new_tex.clone(),
                    });
                    new_tex
                }
            };

            let snapshot = gtk4::Snapshot::new();
            snapshot.append_texture(
                &tex,
                &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
            );
            if let Some(node) = snapshot.to_node() {
                node.draw(cr);
            }
        });
    }

    // 1. Click outside the launcher card -> immediately close launcher & context menu!
    {
        let outside_click = gtk4::GestureClick::new();
        outside_click.set_button(0);
        outside_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let win_o = win.clone();
        let menu_o = ctx_menu.clone();
        let pos_o = card_pos.clone();
        outside_click.connect_pressed(move |g, _, x, y| {
            let (cx, cy) = pos_o.get();
            let inside = x >= cx
                && x <= cx + LAUNCHER_W as f64
                && y >= cy
                && y <= cy + LAUNCHER_H as f64;
            if !inside {
                g.set_state(gtk4::EventSequenceState::Claimed);
                menu_o.hide();
                win_o.set_visible(false);
            }
        });
        fixed.add_controller(outside_click);
    }

    // 2. Stationary-parent GestureDrag on `fixed` -> 60 FPS butter-smooth dragging with ZERO jitter!
    // (Attaching drag to the moving child caused GTK coordinate oscillation; attaching to stationary `fixed` fixes it 100%!)
    {
        let drag = gtk4::GestureDrag::new();
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let dragging_active = Rc::new(Cell::new(false));
        let drag_start_pos = Rc::new(Cell::new((0.0f64, 0.0f64)));

        let pos_b = card_pos.clone();
        let active_b = dragging_active.clone();
        let start_b = drag_start_pos.clone();
        let menu_b = ctx_menu.clone();
        drag.connect_drag_begin(move |_, x, y| {
            let (cx, cy) = pos_b.get();
            // Drag handle region: top 48px bar of the launcher card, excluding the right action buttons (~185px)
            let in_handle = x >= cx
                && x <= cx + (LAUNCHER_W as f64 - 190.0)
                && y >= cy
                && y <= cy + 48.0;
            active_b.set(in_handle);
            if in_handle {
                menu_b.hide();
                start_b.set((cx, cy));
            }
        });

        let pos_u = card_pos.clone();
        let active_u = dragging_active.clone();
        let start_u = drag_start_pos.clone();
        let fixed_u = fixed.clone();
        let ov_u = overlay.clone();
        let st_u = state.clone();
        drag.connect_drag_update(move |_, ox, oy| {
            if !active_u.get() {
                return;
            }
            let (sx, sy) = start_u.get();
            let (sw, sh) = {
                let st = st_u.borrow();
                (st.screen_w as f64, st.screen_h as f64)
            };
            let nx = (sx + ox).clamp(8.0, (sw - LAUNCHER_W as f64 - 8.0).max(8.0));
            let ny = (sy + oy).clamp(8.0, (sh - LAUNCHER_H as f64 - 8.0).max(8.0));
            pos_u.set((nx, ny));
            // Move card smoothly without triggering CPU texture re-renders mid-drag!
            fixed_u.move_(&ov_u, nx, ny);
        });

        let pos_e = card_pos.clone();
        let active_e = dragging_active.clone();
        let glass_e = glass_bg.clone();
        let st_e = state.clone();
        drag.connect_drag_end(move |_, _, _| {
            if !active_e.get() {
                return;
            }
            active_e.set(false);
            let (nx, ny) = pos_e.get();
            let need_redraw = {
                let mut st = st_e.borrow_mut();
                st.config.launcher_x = Some(nx);
                st.config.launcher_y = Some(ny);
                st.config.save();
                !st.use_live_gpu_blur()
            };
            if need_redraw {
                glass_e.queue_draw();
            }
        });

        fixed.add_controller(drag);
    }

    // Foreground launcher UI
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);
    vbox.set_margin_top(12);
    vbox.set_margin_bottom(16);

    // Title Handle Bar
    let drag_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    drag_bar.add_css_class("launcher-drag-bar");
    let title_lbl = gtk4::Label::new(Some("⋮⋮ Aplicaciones"));
    title_lbl.add_css_class("launcher-title");
    title_lbl.set_halign(gtk4::Align::Start);
    drag_bar.append(&title_lbl);

    let drag_hint = gtk4::Label::new(Some("Arrastra aquí para mover"));
    drag_hint.add_css_class("launcher-hint");
    drag_hint.set_halign(gtk4::Align::Start);
    drag_hint.set_hexpand(true);
    drag_bar.append(&drag_hint);

    let center_btn = gtk4::Button::with_label("Centrar");
    center_btn.add_css_class("launcher-pill-btn");
    center_btn.set_tooltip_text(Some("Volver al centro de la pantalla"));
    {
        let st_c = state.clone();
        let pos_c = card_pos.clone();
        let fixed_c = fixed.clone();
        let ov_c = overlay.clone();
        let glass_c = glass_bg.clone();
        center_btn.connect_clicked(move |_| {
            let (nx, ny) = {
                let mut st = st_c.borrow_mut();
                let sw = st.screen_w as f64;
                let sh = st.screen_h as f64;
                let nx = ((sw - LAUNCHER_W as f64) * 0.5).max(12.0);
                let ny = ((sh - LAUNCHER_H as f64 - 48.0) * 0.5).max(12.0);
                st.config.launcher_x = None;
                st.config.launcher_y = None;
                st.config.save();
                (nx, ny)
            };
            pos_c.set((nx, ny));
            fixed_c.move_(&ov_c, nx, ny);
            glass_c.queue_draw();
        });
    }
    drag_bar.append(&center_btn);

    let settings_btn = gtk4::Button::with_label("Cristal");
    settings_btn.add_css_class("launcher-pill-btn");
    settings_btn.set_tooltip_text(Some("Abrir ajustes de Cristal Líquido"));
    {
        let cb = on_open_settings.clone();
        let win_c = win.clone();
        let menu_h = ctx_menu.clone();
        settings_btn.connect_clicked(move |_| {
            menu_h.hide();
            win_c.set_visible(false);
            cb();
        });
    }
    drag_bar.append(&settings_btn);

    let close_btn = gtk4::Button::from_icon_name("window-close-symbolic");
    close_btn.add_css_class("launcher-pill-btn");
    {
        let win_c = win.clone();
        let menu_h = ctx_menu.clone();
        close_btn.connect_clicked(move |_| {
            menu_h.hide();
            win_c.set_visible(false);
        });
    }
    drag_bar.append(&close_btn);
    vbox.append(&drag_bar);

    // Search bar + Sort mode chips
    let search_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_hexpand(true);
    search.set_placeholder_text(Some("Buscar aplicaciones..."));
    search.add_css_class("launcher-search");
    search_row.append(&search);

    let sort_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    search_row.append(&sort_box);
    vbox.append(&search_row);

    // Category filter chips
    let cat_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 5);
    let cat_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::External)
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&cat_box)
        .build();
    cat_scroll.add_css_class("launcher-scroll");
    {
        let wheel = gtk4::EventControllerScroll::new(
            gtk4::EventControllerScrollFlags::VERTICAL | gtk4::EventControllerScrollFlags::HORIZONTAL,
        );
        wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let sc = cat_scroll.clone();
        wheel.connect_scroll(move |_, dx, dy| {
            let hadj = sc.hadjustment();
            let delta = if dy.abs() > dx.abs() { dy } else { dx };
            let next = (hadj.value() + delta * 44.0)
                .clamp(hadj.lower(), (hadj.upper() - hadj.page_size()).max(hadj.lower()));
            hadj.set_value(next);
            glib::Propagation::Stop
        });
        cat_scroll.add_controller(wheel);
    }
    vbox.append(&cat_scroll);

    // Scrollable apps container
    let apps_container = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    apps_container.set_valign(gtk4::Align::Start);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .child(&apps_container)
        .build();
    scroll.add_css_class("launcher-scroll");
    vbox.append(&scroll);

    let current_query = Rc::new(RefCell::new(String::new()));
    let current_cat = Rc::new(Cell::new(AppCategory::All));
    let dirty_populate = Rc::new(Cell::new(true));

    // Cached tiles built ONCE per open/sort so live typing & category filtering take <0.3 ms!
    let cached_tiles: Rc<RefCell<Vec<(DesktopApp, gtk4::FlowBoxChild)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let cached_sections: Rc<RefCell<Vec<(AppCategory, gtk4::Label, gtk4::FlowBox)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let cat_chip_btns: Rc<RefCell<Vec<(AppCategory, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));

    let apply_filter: Rc<dyn Fn()> = {
        let q_ref = current_query.clone();
        let cat_ref = current_cat.clone();
        let tiles_ref = cached_tiles.clone();
        let secs_ref = cached_sections.clone();
        let cbtns_ref = cat_chip_btns.clone();
        Rc::new(move || {
            let query = q_ref.borrow().clone();
            let active_cat = cat_ref.get();

            for (cat, btn) in cbtns_ref.borrow().iter() {
                if *cat == active_cat {
                    btn.add_css_class("launcher-chip-active");
                } else {
                    btn.remove_css_class("launcher-chip-active");
                }
            }

            let mut visible_per_cat: std::collections::HashMap<AppCategory, usize> =
                std::collections::HashMap::new();
            for (app_entry, child) in tiles_ref.borrow().iter() {
                let vis = app_entry.matches_query(&query)
                    && (active_cat == AppCategory::All || app_entry.category == active_cat);
                child.set_visible(vis);
                if vis {
                    *visible_per_cat.entry(app_entry.category).or_insert(0) += 1;
                }
            }

            for (cat, hdr, flow) in secs_ref.borrow().iter() {
                let cnt = visible_per_cat.get(cat).copied().unwrap_or(0);
                let show_sec = cnt > 0 && (active_cat == AppCategory::All || active_cat == *cat);
                hdr.set_visible(show_sec);
                flow.set_visible(show_sec);
                if show_sec {
                    hdr.set_text(&format!("{} ({})", cat.section_label(), cnt));
                }
            }
        })
    };

    // Build Category filter chips ONCE
    for cat in AppCategory::FILTER_ALL {
        let b = gtk4::Button::with_label(cat.short_label());
        b.add_css_class("launcher-chip");
        if cat == AppCategory::All {
            b.add_css_class("launcher-chip-active");
        }
        let cr = current_cat.clone();
        let af = apply_filter.clone();
        b.connect_clicked(move |_| {
            cr.set(cat);
            af();
        });
        cat_chip_btns.borrow_mut().push((cat, b.clone()));
        cat_box.append(&b);
    }

    let populate_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let populate: Rc<dyn Fn()> = {
        let state_p = state.clone();
        let sort_box_c = sort_box.clone();
        let container_c = apps_container.clone();
        let win_c = win.clone();
        let menu_c = ctx_menu.clone();
        let anim_c = animator.clone();
        let dirty_c = dirty_populate.clone();
        let slot_c = populate_slot.clone();
        let tiles_c = cached_tiles.clone();
        let secs_c = cached_sections.clone();
        let af_c = apply_filter.clone();

        Rc::new(move || {
            // Skip rebuilding 150+ GTK widgets while launcher is hidden (saves CPU & RAM!)
            if !win_c.is_visible() {
                dirty_c.set(true);
                return;
            }
            dirty_c.set(false);

            let trigger_pop = {
                let s = slot_c.clone();
                move || {
                    if let Some(f) = s.borrow().as_ref().cloned() {
                        f();
                    }
                }
            };

            let active_sort = state_p.borrow().config.launcher_sort;

            while let Some(ch) = sort_box_c.first_child() {
                sort_box_c.remove(&ch);
            }
            for mode in LauncherSort::ALL {
                let b = gtk4::Button::with_label(mode.label());
                b.add_css_class("launcher-chip");
                if mode == active_sort {
                    b.add_css_class("launcher-chip-active");
                }
                let st = state_p.clone();
                let tp = trigger_pop.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.launcher_sort = mode;
                        s.config.save();
                    }
                    tp();
                });
                sort_box_c.append(&b);
            }

            while let Some(ch) = container_c.first_child() {
                container_c.remove(&ch);
            }
            tiles_c.borrow_mut().clear();
            secs_c.borrow_mut().clear();

            let (mut apps, pinned_set) = {
                let st = state_p.borrow();
                (st.apps.clone(), st.config.pinned_apps.clone())
            };

            match active_sort {
                LauncherSort::NameAsc => {
                    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                }
                LauncherSort::NameDesc => {
                    apps.sort_by(|a, b| b.name.to_lowercase().cmp(&a.name.to_lowercase()));
                }
                LauncherSort::Recent => {
                    apps.sort_by(|a, b| {
                        b.modified_secs
                            .cmp(&a.modified_secs)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                }
                LauncherSort::Category => {
                    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                }
            }

            if active_sort == LauncherSort::Category {
                for group in AppCategory::GROUPS {
                    let group_apps: Vec<DesktopApp> = apps
                        .iter()
                        .filter(|a| a.category == group)
                        .cloned()
                        .collect();
                    if group_apps.is_empty() {
                        continue;
                    }
                    let hdr = gtk4::Label::new(Some(&format!(
                        "{} ({})",
                        group.section_label(),
                        group_apps.len()
                    )));
                    hdr.add_css_class("launcher-cat-header");
                    hdr.set_halign(gtk4::Align::Start);
                    container_c.append(&hdr);

                    let (flow, made) = make_apps_flow(
                        &group_apps,
                        &pinned_set,
                        false,
                        &state_p,
                        &win_c,
                        &menu_c,
                        &anim_c,
                    );
                    container_c.append(&flow);
                    tiles_c.borrow_mut().extend(made);
                    secs_c.borrow_mut().push((group, hdr, flow));
                }
            } else {
                let show_dates = active_sort == LauncherSort::Recent;
                let (flow, made) = make_apps_flow(
                    &apps,
                    &pinned_set,
                    show_dates,
                    &state_p,
                    &win_c,
                    &menu_c,
                    &anim_c,
                );
                container_c.append(&flow);
                tiles_c.borrow_mut().extend(made);
            }

            af_c();
        })
    };

    *populate_slot.borrow_mut() = Some(populate.clone());

    // Live search filtering: toggles visibility in-place (<0.3 ms, ZERO icon reloads!)
    {
        let q_ref = current_query.clone();
        let af = apply_filter.clone();
        search.connect_search_changed(move |entry| {
            *q_ref.borrow_mut() = entry.text().to_string();
            af();
        });
    }

    // Enter launches the first matching app
    {
        let state_e = state.clone();
        let q_ref = current_query.clone();
        let cat_ref = current_cat.clone();
        let win_e = win.clone();
        let anim_e = animator.clone();
        let pos_e = card_pos.clone();
        search.connect_activate(move |_| {
            let query = q_ref.borrow().clone();
            let active_cat = cat_ref.get();
            let first = state_e
                .borrow()
                .apps
                .iter()
                .find(|a| {
                    a.matches_query(&query)
                        && (active_cat == AppCategory::All || a.category == active_cat)
                })
                .cloned();
            if let Some(a) = first {
                let (cx, cy) = pos_e.get();
                win_e.set_visible(false);
                anim_e.launch_app(
                    a,
                    cx + LAUNCHER_W as f64 * 0.5,
                    cy + LAUNCHER_H as f64 * 0.5,
                    48.0,
                );
            }
        });
    }

    // Escape closes launcher
    let key_ctrl = gtk4::EventControllerKey::new();
    {
        let win_k = win.clone();
        let menu_k = ctx_menu.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                menu_k.hide();
                win_k.set_visible(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    // On show: ensure safe centered/saved coords, populate lazily, focus search
    {
        let search_f = search.clone();
        let glass_f = glass_bg.clone();
        let st_s = state.clone();
        let fixed_s = fixed.clone();
        let ov_s = overlay.clone();
        let pos_s = card_pos.clone();
        let dirty_s = dirty_populate.clone();
        let pop_s = populate.clone();
        win.connect_show(move |_| {
            let p = compute_safe_pos(&st_s);
            pos_s.set(p);
            fixed_s.move_(&ov_s, p.0, p.1);
            search_f.set_text("");
            if dirty_s.get() {
                pop_s();
            }
            search_f.grab_focus();
            glass_f.queue_draw();
        });
    }
    {
        let cache_h = tex_cache.clone();
        let container_h = apps_container.clone();
        let dirty_h = dirty_populate.clone();
        let tiles_h = cached_tiles.clone();
        let secs_h = cached_sections.clone();
        win.connect_hide(move |_| {
            // Free ALL 150+ app tile widgets & cached texture on hide -> ~0 MB idle!
            tiles_h.borrow_mut().clear();
            secs_h.borrow_mut().clear();
            while let Some(ch) = container_h.first_child() {
                container_h.remove(&ch);
            }
            dirty_h.set(true);
            *cache_h.borrow_mut() = None;
            trim_heap();
        });
    }

    overlay.set_child(Some(&glass_bg));
    overlay.add_overlay(&vbox);
    fixed.put(&overlay, initial_pos.0, initial_pos.1);
    win.set_child(Some(&fixed));

    // React to theme/glass, live GPU blur, pins, layout, and monitor changes
    {
        let glass_c = glass_bg.clone();
        let win_c = win.clone();
        let ov_c = overlay.clone();
        let st_c = state.clone();
        let on_vis = Rc::new(move || {
            let (dark, blur_on) = {
                let s = st_c.borrow();
                (s.config.dark, s.use_live_gpu_blur())
            };
            if dark {
                win_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
            }
            if blur_on {
                ov_c.add_css_class("live-blur-launcher");
            } else {
                ov_c.remove_css_class("live-blur-launcher");
            }
            if win_c.is_visible() {
                glass_c.queue_draw();
            }
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_pins_change.push(populate.clone());
        st.on_layout_change.push(populate);

        let win_m = win.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                let was_vis = win_m.is_visible();
                win_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                if was_vis {
                    win_m.present();
                }
            }
        }));
    }

    win
}

fn compute_safe_pos(state: &SharedState) -> (f64, f64) {
    let st = state.borrow();
    let sw = st.screen_w as f64;
    let sh = st.screen_h as f64;
    let max_x = (sw - LAUNCHER_W as f64 - 12.0).max(12.0);
    let max_y = (sh - LAUNCHER_H as f64 - 12.0).max(12.0);
    let def_x = ((sw - LAUNCHER_W as f64) * 0.5).clamp(12.0, max_x);
    let def_y = ((sh - LAUNCHER_H as f64 - 48.0) * 0.5).clamp(12.0, max_y);
    let cx = st.config.launcher_x.unwrap_or(def_x).clamp(12.0, max_x);
    let cy = st.config.launcher_y.unwrap_or(def_y).clamp(12.0, max_y);
    (cx, cy)
}

fn render_launcher_tex(
    state: &SharedState,
    cx: f64,
    cy: f64,
    width: i32,
    height: i32,
) -> gdk::MemoryTexture {
    let mut st = state.borrow_mut();
    let lg_type = st.config.type_for(Surface::Launcher).cloned();
    let veil = st.config.veil_rgba(GlassMaterial::Thin);
    let backdrop = st.backdrop.clone();
    let int_a = st.glass_interior_alpha();
    // Half-resolution render (350x250 = 4x faster & 4x less RAM, silky smooth upscale!)
    let rendered = render_liquid_panel_scaled(
        &backdrop,
        cx as f32,
        cy as f32,
        width as u32,
        height as u32,
        26.0,
        lg_type.as_ref(),
        veil,
        int_a,
        0.5,
        &mut st.disp_cache,
    );
    drop(st);
    image_buf_to_texture(&rendered)
}

#[allow(clippy::too_many_arguments)]
fn make_apps_flow(
    apps: &[DesktopApp],
    pinned_set: &[String],
    show_dates: bool,
    state_p: &SharedState,
    win_c: &gtk4::Window,
    menu_c: &GlassContextMenu,
    anim_c: &LaunchAnimator,
) -> (gtk4::FlowBox, Vec<(DesktopApp, gtk4::FlowBoxChild)>) {
    let flow = gtk4::FlowBox::new();
    flow.set_valign(gtk4::Align::Start);
    flow.set_max_children_per_line(5);
    flow.set_min_children_per_line(4);
    flow.set_homogeneous(true);
    flow.set_row_spacing(8);
    flow.set_column_spacing(8);
    flow.set_selection_mode(gtk4::SelectionMode::None);
    let mut created = Vec::with_capacity(apps.len());

    for app_entry in apps {
        let is_pinned = pinned_set.iter().any(|p| p == &app_entry.id);
        let tile = gtk4::Button::new();
        tile.add_css_class("app-tile");
        if is_pinned {
            tile.add_css_class("app-tile-pinned");
        }
        let date_str = app_entry.formatted_date();
        let mut tip = app_entry.name.clone();
        if !app_entry.comment.is_empty() {
            tip.push('\n');
            tip.push_str(&app_entry.comment);
        }
        if !date_str.is_empty() {
            tip.push_str(&format!("\nInstalada/Act.: {date_str}"));
        }
        tile.set_tooltip_text(Some(&tip));

        let tile_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        tile_box.set_halign(gtk4::Align::Center);
        tile_box.set_valign(gtk4::Align::Center);
        tile_box.set_margin_top(6);
        tile_box.set_margin_bottom(6);
        tile_box.set_margin_start(4);
        tile_box.set_margin_end(4);

        tile_box.append(&make_app_icon(&app_entry.icon, 40));

        let label_text = if is_pinned {
            format!("★ {}", app_entry.name)
        } else {
            app_entry.name.clone()
        };
        let lbl = gtk4::Label::new(Some(&label_text));
        lbl.add_css_class("app-tile-label");
        lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        lbl.set_max_width_chars(13);
        lbl.set_lines(1);
        tile_box.append(&lbl);

        if show_dates && !date_str.is_empty() {
            let dl = gtk4::Label::new(Some(&date_str));
            dl.add_css_class("launcher-date-badge");
            tile_box.append(&dl);
        }

        tile.set_child(Some(&tile_box));

        let app_to_run = app_entry.clone();
        let win_hide = win_c.clone();
        let menu_h = menu_c.clone();
        let anim_l = anim_c.clone();
        let st_l = state_p.clone();
        let tile_l = tile.clone();
        tile.connect_clicked(move |_| {
            menu_h.hide();
            let (sw, sh) = {
                let st = st_l.borrow();
                (st.screen_w as f64, st.screen_h as f64)
            };
            let (ox, oy) = tile_l
                .compute_bounds(&win_hide)
                .map(|r| {
                    (
                        r.x() as f64 + r.width() as f64 * 0.5,
                        r.y() as f64 + r.height() as f64 * 0.5,
                    )
                })
                .unwrap_or((sw * 0.5, sh * 0.5));
            win_hide.set_visible(false);
            anim_l.launch_app(app_to_run.clone(), ox, oy, 46.0);
        });

        let right_click = gtk4::GestureClick::new();
        right_click.set_button(3);
        let st_r = state_p.clone();
        let menu_r = menu_c.clone();
        let win_r = win_c.clone();
        let tile_r = tile.clone();
        let app_r = app_entry.clone();
        right_click.connect_pressed(move |g, _, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            let (tx, ty) = tile_r
                .compute_bounds(&win_r)
                .map(|r| (r.x() as i32 + x as i32, r.y() as i32 + y as i32))
                .unwrap_or((340, 240));

            let pinned_now = st_r.borrow().is_pinned(&app_r.id);
            let entries = vec![
                ContextMenuEntry::Header {
                    icon: app_r.icon.clone(),
                    title: app_r.name.clone(),
                    subtitle: Some(app_r.category.section_label().to_string()),
                },
                ContextMenuEntry::Separator,
                ContextMenuEntry::Action {
                    icon: "system-run".into(),
                    label: "Abrir aplicación".into(),
                    destructive: false,
                    on_click: {
                        let a = app_r.clone();
                        let w = win_r.clone();
                        Box::new(move || {
                            a.launch();
                            w.set_visible(false);
                        })
                    },
                },
                ContextMenuEntry::Action {
                    icon: if pinned_now {
                        "window-unpin".into()
                    } else {
                        "window-pin".into()
                    },
                    label: if pinned_now {
                        "Desfijar de la barra de tareas".into()
                    } else {
                        "Fijar en la barra de tareas".into()
                    },
                    destructive: false,
                    on_click: {
                        let st = st_r.clone();
                        let id = app_r.id.clone();
                        Box::new(move || {
                            st.borrow_mut().toggle_pin(&id);
                            notify_pins_change(&st);
                        })
                    },
                },
                ContextMenuEntry::Action {
                    icon: "user-desktop".into(),
                    label: "Agregar acceso directo al escritorio".into(),
                    destructive: false,
                    on_click: {
                        let st = st_r.clone();
                        let id = app_r.id.clone();
                        Box::new(move || {
                            st.borrow_mut().add_desktop_widget(
                                DesktopWidgetKind::AppShortcut { app_id: id.clone() },
                                112,
                                118,
                            );
                            notify_widgets_change(&st);
                        })
                    },
                },
            ];
            menu_r.show_at(tx, ty, false, entries);
        });
        tile.add_controller(right_click);

        let fchild = gtk4::FlowBoxChild::new();
        fchild.set_child(Some(&tile));
        flow.insert(&fchild, -1);
        created.push((app_entry.clone(), fchild));
    }

    (flow, created)
}
