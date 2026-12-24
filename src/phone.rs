//! Phones and tablets linked with KDE Connect. Its service does the work and tells when something changes.

use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SERVICE: &str = "org.kde.kdeconnect";
const ROOT: &str = "/modules/kdeconnect";
const DEVICE: &str = "org.kde.kdeconnect.device";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub icon: &'static str,
    pub battery: Option<u32>,
    pub charging: bool,
    /// What it lets do ("share", "findmyphone"...).
    abilities: Vec<String>,
}

impl Phone {
    pub fn can(&self, ability: &str) -> bool {
        self.abilities.iter().any(|a| a.strip_prefix("kdeconnect_") == Some(ability))
    }
}

struct Inner {
    bus: RefCell<Option<gio::DBusConnection>>,
    phones: RefCell<Vec<Phone>>,
    asking: Cell<bool>,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
}

#[derive(Clone)]
pub struct Phones(Rc<Inner>);

impl Phones {
    pub fn watch() -> Self {
        let me = Self(Rc::new(Inner {
            bus: RefCell::default(),
            phones: RefCell::default(),
            asking: Cell::new(false),
            on_change: RefCell::default(),
        }));
        let (m, gone) = (me.clone(), me.clone());
        // Without starting it: whoever does not use KDE Connect should not have it running
        gio::bus_watch_name(
            gio::BusType::Session,
            SERVICE,
            gio::BusNameWatcherFlags::NONE,
            move |bus, _, _| {
                if m.0.bus.replace(Some(bus.clone())).is_none() {
                    m.subscribe(&bus);
                }
                m.read_soon();
            },
            move |_, _| gone.take(Vec::new()),
        );
        me
    }

    #[allow(deprecated)] // `subscribe_to_signal` ends with the value it returns, and this never ends
    fn subscribe(&self, bus: &gio::DBusConnection) {
        for (interface, member) in [
            ("org.kde.kdeconnect.daemon", "deviceListChanged"),
            ("org.kde.kdeconnect.daemon", "deviceVisibilityChanged"),
            (DEVICE, "reachableChanged"),
            (DEVICE, "nameChanged"),
            (DEVICE, "pluginsChanged"),
            ("org.kde.kdeconnect.device.battery", "refreshed"),
        ] {
            let me = self.clone();
            bus.signal_subscribe(
                Some(SERVICE),
                Some(interface),
                Some(member),
                None,
                None,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| me.read_soon(),
            );
        }
    }

    /// A phone that arrives sends many signals in a row.
    fn read_soon(&self) {
        if self.0.asking.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(400)).await;
            me.0.asking.set(false);
            let ids = me.call(ROOT, "org.kde.kdeconnect.daemon", "devices", Some((true, true).to_variant())).await;
            let ids = ids.and_then(|v| v.child_value(0).get::<Vec<String>>()).unwrap_or_default();
            let mut phones = Vec::new();
            for id in ids {
                phones.extend(me.read(id).await);
            }
            me.take(phones);
        });
    }

    async fn read(&self, id: String) -> Option<Phone> {
        let path = format!("{ROOT}/devices/{id}");
        let battery = format!("{path}/battery");
        let name = self.property(&path, DEVICE, "name").await?.get::<String>()?;
        let kind = self.property(&path, DEVICE, "type").await.and_then(|v| v.get::<String>()).unwrap_or_default();
        let abilities = self.call(&path, DEVICE, "loadedPlugins", None).await;
        const BATTERY: &str = "org.kde.kdeconnect.device.battery";
        let charge = self.property(&battery, BATTERY, "charge").await.and_then(|v| v.get::<i32>());
        let charging = self.property(&battery, BATTERY, "isCharging").await.and_then(|v| v.get::<bool>());
        Some(Phone {
            id,
            name,
            icon: match kind.as_str() {
                "tablet" => "tablet-symbolic",
                "desktop" | "laptop" => "computer-symbolic",
                "tv" => "video-display-symbolic",
                _ => "smartphone-symbolic",
            },
            // -1 when it has not said it yet
            battery: charge.and_then(|c| u32::try_from(c).ok()),
            charging: charging.unwrap_or(false),
            abilities: abilities.and_then(|v| v.child_value(0).get()).unwrap_or_default(),
        })
    }

    fn take(&self, now: Vec<Phone>) {
        if self.0.phones.replace(now.clone()) != now {
            for cb in self.0.on_change.borrow().clone() {
                cb();
            }
        }
    }

    pub fn list(&self) -> Vec<Phone> {
        self.0.phones.borrow().clone()
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.0.on_change.borrow_mut().push(Rc::new(cb));
    }

    async fn call(&self, path: &str, interface: &str, method: &str, args: Option<glib::Variant>) -> Option<glib::Variant> {
        let bus = self.0.bus.borrow().clone()?;
        bus.call_future(Some(SERVICE), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5000)
            .await
            .ok()
    }

    async fn property(&self, path: &str, interface: &str, name: &str) -> Option<glib::Variant> {
        let args = (interface, name).to_variant();
        self.call(path, "org.freedesktop.DBus.Properties", "Get", Some(args)).await?.child_value(0).as_variant()
    }

    /// Asks one of its parts to do something. The answer comes from the phone itself.
    fn ask(&self, phone: &Phone, part: &str, method: &'static str, args: Option<glib::Variant>) {
        let path = format!("{ROOT}/devices/{}/{part}", phone.id);
        let interface = format!("{DEVICE}.{part}");
        let me = self.clone();
        glib::spawn_future_local(async move {
            me.call(&path, &interface, method, args).await;
        });
    }

    pub fn ring(&self, phone: &Phone) {
        self.ask(phone, "findmyphone", "ring", None);
    }

    pub fn send_clipboard(&self, phone: &Phone) {
        self.ask(phone, "clipboard", "sendClipboard", None);
    }

    pub fn browse(&self, phone: &Phone) {
        self.ask(phone, "sftp", "startBrowsing", None);
    }

    pub fn send_files(&self, phone: &Phone, uris: Vec<String>) {
        self.ask(phone, "share", "shareUrls", Some((uris,).to_variant()));
    }
}
