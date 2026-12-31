//! "Cristal": how the glass bends and colors what is behind it, with pieces of the shell to see it.

use super::rows::{buttons, Sheet, Unit};
use super::{Settings, Then};
use crate::kwin_glass_bridge::{self as kwin, KwinPluginStatus as Plugin};
use crate::liquid_glass::{
    blit_over, render_liquid_panel, render_yoshuke_panel_scaled, DispMapCache, GlassEngine, GlassMaterial, LgType, ShellConfig, Surface,
    YoshukeGlassConfig, CLASSIC_ID,
};
use crate::state::{notify_visual_change, rgb_buf_to_texture, SharedState};
use crate::ui;
use crate::wallpaper::{paint_grid, paint_waves, scale_shared_buf, BackdropPyramid, RgbBuf};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const HEIGHT: i32 = 200;
const LENS: f32 = 96.0;
const THUMB: (u32, u32) = (124, 72);

#[derive(Clone, Copy, PartialEq)]
enum Behind {
    Wallpaper,
    Grid,
    Waves,
}

/// The pieces over a picture. It only exists drawn while its section is open.
pub struct Scene {
    root: gtk4::Overlay,
    area: gtk4::DrawingArea,
    /// Name of what is being edited, on the panel.
    title: gtk4::Label,
    icons: gtk4::Box,
    inner: Rc<Inner>,
}

struct Inner {
    state: SharedState,
    /// The style being edited.
    style: RefCell<String>,
    behind: Cell<Behind>,
    picture: RefCell<Option<((u32, u32), Behind, String, BackdropPyramid)>>,
    /// Center of the lens, as a part of the size.
    lens: Cell<(f32, f32)>,
    maps: RefCell<DispMapCache>,
}

impl Inner {
    fn draw(&self, w: u32, h: u32) -> RgbBuf {
        let st = self.state.borrow();
        let label = st.backdrop.source_label.clone();
        let mut picture = self.picture.borrow_mut();
        let good = picture.as_ref().is_some_and(|(size, behind, of, _)| {
            *size == (w, h) && *behind == self.behind.get() && (*behind != Behind::Wallpaper || *of == label)
        });
        if !good {
            let sharp = match self.behind.get() {
                Behind::Wallpaper => crop(&st.backdrop, w, h),
                Behind::Grid => paint_grid(w, h),
                Behind::Waves => paint_waves(w, h),
            };
            *picture = Some(((w, h), self.behind.get(), label.clone(), BackdropPyramid::from_sharp(sharp, label)));
        }
        let Some((.., pyramid)) = picture.as_ref() else {
            return RgbBuf::new(w, h);
        };
        let c = &st.config;
        let style = if c.enabled { c.type_of(&self.style.borrow()).cloned() } else { None };
        let mut frame = pyramid.sharp.to_rgb_buf();
        let (fw, fh) = (w as f32, h as f32);
        let (bar_w, bar_h) = (BAR.0.min(fw - 40.0), BAR.1);
        let lens = self.lens.get();
        let pieces = [
            (PANEL.0, PANEL.1, PANEL.2, PANEL.3, 22.0),
            ((fw - bar_w) / 2.0, fh - bar_h - 14.0, bar_w, bar_h, -1.0),
            (lens.0 * fw - LENS / 2.0, lens.1 * fh - LENS / 2.0, LENS, LENS, LENS / 2.0),
        ];
        let mut maps = self.maps.borrow_mut();
        for (i, (x, y, pw, ph, r)) in pieces.into_iter().enumerate() {
            // The lens is always round
            let r = if i == 2 { r } else { crate::theme::radius(r) };
            let piece = paint(c, pyramid, (x, y, pw as u32, ph as u32), r, style.as_ref(), &mut maps);
            blit_over(&mut frame, &piece, x.round() as i32, y.round() as i32);
        }
        frame
    }
}

/// Place and size of the panel, and size of the taskbar.
const PANEL: (f32, f32, f32, f32) = (22.0, 18.0, 270.0, 100.0);
const BAR: (f32, f32) = (400.0, 54.0);

