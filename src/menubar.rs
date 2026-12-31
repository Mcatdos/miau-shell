//! The menus of the program in use (Archivo, Editar...), in the taskbar instead of in its window.
//!
//! KDE's programs give their menus away when somebody says that it shows them, which is having the name
//! `org.kde.kappmenuview` in the bus. KWin tells where the ones of each window are.

use crate::context_menu::{ContextMenuEntry, GlassContextMenu, NO_ICON};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;

const VIEW: &str = "org.kde.kappmenuview";
const DBUSMENU: &str = "com.canonical.dbusmenu";

thread_local! {
    static OURS: RefCell<Option<gio::OwnerId>> = const { RefCell::new(None) };
}

/// From now on the programs keep their menus for us, or show them themselves again.
pub fn turn(on: bool) {
    OURS.with_borrow_mut(|ours| match (on, ours.take()) {
        (true, None) => *ours = Some(gio::bus_own_name(gio::BusType::Session, VIEW, gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, _| {}, |_, _| {})),
        (true, had) => *ours = had,
        (false, Some(id)) => gio::bus_unown_name(id),
        (false, None) => {}
    });
}

/// Where the menus of a window are: service and path.
pub type Address = (String, String);

#[derive(Debug, PartialEq)]
struct Item {
    id: i32,
    label: String,
    on: bool,
    /// Marked, if it can be.
    checked: bool,
    opens: bool,
    line: bool,
}

async fn call(at: &Address, method: &str, args: glib::Variant) -> Option<glib::Variant> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    bus.call_future(Some(&at.0), &at.1, DBUSMENU, method, Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, 1500).await.ok()
}

/// The reply of `GetLayout`: revision, and the node with its children.
fn read(reply: &glib::Variant) -> Vec<Item> {
    if reply.n_children() < 2 {
        return Vec::new();
    }
    let children = reply.child_value(1).child_value(2);
    let mut items: Vec<Item> = Vec::new();
    for child in children.iter() {
        let child = child.as_variant().unwrap_or(child);
        let p = glib::VariantDict::new(Some(&child.child_value(1)));
        let text = |k: &str| p.lookup::<String>(k).ok().flatten().unwrap_or_default();
        if p.lookup::<bool>("visible").ok().flatten() == Some(false) {
            continue;
        }
        let line = text("type") == "separator";
        let label = plain(&text("label"));
        if line && items.last().is_none_or(|i| i.line) || !line && label.is_empty() {
            continue;
        }
        items.push(Item {
            id: child.child_value(0).get::<i32>().unwrap_or(0),
            label,
            on: p.lookup::<bool>("enabled").ok().flatten() != Some(false),
            checked: p.lookup::<i32>("toggle-state").ok().flatten() == Some(1),
            opens: text("children-display") == "submenu" || child.child_value(2).n_children() > 0,
            line,
        });
    }
    items
}

/// Without the underscores of the keyboard.
fn plain(label: &str) -> String {
    label.replace("__", "\u{1}").replace('_', "").replace('\u{1}', "_").trim().to_string()
}

/// Shows one level of the menus. `trail`: how it got here, to go back.
pub fn show(menu: &GlassContextMenu, at: Address, app: (String, String), (x, y): (i32, i32), trail: Vec<(i32, String)>) {
    let menu = menu.clone();
    glib::spawn_future_local(async move {
        let parent = trail.last().map_or(0, |t| t.0);
        // Many programs only write a menu when it is going to be seen
        call(&at, "AboutToShow", (parent,).to_variant()).await;
        let args = (parent, 1i32, Vec::<String>::new()).to_variant();
        let items = call(&at, "GetLayout", args).await.map(|r| read(&r)).unwrap_or_default();
        let title = trail.last().map_or(app.0.clone(), |t| t.1.clone());
        let mut entries = vec![ContextMenuEntry::Header { icon: app.1.clone(), title, subtitle: None }, ContextMenuEntry::Separator];
        if !trail.is_empty() {
            let (menu, at, app, mut back) = (menu.clone(), at.clone(), app.clone(), trail.clone());
            back.pop();
            entries.push(ContextMenuEntry::Submenu {
                icon: "go-previous-symbolic".into(),
                label: "Atrás".into(),
                on_click: Box::new(move || show(&menu, at.clone(), app.clone(), (x, y), back.clone())),
            });
        }
        if items.is_empty() {
            entries.push(ContextMenuEntry::Action { icon: NO_ICON.into(), label: "Está vacío".into(), destructive: false, on_click: Box::new(|| {}) });
        }
        for i in items {
            entries.push(match i {
                i if i.line => ContextMenuEntry::Separator,
                i if i.opens => {
                    let (menu, at, app, mut trail) = (menu.clone(), at.clone(), app.clone(), trail.clone());
                    trail.push((i.id, i.label.clone()));
                    ContextMenuEntry::Submenu {
                        icon: "go-next-symbolic".into(),
                        label: i.label,
                        on_click: Box::new(move || show(&menu, at.clone(), app.clone(), (x, y), trail.clone())),
                    }
                }
                // What cannot be used now is not worth its place
                i if !i.on => continue,
                i => {
                    let (at, id) = (at.clone(), i.id);
                    ContextMenuEntry::Action {
                        icon: if i.checked { "object-select-symbolic" } else { NO_ICON }.into(),
                        label: i.label,
                        destructive: false,
                        on_click: Box::new(move || {
                            let at = at.clone();
                            glib::spawn_future_local(async move { call(&at, "Event", (id, "clicked", "".to_variant(), 0u32).to_variant()).await });
                        }),
                    }
                }
            });
        }
        menu.show_at(x, y, true, entries);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn one_level_of_a_menu() {
        let node = |id: i32, p: Vec<(&str, glib::Variant)>| (id, p.into_iter().collect::<HashMap<&str, glib::Variant>>(), Vec::<glib::Variant>::new()).to_variant();
        let children = vec![
            node(9, vec![("type", "separator".to_variant())]),
            node(1, vec![("label", "_Archivo".to_variant()), ("children-display", "submenu".to_variant())]),
            node(2, vec![("type", "separator".to_variant())]),
            node(3, vec![("label", "snake__case".to_variant()), ("toggle-state", 1i32.to_variant()), ("enabled", false.to_variant())]),
            node(4, vec![("label", "Nada".to_variant()), ("visible", false.to_variant())]),
        ];
        let reply = (7u32, (0i32, HashMap::<&str, glib::Variant>::new(), children)).to_variant();
        let items = read(&reply);
        assert_eq!(items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Archivo", "", "snake_case"]);
        assert!(items[0].opens && items[1].line && items[2].checked && !items[2].on);
    }
}
