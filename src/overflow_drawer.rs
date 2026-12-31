use crate::context_menu::GlassContextMenu;
use crate::glass_panel::GlassPanelOptions;
use crate::kwin_glass_bridge as kwin;
use crate::liquid_glass::SectionMode;
use crate::popup::{Popup, PopupSpec};
use crate::quick_panel::{QuickPanel, QuickTab};
use crate::state::SharedState;
use crate::tray::{make_tray_icon_widget, TrayItem, TrayManager};
use chrono::Local;
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// One of the panels of the system, with its state now.
pub struct SystemButton {
    pub tab: QuickTab,
    pub icon: String,
    pub name: String,
    pub detail: String,
}

/// Floating Liquid Glass overflow drawer opened by clicking the `▴` tab on the taskbar.
/// Houses any sections the user chose to collapse with soap-bubble drag physics, live 60 FPS GPU blur & 0 idle RAM!
#[derive(Clone)]
pub struct OverflowDrawer {
    popup: Popup,
    content_box: gtk4::Box,
    state: SharedState,
    system: Rc<RefCell<Option<Rc<dyn Fn() -> Vec<SystemButton>>>>>,
}

impl OverflowDrawer {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        let wrapper = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        wrapper.add_css_class("p-panel");
        wrapper.set_size_request(344, -1);

        let drag_pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        drag_pill.add_css_class("p-grip");
        drag_pill.set_halign(gtk4::Align::Center);
        drag_pill.set_tooltip_text(Some("Arrastra para mover este cajón"));
        wrapper.append(&drag_pill);

        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        wrapper.append(&content_box);

        let popup = Popup::new(
            app,
            &state,
            monitor,
            PopupSpec {
                title: "MiauShell Overflow",
                namespace: "miau-overflow-drawer",
                slot: kwin::SLOT_OVERFLOW,
                win_id: kwin::WIN_OVERFLOW,
                glass: GlassPanelOptions::popup(20.0),
                drag_zone: |_, y, _, _| y <= 56.0,
                strict_focus: false,
                grab_keyboard: false,
                quick: false,
            },
            &wrapper,
        );
        {
            let content = content_box.clone();
            popup.connect_visibility(move |open| {
                if !open {
                    while let Some(c) = content.first_child() {
                        content.remove(&c);
                    }
                }
            });
        }

