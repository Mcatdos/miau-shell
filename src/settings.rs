use crate::launch_anim::{evaluate_curve, LaunchAnimator};
use crate::liquid_glass::{
    blit_over, render_liquid_panel, AnimCurve, DispMapCache, DockSectionsConfig, GlassMaterial,
    LaunchColorMode, LaunchStyle, LgType, SectionMode, Surface, CLASSIC_ID,
};
use crate::plasma_import::{
    is_natsuki_pet_running, read_plasma_pinned_apps, trigger_natsuki_pirouette,
};
use crate::state::{
    notify_layout_change, notify_monitor_change, notify_pins_change, notify_secondary_change,
    notify_visual_change, notify_widgets_change, rgb_buf_to_texture, schedule_config_save,
    trim_heap, SharedState,
};
use crate::wallpaper::{paint_grid, paint_waves, scale_shared_buf, BackdropPyramid};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewBackdrop {
    Wallpaper,
    Grid,
    Waves,
}

impl PreviewBackdrop {
    const ALL: [PreviewBackdrop; 3] = [
        PreviewBackdrop::Wallpaper,
        PreviewBackdrop::Grid,
        PreviewBackdrop::Waves,
    ];

    fn label(&self) -> &'static str {
        match self {
            PreviewBackdrop::Wallpaper => "Mi fondo",
            PreviewBackdrop::Grid => "Rejilla",
            PreviewBackdrop::Waves => "Ondas",
        }
    }
}

#[derive(Clone)]
struct PreviewShape {
    cx: f32,
    cy: f32,
    w: u32,
    h: u32,
    r: f32,
}

struct PreviewState {
    backdrop_kind: PreviewBackdrop,
    cached_size: (u32, u32),
    cached_kind: PreviewBackdrop,
    cached_wall_label: String,
    pyramid: Option<BackdropPyramid>,
    shapes: Vec<PreviewShape>,
    dragging: Option<(usize, f32, f32)>,
    disp_cache: DispMapCache,
}

impl PreviewState {
    fn new() -> Self {
        Self {
            backdrop_kind: PreviewBackdrop::Waves,
            cached_size: (0, 0),
            cached_kind: PreviewBackdrop::Waves,
            cached_wall_label: String::new(),
            pyramid: None,
            shapes: Vec::new(),
            dragging: None,
            disp_cache: DispMapCache::default(),
        }
    }

    fn ensure_shapes(&mut self, w: f32, h: f32) {
        if self.shapes.is_empty() {
            // Exact 3 shapes from MiauLauncher's LiquidPreview.kt
            self.shapes = vec![
                PreviewShape {
                    cx: w * 0.34,
                    cy: h * 0.30,
                    w: 190,
                    h: 62,
                    r: -1.0,
                },
                PreviewShape {
                    cx: w * 0.80,
                    cy: h * 0.30,
                    w: 74,
                    h: 74,
                    r: 37.0,
                },
                PreviewShape {
                    cx: w * 0.50,
                    cy: h * 0.72,
                    w: 240,
                    h: 96,
                    r: 28.0,
                },
            ];
        }
    }

    fn ensure_backdrop(&mut self, w: u32, h: u32, state: &SharedState) -> &BackdropPyramid {
        let wall_label = state.borrow().backdrop.source_label.clone();
        let needs_rebuild = self.pyramid.is_none()
            || self.cached_size != (w, h)
            || self.cached_kind != self.backdrop_kind
            || (self.backdrop_kind == PreviewBackdrop::Wallpaper
                && self.cached_wall_label != wall_label);

        if needs_rebuild || self.pyramid.is_none() {
            let sharp = match self.backdrop_kind {
                PreviewBackdrop::Wallpaper => {
                    let st = state.borrow();
                    scale_shared_buf(&st.backdrop.sharp, w, h)
                }
                PreviewBackdrop::Grid => paint_grid(w, h),
                PreviewBackdrop::Waves => paint_waves(w, h),
            };
            self.cached_size = (w, h);
            self.cached_kind = self.backdrop_kind;
            self.cached_wall_label = wall_label.clone();
            return self
                .pyramid
                .insert(BackdropPyramid::from_sharp(sharp, wall_label));
        }
        self.pyramid.get_or_insert_with(|| {
            BackdropPyramid::from_sharp(paint_waves(w, h), wall_label)
        })
    }
}

