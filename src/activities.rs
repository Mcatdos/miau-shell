//! Activities: the sets of windows that KDE keeps apart. Who manages them is `kactivitymanagerd`.

use crate::context_menu::{ContextMenuEntry, GlassContextMenu, NO_ICON};
use gtk4::prelude::*;
use gtk4::{gio, glib};

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub id: String,
    pub name: String,
    pub current: bool,
}

async fn ask(method: &str, args: Option<glib::Variant>) -> Option<glib::Variant> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let (who, path, what) = ("org.kde.ActivityManager", "/ActivityManager/Activities", "org.kde.ActivityManager.Activities");
    bus.call_future(Some(who), path, what, method, args.as_ref(), None, gio::DBusCallFlags::NONE, 2000).await.ok()
}

pub async fn list() -> Vec<Activity> {
    let now = ask("CurrentActivity", None).await.and_then(|v| v.child_value(0).get::<String>()).unwrap_or_default();
    let all = ask("ListActivitiesWithInformation", None).await;
    all.map(|v| read(&v.child_value(0), &now)).unwrap_or_default()
}

/// Identifier, name, description, icon and state of each one.
fn read(all: &glib::Variant, now: &str) -> Vec<Activity> {
    let list = all.get::<Vec<(String, String, String, String, i32)>>().unwrap_or_default();
    list.into_iter().map(|(id, name, ..)| Activity { current: id == now, name: if name.is_empty() { "Sin nombre".into() } else { name }, id }).collect()
}

pub fn go(id: &str) {
    let id = id.to_string();
    glib::spawn_future_local(async move { ask("SetCurrentActivity", Some((id,).to_variant())).await });
}

pub fn step(forward: bool) {
    glib::spawn_future_local(async move { ask(if forward { "NextActivity" } else { "PreviousActivity" }, None).await });
}

pub fn add(name: &str, done: impl FnOnce() + 'static) {
    let name = name.to_string();
    glib::spawn_future_local(async move {
        ask("AddActivity", Some((name,).to_variant())).await;
        done();
    });
}

pub fn remove(id: &str, done: impl FnOnce() + 'static) {
    let id = id.to_string();
    glib::spawn_future_local(async move {
        ask("RemoveActivity", Some((id,).to_variant())).await;
        done();
    });
}

/// To choose one, with Meta + Q.
pub fn show_menu(menu: &GlassContextMenu, (x, y): (i32, i32)) {
    let menu = menu.clone();
    glib::spawn_future_local(async move {
        let mut entries = vec![
            ContextMenuEntry::Header { icon: "activities".into(), title: "Actividades".into(), subtitle: Some("Cada una con sus ventanas".into()) },
            ContextMenuEntry::Separator,
        ];
        for a in list().await {
            let id = a.id.clone();
            entries.push(ContextMenuEntry::Action {
                icon: if a.current { "object-select-symbolic" } else { NO_ICON }.into(),
                label: a.name,
                destructive: false,
                on_click: Box::new(move || go(&id)),
            });
        }
        entries.push(ContextMenuEntry::Separator);
        entries.push(ContextMenuEntry::Action {
            icon: "configure-symbolic".into(),
            label: "Crear o quitar".into(),
            destructive: false,
            on_click: Box::new(|| crate::quick_panel::open_settings("plasma")),
        });
        menu.show_at(x, y, false, entries);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_manager_says() {
        let one = |id: &str, name: &str| (id.to_string(), name.to_string(), String::new(), String::new(), 2i32);
        let v = vec![one("a", "Trabajo"), one("b", "")].to_variant();
        let names: Vec<_> = read(&v, "b").into_iter().map(|a| (a.name, a.current)).collect();
        assert_eq!(names, [("Trabajo".to_string(), false), ("Sin nombre".to_string(), true)]);
    }
}