        Self {
            popup,
            content_box,
            state,
            system: Rc::default(),
        }
    }

    /// Who knows how the system is.
    pub fn set_system(&self, read: impl Fn() -> Vec<SystemButton> + 'static) {
        *self.system.borrow_mut() = Some(Rc::new(read));
    }

    pub fn hide(&self) {
        self.popup.hide();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn toggle_at(
        &self,
        anchor_x: i32,
        anchor_y_bottom: i32,
        overflow_tray_items: Vec<TrayItem>,
        tray_mgr: TrayManager,
        ctx_menu: GlassContextMenu,
        quick_panel: QuickPanel,
        on_toggle_launcher: Rc<dyn Fn()>,
        on_open_clipboard: Rc<dyn Fn(i32)>,
        on_open_widgets: Rc<dyn Fn()>,
        on_open_settings: Rc<dyn Fn()>,
    ) {
        if self.popup.is_visible() {
            self.popup.hide();
            return;
        }

        while let Some(c) = self.content_box.first_child() {
            self.content_box.remove(&c);
        }

        let sec = self.state.borrow().config.dock_sections.clone();

        // 2. Collapsed System Indicators (Network, Audio, BT, Power, Notifications)
        if sec.sys_mode == SectionMode::Collapsed {
            let hdr = gtk4::Label::new(Some("Sistema"));
            hdr.add_css_class("p-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let read = self.system.borrow().clone();
            let buttons = read.map(|read| read()).unwrap_or_default();
            let sys_row = gtk4::FlowBox::new();
            sys_row.add_css_class("p-card");
            sys_row.set_selection_mode(gtk4::SelectionMode::None);
            sys_row.set_homogeneous(true);
            // All of them in one line, or in two alike
            let line = if buttons.len() > 5 { buttons.len().div_ceil(2) } else { buttons.len() } as u32;
            sys_row.set_max_children_per_line(line.max(1));
            sys_row.set_min_children_per_line(line.max(1));
            for button in buttons {
                let b = gtk4::Button::new();
                b.add_css_class("p-choice");
                b.set_tooltip_text(Some(&button.detail));
                let vb = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
                vb.append(&crate::ui::icon(&button.icon, 18));
                vb.append(&gtk4::Label::new(Some(&button.name)));
                b.set_child(Some(&vb));
                let qp_c = quick_panel.clone();
                let popup = self.popup.clone();
                b.connect_clicked(move |_| {
                    popup.hide();
                    qp_c.show_at(button.tab, anchor_x);
                });
                sys_row.insert(&b, -1);
                if let Some(cell) = b.parent() {
                    cell.set_focusable(false);
                }
            }
            self.content_box.append(&sys_row);
        }

        // 1. Collapsed background apps tray (MiauMouse, GPU Screen Recorder, Discord, etc.)
        if !overflow_tray_items.is_empty() {
            let hdr = gtk4::Label::new(Some("En segundo plano"));
            hdr.add_css_class("p-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let tray_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
            tray_card.add_css_class("p-card");

            for item in overflow_tray_items {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                let btn = gtk4::Button::new();
                btn.add_css_class("p-row");
                btn.set_hexpand(true);
                btn.set_tooltip_text(Some(&format!(
                    "{}\nClic izquierdo: abrir · Clic derecho: menú",
                    item.tooltip
                )));

                let inner = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                inner.append(&make_tray_icon_widget(&item, 20));
                let lbl = gtk4::Label::new(Some(&item.title));
                lbl.add_css_class("p-name");
                lbl.set_halign(gtk4::Align::Start);
                lbl.set_hexpand(true);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                inner.append(&lbl);
                btn.set_child(Some(&inner));

                // The menu of the app opens beside the pointer and this drawer waits behind, unless the
                // app shows a menu of its own: that one would be left underneath
                let open_menu: Rc<dyn Fn(&gtk4::Widget, f64, f64)> = {
                    let (tray, item, menu, popup) = (tray_mgr.clone(), item.clone(), ctx_menu.clone(), self.popup.clone());
                    Rc::new(move |from, x, y| {
                        let at = from
                            .compute_point(&popup.win, &gtk4::graphene::Point::new(x as f32, y as f32))
                            .map_or((anchor_x, anchor_y_bottom), |p| (p.x() as i32, p.y() as i32));
                        if !tray.open_context_menu(&item, at, false, &menu) {
                            popup.hide();
                        }
                    })
                };

                // Left-click: Activate (or DBusMenu if ItemIsMenu)
                {
                    let tm_l = tray_mgr.clone();
                    let it_l = item.clone();
                    let mn_l = ctx_menu.clone();
                    let popup = self.popup.clone();
                    let open_menu = open_menu.clone();
                    btn.connect_clicked(move |b| {
                        if it_l.item_is_menu && !it_l.menu_path.is_empty() {
                            open_menu(b.upcast_ref(), b.width() as f64 * 0.5, b.height() as f64);
                            return;
                        }
                        popup.hide();
                        tm_l.activate(&it_l, anchor_x, anchor_y_bottom, &mn_l);
                    });
                }

                // Right-click: Live DBusMenu in Liquid Glass!
                {
                    let rc = gtk4::GestureClick::new();
                    rc.set_button(3);
                    let open_menu = open_menu.clone();
                    rc.connect_pressed(move |g, _, x, y| {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        if let Some(from) = g.widget() {
                            open_menu(&from, x, y);
                        }
                    });
                    btn.add_controller(rc);
                }

                // Dedicated quick menu button `⋮` for easy access to DBusMenu even with left-click!
                let menu_btn = gtk4::Button::from_icon_name("open-menu-symbolic");
                menu_btn.add_css_class("p-icon-btn");
                menu_btn.set_tooltip_text(Some("Abrir menú de esta app"));
                menu_btn.connect_clicked(move |b| open_menu(b.upcast_ref(), 0.0, b.height() as f64));

                row.append(&btn);
                row.append(&menu_btn);
                tray_card.append(&row);
            }
            self.content_box.append(&tray_card);
        }

        // 3. Collapsed Clock
        if sec.clock_mode == SectionMode::Collapsed {
            let now = Local::now();
            let c_card = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            c_card.add_css_class("p-card");
            let t_lbl = gtk4::Label::new(Some(&now.format("%H:%M").to_string()));
            t_lbl.add_css_class("p-name");
            let d_lbl = gtk4::Label::new(Some(&crate::calendar::long_date(now.date_naive())));
            d_lbl.add_css_class("p-detail");
            d_lbl.set_hexpand(true);
            d_lbl.set_halign(gtk4::Align::End);
            c_card.append(&t_lbl);
            c_card.append(&d_lbl);
            let open = crate::ui::row_button(&c_card);
            open.set_tooltip_text(Some("Abrir el calendario"));
            let (qp, popup) = (quick_panel.clone(), self.popup.clone());
            open.connect_clicked(move |_| {
                popup.hide();
                qp.show_at(QuickTab::Calendar, anchor_x);
            });
            self.content_box.append(&open);
        }

        // 4. Collapsed Quick Actions (Launcher, Clipboard, Widgets, Settings)
        let any_quick = sec.launcher_mode == SectionMode::Collapsed
            || sec.clipboard_mode == SectionMode::Collapsed
            || sec.tools_mode == SectionMode::Collapsed
            || sec.widgets_mode == SectionMode::Collapsed
            || sec.settings_mode == SectionMode::Collapsed;
        if any_quick {
            let hdr = gtk4::Label::new(Some("Accesos"));
            hdr.add_css_class("p-section");
            hdr.set_halign(gtk4::Align::Start);
            self.content_box.append(&hdr);

            let q_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            q_row.add_css_class("p-card");
            q_row.set_homogeneous(true);

            if sec.launcher_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Apps");
                b.add_css_class("p-choice");
                let cb = on_toggle_launcher.clone();
                let popup = self.popup.clone();
                b.connect_clicked(move |_| {
                    popup.hide();
                    cb();
                });
                q_row.append(&b);
            }
            if sec.clipboard_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Copiar");
                b.add_css_class("p-choice");
                let cb = on_open_clipboard.clone();
                let popup = self.popup.clone();
                b.connect_clicked(move |_| {
                    popup.hide();
                    cb(anchor_x);
                });
                q_row.append(&b);
            }
            if sec.tools_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Herramientas");
                b.add_css_class("p-choice");
                let (qp, popup) = (quick_panel.clone(), self.popup.clone());
                b.connect_clicked(move |_| {
                    popup.hide();
                    qp.show_at(QuickTab::Tools, anchor_x);
                });
                q_row.append(&b);
            }
            if sec.widgets_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Widgets");
                b.add_css_class("p-choice");
                let cb = on_open_widgets.clone();
                let popup = self.popup.clone();
                b.connect_clicked(move |_| {
                    popup.hide();
                    cb();
                });
                q_row.append(&b);
            }
            if sec.settings_mode == SectionMode::Collapsed {
                let b = gtk4::Button::with_label("Ajustes");
                b.add_css_class("p-choice");
                let cb = on_open_settings.clone();
                let popup = self.popup.clone();
                b.connect_clicked(move |_| {
                    popup.hide();
                    cb();
                });
                q_row.append(&b);
            }
            self.content_box.append(&q_row);
        }

        self.popup.open_above_dock(anchor_x);
    }
}