pub fn build_settings_window(
    app: &gtk4::Application,
    state: SharedState,
    animator: LaunchAnimator,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("Cristal líquido — MiauShell")
        .default_width(540)
        .default_height(820)
        .build();
    win.add_css_class("settings-window");

    // Destroy on close to release all preview bitmaps and GTK widgets back to the OS!
    win.connect_close_request(|w| {
        w.destroy();
        trim_heap();
        gtk4::glib::Propagation::Stop
    });

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

    // Title
    let title = gtk4::Label::new(Some("Cristal líquido"));
    title.add_css_class("settings-title");
    title.set_halign(gtk4::Align::Start);
    title.set_margin_start(20);
    title.set_margin_end(20);
    title.set_margin_top(16);
    title.set_margin_bottom(8);
    root.append(&title);

    // Interactive Preview (fixed at top, exact parity with LiquidGlassActivity.kt)
    let editing_id: Rc<RefCell<String>> = {
        let initial = state
            .borrow()
            .config
            .type_for(Surface::Taskbar)
            .map(|t| t.id.clone())
            .unwrap_or_else(|| "liquid".to_string());
        Rc::new(RefCell::new(initial))
    };
    let preview_state = Rc::new(RefCell::new(PreviewState::new()));

    let preview_area = gtk4::DrawingArea::new();
    preview_area.set_content_height(250);
    preview_area.set_hexpand(true);
    preview_area.set_margin_start(16);
    preview_area.set_margin_end(16);
    preview_area.add_css_class("preview-frame");

    {
        let st_c = state.clone();
        let pv_c = preview_state.clone();
        let ed_c = editing_id.clone();
        preview_area.set_draw_func(move |_area, cr, width, height| {
            if width < 8 || height < 8 {
                return;
            }
            let w = width as u32;
            let h = height as u32;
            let mut pv = pv_c.borrow_mut();
            pv.ensure_shapes(width as f32, height as f32);
            let pyramid = pv.ensure_backdrop(w, h, &st_c).clone();

            let (lg_type, veil) = {
                let st = st_c.borrow();
                let id = ed_c.borrow().clone();
                let t = if st.config.enabled {
                    st.config.type_of(&id).cloned()
                } else {
                    None
                };
                (t, st.config.veil_rgba(GlassMaterial::Thin))
            };

            let mut frame = pyramid.sharp.to_rgb_buf();
            let shapes = pv.shapes.clone();
            for s in &shapes {
                let l = s.cx - (s.w as f32) * 0.5;
                let t = s.cy - (s.h as f32) * 0.5;
                let panel = render_liquid_panel(
                    &pyramid,
                    l,
                    t,
                    s.w,
                    s.h,
                    s.r,
                    lg_type.as_ref(),
                    veil,
                    &mut pv.disp_cache,
                );
                blit_over(&mut frame, &panel, l.round() as i32, t.round() as i32);
            }
            drop(pv);

            let tex = rgb_buf_to_texture(frame);
            let snap = gtk4::Snapshot::new();
            snap.append_texture(
                &tex,
                &gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
            );
            if let Some(node) = snap.to_node() {
                node.draw(cr);
            }
        });
    }

    // Mouse drag gesture for the 3 glass shapes
    let drag = gtk4::GestureDrag::new();
    {
        let pv_s = preview_state.clone();
        drag.connect_drag_begin(move |_, x, y| {
            let mut pv = pv_s.borrow_mut();
            let xf = x as f32;
            let yf = y as f32;
            let mut picked = None;
            for (i, s) in pv.shapes.iter().enumerate().rev() {
                if (xf - s.cx).abs() < (s.w as f32) * 0.5 && (yf - s.cy).abs() < (s.h as f32) * 0.5
                {
                    picked = Some((i, s.cx, s.cy));
                    break;
                }
            }
            if picked.is_none() {
                picked = pv
                    .shapes
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        let da = (xf - a.cx).hypot(yf - a.cy);
                        let db = (xf - b.cx).hypot(yf - b.cy);
                        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(i, s)| (i, s.cx, s.cy));
            }
            pv.dragging = picked;
        });
    }
    {
        let pv_u = preview_state.clone();
        let area_w = preview_area.downgrade();
        drag.connect_drag_update(move |_, ox, oy| {
            let Some(area_u) = area_w.upgrade() else {
                return;
            };
            let mut pv = pv_u.borrow_mut();
            let w = area_u.width().max(1) as f32;
            let h = area_u.height().max(1) as f32;
            if let Some((idx, start_cx, start_cy)) = pv.dragging {
                if let Some(shape) = pv.shapes.get_mut(idx) {
                    shape.cx = (start_cx + ox as f32).clamp(0.0, w);
                    shape.cy = (start_cy + oy as f32).clamp(0.0, h);
                }
                area_u.queue_draw();
            }
        });
    }
    {
        let pv_e = preview_state.clone();
        drag.connect_drag_end(move |_, _, _| {
            pv_e.borrow_mut().dragging = None;
        });
    }
    preview_area.add_controller(drag);
    root.append(&preview_area);

    let preview_hint = gtk4::Label::new(Some(
        "Arrastra las figuras para ver cómo doblan el fondo",
    ));
    preview_hint.add_css_class("settings-hint");
    preview_hint.set_margin_top(6);
    preview_hint.set_margin_bottom(8);
    root.append(&preview_hint);

    // Scrollable controls column
    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    col.set_margin_start(20);
    col.set_margin_end(20);
    col.set_margin_top(8);
    col.set_margin_bottom(28);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vscrollbar_policy(gtk4::PolicyType::Automatic)
        .vexpand(true)
        .child(&col)
        .build();
    root.append(&scroll);
    win.set_child(Some(&root));

    // Recursive rebuild closure using Weak reference to `rebuild_slot` + destroy cleanup
    // -> ZERO self-referencing Rc cycle, 100% of preview bitmaps & widgets freed on close!
    let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild: Rc<dyn Fn()> = {
        let col_c = col.clone();
        let state_c = state.clone();
        let pv_c = preview_state.clone();
        let area_c = preview_area.clone();
        let ed_c = editing_id.clone();
        let win_c = win.clone();
        let anim_c = animator.clone();
        let slot_w = Rc::downgrade(&rebuild_slot);

        Rc::new(move || {
            while let Some(child) = col_c.first_child() {
                col_c.remove(&child);
            }

            let trigger_rebuild = {
                let slot_w = slot_w.clone();
                move || {
                    if let Some(slot_rc) = slot_w.upgrade() {
                        if let Some(f) = slot_rc.borrow().as_ref().cloned() {
                            f();
                        }
                    }
                }
            };

            let (enabled, dark, wall_label, types_snapshot, current_type) = {
                let st = state_c.borrow();
                let mut cur_id = ed_c.borrow().clone();
                if st.config.type_of(&cur_id).is_none() {
                    cur_id = st
                        .config
                        .types
                        .first()
                        .map(|t| t.id.clone())
                        .unwrap_or_else(|| "liquid".into());
                    *ed_c.borrow_mut() = cur_id.clone();
                }
                let cur = st
                    .config
                    .type_of(&cur_id)
                    .cloned()
                    .unwrap_or_else(|| LgType::defaults()[0].clone());
                (
                    st.config.enabled,
                    st.config.dark,
                    st.backdrop.source_label.clone(),
                    st.config.types.clone(),
                    cur,
                )
            };

            // 1. Master switch: Activar cristal líquido
            let sw_row = make_switch_row("Activar cristal líquido", enabled, {
                let st = state_c.clone();
                let area = area_c.clone();
                let reb = trigger_rebuild.clone();
                move |on| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.enabled = on;
                        s.config.save();
                    }
                    notify_visual_change(&st);
                    area.queue_draw();
                    reb();
                }
            });
            col_c.append(&sw_row);

            // 2. Dark / Light veil switch
            let dark_row = make_switch_row("Modo oscuro (velo del cristal)", dark, {
                let st = state_c.clone();
                let area = area_c.clone();
                move |on| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.dark = on;
                        s.config.save();
                    }
                    notify_visual_change(&st);
                    area.queue_draw();
                }
            });
            col_c.append(&dark_row);

            // 2b. Live windows behind glass via native GTK 4.24 + KWin ext_background_effect_v1 (0 MB RAM, 60 FPS GPU!)
            let (live_on, live_alpha) = {
                let st = state_c.borrow();
                (
                    st.config.live_backdrop_enabled,
                    st.config.live_passthrough_alpha,
                )
            };
            col_c.append(&make_switch_row(
                "Desenfoque GPU en vivo de ventanas detrás (KWin · 0 MB RAM)",
                live_on,
                {
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.live_backdrop_enabled = on;
                            s.config.save();
                        }
                        notify_visual_change(&st);
                        reb();
                    }
                },
            ));
            if live_on {
                let cap_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                cap_row.set_margin_top(2);
                cap_row.set_margin_bottom(4);
                let cap_lbl = gtk4::Label::new(Some("Opacidad del tinte/refracción sobre el blur GPU"));
                cap_lbl.set_halign(gtk4::Align::Start);
                cap_lbl.set_hexpand(true);
                let cap_val = gtk4::Label::new(Some(&format!("{} %", (live_alpha * 100.0).round() as i32)));
                cap_val.add_css_class("settings-value");
                cap_row.append(&cap_lbl);
                cap_row.append(&cap_val);
                col_c.append(&cap_row);

                let cap_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.14, 0.92, 0.01);
                cap_scale.set_draw_value(false);
                cap_scale.set_value(live_alpha.clamp(0.14, 0.92) as f64);
                {
                    let st = state_c.clone();
                    let val_l = cap_val.clone();
                    cap_scale.connect_value_changed(move |sc| {
                        let v = sc.value() as f32;
                        val_l.set_text(&format!("{} %", (v * 100.0).round() as i32));
                        {
                            let mut s = st.borrow_mut();
                            s.config.live_passthrough_alpha = v;
                        }
                        schedule_config_save(&st);
                        notify_visual_change(&st);
                    });
                }
                col_c.append(&cap_scale);
            }

            // 3. Wallpaper selector row
            let wall_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            wall_box.set_margin_top(6);
            wall_box.set_margin_bottom(6);
            let wall_lbl = gtk4::Label::new(Some(&format!("Fondo: {}", short_path(&wall_label))));
            wall_lbl.set_halign(gtk4::Align::Start);
            wall_lbl.set_hexpand(true);
            wall_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            wall_lbl.add_css_class("settings-subtext");
            wall_box.append(&wall_lbl);

            let pick_wall_btn = gtk4::Button::with_label("Elegir fondo...");
            pick_wall_btn.add_css_class("chip-btn");
            {
                let win_p = win_c.clone();
                let st_p = state_c.clone();
                let area_p = area_c.clone();
                let reb = trigger_rebuild.clone();
                pick_wall_btn.connect_clicked(move |_| {
                    let dialog = gtk4::FileDialog::builder()
                        .title("Elegir imagen de fondo de pantalla")
                        .build();
                    let st_p2 = st_p.clone();
                    let area_p2 = area_p.clone();
                    let reb2 = reb.clone();
                    dialog.open(Some(&win_p), gtk4::gio::Cancellable::NONE, move |res| {
                        if let Ok(file) = res {
                            if let Some(path) = file.path() {
                                {
                                    let mut s = st_p2.borrow_mut();
                                    s.config.custom_wallpaper =
                                        Some(path.to_string_lossy().to_string());
                                    s.config.save();
                                    s.reload_wallpaper();
                                }
                                notify_visual_change(&st_p2);
                                area_p2.queue_draw();
                                reb2();
                            }
                        }
                    });
                });
            }
            wall_box.append(&pick_wall_btn);

            let sys_wall_btn = gtk4::Button::with_label("Sistema");
            sys_wall_btn.add_css_class("chip-btn");
            {
                let st_p = state_c.clone();
                let area_p = area_c.clone();
                let reb = trigger_rebuild.clone();
                sys_wall_btn.connect_clicked(move |_| {
                    {
                        let mut s = st_p.borrow_mut();
                        s.config.custom_wallpaper = None;
                        s.config.save();
                        s.reload_wallpaper();
                    }
                    notify_visual_change(&st_p);
                    area_p.queue_draw();
                    reb();
                });
            }
            wall_box.append(&sys_wall_btn);
            col_c.append(&wall_box);

            // 4. Backdrop chips for Preview
            col_c.append(&make_sub_label("Fondo de la vista previa"));
            let bg_chips = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let active_bg = pv_c.borrow().backdrop_kind;
            for kind in PreviewBackdrop::ALL {
                let b = gtk4::Button::with_label(kind.label());
                b.add_css_class("chip-btn");
                if kind == active_bg {
                    b.add_css_class("chip-selected");
                }
                let pv_k = pv_c.clone();
                let area_k = area_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    pv_k.borrow_mut().backdrop_kind = kind;
                    area_k.queue_draw();
                    reb();
                });
                bg_chips.append(&b);
            }
            col_c.append(&bg_chips);

            // 5. Section: Tipo a editar
            col_c.append(&make_section_label("Tipo a editar"));
            let type_chips = gtk4::FlowBox::new();
            type_chips.set_selection_mode(gtk4::SelectionMode::None);
            type_chips.set_row_spacing(6);
            type_chips.set_column_spacing(6);

            for t in &types_snapshot {
                let b = gtk4::Button::with_label(&t.name);
                b.add_css_class("chip-btn");
                if t.id == current_type.id {
                    b.add_css_class("chip-selected");
                }
                let tid = t.id.clone();
                let ed = ed_c.clone();
                let area = area_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    *ed.borrow_mut() = tid.clone();
                    area.queue_draw();
                    reb();
                });
                type_chips.insert(&b, -1);
            }

            let add_btn = gtk4::Button::with_label("＋ Nuevo");
            add_btn.add_css_class("chip-btn");
            {
                let st = state_c.clone();
                let cur = current_type.clone();
                let ed = ed_c.clone();
                let area = area_c.clone();
                let reb = trigger_rebuild.clone();
                add_btn.connect_clicked(move |_| {
                    let created = st.borrow_mut().config.duplicate_type(&cur);
                    *ed.borrow_mut() = created.id;
                    notify_visual_change(&st);
                    area.queue_draw();
                    reb();
                });
            }
            type_chips.insert(&add_btn, -1);
            col_c.append(&type_chips);

            // Actions row: Renombrar, Restablecer / Eliminar
            let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            actions.set_margin_top(6);

            let rename_entry = gtk4::Entry::new();
            rename_entry.set_text(&current_type.name);
            rename_entry.set_hexpand(true);
            rename_entry.set_placeholder_text(Some("Nombre del tipo"));
            actions.append(&rename_entry);

            let save_name_btn = gtk4::Button::with_label("Renombrar");
            save_name_btn.add_css_class("link-btn");
            {
                let st = state_c.clone();
                let tid = current_type.id.clone();
                let ent = rename_entry.clone();
                let reb = trigger_rebuild.clone();
                save_name_btn.connect_clicked(move |_| {
                    let new_name = ent.text().trim().to_string();
                    if !new_name.is_empty() {
                        let mut s = st.borrow_mut();
                        if let Some(slot) = s.config.type_of_mut(&tid) {
                            slot.name = new_name;
                            s.config.save();
                        }
                        drop(s);
                        reb();
                    }
                });
            }
            actions.append(&save_name_btn);

            if current_type.is_builtin() {
                let reset_btn = gtk4::Button::with_label("Restablecer");
                reset_btn.add_css_class("link-btn");
                {
                    let st = state_c.clone();
                    let pv = pv_c.clone();
                    let area = area_c.clone();
                    let tid = current_type.id.clone();
                    let reb = trigger_rebuild.clone();
                    reset_btn.connect_clicked(move |_| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.reset_type(&tid);
                            s.disp_cache.clear();
                        }
                        pv.borrow_mut().disp_cache.clear();
                        notify_visual_change(&st);
                        area.queue_draw();
                        reb();
                    });
                }
                actions.append(&reset_btn);
            } else {
                let del_btn = gtk4::Button::with_label("Eliminar");
                del_btn.add_css_class("danger-btn");
                {
                    let st = state_c.clone();
                    let ed = ed_c.clone();
                    let area = area_c.clone();
                    let tid = current_type.id.clone();
                    let reb = trigger_rebuild.clone();
                    del_btn.connect_clicked(move |_| {
                        st.borrow_mut().config.remove_type(&tid);
                        *ed.borrow_mut() = "liquid".into();
                        notify_visual_change(&st);
                        area.queue_draw();
                        reb();
                    });
                }
                actions.append(&del_btn);
            }
            col_c.append(&actions);

            // 6. All 13 sliders from LiquidGlassActivity.kt
            col_c.append(&make_sub_label("Canto (mapa de desplazamiento)"));
            let tid = current_type.id.clone();

            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Refracción (negativa = lente cóncava)",
                current_type.refraction,
                -80.0,
                200.0,
                1.0,
                " dp",
                false,
                |t, v| t.refraction = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Ancho del canto",
                current_type.bevel,
                1.0,
                80.0,
                1.0,
                " dp",
                false,
                |t, v| t.bevel = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Forma del canto (suave ↔ abrupto)",
                current_type.profile,
                1.05,
                12.0,
                0.05,
                "",
                false,
                |t, v| t.profile = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Grosor del vidrio",
                current_type.thickness,
                0.05,
                12.0,
                0.05,
                "",
                false,
                |t, v| t.thickness = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Hilo de luz",
                current_type.rim,
                0.1,
                8.0,
                0.1,
                " dp",
                false,
                |t, v| t.rim = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Índice de refracción (1 = aire, 1.5 = vidrio, 2.4 = diamante)",
                current_type.ior,
                1.0,
                3.0,
                0.01,
                "",
                false,
                |t, v| t.ior = v,
            );

            col_c.append(&make_sub_label("Material"));
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Escarcha",
                current_type.frost,
                0.0,
                1.0,
                0.01,
                "",
                true,
                |t, v| t.frost = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Canto nítido",
                current_type.rim_clear,
                0.0,
                1.0,
                0.01,
                "",
                true,
                |t, v| t.rim_clear = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Arcoíris del canto (negativo = colores invertidos)",
                current_type.chroma,
                -1.0,
                1.0,
                0.01,
                "",
                false,
                |t, v| t.chroma = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Brillo",
                current_type.specular,
                0.0,
                3.0,
                0.01,
                "",
                true,
                |t, v| t.specular = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Sombra interior (negativa = aclara)",
                current_type.shade,
                -1.0,
                2.0,
                0.01,
                "",
                true,
                |t, v| t.shade = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Saturación",
                current_type.saturation,
                0.0,
                3.0,
                0.01,
                "",
                true,
                |t, v| t.saturation = v,
            );
            add_slider(
                &col_c,
                &state_c,
                &area_c,
                &tid,
                "Tinte del material",
                current_type.tint,
                0.0,
                2.0,
                0.01,
                "",
                true,
                |t, v| t.tint = v,
            );

            // 7. Surface assignments: Dónde se usa cada tipo
            col_c.append(&make_section_label("Dónde se usa cada tipo"));
            let mut opt_ids: Vec<String> = types_snapshot.iter().map(|t| t.id.clone()).collect();
            opt_ids.push(CLASSIC_ID.to_string());
            let mut opt_labels: Vec<String> =
                types_snapshot.iter().map(|t| t.name.clone()).collect();
            opt_labels.push("Clásico (sin refracción)".to_string());
            let label_refs: Vec<&str> = opt_labels.iter().map(|s| s.as_str()).collect();

            for surface in Surface::ALL {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                row.set_margin_top(4);
                row.set_margin_bottom(4);
                let lbl = gtk4::Label::new(Some(surface.label()));
                lbl.set_halign(gtk4::Align::Start);
                lbl.set_hexpand(true);
                row.append(&lbl);

                let dd = gtk4::DropDown::from_strings(&label_refs);
                let cur_id = state_c.borrow().config.id_for(surface).to_string();
                let selected_idx = opt_ids.iter().position(|id| id == &cur_id).unwrap_or(0);
                dd.set_selected(selected_idx as u32);

                let st_s = state_c.clone();
                let ids_c = opt_ids.clone();
                dd.connect_selected_notify(move |drop_down| {
                    let idx = drop_down.selected() as usize;
                    if let Some(chosen_id) = ids_c.get(idx) {
                        {
                            let mut s = st_s.borrow_mut();
                            s.config.surfaces.insert(surface, chosen_id.clone());
                            s.config.save();
                        }
                        notify_visual_change(&st_s);
                    }
                });
                row.append(&dd);
                col_c.append(&row);
            }

            // 8. Taskbar sizing, Desktop & KDE Icons section
            let (dock_icon, dock_pad, dock_w, dock_mb, show_titles, desktop_on, screen_w, kde_theme) = {
                let st = state_c.borrow();
                (
                    st.config.dock_icon_size,
                    st.config.dock_padding,
                    st.config.dock_width,
                    st.config.dock_margin_bottom,
                    st.config.show_window_titles,
                    st.config.desktop_enabled,
                    st.screen_w as i32,
                    st.kde_icon_theme.clone(),
                )
            };

            col_c.append(&make_section_label("Barra de tareas y Escritorio"));

            // Monitor selector: choose which display shows the taskbar & shell!
            if let Some(display) = gdk::Display::default() {
                let monitors = display.monitors();
                let n_mon = monitors.n_items();
                if n_mon > 0 {
                    col_c.append(&make_sub_label("Pantalla donde se muestra la barra"));
                    let mon_box = gtk4::FlowBox::new();
                    mon_box.set_selection_mode(gtk4::SelectionMode::None);
                    mon_box.set_row_spacing(6);
                    mon_box.set_column_spacing(6);
                    let cur_conn = state_c.borrow().config.monitor_connector.clone();
                    let cur_w = state_c.borrow().screen_w as i32;
                    let cur_h = state_c.borrow().screen_h as i32;

                    for i in 0..n_mon {
                        let Some(obj) = monitors.item(i) else {
                            continue;
                        };
                        let Ok(mon) = obj.downcast::<gdk::Monitor>() else {
                            continue;
                        };
                        let g = mon.geometry();
                        let conn = mon
                            .connector()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| format!("Monitor {}", i + 1));
                        let lbl = format!("{} ({}×{})", conn, g.width(), g.height());
                        let is_selected = match &cur_conn {
                            Some(saved) => saved == &conn,
                            None => g.width() == cur_w && g.height() == cur_h && i == 0,
                        };
                        let btn = gtk4::Button::with_label(&lbl);
                        btn.add_css_class("chip-btn");
                        if is_selected {
                            btn.add_css_class("chip-selected");
                        }
                        let st_m = state_c.clone();
                        let reb = trigger_rebuild.clone();
                        let mon_c = mon.clone();
                        let conn_c = conn.clone();
                        btn.connect_clicked(move |_| {
                            let mg = mon_c.geometry();
                            st_m.borrow_mut().set_monitor_geometry(
                                mg.x(),
                                mg.y(),
                                mg.width().max(640) as u32,
                                mg.height().max(480) as u32,
                                Some(conn_c.clone()),
                            );
                            notify_monitor_change(&st_m, &mon_c);
                            reb();
                        });
                        mon_box.insert(&btn, -1);
                    }
                    col_c.append(&mon_box);

                    // Per-monitor independent wallpapers + Secondary Monitor Taskbar Customization!
                    if n_mon > 1 {
                        col_c.append(&make_sub_label("Fondos de pantalla independientes por monitor"));
                        for i in 0..n_mon {
                            let Some(obj) = monitors.item(i) else { continue };
                            let Ok(mon) = obj.downcast::<gdk::Monitor>() else { continue };
                            let g = mon.geometry();
                            let conn = mon
                                .connector()
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| format!("Monitor {}", i + 1));
                            let cur_wall = state_c
                                .borrow()
                                .config
                                .monitor_wallpapers
                                .get(&conn)
                                .cloned();

                            let mrow = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                            mrow.set_margin_top(3);
                            mrow.set_margin_bottom(3);
                            let mlbl = gtk4::Label::new(Some(&format!(
                                "{} ({}×{}): {}",
                                conn,
                                g.width(),
                                g.height(),
                                cur_wall
                                    .as_deref()
                                    .map(short_path)
                                    .unwrap_or_else(|| "Igual al principal".into())
                            )));
                            mlbl.set_halign(gtk4::Align::Start);
                            mlbl.set_hexpand(true);
                            mlbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
                            mlbl.add_css_class("settings-subtext");
                            mrow.append(&mlbl);

                            let pick_m = gtk4::Button::with_label("Cambiar fondo...");
                            pick_m.add_css_class("chip-btn");
                            {
                                let wf = win_c.clone();
                                let sf = state_c.clone();
                                let cf = conn.clone();
                                let rb = trigger_rebuild.clone();
                                pick_m.connect_clicked(move |_| {
                                    let dialog = gtk4::FileDialog::builder()
                                        .title(&format!("Elegir fondo de pantalla para {cf}"))
                                        .build();
                                    let s2 = sf.clone();
                                    let c2 = cf.clone();
                                    let rb2 = rb.clone();
                                    dialog.open(Some(&wf), gtk4::gio::Cancellable::NONE, move |res| {
                                        if let Ok(file) = res {
                                            if let Some(path) = file.path() {
                                                s2.borrow_mut().set_monitor_wallpaper(
                                                    &c2,
                                                    Some(path.to_string_lossy().to_string()),
                                                );
                                                notify_visual_change(&s2);
                                                rb2();
                                            }
                                        }
                                    });
                                });
                            }
                            mrow.append(&pick_m);

                            if cur_wall.is_some() {
                                let rst_m = gtk4::Button::with_label("Principal");
                                rst_m.add_css_class("chip-btn");
                                let sf = state_c.clone();
                                let cf = conn.clone();
                                let rb = trigger_rebuild.clone();
                                rst_m.connect_clicked(move |_| {
                                    sf.borrow_mut().set_monitor_wallpaper(&cf, None);
                                    notify_visual_change(&sf);
                                    rb();
                                });
                                mrow.append(&rst_m);
                            }
                            col_c.append(&mrow);
                        }

                        // Secondary monitor taskbar toggle & granular customization
                        let sec_cfg = state_c.borrow().config.secondary_dock.clone();
                        col_c.append(&make_sub_label("Segunda pantalla (barra opcional)"));
                        col_c.append(&make_switch_row(
                            "Mostrar barra de tareas en la segunda pantalla (desactivado = solo fondo)",
                            sec_cfg.enabled,
                            {
                                let st = state_c.clone();
                                let rb = trigger_rebuild.clone();
                                move |on| {
                                    {
                                        let mut s = st.borrow_mut();
                                        s.config.secondary_dock.enabled = on;
                                        s.config.save();
                                    }
                                    notify_secondary_change(&st);
                                    rb();
                                }
                            },
                        ));

                        if sec_cfg.enabled {
                            // Quick presets for secondary taskbar
                            let sec_presets = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                            sec_presets.set_margin_top(4);
                            sec_presets.set_margin_bottom(4);
                            for (lbl, preset_id) in [
                                ("Solo la hora", 0u8),
                                ("Hora + Apps abiertas", 1u8),
                                ("Barra completa", 2u8),
                            ] {
                                let pb = gtk4::Button::with_label(lbl);
                                pb.add_css_class("chip-btn");
                                let st = state_c.clone();
                                let rb = trigger_rebuild.clone();
                                pb.connect_clicked(move |_| {
                                    {
                                        let mut s = st.borrow_mut();
                                        let sd = &mut s.config.secondary_dock;
                                        sd.enabled = true;
                                        match preset_id {
                                            0 => {
                                                sd.show_launcher = false;
                                                sd.show_pinned = false;
                                                sd.show_open_windows = false;
                                                sd.show_tray = false;
                                                sd.show_widgets = false;
                                                sd.show_clock = true;
                                                sd.show_settings = false;
                                            }
                                            1 => {
                                                sd.show_launcher = false;
                                                sd.show_pinned = false;
                                                sd.show_open_windows = true;
                                                sd.show_tray = false;
                                                sd.show_widgets = false;
                                                sd.show_clock = true;
                                                sd.show_settings = false;
                                            }
                                            _ => {
                                                sd.show_launcher = true;
                                                sd.show_pinned = true;
                                                sd.show_open_windows = true;
                                                sd.show_tray = true;
                                                sd.show_widgets = true;
                                                sd.show_clock = true;
                                                sd.show_settings = true;
                                            }
                                        }
                                        s.config.save();
                                    }
                                    notify_secondary_change(&st);
                                    rb();
                                });
                                sec_presets.append(&pb);
                            }
                            col_c.append(&sec_presets);

                            let sec_toggles: [(&str, bool, fn(&mut crate::liquid_glass::SecondaryDockConfig, bool)); 7] = [
                                ("Cajón de apps (Home)", sec_cfg.show_launcher, |d, v| d.show_launcher = v),
                                ("Apps fijadas", sec_cfg.show_pinned, |d, v| d.show_pinned = v),
                                ("Ventanas abiertas", sec_cfg.show_open_windows, |d, v| d.show_open_windows = v),
                                ("Bandeja del sistema (MiauMouse...)", sec_cfg.show_tray, |d, v| d.show_tray = v),
                                ("Botón de Widgets", sec_cfg.show_widgets, |d, v| d.show_widgets = v),
                                ("Reloj / Hora", sec_cfg.show_clock, |d, v| d.show_clock = v),
                                ("Botón de Configuración", sec_cfg.show_settings, |d, v| d.show_settings = v),
                            ];
                            for (lbl, cur_on, apply_fn) in sec_toggles {
                                let st = state_c.clone();
                                col_c.append(&make_switch_row(lbl, cur_on, move |on| {
                                    {
                                        let mut s = st.borrow_mut();
                                        apply_fn(&mut s.config.secondary_dock, on);
                                        s.config.save();
                                    }
                                    notify_secondary_change(&st);
                                }));
                            }
                        }
                    }
                }
            }

            col_c.append(&make_switch_row(
                "Activar escritorio (fondo de pantalla y widgets)",
                desktop_on,
                {
                    let st = state_c.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.desktop_enabled = on;
                            s.config.save();
                        }
                        notify_visual_change(&st);
                    }
                },
            ));

            col_c.append(&make_switch_row(
                "Mostrar títulos en pestañas abiertas (estilo Windows/Plasma)",
                show_titles,
                {
                    let st = state_c.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.show_window_titles = on;
                            s.config.save();
                        }
                        notify_layout_change(&st);
                    }
                },
            ));

            add_int_slider(
                &col_c,
                &state_c,
                "Tamaño de iconos / altura de la barra",
                dock_icon,
                18,
                56,
                " px",
                false,
                |c, v| c.dock_icon_size = v,
            );

            add_int_slider(
                &col_c,
                &state_c,
                "Relleno interno (grosor de la barra)",
                dock_pad,
                2,
                18,
                " px",
                false,
                |c, v| c.dock_padding = v,
            );

            add_int_slider(
                &col_c,
                &state_c,
                "Ancho de la barra (0 = automático)",
                dock_w.clamp(0, screen_w),
                0,
                screen_w,
                " px",
                true,
                |c, v| c.dock_width = v,
            );

            // Quick width preset chips
            let width_presets = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            width_presets.set_margin_top(4);
            width_presets.set_margin_bottom(4);
            for (lbl, target_w) in [
                ("Compacta (Auto)", 0),
                ("Mediana (70%)", (screen_w as f32 * 0.70) as i32),
                ("Ancho completo", screen_w),
            ] {
                let b = gtk4::Button::with_label(lbl);
                b.add_css_class("chip-btn");
                if (target_w == 0 && dock_w == 0)
                    || (target_w > 0 && (dock_w - target_w).abs() < 24)
                {
                    b.add_css_class("chip-selected");
                }
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.dock_width = target_w;
                        s.config.save();
                    }
                    notify_layout_change(&st);
                    reb();
                });
                width_presets.append(&b);
            }
            col_c.append(&width_presets);

            add_int_slider(
                &col_c,
                &state_c,
                "Separación del borde inferior (0 = pegada abajo)",
                dock_mb,
                0,
                48,
                " px",
                false,
                |c, v| c.dock_margin_bottom = v,
            );

            // 8b. Per-Section Sizing & Collapsible Overflow Tab (`▴`) Customization!
            col_c.append(&make_section_label(
                "Secciones de la barra (tamaño y pestañita desplegable ▴)",
            ));
            let sec_hint = gtk4::Label::new(Some(
                "Elige cuánto espacio y tamaño tiene cada parte de la barra, o guárdala en una pestañita desplegable ▴ para dar más lugar a tus apps.",
            ));
            sec_hint.add_css_class("settings-subtext");
            sec_hint.set_halign(gtk4::Align::Start);
            sec_hint.set_wrap(true);
            col_c.append(&sec_hint);

            let cur_sec = state_c.borrow().config.dock_sections.clone();

            // Quick layout presets for 1-click setup!
            let sec_presets = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            sec_presets.set_margin_top(6);
            sec_presets.set_margin_bottom(8);
            let preset_defs: [(&str, fn() -> DockSectionsConfig); 3] = [
                ("Máximo Apps (Compacto)", || DockSectionsConfig {
                    launcher_mode: SectionMode::Visible,
                    launcher_scale: 0.85,
                    tasks_share_pct: 82,
                    tasks_scale: 1.05,
                    tray_mode: SectionMode::Collapsed,
                    tray_max_inline: 0,
                    tray_scale: 0.80,
                    sys_mode: SectionMode::Visible,
                    sys_scale: 0.82,
                    sys_show_bat_text: false,
                    widgets_mode: SectionMode::Collapsed,
                    widgets_scale: 0.85,
                    clock_mode: SectionMode::Visible,
                    clock_scale: 0.85,
                    clock_show_date: false,
                    settings_mode: SectionMode::Visible,
                    settings_scale: 0.85,
                    clipboard_mode: SectionMode::Visible,
                    clipboard_scale: 0.85,
                    show_desktop_mode: SectionMode::Visible,
                }),
                ("Equilibrado", DockSectionsConfig::default),
                ("Minimalista (todo en ▴)", || DockSectionsConfig {
                    launcher_mode: SectionMode::Collapsed,
                    launcher_scale: 0.90,
                    tasks_share_pct: 88,
                    tasks_scale: 1.05,
                    tray_mode: SectionMode::Collapsed,
                    tray_max_inline: 0,
                    tray_scale: 0.85,
                    sys_mode: SectionMode::Collapsed,
                    sys_scale: 0.85,
                    sys_show_bat_text: false,
                    widgets_mode: SectionMode::Collapsed,
                    widgets_scale: 0.85,
                    clock_mode: SectionMode::Visible,
                    clock_scale: 0.85,
                    clock_show_date: false,
                    settings_mode: SectionMode::Collapsed,
                    settings_scale: 0.85,
                    clipboard_mode: SectionMode::Collapsed,
                    clipboard_scale: 0.85,
                    show_desktop_mode: SectionMode::Visible,
                }),
            ];
            for (lbl, make_preset) in preset_defs {
                let b = gtk4::Button::with_label(lbl);
                b.add_css_class("chip-btn");
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.dock_sections = make_preset();
                        s.config.save();
                    }
                    notify_layout_change(&st);
                    reb();
                });
                sec_presets.append(&b);
            }
            col_c.append(&sec_presets);

            // Section 1: Applications (central strip)
            col_c.append(&make_sub_label("1. Aplicaciones (fijadas y abiertas)"));
            add_int_slider(
                &col_c,
                &state_c,
                "Espacio asignado a Aplicaciones",
                cur_sec.tasks_share_pct,
                35,
                92,
                "%",
                false,
                |c, v| c.dock_sections.tasks_share_pct = v,
            );
            add_int_slider(
                &col_c,
                &state_c,
                "Tamaño de iconos de Aplicaciones",
                (cur_sec.tasks_scale * 100.0).round() as i32,
                70,
                140,
                "%",
                false,
                |c, v| c.dock_sections.tasks_scale = (v as f32) / 100.0,
            );

            // Helper closure for adding a 3-mode row (En barra | Pestañita ▴ | Oculta)
            let add_mode_row = |col: &gtk4::Box,
                                title: &str,
                                current: SectionMode,
                                setter: fn(&mut DockSectionsConfig, SectionMode)| {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                row.set_margin_top(6);
                row.set_margin_bottom(2);
                let l = gtk4::Label::new(Some(title));
                l.set_halign(gtk4::Align::Start);
                l.set_hexpand(true);
                l.add_css_class("slider-label");
                row.append(&l);

                for (mode, m_lbl) in [
                    (SectionMode::Visible, "En barra"),
                    (SectionMode::Collapsed, "Pestañita ▴"),
                    (SectionMode::Hidden, "Oculta"),
                ] {
                    let b = gtk4::Button::with_label(m_lbl);
                    b.add_css_class("chip-btn");
                    if current == mode {
                        b.add_css_class("chip-selected");
                    }
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    b.connect_clicked(move |_| {
                        {
                            let mut s = st.borrow_mut();
                            setter(&mut s.config.dock_sections, mode);
                            s.config.save();
                        }
                        notify_layout_change(&st);
                        reb();
                    });
                    row.append(&b);
                }
                col.append(&row);
            };

            // Section 2: Tray (MiauMouse, GPU Screen Recorder, Discord...)
            add_mode_row(
                &col_c,
                "2. Bandeja (MiauMouse, GPU Recorder...)",
                cur_sec.tray_mode,
                |ds, m| ds.tray_mode = m,
            );
            if cur_sec.tray_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Iconos de bandeja en barra (0 = todos; resto en ▴)",
                    cur_sec.tray_max_inline,
                    0,
                    8,
                    "",
                    false,
                    |c, v| c.dock_sections.tray_max_inline = v,
                );
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño de iconos de bandeja",
                    (cur_sec.tray_scale * 100.0).round() as i32,
                    60,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.tray_scale = (v as f32) / 100.0,
                );
            }

            // Section 3: System Indicators (Internet, Audio, BT, Battery, Notifications)
            add_mode_row(
                &col_c,
                "3. Sistema (Red, Audio, BT, Batería, Avisos)",
                cur_sec.sys_mode,
                |ds, m| ds.sys_mode = m,
            );
            if cur_sec.sys_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño de indicadores del sistema",
                    (cur_sec.sys_scale * 100.0).round() as i32,
                    65,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.sys_scale = (v as f32) / 100.0,
                );
                col_c.append(&make_switch_row(
                    "Mostrar % junto al icono de batería",
                    cur_sec.sys_show_bat_text,
                    {
                        let st = state_c.clone();
                        move |active| {
                            {
                                let mut s = st.borrow_mut();
                                s.config.dock_sections.sys_show_bat_text = active;
                                s.config.save();
                            }
                            notify_layout_change(&st);
                        }
                    },
                ));
            }

            // Section 4: Launcher (Home button)
            add_mode_row(
                &col_c,
                "4. Botón Inicio (Cajón de apps)",
                cur_sec.launcher_mode,
                |ds, m| ds.launcher_mode = m,
            );
            if cur_sec.launcher_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño botón Inicio",
                    (cur_sec.launcher_scale * 100.0).round() as i32,
                    65,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.launcher_scale = (v as f32) / 100.0,
                );
            }

            // Section 5: Widgets button
            add_mode_row(
                &col_c,
                "5. Botón de Widgets",
                cur_sec.widgets_mode,
                |ds, m| ds.widgets_mode = m,
            );
            if cur_sec.widgets_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño botón Widgets",
                    (cur_sec.widgets_scale * 100.0).round() as i32,
                    65,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.widgets_scale = (v as f32) / 100.0,
                );
            }

            // Section 6: Clock & Date
            add_mode_row(
                &col_c,
                "6. Reloj y Fecha",
                cur_sec.clock_mode,
                |ds, m| ds.clock_mode = m,
            );
            if cur_sec.clock_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño del reloj",
                    (cur_sec.clock_scale * 100.0).round() as i32,
                    70,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.clock_scale = (v as f32) / 100.0,
                );
                col_c.append(&make_switch_row(
                    "Mostrar fecha debajo de la hora",
                    cur_sec.clock_show_date,
                    {
                        let st = state_c.clone();
                        move |active| {
                            {
                                let mut s = st.borrow_mut();
                                s.config.dock_sections.clock_show_date = active;
                                s.config.save();
                            }
                            notify_layout_change(&st);
                        }
                    },
                ));
            }

            // Section 7: Settings button
            add_mode_row(
                &col_c,
                "7. Botón de Ajustes",
                cur_sec.settings_mode,
                |ds, m| ds.settings_mode = m,
            );
            if cur_sec.settings_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño botón Ajustes",
                    (cur_sec.settings_scale * 100.0).round() as i32,
                    65,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.settings_scale = (v as f32) / 100.0,
                );
            }

            // Section 8: Clipboard History (Ctrl+C text & images)
            add_mode_row(
                &col_c,
                "8. Portapapeles (Historial Ctrl+C)",
                cur_sec.clipboard_mode,
                |ds, m| ds.clipboard_mode = m,
            );
            if cur_sec.clipboard_mode == SectionMode::Visible {
                add_int_slider(
                    &col_c,
                    &state_c,
                    "Tamaño botón Portapapeles",
                    (cur_sec.clipboard_scale * 100.0).round() as i32,
                    65,
                    135,
                    "%",
                    false,
                    |c, v| c.dock_sections.clipboard_scale = (v as f32) / 100.0,
                );
            }

            // Section 9: Show Desktop edge button
            col_c.append(&make_switch_row(
                "9. Botón Mostrar escritorio (borde derecho)",
                cur_sec.show_desktop_mode == SectionMode::Visible,
                {
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.dock_sections.show_desktop_mode = if on {
                                SectionMode::Visible
                            } else {
                                SectionMode::Hidden
                            };
                            s.config.save();
                        }
                        notify_layout_change(&st);
                        reb();
                    }
                },
            ));

            // KDE icon theme sync row
            let kde_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            kde_row.set_margin_top(8);
            let kde_lbl = gtk4::Label::new(Some(&format!("Tema de iconos KDE: {kde_theme}")));
            kde_lbl.set_halign(gtk4::Align::Start);
            kde_lbl.set_hexpand(true);
            kde_lbl.add_css_class("settings-subtext");
            kde_row.append(&kde_lbl);

            let kde_reload = gtk4::Button::with_label("Recargar iconos KDE");
            kde_reload.add_css_class("chip-btn");
            {
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                kde_reload.connect_clicked(move |_| {
                    st.borrow_mut().reload_kde_icons();
                    notify_layout_change(&st);
                    notify_widgets_change(&st);
                    reb();
                });
            }
            kde_row.append(&kde_reload);
            col_c.append(&kde_row);

            // 9. PlasmaShell Pinned Apps Importer + Natsuki Pet Compatibility
            col_c.append(&make_section_label("Compatibilidad con PlasmaShell y Natsuki Pet"));

            let plasma_count = {
                let st = state_c.borrow();
                read_plasma_pinned_apps(&st.apps).len()
            };
            let plasma_lbl = gtk4::Label::new(Some(&format!(
                "Apps fijadas detectadas en PlasmaShell: {plasma_count}"
            )));
            plasma_lbl.set_halign(gtk4::Align::Start);
            plasma_lbl.add_css_class("settings-subtext");
            col_c.append(&plasma_lbl);

            let plasma_btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            plasma_btns.set_margin_top(4);
            plasma_btns.set_margin_bottom(6);

            let import_replace = gtk4::Button::with_label("Importar de PlasmaShell (reemplazar)");
            import_replace.add_css_class("chip-btn");
            {
                let st = state_c.clone();
                import_replace.connect_clicked(move |_| {
                    st.borrow_mut().import_plasma_pinned(true);
                    notify_pins_change(&st);
                });
            }
            plasma_btns.append(&import_replace);

            let import_merge = gtk4::Button::with_label("Combinar con las actuales");
            import_merge.add_css_class("chip-btn");
            {
                let st = state_c.clone();
                import_merge.connect_clicked(move |_| {
                    st.borrow_mut().import_plasma_pinned(false);
                    notify_pins_change(&st);
                });
            }
            plasma_btns.append(&import_merge);
            col_c.append(&plasma_btns);

            // Natsuki Pet collision status row
            let natsuki_running = is_natsuki_pet_running();
            let natsuki_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            natsuki_row.set_margin_top(4);
            natsuki_row.set_margin_bottom(6);
            let natsuki_lbl = gtk4::Label::new(Some(if natsuki_running {
                "Natsuki Pet detectada · Colisión activa con la barra (dock)"
            } else {
                "Natsuki Pet: lista para colisionar al abrirse (namespace=dock)"
            }));
            natsuki_lbl.set_halign(gtk4::Align::Start);
            natsuki_lbl.set_hexpand(true);
            natsuki_lbl.set_wrap(true);
            natsuki_lbl.add_css_class("settings-subtext");
            natsuki_row.append(&natsuki_lbl);

            if natsuki_running {
                let pir_btn = gtk4::Button::with_label("Pirueta a Natsuki");
                pir_btn.add_css_class("chip-btn");
                pir_btn.connect_clicked(|_| trigger_natsuki_pirouette());
                natsuki_row.append(&pir_btn);
            }
            col_c.append(&natsuki_row);

            // 10. Interactive Animation Editor (Curves, Speed & Color Fade)
            col_c.append(&make_section_label("Editor de animaciones al abrir apps"));
            let anim_cfg = state_c.borrow().config.animation.clone();

            col_c.append(&make_switch_row(
                "Activar animación al abrir apps",
                anim_cfg.enabled,
                {
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.animation.enabled = on;
                            s.config.save();
                        }
                        reb();
                    }
                },
            ));

            // Interactive Curve + Color Fade Live Graph
            let curve_area = gtk4::DrawingArea::new();
            curve_area.set_content_height(165);
            curve_area.set_hexpand(true);
            curve_area.set_margin_top(6);
            curve_area.set_margin_bottom(4);

            let graph_phase = Rc::new(Cell::new(0.0f64));
            let graph_start = Rc::new(Cell::new(Instant::now()));

            {
                let st_g = state_c.clone();
                let phase_g = graph_phase.clone();
                curve_area.set_draw_func(move |_a, cr, width, height| {
                    let w = width as f64;
                    let h = height as f64;
                    let cfg = st_g.borrow().config.animation.clone();

                    // Dark rounded graph card
                    cr.set_source_rgba(0.09, 0.10, 0.14, 0.92);
                    cr.rectangle(0.0, 0.0, w, h);
                    let _ = cr.fill();

                    let pad_x = 24.0;
                    let pad_y = 22.0;
                    let gw = (w - pad_x * 2.0).max(40.0);
                    let gh = (h - pad_y * 2.0).max(40.0);
                    let to_x = |u: f64| pad_x + u * gw;
                    let to_y = |v: f64| pad_y + gh - v * gh;

                    // Subtle grid lines
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                    cr.set_line_width(1.0);
                    for i in 0..=4 {
                        let frac = i as f64 / 4.0;
                        let gx = to_x(frac);
                        let gy = to_y(frac);
                        cr.move_to(gx, pad_y);
                        cr.line_to(gx, pad_y + gh);
                        cr.move_to(pad_x, gy);
                        cr.line_to(pad_x + gw, gy);
                    }
                    let _ = cr.stroke();

                    // Live color-fade preview bloom on the right side of the graph
                    let t_now = phase_g.get();
                    let y_now = evaluate_curve(&cfg, t_now);
                    let [r, g, b] = [
                        cfg.custom_color[0] as f64 / 255.0,
                        cfg.custom_color[1] as f64 / 255.0,
                        cfg.custom_color[2] as f64 / 255.0,
                    ];
                    if cfg.color_fade_enabled {
                        let cx = to_x(t_now);
                        let cy = to_y(y_now.clamp(-0.25, 1.25));
                        let rad = (16.0 + 48.0 * cfg.color_blur_spread as f64 * y_now.max(0.0))
                            .max(8.0);
                        let grad = gtk4::cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, rad);
                        let alpha = (cfg.color_opacity as f64 * 0.55).clamp(0.05, 0.75);
                        if cfg.color_mode == LaunchColorMode::Aurora {
                            grad.add_color_stop_rgba(0.0, 1.0, 0.49, 0.70, alpha);
                            grad.add_color_stop_rgba(0.55, 0.35, 0.55, 1.0, alpha * 0.45);
                            grad.add_color_stop_rgba(1.0, 0.16, 0.80, 0.95, 0.0);
                        } else {
                            grad.add_color_stop_rgba(0.0, r, g, b, alpha);
                            grad.add_color_stop_rgba(1.0, r, g, b, 0.0);
                        }
                        let _ = cr.set_source(&grad);
                        cr.arc(cx, cy, rad, 0.0, 2.0 * PI);
                        let _ = cr.fill();
                    }

                    // Draw Bézier handles when CustomBezier is active
                    if cfg.curve == AnimCurve::CustomBezier {
                        let p1x = to_x(cfg.bezier_p1x as f64);
                        let p1y = to_y(cfg.bezier_p1y as f64);
                        let p2x = to_x(cfg.bezier_p2x as f64);
                        let p2y = to_y(cfg.bezier_p2y as f64);
                        cr.set_source_rgba(1.0, 1.0, 1.0, 0.40);
                        cr.set_line_width(1.3);
                        cr.move_to(to_x(0.0), to_y(0.0));
                        cr.line_to(p1x, p1y);
                        cr.move_to(to_x(1.0), to_y(1.0));
                        cr.line_to(p2x, p2y);
                        let _ = cr.stroke();

                        for (hx, hy, col) in [
                            (p1x, p1y, (1.0, 0.49, 0.70)),
                            (p2x, p2y, (0.22, 0.74, 0.97)),
                        ] {
                            cr.set_source_rgb(col.0, col.1, col.2);
                            cr.arc(hx, hy, 6.0, 0.0, 2.0 * PI);
                            let _ = cr.fill();
                        }
                    }

                    // Plot curve f(t)
                    cr.set_source_rgb(0.22, 0.74, 0.97);
                    cr.set_line_width(2.6);
                    for i in 0..=80 {
                        let u = i as f64 / 80.0;
                        let v = evaluate_curve(&cfg, u).clamp(-0.25, 1.25);
                        if i == 0 {
                            cr.move_to(to_x(u), to_y(v));
                        } else {
                            cr.line_to(to_x(u), to_y(v));
                        }
                    }
                    let _ = cr.stroke();

                    // Animated progress dot along the curve
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    cr.arc(to_x(t_now), to_y(y_now.clamp(-0.25, 1.25)), 5.0, 0.0, 2.0 * PI);
                    let _ = cr.fill();
                });
            }

            // Draggable P1/P2 control handles on the graph when CustomBezier is selected
            let bez_drag = gtk4::GestureDrag::new();
            let drag_which: Rc<Cell<u8>> = Rc::new(Cell::new(0)); // 1 = P1, 2 = P2
            let drag_origin: Rc<Cell<(f64, f64)>> = Rc::new(Cell::new((0.0, 0.0)));
            {
                let st_b = state_c.clone();
                let area_b = curve_area.clone();
                let dw = drag_which.clone();
                let do_ref = drag_origin.clone();
                bez_drag.connect_drag_begin(move |_, x, y| {
                    let cfg = st_b.borrow().config.animation.clone();
                    if cfg.curve != AnimCurve::CustomBezier {
                        dw.set(0);
                        return;
                    }
                    let gw = (area_b.width() as f64 - 48.0).max(40.0);
                    let gh = (area_b.height() as f64 - 44.0).max(40.0);
                    let p1x = 24.0 + cfg.bezier_p1x as f64 * gw;
                    let p1y = 22.0 + gh - cfg.bezier_p1y as f64 * gh;
                    let p2x = 24.0 + cfg.bezier_p2x as f64 * gw;
                    let p2y = 22.0 + gh - cfg.bezier_p2y as f64 * gh;
                    let d1 = (x - p1x).hypot(y - p1y);
                    let d2 = (x - p2x).hypot(y - p2y);
                    dw.set(if d1 <= d2 { 1 } else { 2 });
                    do_ref.set((x, y));
                });
            }
            {
                let st_u = state_c.clone();
                let area_w = curve_area.downgrade();
                let dw = drag_which.clone();
                let do_ref = drag_origin.clone();
                bez_drag.connect_drag_update(move |_, ox, oy| {
                    let Some(area_u) = area_w.upgrade() else {
                        return;
                    };
                    let which = dw.get();
                    if which == 0 {
                        return;
                    }
                    let (sx, sy) = do_ref.get();
                    let gw = (area_u.width() as f64 - 48.0).max(40.0);
                    let gh = (area_u.height() as f64 - 44.0).max(40.0);
                    let nx = ((sx + ox - 24.0) / gw).clamp(0.0, 1.0) as f32;
                    let ny = ((22.0 + gh - (sy + oy)) / gh).clamp(-0.3, 1.35) as f32;
                    {
                        let mut s = st_u.borrow_mut();
                        if which == 1 {
                            s.config.animation.bezier_p1x = nx;
                            s.config.animation.bezier_p1y = ny;
                        } else {
                            s.config.animation.bezier_p2x = nx;
                            s.config.animation.bezier_p2y = ny;
                        }
                        s.config.save();
                    }
                    area_u.queue_draw();
                });
            }
            curve_area.add_controller(bez_drag);
            col_c.append(&curve_area);

            // Animate the preview dot continuously while the curve widget is mapped (weak ref -> 0 leak!)
            {
                let area_w = curve_area.downgrade();
                let st_anim = state_c.clone();
                let phase_anim = graph_phase.clone();
                let start_anim = graph_start.clone();
                glib::timeout_add_local(Duration::from_millis(24), move || {
                    let Some(area_anim) = area_w.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if area_anim.root().is_none() {
                        return glib::ControlFlow::Break;
                    }
                    let dur = (st_anim.borrow().config.animation.duration_ms.max(120) as f64)
                        / 1000.0;
                    let cycle = dur + 0.55;
                    let el = start_anim.get().elapsed().as_secs_f64() % cycle;
                    phase_anim.set((el / dur).clamp(0.0, 1.0));
                    area_anim.queue_draw();
                    glib::ControlFlow::Continue
                });
            }

            // Test animation button
            let test_anim_btn = gtk4::Button::with_label("▶ Probar animación en pantalla");
            test_anim_btn.add_css_class("chip-btn");
            test_anim_btn.add_css_class("chip-selected");
            test_anim_btn.set_margin_top(4);
            test_anim_btn.set_margin_bottom(6);
            {
                let anim_run = anim_c.clone();
                test_anim_btn.connect_clicked(move |_| anim_run.play_test_preview());
            }
            col_c.append(&test_anim_btn);

            // Curve selector chips
            col_c.append(&make_sub_label("Curva de animación"));
            let curve_chips = gtk4::FlowBox::new();
            curve_chips.set_selection_mode(gtk4::SelectionMode::None);
            curve_chips.set_row_spacing(6);
            curve_chips.set_column_spacing(6);
            for curve in AnimCurve::ALL {
                let b = gtk4::Button::with_label(curve.label());
                b.add_css_class("chip-btn");
                if curve == anim_cfg.curve {
                    b.add_css_class("chip-selected");
                }
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.animation.curve = curve;
                        s.config.save();
                    }
                    reb();
                });
                curve_chips.insert(&b, -1);
            }
            col_c.append(&curve_chips);

            if anim_cfg.curve == AnimCurve::CustomBezier {
                let b_hint = gtk4::Label::new(Some(
                    "Arrastra los puntos rosa (P1) y celeste (P2) en la gráfica para moldear tu curva.",
                ));
                b_hint.add_css_class("settings-hint");
                b_hint.set_halign(gtk4::Align::Start);
                col_c.append(&b_hint);
            }

            // Speed / Duration slider
            add_int_slider(
                &col_c,
                &state_c,
                "Velocidad / Duración al abrir app",
                anim_cfg.duration_ms as i32,
                120,
                1200,
                " ms",
                false,
                |c, v| c.animation.duration_ms = v.max(80) as u32,
            );

            if anim_cfg.curve == AnimCurve::Spring {
                add_anim_float_slider(
                    &col_c,
                    &state_c,
                    &curve_area,
                    "Rigidez del resorte (más = más rápido)",
                    anim_cfg.spring_stiffness,
                    100.0,
                    1200.0,
                    10.0,
                    false,
                    |a, v| a.spring_stiffness = v,
                );
                add_anim_float_slider(
                    &col_c,
                    &state_c,
                    &curve_area,
                    "Amortiguación (0.4 = rebote · 1.0 = sin rebote)",
                    anim_cfg.spring_damping,
                    0.35,
                    1.0,
                    0.01,
                    false,
                    |a, v| a.spring_damping = v,
                );
            }

            // Launch style chips
            col_c.append(&make_sub_label("Estilo de apertura y difuminado de color"));
            let style_chips = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            for style in LaunchStyle::ALL {
                let b = gtk4::Button::with_label(style.label());
                b.add_css_class("chip-btn");
                if style == anim_cfg.launch_style {
                    b.add_css_class("chip-selected");
                }
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.animation.launch_style = style;
                        s.config.save();
                    }
                    reb();
                });
                style_chips.append(&b);
            }
            col_c.append(&style_chips);

            col_c.append(&make_switch_row(
                "Activar difuminado de color",
                anim_cfg.color_fade_enabled,
                {
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    move |on| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.animation.color_fade_enabled = on;
                            s.config.save();
                        }
                        reb();
                    }
                },
            ));

            // Color mode chips
            let cmode_chips = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            for cmode in LaunchColorMode::ALL {
                let b = gtk4::Button::with_label(cmode.label());
                b.add_css_class("chip-btn");
                if cmode == anim_cfg.color_mode {
                    b.add_css_class("chip-selected");
                }
                let st = state_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.animation.color_mode = cmode;
                        s.config.save();
                    }
                    reb();
                });
                cmode_chips.append(&b);
            }
            col_c.append(&cmode_chips);

            // Quick color swatches for custom color
            if anim_cfg.color_mode == LaunchColorMode::Accent {
                let swatches = gtk4::FlowBox::new();
                swatches.set_selection_mode(gtk4::SelectionMode::None);
                swatches.set_row_spacing(6);
                swatches.set_column_spacing(6);
                swatches.set_margin_top(6);
                for (name, rgb) in [
                    ("Rosa Natsuki", [255, 126, 179]),
                    ("Azul iOS", [10, 132, 255]),
                    ("Violeta", [155, 93, 229]),
                    ("Cian", [34, 211, 238]),
                    ("Esmeralda", [52, 211, 153]),
                    ("Ámbar", [251, 191, 36]),
                ] {
                    let b = gtk4::Button::with_label(name);
                    b.add_css_class("chip-btn");
                    if anim_cfg.custom_color == rgb {
                        b.add_css_class("chip-selected");
                    }
                    let st = state_c.clone();
                    let reb = trigger_rebuild.clone();
                    b.connect_clicked(move |_| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.animation.custom_color = rgb;
                            s.config.save();
                        }
                        reb();
                    });
                    swatches.insert(&b, -1);
                }
                col_c.append(&swatches);
            }

            add_anim_float_slider(
                &col_c,
                &state_c,
                &curve_area,
                "Radio / expansión del difuminado de color",
                anim_cfg.color_blur_spread,
                0.15,
                1.0,
                0.01,
                true,
                |a, v| a.color_blur_spread = v,
            );
            add_anim_float_slider(
                &col_c,
                &state_c,
                &curve_area,
                "Intensidad / opacidad del color",
                anim_cfg.color_opacity,
                0.15,
                0.95,
                0.01,
                true,
                |a, v| a.color_opacity = v,
            );
        })
    };

    *rebuild_slot.borrow_mut() = Some(rebuild.clone());
    rebuild();

    // Break rebuild_slot & flush any pending debounced config save when Settings closes
    {
        let slot_d = rebuild_slot;
        let st_d = state;
        let pv_d = preview_state;
        win.connect_destroy(move |_| {
            *slot_d.borrow_mut() = None;
            {
                let mut pv = pv_d.borrow_mut();
                pv.pyramid = None;
                pv.disp_cache.clear();
            }
            st_d.borrow().config.save();
            trim_heap();
        });
    }

    win
}