/// The middle of the wallpaper, at its size: shrunk, nothing would look like it does on the screen.
fn crop(of: &BackdropPyramid, w: u32, h: u32) -> RgbBuf {
    let from = &of.sharp;
    if from.w < w || from.h < h {
        return scale_shared_buf(from, w, h);
    }
    let (left, top) = ((from.w - w) / 2, (from.h - h) / 2);
    let mut out = RgbBuf::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let c = from.sample_rgb((left + x) as f32, (top + y) as f32);
            let at = ((y * w + x) * 3) as usize;
            for i in 0..3 {
                out.data[at + i] = (c[i] * 255.0).round() as u8;
            }
        }
    }
    out
}

fn paint(
    c: &ShellConfig,
    behind: &BackdropPyramid,
    (x, y, w, h): (f32, f32, u32, u32),
    radius: f32,
    style: Option<&LgType>,
    maps: &mut DispMapCache,
) -> crate::wallpaper::ImageBuf {
    let veil = c.veil_rgba(GlassMaterial::Thin);
    if c.enabled && c.glass_engine == GlassEngine::Yoshuke123 {
        render_yoshuke_panel_scaled(behind, x, y, w, h, radius, &c.yoshuke, veil, c.dark, 1.0, 1.0, maps)
    } else {
        render_liquid_panel(behind, x, y, w, h, radius, style, veil, maps)
    }
}

