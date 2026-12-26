use crate::liquid_glass::{
    blit_over, render_liquid_panel, render_yoshuke_panel_scaled, DispMapCache, DockSectionsConfig,
    GlassEngine, GlassMaterial, LgType, SectionMode, Surface, YoshukeGlassConfig, CLASSIC_ID,
};
use crate::plasma_import::{
    is_natsuki_pet_running, read_plasma_pinned_apps, trigger_natsuki_pirouette,
};
use crate::liquid_glass::DockVisibility;
use crate::slides::Slides;
use crate::state::{
    notify_layout_change, notify_monitor_change, notify_pins_change, notify_secondary_change,
    notify_visual_change, notify_widgets_change, rgb_buf_to_texture, schedule_config_save,
    trim_heap, SharedState,
};
use crate::wallpaper::{paint_grid, paint_waves, scale_shared_buf, BackdropPyramid};
use gtk4::gdk;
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

            let (enabled, dark, engine, yosh_cfg, lg_type, veil) = {
                let st = st_c.borrow();
                let id = ed_c.borrow().clone();
                let t = if st.config.enabled {
                    st.config.type_of(&id).cloned()
                } else {
                    None
                };
                (
                    st.config.enabled,
                    st.config.dark,
                    st.config.glass_engine,
                    st.config.yoshuke.clone(),
                    t,
                    st.config.veil_rgba(GlassMaterial::Thin),
                )
            };

            let mut frame = pyramid.sharp.to_rgb_buf();
            let shapes = pv.shapes.clone();
            for s in &shapes {
                let l = s.cx - (s.w as f32) * 0.5;
                let t = s.cy - (s.h as f32) * 0.5;
                let panel = if enabled && engine == GlassEngine::Yoshuke123 {
                    render_yoshuke_panel_scaled(
                        &pyramid,
                        l,
                        t,
                        s.w,
                        s.h,
                        s.r,
                        &yosh_cfg,
                        veil,
                        dark,
                        1.0,
                        1.0,
                        &mut pv.disp_cache,
                    )
                } else {
                    render_liquid_panel(
                        &pyramid,
                        l,
                        t,
                        s.w,
                        s.h,
                        s.r,
                        lg_type.as_ref(),
                        veil,
                        &mut pv.disp_cache,
                    )
                };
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

            col_c.append(&make_section_label("Colores y temas"));
            col_c.append(&crate::settings_theme::build(
                &state_c,
                &area_c,
                Rc::new(trigger_rebuild.clone()),
            ));

            // 1b. Selector de motor de Liquid Glass: MiauLiquidGlass vs Liquid Glass de yoshuke123
            let (cur_engine, yosh_snap) = {
                let st = state_c.borrow();
                (st.config.glass_engine, st.config.yoshuke.clone())
            };
            col_c.append(&make_section_label("Motor de Cristal Líquido"));
            let engine_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            engine_row.set_margin_bottom(2);
            for eng in GlassEngine::ALL {
                let b = gtk4::Button::with_label(eng.label());
                b.add_css_class("chip-btn");
                b.set_hexpand(true);
                if eng == cur_engine {
                    b.add_css_class("chip-selected");
                }
                let st = state_c.clone();
                let area = area_c.clone();
                let reb = trigger_rebuild.clone();
                b.connect_clicked(move |_| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.glass_engine = eng;
                        s.config.save();
                    }
                    notify_visual_change(&st);
                    area.queue_draw();
                    reb();
                });
                engine_row.append(&b);
            }
            col_c.append(&engine_row);
            let eng_hint = gtk4::Label::new(Some(match cur_engine {
                GlassEngine::MiauLiquidGlass => {
                    "MiauLiquidGlass: motor óptico propio con perfiles, biseles y tipos por superficie."
                }
                GlassEngine::Yoshuke123 => {
                    "Liquid Glass de yoshuke123 (ryohsuke1231/liquid-glass): esquinas squircle, domo superelíptico, borde Fresnel direccional, AO interior y reflejos Oklab."
                }
            }));
            eng_hint.add_css_class("settings-hint");
            eng_hint.set_halign(gtk4::Align::Start);
            eng_hint.set_wrap(true);
            eng_hint.set_margin_bottom(6);
            col_c.append(&eng_hint);

            // 1c. Live KWin 6 GPU Liquid Glass plugin status + 1-click install/update/reload
            {
                let status = crate::kwin_glass_bridge::check_kwin_plugin_status();
                let kwin_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                kwin_row.set_margin_bottom(8);
                let (status_txt, btn_label) = match &status {
                    crate::kwin_glass_bridge::KwinPluginStatus::Active(ver) => (
                        format!(
                            "GPU KWin {ver}: Activo (refracción real a 60/120 FPS · 0% CPU)"
                        ),
                        "Recompilar",
                    ),
                    crate::kwin_glass_bridge::KwinPluginStatus::NeedsUpdate {
                        kwin_ver,
                        plugin_ver,
                    } => (
                        format!(
                            "KWin actualizado ({plugin_ver} → {kwin_ver}): requiere recompilar plugin GPU"
                        ),
                        "Actualizar ahora",
                    ),
                    crate::kwin_glass_bridge::KwinPluginStatus::Behind(_) => (
                        "Hay una versión nueva del cristal: también lo pone en las ventanas de Fotos".to_string(),
                        "Actualizar ahora",
                    ),
                    crate::kwin_glass_bridge::KwinPluginStatus::InstalledInactive(ver) => (
                        format!(
                            "Plugin GPU KWin {ver} instalado pero inactivo (usando respaldo)"
                        ),
                        "Activar GPU",
                    ),
                    crate::kwin_glass_bridge::KwinPluginStatus::NotInstalled(ver) => (
                        format!(
                            "Plugin GPU KWin {ver} no instalado (usando respaldo)"
                        ),
                        "Instalar GPU",
                    ),
                };
                let st_lbl = gtk4::Label::new(Some(&status_txt));
                st_lbl.add_css_class("settings-subtext");
                st_lbl.set_halign(gtk4::Align::Start);
                st_lbl.set_hexpand(true);
                st_lbl.set_wrap(true);
                kwin_row.append(&st_lbl);

                let act_btn = gtk4::Button::with_label(btn_label);
                act_btn.add_css_class("chip-btn");
                if !matches!(
                    status,
                    crate::kwin_glass_bridge::KwinPluginStatus::Active(_)
                ) {
                    act_btn.add_css_class("chip-selected");
                }
                let st_u = state_c.clone();
                let reb_u = trigger_rebuild.clone();
                let is_inactive = matches!(
                    status,
                    crate::kwin_glass_bridge::KwinPluginStatus::InstalledInactive(_)
                );
                act_btn.connect_clicked(move |b| {
                    b.set_sensitive(false);
                    if is_inactive && crate::kwin_glass_bridge::try_load_kwin_effect() {
                        crate::kwin_glass_bridge::sync_config(&st_u.borrow().config);
                        notify_visual_change(&st_u);
                        reb_u();
                        return;
                    }
                    b.set_label("Compilando...");
                    let st_d = st_u.clone();
                    let reb_d = reb_u.clone();
                    crate::kwin_glass_bridge::spawn_kwin_plugin_updater(move |_ok| {
                        crate::kwin_glass_bridge::sync_config(&st_d.borrow().config);
                        notify_visual_change(&st_d);
                        reb_d();
                    });
                });
                kwin_row.append(&act_btn);
                col_c.append(&kwin_row);
            }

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
            let live_on = state_c.borrow().config.live_backdrop_enabled;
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

            if cur_engine == GlassEngine::Yoshuke123 {
                // =========================================================================
                // Liquid Glass de yoshuke123 (port fiel de ryohsuke1231/liquid-glass)
                // =========================================================================
                col_c.append(&make_section_label("Ajustes de Liquid Glass de yoshuke123"));

                let reset_y_btn = gtk4::Button::with_label("Restaurar valores de yoshuke123");
                reset_y_btn.add_css_class("chip-btn");
                reset_y_btn.set_halign(gtk4::Align::Start);
                reset_y_btn.set_margin_bottom(6);
                {
                    let st = state_c.clone();
                    let pv = pv_c.clone();
                    let area = area_c.clone();
                    let reb = trigger_rebuild.clone();
                    reset_y_btn.connect_clicked(move |_| {
                        {
                            let mut s = st.borrow_mut();
                            s.config.yoshuke = YoshukeGlassConfig::default();
                            s.config.save();
                        }
                        pv.borrow_mut().disp_cache.clear();
                        notify_visual_change(&st);
                        area.queue_draw();
                        reb();
                    });
                }
                col_c.append(&reset_y_btn);

                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Desenfoque de fondo (blur_radius)",
                    yosh_snap.blur_radius,
                    0.0,
                    32.0,
                    0.5,
                    " px",
                    false,
                    |y, v| y.blur_radius = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Tinte / opacidad interior (tint_strength)",
                    yosh_snap.tint_strength,
                    0.0,
                    0.75,
                    0.01,
                    "",
                    true,
                    |y, v| y.tint_strength = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Grosor del domo (max_z)",
                    yosh_snap.max_z,
                    10.0,
                    180.0,
                    1.0,
                    "",
                    false,
                    |y, v| y.max_z = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Escala de refracción (displacement_scale)",
                    yosh_snap.displacement_scale,
                    0.0,
                    40.0,
                    0.5,
                    " px",
                    false,
                    |y, v| y.displacement_scale = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Perfil superelíptico N (profile_shape_n)",
                    yosh_snap.profile_shape_n,
                    1.2,
                    8.0,
                    0.1,
                    "",
                    false,
                    |y, v| y.profile_shape_n = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Índice de refracción (IOR)",
                    yosh_snap.ior,
                    1.05,
                    3.20,
                    0.02,
                    "",
                    false,
                    |y, v| y.ior = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Suavizado de esquinas squircle",
                    yosh_snap.corner_smoothing,
                    0.0,
                    1.0,
                    0.02,
                    "",
                    true,
                    |y, v| y.corner_smoothing = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Intensidad del borde luminoso (rim_intensity)",
                    yosh_snap.rim_intensity,
                    0.0,
                    2.0,
                    0.02,
                    "",
                    true,
                    |y, v| y.rim_intensity = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Ancho del borde luminoso (rim_width)",
                    yosh_snap.rim_width,
                    0.0,
                    8.0,
                    0.1,
                    " px",
                    false,
                    |y, v| y.rim_width = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Ángulo de luz (light_angle_deg)",
                    yosh_snap.light_angle_deg,
                    0.0,
                    360.0,
                    2.0,
                    "°",
                    false,
                    |y, v| y.light_angle_deg = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Sombra interior opuesta (ao_intensity)",
                    yosh_snap.ao_intensity,
                    0.0,
                    1.0,
                    0.02,
                    "",
                    true,
                    |y, v| y.ao_intensity = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Radio de sombra interior (ao_radius)",
                    yosh_snap.ao_radius,
                    0.5,
                    18.0,
                    0.5,
                    " px",
                    false,
                    |y, v| y.ao_radius = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Dispersión cromática (chroma_strength)",
                    yosh_snap.chroma_strength,
                    0.0,
                    1.0,
                    0.02,
                    "",
                    true,
                    |y, v| y.chroma_strength = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Brillo especular (specular_intensity)",
                    yosh_snap.specular_intensity,
                    0.0,
                    1.5,
                    0.02,
                    "",
                    true,
                    |y, v| y.specular_intensity = v,
                );
                add_yoshuke_slider(
                    &col_c,
                    &state_c,
                    &area_c,
                    "Resplandor de superficie (sheen_intensity)",
                    yosh_snap.sheen_intensity,
                    0.0,
                    0.8,
                    0.01,
                    "",
                    true,
                    |y, v| y.sheen_intensity = v,
                );
                col_c.append(&make_switch_row(
                    "Reflejos con el color del fondo (Oklab)",
                    yosh_snap.highlight_backdrop_color,
                    {
                        let st = state_c.clone();
                        let area = area_c.clone();
                        move |on| {
                            {
                                let mut s = st.borrow_mut();
                                s.config.yoshuke.highlight_backdrop_color = on;
                                s.config.save();
                            }
                            notify_visual_change(&st);
                            area.queue_draw();
                        }
                    },
                ));
                col_c.append(&make_switch_row(
                    "Invertir lente (cóncavo hacia dentro)",
                    yosh_snap.lens_flip,
                    {
                        let st = state_c.clone();
                        let area = area_c.clone();
                        move |on| {
                            {
                                let mut s = st.borrow_mut();
                                s.config.yoshuke.lens_flip = on;
                                s.config.save();
                            }
                            notify_visual_change(&st);
                            area.queue_draw();
                        }
                    },
                ));
            } else {
            // 5. Section: Tipo a editar (MiauLiquidGlass)
            col_c.append(&make_section_label("MiauLiquidGlass — Tipo a editar"));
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
            } // end MiauLiquidGlass vs Liquid Glass de yoshuke123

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

            let icons_on = state_c.borrow().config.desktop_icons;
            col_c.append(&make_switch_row("Mostrar los archivos de la carpeta Escritorio", icons_on, {
                let st = state_c.clone();
                move |on| {
                    st.borrow_mut().config.desktop_icons = on;
                    st.borrow().config.save();
                    notify_layout_change(&st);
                }
            }));
            let snap = state_c.borrow().config.desktop_snap;
            col_c.append(&make_switch_row("Acomodar en cuadrícula los iconos que suelto", snap, {
                let st = state_c.clone();
                move |on| {
                    st.borrow_mut().config.desktop_snap = on;
                    st.borrow().config.save();
                }
            }));
            const SIZES: [(i32, &str); 4] = [(32, "Chicos"), (48, "Medianos"), (64, "Grandes"), (80, "Enormes")];
            let size = state_c.borrow().config.desktop_icon_size;
            let active = SIZES.iter().position(|(px, _)| *px == size);
            col_c.append(&make_chips_row("Tamaño de esos iconos", &SIZES.map(|(_, name)| name), active, {
                let st = state_c.clone();
                move |i| {
                    {
                        let mut s = st.borrow_mut();
                        s.config.desktop_icon_size = SIZES[i].0;
                        s.config.save();
                    }
                    notify_layout_change(&st);
                }
            }));

            const WAYS: [(DockVisibility, &str); 3] = [
                (DockVisibility::Always, "Siempre visible"),
                (DockVisibility::Behind, "Detrás de las ventanas"),
                (DockVisibility::Hidden, "Se oculta sola"),
            ];
            let way = state_c.borrow().config.dock_visibility;
            let active = WAYS.iter().position(|(w, _)| *w == way);
            col_c.append(&make_chips_row("La barra", &WAYS.map(|(_, name)| name), active, {
                let st = state_c.clone();
                move |i| {
                    st.borrow_mut().config.dock_visibility = WAYS[i].0;
                    st.borrow().config.save();
                    notify_layout_change(&st);
                }
            }));

            const EVERY: [(u32, &str); 5] = [(0, "Nunca"), (10, "10 min"), (30, "30 min"), (60, "1 hora"), (1440, "1 día")];
            let slides = state_c.borrow().config.wallpaper_slides.clone();
            let minutes = slides.as_ref().map_or(0, |s| s.minutes);
            let active = EVERY.iter().position(|(m, _)| *m == minutes);
            col_c.append(&make_chips_row("Cambiar el fondo solo", &EVERY.map(|(_, name)| name), active, {
                let (st, win) = (state_c.clone(), win_c.clone());
                move |i| {
                    let minutes = EVERY[i].0;
                    let folder = st.borrow().config.wallpaper_slides.as_ref().map(|s| s.folder.clone());
                    match folder {
                        _ if minutes == 0 => {
                            st.borrow_mut().config.wallpaper_slides = None;
                            st.borrow().config.save();
                        }
                        Some(folder) => {
                            st.borrow_mut().config.wallpaper_slides = Some(Slides { folder, minutes });
                            st.borrow().config.save();
                        }
                        None => pick_slides_folder(&win, &st, minutes),
                    }
                }
            }));
            let folder = make_folder_row(&win_c, &state_c);
            col_c.append(&folder);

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
                    tools_mode: SectionMode::Visible,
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
                    tools_mode: SectionMode::Collapsed,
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

            add_mode_row(&col_c, "Herramientas (capturas, grabar, plugins)", cur_sec.tools_mode, |ds, m| ds.tools_mode = m);

            let ours = state_c.borrow().config.capture_key_ours.unwrap_or(true);
            col_c.append(&make_switch_row("Win + Shift + S abre la captura de miau-shell (si no, Spectacle)", ours, {
                let st = state_c.clone();
                move |on| {
                    let st = st.clone();
                    gtk4::glib::spawn_future_local(async move {
                        if crate::shortcuts::give_keys(crate::shortcuts::Keys::Capture, on).await {
                            st.borrow_mut().config.capture_key_ours = Some(on);
                            st.borrow().config.save();
                        }
                    });
                }
            }));
            if crate::recorder::available() {
                add_recording_rows(&col_c, &state_c);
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

/// Options of which one is active, with their name on the left.
fn make_chips_row(title: &str, options: &[&str], active: Option<usize>, on_pick: impl Fn(usize) + 'static) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let title = gtk4::Label::new(Some(title));
    title.set_hexpand(true);
    title.set_halign(gtk4::Align::Start);
    row.append(&title);
    let on_pick = Rc::new(on_pick);
    for (i, name) in options.iter().enumerate() {
        let chip = gtk4::Button::with_label(name);
        chip.add_css_class("chip-btn");
        if Some(i) == active {
            chip.add_css_class("chip-selected");
        }
        let on_pick = on_pick.clone();
        chip.connect_clicked(move |b| {
            let mut other = b.parent().and_then(|p| p.first_child());
            while let Some(o) = other {
                o.remove_css_class("chip-selected");
                other = o.next_sibling();
            }
            b.add_css_class("chip-selected");
            on_pick(i);
        });
        row.append(&chip);
    }
    row
}

/// How the screen is recorded. What changes most often is in the panel of tools.
fn add_recording_rows(col: &gtk4::Box, state: &SharedState) {
    use crate::recorder::{Quality, RecordConfig};
    let now = state.borrow().config.recording.clone();
    let set = |change: fn(&mut RecordConfig, usize)| {
        let state = state.clone();
        move |i: usize| {
            let mut st = state.borrow_mut();
            change(&mut st.config.recording, i);
            st.config.save();
        }
    };
    const FPS: [u32; 3] = [30, 60, 120];
    const SECONDS: [u32; 4] = [15, 30, 60, 300];
    col.append(&make_section_label("Grabación de pantalla"));
    let names = Quality::ALL.map(|(_, name)| name);
    let active = Quality::ALL.iter().position(|(q, _)| *q == now.quality);
    col.append(&make_chips_row("Calidad", &names, active, set(|c, i| c.quality = Quality::ALL[i].0)));
    let active = FPS.iter().position(|f| *f == now.fps);
    col.append(&make_chips_row("Cuadros por segundo", &["30", "60", "120"], active, set(|c, i| c.fps = FPS[i])));
    let active = SECONDS.iter().position(|s| *s == now.replay_seconds);
    let times = ["15 s", "30 s", "1 min", "5 min"];
    col.append(&make_chips_row("Repetición instantánea", &times, active, set(|c, i| c.replay_seconds = SECONDS[i])));
    let tracks = set(|c, on| c.two_tracks = on == 1);
    col.append(&make_switch_row("Micrófono en una pista aparte, para editar", now.two_tracks, move |on| tracks(on as usize)));
    let st = state.clone();
    col.append(&make_switch_row("Win + R y sus variantes graban con miau-shell (si no, Spectacle)", now.keys_ours.unwrap_or(true), move |on| {
        let st = st.clone();
        gtk4::glib::spawn_future_local(async move {
            if crate::shortcuts::give_keys(crate::shortcuts::Keys::Record, on).await {
                st.borrow_mut().config.recording.keys_ours = Some(on);
                st.borrow().config.save();
            }
        });
    }));
}

/// Asks for the folder with the wallpapers and shows the first one.
fn pick_slides_folder(win: &gtk4::Window, state: &SharedState, minutes: u32) {
    let dialog = gtk4::FileDialog::builder().title("Carpeta con los fondos").build();
    let state = state.clone();
    dialog.select_folder(Some(win), gtk4::gio::Cancellable::NONE, move |chosen| {
        let Some(folder) = chosen.ok().and_then(|f| f.path()) else {
            return;
        };
        let folder = folder.to_string_lossy().into_owned();
        state.borrow_mut().config.wallpaper_slides = Some(Slides { folder, minutes });
        state.borrow().config.save();
        crate::slides::next(&state);
    });
}

fn make_folder_row(win: &gtk4::Window, state: &SharedState) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let folder = state.borrow().config.wallpaper_slides.as_ref().map(|s| s.folder.clone());
    let text = folder.map_or("Al elegir cada cuánto, te pregunto la carpeta".to_string(), |f| format!("Carpeta: {}", short_path(&f)));
    let label = gtk4::Label::new(Some(&text));
    label.add_css_class("settings-subtext");
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Start);
    row.append(&label);
    if let Some(s) = state.borrow().config.wallpaper_slides.clone() {
        let change = gtk4::Button::with_label("Otra carpeta…");
        change.add_css_class("chip-btn");
        let (win, state) = (win.clone(), state.clone());
        change.connect_clicked(move |_| pick_slides_folder(&win, &state, s.minutes));
        row.append(&change);
    }
    row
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
fn add_yoshuke_slider<F>(
    col: &gtk4::Box,
    state: &SharedState,
    preview_area: &gtk4::DrawingArea,
    label: &str,
    cur: f32,
    min: f32,
    max: f32,
    step: f32,
    unit: &str,
    pct: bool,
    setter: F,
) where
    F: Fn(&mut YoshukeGlassConfig, f32) + 'static,
{
    let unit_s = unit.to_string();
    let fmt = move |v: f32| -> String {
        if pct {
            format!("{} %", (v * 100.0).round() as i32)
        } else if step >= 1.0 {
            format!("{}{}", v.round() as i32, unit_s)
        } else {
            format!("{:.2}{}", v, unit_s)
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
    scale.connect_value_changed(move |s| {
        let v = s.value() as f32;
        val_lbl.set_text(&fmt(v));
        {
            let mut st = st_c.borrow_mut();
            setter(&mut st.config.yoshuke, v);
        }
        schedule_config_save(&st_c);
        notify_visual_change(&st_c);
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