fn make_section_label(text: &str) -> gtk4::Label {
    let lbl = gtk4::Label::new(Some(text));
    lbl.add_css_class("settings-section");
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_margin_top(16);
    lbl.set_margin_bottom(4);
    lbl
}

fn make_sub_label(text: &str) -> gtk4::Label {
    let lbl = gtk4::Label::new(Some(text));
    lbl.add_css_class("settings-sub");
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_margin_top(10);
    lbl.set_margin_bottom(2);
    lbl
}

fn make_switch_row<F: Fn(bool) + 'static>(label: &str, active: bool, on_toggle: F) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_hexpand(true);
    let sw = gtk4::Switch::new();
    sw.set_active(active);
    sw.set_valign(gtk4::Align::Center);
    sw.connect_state_set(move |_, on| {
        on_toggle(on);
        gtk4::glib::Propagation::Proceed
    });
    row.append(&lbl);
    row.append(&sw);
    row
}

#[allow(clippy::too_many_arguments)]
fn add_slider<F>(
    col: &gtk4::Box,
    state: &SharedState,
    preview_area: &gtk4::DrawingArea,
    type_id: &str,
    label: &str,
    cur: f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &'static str,
    pct: bool,
    setter: F,
) where
    F: Fn(&mut LgType, f32) + 'static,
{
    let fmt = move |v: f32| -> String {
        if pct {
            format!("{} %", (v * 100.0).round() as i32)
        } else if step >= 1.0 {
            format!("{}{}", v.round() as i32, unit)
        } else {
            format!("{:.2}{}", v, unit)
        }
    };

    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    header.set_margin_top(6);
    let name_lbl = gtk4::Label::new(Some(label));
    name_lbl.set_halign(gtk4::Align::Start);
    name_lbl.set_hexpand(true);
    name_lbl.set_wrap(true);
    let val_lbl = gtk4::Label::new(Some(&fmt(cur)));
    val_lbl.add_css_class("settings-value");
    header.append(&name_lbl);
    header.append(&val_lbl);
    col.append(&header);

    let scale = gtk4::Scale::with_range(
        gtk4::Orientation::Horizontal,
        min as f64,
        max as f64,
        step as f64,
    );
    scale.set_draw_value(false);
    scale.set_value(cur as f64);

    let st_c = state.clone();
    let area_c = preview_area.clone();
    let tid = type_id.to_string();
    scale.connect_value_changed(move |s| {
        let v = s.value() as f32;
        val_lbl.set_text(&fmt(v));
        {
            let mut st = st_c.borrow_mut();
            if let Some(slot) = st.config.type_of_mut(&tid) {
                setter(slot, v);
                st.disp_cache.clear();
            }
        }
        schedule_config_save(&st_c);
        notify_visual_change(&st_c);
        area_c.queue_draw();
    });
    col.append(&scale);
}

