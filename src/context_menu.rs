use crate::glass_panel::GlassPanelOptions;
use crate::icons::make_themed_icon;
use crate::kwin_glass_bridge as kwin;
use crate::popup::{Popup, PopupSpec};
use crate::state::SharedState;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::rc::Rc;

pub enum ContextMenuEntry {
    Header {
        icon: String,
        title: String,
        subtitle: Option<String>,
    },
    Action {
        /// With `NO_ICON` there is only its room, to line up with the others.
        icon: String,
        label: String,
        destructive: bool,
        on_click: Box<dyn Fn()>,
    },
    /// Like `Action`, but the menu stays open because `on_click` replaces its entries.
    Submenu {
        icon: String,
        label: String,
        on_click: Box<dyn Fn()>,
    },
    Separator,
}

pub const NO_ICON: &str = "-";

/// What the application itself offers, for the menus of its icon.
pub fn app_actions(app: &crate::apps::DesktopApp) -> Vec<ContextMenuEntry> {
    app.extra_actions()
        .into_iter()
        .take(8)
        .map(|action| {
            let app = app.clone();
            ContextMenuEntry::Action {
                icon: action.icon.clone(),
                label: action.name.clone(),
                destructive: false,
                on_click: Box::new(move || app.launch_action(&action)),
            }
        })
        .collect()
}

/// The last files that the application has opened, after a line.
pub fn recent_files(app: &crate::apps::DesktopApp) -> Vec<ContextMenuEntry> {
    let files = crate::recents::of(app, 5);
    if files.is_empty() {
        return Vec::new();
    }
    let mut entries = vec![ContextMenuEntry::Separator];
    for file in files {
        let app = app.clone();
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // The end of a name says as much as its beginning
        let count = name.chars().count();
        let short = if count > 34 {
            format!("{}…{}", name.chars().take(20).collect::<String>(), name.chars().skip(count - 13).collect::<String>())
        } else {
            name
        };
        entries.push(ContextMenuEntry::Action {
            icon: crate::recents::icon_of(&file),
            label: short,
            destructive: false,
            on_click: Box::new(move || app.launch_with(std::slice::from_ref(&file))),
        });
    }
    entries.push(ContextMenuEntry::Separator);
    entries
}

/// Singleton Liquid Glass context menu window (`Layer::Overlay`) styled like PlasmaShell
/// with real-time 60 FPS KWin GPU blur, soap-bubble pop-in & drag physics, and instant click-outside dismiss.
#[derive(Clone)]
pub struct GlassContextMenu {
    popup: Popup,
    content_box: gtk4::Box,
    /// For the menus that are taller than the screen.
    scroll: gtk4::ScrolledWindow,
}

impl GlassContextMenu {
    pub fn new(
        app: &gtk4::Application,
        state: SharedState,
        monitor: Option<&gdk::Monitor>,
    ) -> Self {
        let content_box = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
        content_box.add_css_class("glass-ctx-box");
        content_box.set_size_request(268, -1);
        let scroll = crate::ui::scroll(&content_box, 600);
        scroll.set_propagate_natural_width(true);

        let popup = Popup::new(
            app,
            &state,
            monitor,
            PopupSpec {
                title: "MiauShell Menu",
                namespace: "miau-shell-menu",
                slot: kwin::SLOT_CONTEXT_MENU,
                win_id: kwin::WIN_CONTEXT_MENU,
                glass: GlassPanelOptions::context_menu(),
                drag_zone: |_, _, _, _| true,
                strict_focus: true,
                grab_keyboard: false,
                quick: false,
            },
            &scroll,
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

        Self { popup, content_box, scroll }
    }

    pub fn hide(&self) {
        self.popup.hide();
    }

    /// Shows the Liquid Glass context menu at screen coordinates `(screen_x, screen_y)`.
    /// If `anchor_above` is true, `(screen_x, screen_y)` represents the bottom edge where the menu should sit above.
    pub fn show_at(
        &self,
        screen_x: i32,
        screen_y: i32,
        anchor_above: bool,
        entries: Vec<ContextMenuEntry>,
    ) {
        while let Some(child) = self.content_box.first_child() {
            self.content_box.remove(&child);
        }

        for entry in entries {
            match entry {
                ContextMenuEntry::Header {
                    icon,
                    title,
                    subtitle,
                } => {
                    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
                    row.add_css_class("glass-ctx-header");
                    row.set_margin_start(6);
                    row.set_margin_end(6);
                    row.set_margin_top(2);
                    row.set_margin_bottom(4);
                    if !icon.is_empty() {
                        row.append(&make_themed_icon(&icon, 24));
                    }
                    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
                    col.set_hexpand(true);
                    let tl = gtk4::Label::new(Some(&title));
                    tl.add_css_class("glass-ctx-title");
                    tl.set_halign(gtk4::Align::Start);
                    tl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    tl.set_max_width_chars(24);
                    col.append(&tl);
                    if let Some(sub) = subtitle {
                        if !sub.is_empty() {
                            let sl = gtk4::Label::new(Some(&sub));
                            sl.add_css_class("glass-ctx-subtitle");
                            sl.set_halign(gtk4::Align::Start);
                            sl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                            sl.set_max_width_chars(26);
                            col.append(&sl);
                        }
                    }
                    row.append(&col);
                    self.content_box.append(&row);
                }
                ContextMenuEntry::Separator => {
                    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
                    sep.add_css_class("glass-ctx-sep");
                    sep.set_margin_top(3);
                    sep.set_margin_bottom(3);
                    self.content_box.append(&sep);
                }
                ContextMenuEntry::Action {
                    icon,
                    label,
                    destructive,
                    on_click,
                } => {
                    let btn = make_item_button(&icon, &label, destructive);
                    let popup = self.popup.clone();
                    btn.connect_clicked(move |_| {
                        popup.hide();
                        on_click();
                    });
                    self.content_box.append(&btn);
                }
                ContextMenuEntry::Submenu {
                    icon,
                    label,
                    on_click,
                } => {
                    let btn = make_item_button(&icon, &label, false);
                    let on_click: Rc<dyn Fn()> = on_click.into();
                    btn.connect_clicked(move |_| {
                        // Once the click is over: it removes this very button
                        let f = on_click.clone();
                        glib::idle_add_local_once(move || f());
                    });
                    self.content_box.append(&btn);
                }
            }
        }

        self.scroll.set_max_content_height(self.popup.largest().1);
        self.scroll.vadjustment().set_value(0.0);
        self.popup.open_at(screen_x, screen_y, anchor_above);
    }

    /// Where it starts.
    pub fn top(&self) -> i32 {
        self.popup.top()
    }

    pub fn is_visible(&self) -> bool {
        self.popup.is_visible()
    }
}

fn make_item_button(icon: &str, label: &str, destructive: bool) -> gtk4::Button {
    let btn = gtk4::Button::new();
    btn.add_css_class("glass-ctx-item");
    if destructive {
        btn.add_css_class("glass-ctx-destructive");
    }
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    row.set_valign(gtk4::Align::Center);
    if icon == NO_ICON {
        let room = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        room.set_size_request(18, -1);
        row.append(&room);
    } else if !icon.is_empty() {
        row.append(&make_themed_icon(icon, 18));
    }
    let lbl = gtk4::Label::new(Some(label));
    lbl.set_halign(gtk4::Align::Start);
    lbl.set_hexpand(true);
    row.append(&lbl);
    btn.set_child(Some(&row));
    btn
}
