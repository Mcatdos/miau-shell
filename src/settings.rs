use crate::liquid_glass::{
    blit_over, render_liquid_panel, DispMapCache, GlassMaterial, LgType, Surface, CLASSIC_ID,
};
use crate::state::{
    image_buf_to_texture, notify_layout_change, notify_visual_change, notify_widgets_change,
    SharedState,
};
use crate::wallpaper::{paint_grid, paint_waves, scale_buf, BackdropPyramid};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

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

        if needs_rebuild {
            let sharp = match self.backdrop_kind {
                PreviewBackdrop::Wallpaper => {
                    let st = state.borrow();
                    scale_buf(&st.backdrop.sharp, w, h)
                }
                PreviewBackdrop::Grid => paint_grid(w, h),
                PreviewBackdrop::Waves => paint_waves(w, h),
            };
            self.pyramid = Some(BackdropPyramid::from_sharp(sharp, wall_label.clone()));
            self.cached_size = (w, h);
            self.cached_kind = self.backdrop_kind;
            self.cached_wall_label = wall_label;
        }
        self.pyramid.as_ref().unwrap()
    }
}

pub fn build_settings_window(app: &gtk4::Application, state: SharedState) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("Cristal líquido — MiauShell")
        .default_width(540)
        .default_height(820)
        .build();
    win.add_css_class("settings-window");

    // Hide instead of destroy so reopening is instant
    win.connect_close_request(|w| {
        w.set_visible(false);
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

            let mut frame = pyramid.sharp.clone();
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

            let tex = image_buf_to_texture(&frame);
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
        let area_u = preview_area.clone();
        drag.connect_drag_update(move |_, ox, oy| {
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

    // Recursive rebuild closure so switching presets / adding / deleting / renaming stays clean
    let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let rebuild: Rc<dyn Fn()> = {
        let col_c = col.clone();
        let state_c = state.clone();
        let pv_c = preview_state.clone();
        let area_c = preview_area.clone();
        let ed_c = editing_id.clone();
        let win_c = win.clone();
        let slot_c = rebuild_slot.clone();

        Rc::new(move || {
            while let Some(child) = col_c.first_child() {
                col_c.remove(&child);
            }

            let trigger_rebuild = {
                let slot_c = slot_c.clone();
                move || {
                    if let Some(f) = slot_c.borrow().as_ref().cloned() {
                        f();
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
        })
    };

    *rebuild_slot.borrow_mut() = Some(rebuild.clone());
    rebuild();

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
                st.config.save();
            }
        }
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
            st.config.save();
        }
        notify_layout_change(&st_c);
    });
    col.append(&scale);
}

fn short_path(p: &str) -> String {
    if p.len() <= 38 {
        p.to_string()
    } else {
        format!("…{}", &p[p.len() - 36..])
    }
}