#[allow(clippy::too_many_arguments)]
fn add_int_slider<F>(
    col: &gtk4::Box,
    state: &SharedState,
    label: &str,
    cur: i32,
    min: i32,
    max: i32,
    unit: &'static str,
    zero_is_auto: bool,
    setter: F,
) where
    F: Fn(&mut crate::liquid_glass::ShellConfig, i32) + 'static,
{
    let fmt = move |v: i32| -> String {
        if zero_is_auto && v == 0 {
            "Auto".to_string()
        } else {
            format!("{v}{unit}")
        }
    };

    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    header.set_margin_top(6);
    let name_lbl = gtk4::Label::new(Some(label));
    name_lbl.set_halign(gtk4::Align::Start);
    name_lbl.set_hexpand(true);
    name_lbl.set_wrap(true);
    let val_lbl = gtk4::Label::new(Some(&fmt(cur)));
    val_lbl.add_css_class("settings-value");
    header.append(&name_lbl);
    header.append(&val_lbl);
    col.append(&header);

    let scale = gtk4::Scale::with_range(
        gtk4::Orientation::Horizontal,
        min as f64,
        max as f64,
        1.0,
    );
    scale.set_draw_value(false);
    scale.set_value(cur as f64);

    let st_c = state.clone();
    scale.connect_value_changed(move |s| {
        let v = s.value().round() as i32;
        val_lbl.set_text(&fmt(v));
        {
            let mut st = st_c.borrow_mut();
            setter(&mut st.config, v);
        }
        schedule_config_save(&st_c);
        notify_layout_change(&st_c);
    });
    col.append(&scale);
}

