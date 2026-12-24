//! Virtual desktops of KWin. With only one there is nothing to show.

use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;
use std::rc::Rc;

const SERVICE: &str = "org.kde.KWin";
const PATH: &str = "/VirtualDesktopManager";
const INTERFACE: &str = "org.kde.KWin.VirtualDesktopManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspaces {
    /// Identifier and name.
    pub list: Vec<(String, String)>,
    pub current: String,
}

struct Inner {
    bus: gio::DBusConnection,
    now: RefCell<Workspaces>,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Pager(Option<Rc<Inner>>);

impl Pager {
    #[allow(deprecated)] // `subscribe_to_signal` ends with the value it returns, and this never ends
    pub fn watch() -> Self {
        let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
            return Self(None);
        };
        let me = Self(Some(Rc::new(Inner { bus: bus.clone(), now: RefCell::default(), on_change: RefCell::default() })));
        for signal in ["currentChanged", "desktopCreated", "desktopRemoved", "desktopDataChanged"] {
            let m = me.clone();
            bus.signal_subscribe(
                Some(SERVICE),
                Some(INTERFACE),
                Some(signal),
                Some(PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| m.read(),
            );
        }
        me.read();
        me
    }

    fn read(&self) {
        let Some(me) = self.0.clone() else {
            return;
        };
        glib::spawn_future_local(async move {
            let args = (INTERFACE,).to_variant();
            let reply = me
                .bus
                .call_future(Some(SERVICE), PATH, PROPERTIES, "GetAll", Some(&args), None, gio::DBusCallFlags::NO_AUTO_START, 3000)
                .await;
            let Some(now) = reply.ok().and_then(|r| parse(&r.child_value(0))) else {
                return;
            };
            if me.now.replace(now.clone()) != now {
                for cb in me.on_change.borrow().clone() {
                    cb();
                }
            }
        });
    }

    pub fn now(&self) -> Workspaces {
        self.0.as_ref().map(|i| i.now.borrow().clone()).unwrap_or_default()
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        if let Some(i) = &self.0 {
            i.on_change.borrow_mut().push(Rc::new(cb));
        }
    }

    fn call(&self, interface: &'static str, method: &'static str, args: glib::Variant) {
        if let Some(me) = self.0.clone() {
            glib::spawn_future_local(async move {
                let _ = me
                    .bus
                    .call_future(Some(SERVICE), PATH, interface, method, Some(&args), None, gio::DBusCallFlags::NONE, 3000)
                    .await;
            });
        }
    }

    pub fn go(&self, id: &str) {
        self.call(PROPERTIES, "Set", (INTERFACE, "current", id.to_variant()).to_variant());
    }

    /// To the one beside, without going around.
    pub fn step(&self, by: i32) {
        let now = self.now();
        let at = now.list.iter().position(|(id, _)| *id == now.current).unwrap_or(0) as i32;
        if let Some((id, _)) = usize::try_from(at + by).ok().and_then(|i| now.list.get(i)) {
            self.go(id);
        }
    }

    pub fn add(&self) {
        let n = self.now().list.len() as u32;
        self.call(INTERFACE, "createDesktop", (n, format!("Escritorio {}", n + 1)).to_variant());
    }

    /// The last one. Its windows go to the one before.
    pub fn remove_last(&self) {
        let now = self.now();
        if let Some((id, _)) = now.list.last().filter(|_| now.list.len() > 1) {
            self.call(INTERFACE, "removeDesktop", (id,).to_variant());
        }
    }
}

fn parse(all: &glib::Variant) -> Option<Workspaces> {
    let dict = glib::VariantDict::new(Some(all));
    // The position is described as signed and sent as unsigned
    let mut list: Vec<(u32, String, String)> = dict
        .lookup_value("desktops", None)?
        .iter()
        .filter_map(|d| {
            let at = d.child_value(0);
            let at = at.get::<u32>().or_else(|| at.get::<i32>().map(|n| n.max(0) as u32))?;
            Some((at, d.child_value(1).get()?, d.child_value(2).get()?))
        })
        .collect();
    list.sort();
    let current = dict.lookup_value("current", None)?.get()?;
    Some(Workspaces { list: list.into_iter().map(|(_, id, name)| (id, name)).collect(), current })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_kinds_of_position() {
        for list in [vec![(1u32, "b", "Dos"), (0, "a", "Uno")].to_variant(), vec![(1i32, "b", "Dos"), (0, "a", "Uno")].to_variant()] {
            let dict = glib::VariantDict::new(None);
            dict.insert_value("desktops", &list);
            dict.insert("current", "b");
            let w = parse(&dict.end()).unwrap();
            assert_eq!((w.list[0].1.as_str(), w.current.as_str()), ("Uno", "b"));
        }
    }
}
