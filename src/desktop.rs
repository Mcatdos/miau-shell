use crate::context_menu::{ContextMenuEntry, GlassContextMenu};
use crate::launch_anim::LaunchAnimator;
use crate::liquid_glass::{
    render_liquid_panel, DesktopWidgetConfig, DesktopWidgetKind, GlassMaterial, Surface,
};
use crate::state::{
    image_buf_to_texture, make_app_icon, notify_layout_change, notify_visual_change,
    notify_widgets_change, rgb_buf_to_texture, trim_heap, SharedState,
};
use chrono::Local;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::RefCell;
use std::fs;
use std::process::{Command, Stdio};
use std::rc::Rc;

/// Fullscreen Wayland Background desktop surface: renders the wallpaper + draggable
/// Liquid Glass widgets, KDE Plasmoids, and app shortcuts + Liquid Glass right-click menu.
pub fn build_desktop(
    app: &gtk4::Application,
    state: SharedState,
    monitor: Option<&gtk4::gdk::Monitor>,
    ctx_menu: GlassContextMenu,
    animator: LaunchAnimator,
    on_toggle_launcher: Rc<dyn Fn()>,
    on_open_widgets: Rc<dyn Fn()>,
    on_open_settings: Rc<dyn Fn()>,
) -> gtk4::Window {
    let win = gtk4::Window::builder()
        .application(app)
        .title("MiauShell Desktop")
        .decorated(false)
        .build();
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

    let overlay = gtk4::Overlay::new();

    // 1. Fullscreen Wallpaper surface (cached 3-byte RGB texture -> 0 MB cloned on redraw!)
    let wall_area = gtk4::DrawingArea::new();
    wall_area.set_hexpand(true);
    wall_area.set_vexpand(true);
    let wall_tex_cache: Rc<RefCell<Option<(u64, gtk4::gdk::MemoryTexture)>>> =
        Rc::new(RefCell::new(None));
    {
        let st_c = state.clone();
        let cache_c = wall_tex_cache.clone();
        wall_area.set_draw_func(move |_area, cr, width, height| {
            if width < 4 || height < 4 {
                return;
            }
            let ver = st_c.borrow().visual_version;
            let tex = {
                let mut cache = cache_c.borrow_mut();
                if let Some((k, t)) = cache.as_ref() {
                    if *k == ver {
                        t.clone()
                    } else {
                        let t = rgb_buf_to_texture(&st_c.borrow().backdrop.sharp);
                        *cache = Some((ver, t.clone()));
                        t
                    }
                } else {
                    let t = rgb_buf_to_texture(&st_c.borrow().backdrop.sharp);
                    *cache = Some((ver, t.clone()));
                    t
                }
            };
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

    // 2. Draggable desktop widgets canvas
    let canvas = gtk4::Fixed::new();
    canvas.set_hexpand(true);
    canvas.set_vexpand(true);

    // 3. Left-click on wallpaper dismisses any open context menu
    {
        let left_click = gtk4::GestureClick::new();
        left_click.set_button(1);
        let menu_h = ctx_menu.clone();
        left_click.connect_pressed(move |_, _, _, _| {
            menu_h.hide();
        });
        wall_area.add_controller(left_click);
    }

    // 4. Right-click desktop context menu (PlasmaShell style + Liquid Glass!)
    {
        let right_click = gtk4::GestureClick::new();
        right_click.set_button(3);
        let menu_d = ctx_menu.clone();
        let win_p = win.clone();
        let st_p = state.clone();
        let cb_widgets = on_open_widgets.clone();
        let cb_settings = on_open_settings.clone();
        let cb_launcher = on_toggle_launcher.clone();
        right_click.connect_pressed(move |_, _, x, y| {
            let entries = vec![
                ContextMenuEntry::Header {
                    icon: "user-desktop".into(),
                    title: "Escritorio".into(),
                    subtitle: Some("MiauShell Liquid Glass".into()),
                },
                ContextMenuEntry::Separator,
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
            ];
            menu_d.show_at(x as i32, y as i32, false, entries);
        });
        wall_area.add_controller(right_click);
    }

    // Rebuild all desktop widgets on canvas
    let widget_draw_areas: Rc<RefCell<Vec<gtk4::DrawingArea>>> = Rc::new(RefCell::new(Vec::new()));

    let rebuild_widgets: Rc<dyn Fn()> = {
        let state_w = state.clone();
        let canvas_c = canvas.clone();
        let areas_c = widget_draw_areas.clone();
        let anim_c = animator.clone();
        Rc::new(move || {
            while let Some(child) = canvas_c.first_child() {
                canvas_c.remove(&child);
            }
            areas_c.borrow_mut().clear();

            let widgets_list = state_w.borrow().config.desktop_widgets.clone();
            for wcfg in widgets_list {
                let (widget_node, glass_area) =
                    build_single_desktop_widget(&wcfg, &canvas_c, state_w.clone(), anim_c.clone());
                canvas_c.put(&widget_node, wcfg.x, wcfg.y);
                areas_c.borrow_mut().push(glass_area);
            }
        })
    };

    rebuild_widgets();

    overlay.set_child(Some(&wall_area));
    overlay.add_overlay(&canvas);
    win.set_child(Some(&overlay));

    // Register listeners
    {
        let wall_c = wall_area.clone();
        let areas_c = widget_draw_areas.clone();
        let win_c = win.clone();
        let st_c = state.clone();
        let wcache_c = wall_tex_cache.clone();
        let on_vis = Rc::new(move || {
            let (dark, enabled) = {
                let st = st_c.borrow();
                (st.config.dark, st.config.desktop_enabled)
            };
            win_c.set_visible(enabled);
            if !enabled {
                *wcache_c.borrow_mut() = None;
                trim_heap();
                return;
            }
            if dark {
                win_c.remove_css_class("light-glass-text");
            } else {
                win_c.add_css_class("light-glass-text");
            }
            wall_c.queue_draw();
            for a in areas_c.borrow().iter() {
                a.queue_draw();
            }
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis);
        st.on_widgets_change.push(rebuild_widgets);

        let win_m = win.clone();
        let wall_m = wall_area.clone();
        let st_m = state.clone();
        st.on_monitor_change.push(Rc::new(move |mon| {
            if gtk4_layer_shell::is_supported() {
                let enabled = st_m.borrow().config.desktop_enabled;
                win_m.set_visible(false);
                win_m.set_monitor(Some(mon));
                if enabled {
                    win_m.present();
                    wall_m.queue_draw();
                }
            }
        }));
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

    let wall_area = gtk4::DrawingArea::new();
    wall_area.set_hexpand(true);
    wall_area.set_vexpand(true);
    let wall_tex_cache: Rc<RefCell<Option<((u64, i32, i32), gtk4::gdk::MemoryTexture)>>> =
        Rc::new(RefCell::new(None));
    {
        let st_c = state.clone();
        let conn_c = connector.clone();
        let cache_c = wall_tex_cache.clone();
        wall_area.set_draw_func(move |_area, cr, width, height| {
            if width < 4 || height < 4 {
                return;
            }
            let ver = st_c.borrow().visual_version;
            let key = (ver, width, height);
            let tex = {
                let mut cache = cache_c.borrow_mut();
                if let Some((k, t)) = cache.as_ref() {
                    if *k == key {
                        t.clone()
                    } else {
                        let pyr = st_c
                            .borrow_mut()
                            .backdrop_for_monitor(&conn_c, width as u32, height as u32);
                        let t = rgb_buf_to_texture(&pyr.sharp);
                        *cache = Some((key, t.clone()));
                        t
                    }
                } else {
                    let pyr = st_c
                        .borrow_mut()
                        .backdrop_for_monitor(&conn_c, width as u32, height as u32);
                    let t = rgb_buf_to_texture(&pyr.sharp);
                    *cache = Some((key, t.clone()));
                    t
                }
            };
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
        wall_area.add_controller(rc);
    }

    win.set_child(Some(&wall_area));

    // Redraw whenever wallpaper changes, and hide automatically if this monitor becomes primary!
    {
        let wall_c = wall_area.clone();
        let win_c = win.clone();
        let st_c = state.clone();
        let conn_c = connector.clone();
        let cache_c = wall_tex_cache.clone();
        let on_vis = Rc::new(move || {
            let (enabled, is_primary) = {
                let s = st_c.borrow();
                (
                    s.config.desktop_enabled,
                    s.primary_connector.as_deref() == Some(conn_c.as_str()),
                )
            };
            let show = enabled && !is_primary;
            if show {
                if !win_c.is_visible() {
                    win_c.present();
                }
                wall_c.queue_draw();
            } else {
                win_c.set_visible(false);
                *cache_c.borrow_mut() = None;
            }
        });
        on_vis();
        let mut st = state.borrow_mut();
        st.on_change.push(on_vis.clone());
        st.on_secondary_change.push(on_vis);
    }

    win
}

fn build_single_desktop_widget(
    cfg: &DesktopWidgetConfig,
    canvas: &gtk4::Fixed,
    state: SharedState,
    animator: LaunchAnimator,
) -> (gtk4::Overlay, gtk4::DrawingArea) {
    let overlay = gtk4::Overlay::new();
    overlay.set_size_request(cfg.w, cfg.h);

    let pos = Rc::new(RefCell::new((cfg.x, cfg.y)));

    // Liquid Glass card background sampling exact (x, y) on the desktop wallpaper!
    let glass = gtk4::DrawingArea::new();
    glass.set_content_width(cfg.w);
    glass.set_content_height(cfg.h);
    glass.set_hexpand(true);
    glass.set_vexpand(true);

    {
        let st_d = state.clone();
        let pos_d = pos.clone();
        let radius = if matches!(cfg.kind, DesktopWidgetKind::AppShortcut { .. }) {
            20.0
        } else {
            24.0
        };
        let wtex_cache: Rc<RefCell<Option<((u64, i32, i32), gtk4::gdk::MemoryTexture)>>> =
            Rc::new(RefCell::new(None));
        glass.set_draw_func(move |_area, cr, width, height| {
            if width < 4 || height < 4 {
                return;
            }
            let (px, py) = *pos_d.borrow();
            let ver = st_d.borrow().visual_version;
            let key = (ver, px.round() as i32, py.round() as i32);
            let tex = {
                let mut cache = wtex_cache.borrow_mut();
                if let Some((k, t)) = cache.as_ref() {
                    if *k == key {
                        t.clone()
                    } else {
                        let mut st = st_d.borrow_mut();
                        let lg_type = st.config.type_for(Surface::Widgets).cloned();
                        let veil = st.config.veil_rgba(GlassMaterial::Thin);
                        let backdrop = st.backdrop.clone();
                        let rendered = render_liquid_panel(
                            &backdrop,
                            px as f32,
                            py as f32,
                            width as u32,
                            height as u32,
                            radius,
                            lg_type.as_ref(),
                            veil,
                            &mut st.disp_cache,
                        );
                        drop(st);
                        let t = image_buf_to_texture(&rendered);
                        *cache = Some((key, t.clone()));
                        t
                    }
                } else {
                    let mut st = st_d.borrow_mut();
                    let lg_type = st.config.type_for(Surface::Widgets).cloned();
                    let veil = st.config.veil_rgba(GlassMaterial::Thin);
                    let backdrop = st.backdrop.clone();
                    let rendered = render_liquid_panel(
                        &backdrop,
                        px as f32,
                        py as f32,
                        width as u32,
                        height as u32,
                        radius,
                        lg_type.as_ref(),
                        veil,
                        &mut st.disp_cache,
                    );
                    drop(st);
                    let t = image_buf_to_texture(&rendered);
                    *cache = Some((key, t.clone()));
                    t
                }
            };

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

    // Content container
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    content.set_margin_top(10);
    content.set_margin_bottom(10);
    content.set_margin_start(14);
    content.set_margin_end(14);

    // Top mini-bar with subtle close button
    let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let drag_lbl = gtk4::Label::new(Some(widget_header_label(&cfg.kind)));
    drag_lbl.add_css_class("desktop-widget-header");
    drag_lbl.set_halign(gtk4::Align::Start);
    drag_lbl.set_hexpand(true);
    top_row.append(&drag_lbl);

    let remove_btn = gtk4::Button::with_label("×");
    remove_btn.add_css_class("desktop-widget-close");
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
                dl.set_text(&now.format("%A, %d/%m/%Y").to_string());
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
            let update_media = move || -> bool {
                let (Some(tl), Some(al)) = (tl_w.upgrade(), al_w.upgrade()) else {
                    return false;
                };
                let out = Command::new("playerctl")
                    .args(["metadata", "--format", "{{title}}\n{{artist}}"])
                    .output();
                if let Ok(o) = out {
                    if o.status.success() {
                        let s = String::from_utf8_lossy(&o.stdout);
                        let mut lines = s.lines();
                        let t = lines.next().unwrap_or("").trim();
                        let a = lines.next().unwrap_or("").trim();
                        if !t.is_empty() {
                            tl.set_text(t);
                            al.set_text(a);
                            return true;
                        }
                    }
                }
                tl.set_text("Sin reproducción");
                al.set_text("Inicia música o video");
                true
            };
            update_media();
            glib::timeout_add_seconds_local(2, move || {
                if update_media() {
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
                    let ok = Command::new("systemd-run")
                        .args([
                            "--user",
                            "--scope",
                            "--quiet",
                            "--collect",
                            "--",
                            "sh",
                            "-c",
                            &format!("setsid -f plasmawindowed {p} >/dev/null 2>&1"),
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    if !ok {
                        let _ = Command::new("sh")
                            .arg("-c")
                            .arg(format!("setsid -f plasmawindowed {p} >/dev/null 2>&1"))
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
                let pos_a = pos.clone();
                let w_half = cfg.w as f64 * 0.5;
                let h_half = cfg.h as f64 * 0.5;
                btn.connect_clicked(move |_| {
                    let (px, py) = *pos_a.borrow();
                    animator.launch_app(app_entry.clone(), px + w_half, py + h_half, 48.0);
                });
                content.append(&btn);
            } else {
                content.append(&gtk4::Label::new(Some(app_id)));
            }
        }
    }

    overlay.set_child(Some(&glass));
    overlay.add_overlay(&content);

    // Drag gesture to move the widget anywhere on the desktop (updates Liquid Glass live!)
    let drag = gtk4::GestureDrag::new();
    let drag_start = Rc::new(RefCell::new((cfg.x, cfg.y)));
    {
        let pos_b = pos.clone();
        let ds_b = drag_start.clone();
        drag.connect_drag_begin(move |_, _, _| {
            *ds_b.borrow_mut() = *pos_b.borrow();
        });
    }
    {
        let pos_u = pos.clone();
        let ds_u = drag_start.clone();
        let canvas_u = canvas.clone();
        let overlay_w = overlay.downgrade();
        let glass_w = glass.downgrade();
        let st_u = state.clone();
        let w_w = cfg.w as f64;
        let w_h = cfg.h as f64;
        drag.connect_drag_update(move |_, ox, oy| {
            let (Some(overlay_u), Some(glass_u)) = (overlay_w.upgrade(), glass_w.upgrade()) else {
                return;
            };
            let (sx, sy) = *ds_u.borrow();
            let (sw, sh) = {
                let st = st_u.borrow();
                (st.screen_w as f64, st.screen_h as f64)
            };
            let nx = (sx + ox).clamp(4.0, (sw - w_w - 4.0).max(4.0));
            let ny = (sy + oy).clamp(4.0, (sh - w_h - 4.0).max(4.0));
            *pos_u.borrow_mut() = (nx, ny);
            canvas_u.move_(&overlay_u, nx, ny);
            glass_u.queue_draw();
        });
    }
    {
        let pos_e = pos.clone();
        let st_e = state.clone();
        let wid = cfg.id.clone();
        drag.connect_drag_end(move |_, _, _| {
            let (nx, ny) = *pos_e.borrow();
            st_e.borrow_mut().move_desktop_widget(&wid, nx, ny);
        });
    }
    overlay.add_controller(drag);

    (overlay, glass)
}

fn widget_header_label(kind: &DesktopWidgetKind) -> &'static str {
    match kind {
        DesktopWidgetKind::Clock => "Reloj",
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
    let native_items: [(&str, &str, &str, DesktopWidgetKind, i32, i32); 4] = [
        (
            "Reloj Cristal Líquido",
            "Hora y fecha grande arrastrable sobre el escritorio",
            "preferences-system-time",
            DesktopWidgetKind::Clock,
            240,
            112,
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
            let apps = st_a.borrow().apps.clone();
            for a in apps.into_iter().filter(|a| a.matches_query(query)).take(60) {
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
    if let Ok(text) = fs::read_to_string("/proc/stat") {
        if let Some(line) = text.lines().next() {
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
    let _ = Command::new("playerctl")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