impl Scene {
    pub fn new(state: &SharedState) -> Self {
        let style = state.borrow().config.type_for(Surface::Taskbar).map_or("liquid".into(), |t| t.id.clone());
        let inner = Rc::new(Inner {
            state: state.clone(),
            style: RefCell::new(style),
            behind: Cell::new(Behind::Wallpaper),
            picture: RefCell::default(),
            lens: Cell::new((0.72, 0.36)),
            maps: RefCell::default(),
        });
        let area = gtk4::DrawingArea::new();
        area.set_content_height(HEIGHT);
        area.set_hexpand(true);
        {
            let inner = inner.clone();
            area.set_draw_func(move |_, cr, w, h| {
                if w < 200 || h < 100 {
                    return;
                }
                let frame = rgb_buf_to_texture(inner.draw(w as u32, h as u32));
                let snap = gtk4::Snapshot::new();
                snap.append_texture(&frame, &gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
                if let Some(node) = snap.to_node() {
                    node.draw(cr);
                }
            });
        }
        let drag = gtk4::GestureDrag::new();
        let from = Rc::new(Cell::new((0.0, 0.0)));
        {
            let (inner, from, area) = (inner.clone(), from.clone(), area.downgrade());
            drag.connect_drag_begin(move |g, x, y| {
                let Some(area) = area.upgrade() else { return };
                let (w, h) = (area.width() as f32, area.height() as f32);
                let lens = inner.lens.get();
                let at = (lens.0 * w, lens.1 * h);
                if (x as f32 - at.0).hypot(y as f32 - at.1) > LENS / 2.0 {
                    g.set_state(gtk4::EventSequenceState::Denied);
                    return;
                }
                from.set(at);
            });
        }
        {
            let (inner, area) = (inner.clone(), area.downgrade());
            drag.connect_drag_update(move |_, dx, dy| {
                let Some(area) = area.upgrade() else { return };
                let (w, h) = (area.width().max(1) as f32, area.height().max(1) as f32);
                let (x, y) = from.get();
                inner.lens.set((((x + dx as f32) / w).clamp(0.0, 1.0), ((y + dy as f32) / h).clamp(0.0, 1.0)));
                area.queue_draw();
            });
        }
        area.add_controller(drag);
        // It keeps nothing while it is not seen
        {
            let inner = inner.clone();
            area.connect_unmap(move |_| {
                inner.picture.take();
                inner.maps.borrow_mut().clear();
            });
        }

        let root = gtk4::Overlay::new();
        root.add_css_class("set-scene");
        root.set_overflow(gtk4::Overflow::Hidden);
        root.set_child(Some(&area));
        let text = ui::vbox(2);
        text.set_halign(gtk4::Align::Start);
        text.set_valign(gtk4::Align::Start);
        text.set_margin_start(PANEL.0 as i32 + 18);
        text.set_margin_top(PANEL.1 as i32 + 14);
        text.set_can_target(false);
        let title = ui::label("", "p-title");
        title.set_max_width_chars(20);
        text.append(&title);
        let hint = ui::paragraph("Arrastra la lupa para ver cómo dobla lo que hay detrás", "p-text");
        hint.set_max_width_chars(28);
        text.append(&hint);
        root.add_overlay(&text);
        let icons = ui::hbox(14);
        icons.set_halign(gtk4::Align::Center);
        icons.set_valign(gtk4::Align::End);
        icons.set_margin_bottom(14 + 10);
        icons.set_can_target(false);
        root.add_overlay(&icons);
        let options = ui::choices(&[("", "Mi fondo"), ("", "Rejilla"), ("", "Ondas")], 0, {
            let (inner, area) = (inner.clone(), area.clone());
            move |i| {
                inner.behind.set([Behind::Wallpaper, Behind::Grid, Behind::Waves][i]);
                area.queue_draw();
            }
        });
        options.add_css_class("set-behind");
        options.set_homogeneous(false);
        options.set_halign(gtk4::Align::End);
        options.set_valign(gtk4::Align::Start);
        root.add_overlay(&options);
        Self { root, area, title, icons, inner }
    }

    pub fn redraw(&self) {
        self.area.queue_draw();
    }

    fn forget_shapes(&self) {
        self.inner.maps.borrow_mut().clear();
    }

    fn style(&self) -> String {
        self.inner.style.borrow().clone()
    }

    fn edit(&self, id: &str) {
        self.inner.style.replace(id.into());
        self.redraw();
    }

    /// The applications of the taskbar, on the one of the scene.
    fn refresh(&self, title: &str) {
        self.title.set_text(title);
        ui::clear(&self.icons);
        let st = self.inner.state.borrow();
        let pinned = st.config.pinned_apps.iter().filter_map(|id| st.app_by_id(id));
        for app in pinned.take(7) {
            self.icons.append(&crate::icons::make_themed_icon(&app.icon, 34));
        }
    }
}

pub fn fill(sheet: &Sheet) {
    let ui = &sheet.ui;
    let c = ui.state.borrow().config.clone();
    // What was being edited may have been deleted
    let style = c.type_of(&ui.scene.style()).or(c.types.first()).cloned().unwrap_or_else(|| LgType::defaults()[0].clone());
    ui.scene.edit(&style.id);
    let ours = c.glass_engine == GlassEngine::MiauLiquidGlass;
    sheet.pin(&ui.scene.root);
    ui.scene.refresh(match (c.enabled, ours) {
        (false, _) => "Sin cristal",
        (_, false) => "yoshuke123",
        _ => &style.name,
    });

    let g = sheet.group("");
    g.toggle("Cristal líquido", "Apagado, los paneles solo desenfocan lo de atrás", c.enabled, |me, on| {
        me.change(Then::Look, |c| c.enabled = on);
        me.refill();
    });
    let engines = GlassEngine::ALL.map(|e| if e == GlassEngine::MiauLiquidGlass { "miau" } else { "yoshuke123" });
    let detail = "miau tiene un estilo para cada parte de la shell; yoshuke123, uno solo para todo";
    g.pick("Motor", detail, &engines, GlassEngine::ALL.iter().position(|e| *e == c.glass_engine), |me, i| {
        me.change(Then::Look, |c| c.glass_engine = GlassEngine::ALL[i]);
        me.refill();
    });
    g.switch("Ver las ventanas de atrás en vivo", "Lo dibuja KWin con la tarjeta gráfica", c.live_backdrop_enabled, Then::Look, |c, on| {
        c.live_backdrop_enabled = on;
    });
    plugin(ui, &g);

    if ours {
        styles(sheet, &c, &style);
    } else {
        yoshuke(sheet, &c.yoshuke);
    }
}

/// The effect that makes KWin bend what is behind.
fn plugin(ui: &Rc<Settings>, g: &super::rows::Group) {
    let status = kwin::check_kwin_plugin_status();
    let (detail, label) = match &status {
        Plugin::Active(v) => (format!("Funcionando en KWin {v}"), "Recompilar"),
        Plugin::NeedsUpdate { kwin_ver, plugin_ver } => (format!("KWin pasó de {plugin_ver} a {kwin_ver}: hay que compilarlo de nuevo"), "Actualizar"),
        Plugin::InstalledInactive(v) => (format!("Instalado en KWin {v}, pero apagado"), "Activar"),
        Plugin::NotInstalled(v) => (format!("No está instalado en KWin {v}: el cristal se ve más sencillo"), "Instalar"),
    };
    let b = ui::text_button(label);
    if !matches!(status, Plugin::Active(_)) {
        b.add_css_class("p-btn-main");
    }
    let asleep = matches!(status, Plugin::InstalledInactive(_));
    let me = Rc::downgrade(ui);
    b.connect_clicked(move |b| {
        let Some(me) = me.upgrade() else { return };
        b.set_sensitive(false);
        let state = me.state.clone();
        let me = Rc::downgrade(&me);
        let done = move || {
            kwin::sync_config(&state.borrow().config);
            notify_visual_change(&state);
            if let Some(me) = me.upgrade() {
                me.refill();
            }
        };
        if asleep && kwin::try_load_kwin_effect() {
            return done();
        }
        b.set_label("Compilando…");
        kwin::spawn_kwin_plugin_updater(move |_| done());
    });
    g.row("Efecto de KWin", &detail, &b);
}

fn styles(sheet: &Sheet, c: &ShellConfig, style: &LgType) {
    let ui = &sheet.ui;
    let grid = gtk4::FlowBox::new();
    grid.add_css_class("set-cards");
    grid.set_selection_mode(gtk4::SelectionMode::None);
    grid.set_max_children_per_line(8);
    grid.set_column_spacing(10);
    grid.set_row_spacing(10);
    grid.set_halign(gtk4::Align::Start);
    // With many lines close together, to see how each one bends them
    let small = BackdropPyramid::from_sharp(paint_waves(THUMB.0, THUMB.1), String::new());
    let mut maps = DispMapCache::default();
    for t in &c.types {
        let mut frame = small.sharp.to_rgb_buf();
        let (w, h) = (92, 44);
        let at = ((THUMB.0 - w) as f32 / 2.0, (THUMB.1 - h) as f32 / 2.0);
        let piece = paint(c, &small, (at.0, at.1, w, h), 22.0, Some(t), &mut maps);
        blit_over(&mut frame, &piece, at.0 as i32, at.1 as i32);
        let picture = gtk4::Picture::for_paintable(&rgb_buf_to_texture(frame));
        picture.add_css_class("set-picture");
        picture.set_overflow(gtk4::Overflow::Hidden);
        picture.set_size_request(THUMB.0 as i32, THUMB.1 as i32);
        let b = gtk4::Button::new();
        b.add_css_class("set-card");
        if t.id == style.id {
            b.add_css_class("set-card-on");
        }
        let inside = ui::vbox(6);
        inside.append(&picture);
        let name = ui::label(&t.name, "p-text");
        name.set_xalign(0.5);
        name.set_max_width_chars(12);
        inside.append(&name);
        b.set_child(Some(&inside));
        let id = t.id.clone();
        ui.when_clicked(&b, move |me| {
            me.scene.edit(&id);
            me.refill();
        });
        grid.insert(&b, -1);
    }
    sheet.piece(&ui::label("Estilos", "set-section"));
    sheet.piece(&grid);

    let g = sheet.group(&format!("Estilo “{}”", style.name));
    let name = gtk4::Entry::new();
    name.add_css_class("p-entry");
    name.set_text(&style.name);
    name.set_max_length(24);
    let rename = {
        let (id, me) = (style.id.clone(), Rc::downgrade(ui));
        move |name: &gtk4::Entry| {
            let text = name.text().trim().to_string();
            let Some(me) = me.upgrade().filter(|_| !text.is_empty()) else { return };
            me.change(Then::Nothing, |c| {
                if let Some(t) = c.type_of_mut(&id) {
                    t.name = text;
                }
            });
            me.refill();
        }
    };
    name.connect_activate(rename);
    let control = ui::hbox(8);
    control.append(&name);
    let copy = {
        let from = style.clone();
        Box::new(move |me: &Rc<Settings>| {
            let made = me.state.borrow_mut().config.duplicate_type(&from);
            me.scene.edit(&made.id);
            me.refill();
        })
    };
    let id = style.id.clone();
    let last: (&str, Box<dyn Fn(&Rc<Settings>)>) = if style.is_builtin() {
        ("Como de fábrica", Box::new(move |me| {
            me.change(Then::Look, |c| c.reset_type(&id));
            me.scene.forget_shapes();
            me.refill();
        }))
    } else {
        ("Eliminar", Box::new(move |me| {
            me.change(Then::Look, |c| c.remove_type(&id));
            me.refill();
        }))
    };
    control.append(&buttons(ui, vec![("Duplicar", copy), last]));
    g.row("Nombre", "Enter lo guarda", &control);

    type Set = fn(&mut LgType, f32);
    type Row = (&'static str, &'static str, f32, (f64, f64, f64), Unit, Set);
    let t = style;
    let shape: [Row; 6] = [
        ("Refracción", "Cuánto dobla; negativa, hacia adentro", t.refraction, (-80.0, 200.0, 1.0), Unit::Whole(""), |t, v| t.refraction = v),
        ("Ancho del canto", "", t.bevel, (1.0, 80.0, 1.0), Unit::Whole(" px"), |t, v| t.bevel = v),
        ("Caída del canto", "De suave a abrupta", t.profile, (1.05, 12.0, 0.05), Unit::Decimal(""), |t, v| t.profile = v),
        ("Grosor del vidrio", "", t.thickness, (0.05, 12.0, 0.05), Unit::Decimal(""), |t, v| t.thickness = v),
        ("Hilo de luz", "La línea brillante de la orilla", t.rim, (0.1, 8.0, 0.1), Unit::Decimal(" px"), |t, v| t.rim = v),
        ("Índice de refracción", "1 es aire, 1.5 vidrio, 2.4 diamante", t.ior, (1.0, 3.0, 0.01), Unit::Decimal(""), |t, v| t.ior = v),
    ];
    let material: [Row; 7] = [
        ("Escarcha", "Desenfoque del centro", t.frost, (0.0, 1.0, 0.01), Unit::Percent, |t, v| t.frost = v),
        ("Canto nítido", "", t.rim_clear, (0.0, 1.0, 0.01), Unit::Percent, |t, v| t.rim_clear = v),
        ("Arcoíris del canto", "Negativo, con los colores al revés", t.chroma, (-1.0, 1.0, 0.01), Unit::Percent, |t, v| t.chroma = v),
        ("Brillo", "", t.specular, (0.0, 3.0, 0.01), Unit::Percent, |t, v| t.specular = v),
        ("Sombra interior", "Negativa, aclara", t.shade, (-1.0, 2.0, 0.01), Unit::Percent, |t, v| t.shade = v),
        ("Saturación", "", t.saturation, (0.0, 3.0, 0.01), Unit::Percent, |t, v| t.saturation = v),
        ("Tinte", "Cuánto se nota el color del tema", t.tint, (0.0, 2.0, 0.01), Unit::Percent, |t, v| t.tint = v),
    ];
    for (title, rows) in [("Forma", &shape[..]), ("Material", &material[..])] {
        let g = sheet.group(title);
        for (name, detail, value, range, unit, set) in rows.iter().copied() {
            let id = t.id.clone();
            g.slider(name, detail, value, range, unit, Then::Look, move |c, v| {
                if let Some(t) = c.type_of_mut(&id) {
                    set(t, v as f32);
                }
            });
        }
    }

    let g = sheet.group("Qué estilo usa cada parte");
    let ids: Vec<String> = c.types.iter().map(|t| t.id.clone()).chain([CLASSIC_ID.to_string()]).collect();
    let names: Vec<&str> = c.types.iter().map(|t| t.name.as_str()).chain(["Sin refracción"]).collect();
    for part in Surface::ALL {
        let name = match part {
            Surface::Taskbar => "Barra de tareas",
            Surface::Launcher => "Cajón y paneles",
            Surface::Menus => "Menús",
            Surface::Widgets => "Widgets del escritorio",
            Surface::Buttons => "Botones",
        };
        let now = ids.iter().position(|id| id == c.id_for(part)).unwrap_or(0);
        let ids = ids.clone();
        g.list(name, "", &names, now, move |me, i| {
            if let Some(id) = ids.get(i).cloned() {
                me.change(Then::Look, |c| {
                    c.surfaces.insert(part, id);
                });
            }
        });
    }
}

fn yoshuke(sheet: &Sheet, y: &YoshukeGlassConfig) {
    type Set = fn(&mut YoshukeGlassConfig, f32);
    type Row = (&'static str, &'static str, f32, (f64, f64, f64), Unit, Set);
    let shape: [Row; 6] = [
        ("Refracción", "Cuánto dobla lo que hay detrás", y.displacement_scale, (0.0, 40.0, 0.5), Unit::Decimal(" px"), |y, v| y.displacement_scale = v),
        ("Altura del domo", "", y.max_z, (10.0, 180.0, 1.0), Unit::Whole(""), |y, v| y.max_z = v),
        ("Forma del domo", "De redondo a plano", y.profile_shape_n, (1.2, 8.0, 0.1), Unit::Decimal(""), |y, v| y.profile_shape_n = v),
        ("Índice de refracción", "1 es aire, 1.5 vidrio, 2.4 diamante", y.ior, (1.05, 3.2, 0.02), Unit::Decimal(""), |y, v| y.ior = v),
        ("Suavidad de las esquinas", "", y.corner_smoothing, (0.0, 1.0, 0.02), Unit::Percent, |y, v| y.corner_smoothing = v),
        ("Arcoíris del canto", "", y.chroma_strength, (0.0, 1.0, 0.02), Unit::Percent, |y, v| y.chroma_strength = v),
    ];
    let material: [Row; 2] = [
        ("Desenfoque", "", y.blur_radius, (0.0, 32.0, 0.5), Unit::Decimal(" px"), |y, v| y.blur_radius = v),
        ("Tinte", "Cuánto se nota el color del tema", y.tint_strength, (0.0, 0.75, 0.01), Unit::Percent, |y, v| y.tint_strength = v),
    ];
    let light: [Row; 7] = [
        ("Línea de luz", "", y.rim_intensity, (0.0, 2.0, 0.02), Unit::Percent, |y, v| y.rim_intensity = v),
        ("Ancho de la línea", "", y.rim_width, (0.0, 8.0, 0.1), Unit::Decimal(" px"), |y, v| y.rim_width = v),
        ("De dónde viene la luz", "", y.light_angle_deg, (0.0, 360.0, 2.0), Unit::Whole("°"), |y, v| y.light_angle_deg = v),
        ("Brillo", "", y.specular_intensity, (0.0, 1.5, 0.02), Unit::Percent, |y, v| y.specular_intensity = v),
        ("Resplandor", "", y.sheen_intensity, (0.0, 0.8, 0.01), Unit::Percent, |y, v| y.sheen_intensity = v),
        ("Sombra interior", "Del lado contrario a la luz", y.ao_intensity, (0.0, 1.0, 0.02), Unit::Percent, |y, v| y.ao_intensity = v),
        ("Ancho de la sombra", "", y.ao_radius, (0.5, 18.0, 0.5), Unit::Decimal(" px"), |y, v| y.ao_radius = v),
    ];
    let fill = |g: &super::rows::Group, rows: &[Row]| {
        for (name, detail, value, range, unit, set) in rows.iter().copied() {
            g.slider(name, detail, value, range, unit, Then::Look, move |c, v| set(&mut c.yoshuke, v as f32));
        }
    };
    let g = sheet.group("Forma");
    fill(&g, &shape);
    g.switch("Hacia adentro", "Como una lente cóncava", y.lens_flip, Then::Look, |c, on| c.yoshuke.lens_flip = on);
    fill(&sheet.group("Material"), &material);
    let g = sheet.group("Luz");
    fill(&g, &light);
    g.switch("Reflejos con el color del fondo", "", y.highlight_backdrop_color, Then::Look, |c, on| c.yoshuke.highlight_backdrop_color = on);
    g.button("Valores de fábrica", "", "Restaurar", |me| {
        me.change(Then::Look, |c| c.yoshuke = YoshukeGlassConfig::default());
        me.scene.forget_shapes();
        me.refill();
    });
}