#[allow(clippy::too_many_arguments)]
fn add_anim_float_slider<F>(
    col: &gtk4::Box,
    state: &SharedState,
    curve_area: &gtk4::DrawingArea,
    label: &str,
    cur: f32,
    min: f32,
    max: f32,
    step: f32,
    pct: bool,
    setter: F,
) where
    F: Fn(&mut crate::liquid_glass::AnimationConfig, f32) + 'static,
{
    let fmt = move |v: f32| -> String {
        if pct {
            format!("{} %", (v * 100.0).round() as i32)
        } else if step >= 1.0 {
            format!("{}", v.round() as i32)
        } else {
            format!("{:.2}", v)
        }
    };

    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    header.set_margin_top(6);
    let name_lbl = gtk4::Label::new(Some(label));
    name_lbl.set_halign(gtk4::Align::Start);
    name_lbl.set_hexpand(true);
    name_lbl.set_wrap(true);
    let val_lbl = gtk4::Label::new(Some(&fmt(cur)));
    val_lbl.add_css_class("settings-value");
    header.append(&name_lbl);
    header.append(&val_lbl);
    col.append(&header);

    let scale = gtk4::Scale::with_range(
        gtk4::Orientation::Horizontal,
        min as f64,
        max as f64,
        step as f64,
    );
    scale.set_draw_value(false);
    scale.set_value(cur as f64);

    let st_c = state.clone();
    let area_c = curve_area.clone();
    scale.connect_value_changed(move |s| {
        let v = s.value() as f32;
        val_lbl.set_text(&fmt(v));
        {
            let mut st = st_c.borrow_mut();
            setter(&mut st.config.animation, v);
        }
        schedule_config_save(&st_c);
        area_c.queue_draw();
    });
    col.append(&scale);
}

fn short_path(p: &str) -> String {
    let char_count = p.chars().count();
    if char_count <= 38 {
        p.to_string()
    } else {
        let tail: String = p.chars().skip(char_count - 36).collect();
        format!("…{tail}")
    }
}
