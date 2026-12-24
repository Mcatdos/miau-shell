//! USB sticks, memory cards, external disks and mounted images, through UDisks2. It tells when something
//! changes, so nothing is asked while nobody plugs anything in.

use gtk4::gio::prelude::*;
use gtk4::glib::variant::ObjectPath;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const LOOP: &str = "org.freedesktop.UDisks2.Loop";

type Properties = HashMap<String, glib::Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;

/// How to leave a device ready to be pulled out, once nothing uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Release {
    /// Lets go of what is inside. A card reader stays and takes the next card.
    Eject,
    /// Turns the whole device off, as external hard disks need.
    PowerOff,
    /// A disk image: forget it.
    Forget,
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// Object of UDisks2 with the files, or the locked one.
    path: String,
    drive: String,
    /// The encrypted partition it comes from, to lock it again.
    backing: Option<String>,
    release: Release,
    pub name: String,
    pub icon: &'static str,
    pub size: u64,
    pub mounted_at: Option<String>,
    /// Encrypted and waiting for its password.
    pub locked: bool,
}

struct Inner {
    /// GLib closes the system bus, and forgets the subscriptions, when nobody holds it.
    bus: RefCell<Option<gio::DBusConnection>>,
    volumes: RefCell<Vec<Volume>>,
    known: Cell<bool>,
    asking: Cell<bool>,
    on_change: RefCell<Vec<Rc<dyn Fn()>>>,
    on_added: RefCell<Option<Rc<dyn Fn(&Volume)>>>,
}

#[derive(Clone)]
pub struct Disks(Rc<Inner>);

impl Disks {
    pub fn watch() -> Self {
        let me = Self(Rc::new(Inner {
            bus: RefCell::default(),
            volumes: RefCell::default(),
            known: Cell::new(false),
            asking: Cell::new(false),
            on_change: RefCell::default(),
            on_added: RefCell::default(),
        }));
        let m = me.clone();
        glib::spawn_future_local(async move {
            if let Ok(bus) = gio::bus_get_future(gio::BusType::System).await {
                m.subscribe(&bus);
                *m.0.bus.borrow_mut() = Some(bus);
                m.read_soon();
            }
        });
        me
    }

    #[allow(deprecated)] // `subscribe_to_signal` ends with the value it returns, and this never ends
    fn subscribe(&self, bus: &gio::DBusConnection) {
        let on = |interface: &str, arg0: Option<&str>| {
            let me = self.clone();
            bus.signal_subscribe(
                Some(SERVICE),
                Some(interface),
                None,
                None,
                arg0,
                gio::DBusSignalFlags::NONE,
                move |_, _, _, _, _, _| me.read_soon(),
            );
        };
        on("org.freedesktop.DBus.ObjectManager", None);
        // Not the ones with the health of the disks, which change every few minutes
        for interface in [FILESYSTEM, BLOCK, ENCRYPTED] {
            on("org.freedesktop.DBus.Properties", Some(interface));
        }
    }

    /// Plugging something in sends a dozen signals: reads once when they are over.
    fn read_soon(&self) {
        if self.0.asking.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(250)).await;
            me.0.asking.set(false);
            if let Ok(reply) = call("/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None).await {
                if let Some(objects) = reply.child_value(0).get::<Objects>() {
                    me.take(volumes_in(&objects));
                }
            }
        });
    }

    fn take(&self, now: Vec<Volume>) {
        let before = self.0.volumes.replace(now.clone());
        if before == now {
            self.0.known.set(true);
            return;
        }
        for cb in self.0.on_change.borrow().clone() {
            cb();
        }
        // What was already there when the shell started is not news
        if self.0.known.replace(true) {
            let added = self.0.on_added.borrow().clone();
            for v in now.iter().filter(|v| !before.iter().any(|b| b.path == v.path || b.drive == v.drive && b.drive != "/")) {
                if let Some(cb) = &added {
                    cb(v);
                }
            }
        }
    }

    pub fn volumes(&self) -> Vec<Volume> {
        self.0.volumes.borrow().clone()
    }

    pub fn connect_changed(&self, cb: impl Fn() + 'static) {
        self.0.on_change.borrow_mut().push(Rc::new(cb));
    }

    /// `cb` gets each volume that is plugged in from now on.
    pub fn connect_added(&self, cb: impl Fn(&Volume) + 'static) {
        *self.0.on_added.borrow_mut() = Some(Rc::new(cb));
    }

    /// Mounts it if needed and says where its files are.
    pub async fn open(&self, v: &Volume, password: Option<&str>) -> Result<String, String> {
        if let Some(at) = &v.mounted_at {
            return Ok(at.clone());
        }
        let mut path = v.path.clone();
        if v.locked {
            let args = (password.unwrap_or_default(), options()).to_variant();
            let reply = call(&path, ENCRYPTED, "Unlock", Some(args)).await.map_err(explain)?;
            path = reply.child_value(0).str().unwrap_or_default().to_string();
        }
        let reply = call(&path, FILESYSTEM, "Mount", Some((options(),).to_variant())).await.map_err(explain)?;
        Ok(reply.child_value(0).str().unwrap_or_default().to_string())
    }

    /// Leaves everything that is in the same device as `v` ready to be pulled out.
    pub async fn eject(&self, v: &Volume) -> Result<(), String> {
        let together: Vec<Volume> = self.volumes().into_iter().filter(|o| o.path == v.path || (o.drive == v.drive && v.drive != "/")).collect();
        for o in &together {
            if o.mounted_at.is_some() {
                call(&o.path, FILESYSTEM, "Unmount", Some((options(),).to_variant())).await.map_err(explain)?;
            }
            if let Some(backing) = &o.backing {
                call(backing, ENCRYPTED, "Lock", Some((options(),).to_variant())).await.map_err(explain)?;
            }
        }
        let (path, interface, method) = match v.release {
            Release::Eject => (&v.drive, DRIVE, "Eject"),
            Release::PowerOff => (&v.drive, DRIVE, "PowerOff"),
            Release::Forget => (&v.path, LOOP, "Delete"),
            Release::Nothing => return Ok(()),
        };
        // It is already safe: some devices do not know how to do this last step
        let _ = call(path, interface, method, Some((options(),).to_variant())).await;
        Ok(())
    }
}

impl Volume {
    /// Tells volumes apart.
    pub fn key(&self) -> &str {
        &self.path
    }

    /// Free space, if it is mounted. It may take long with a slow device.
    pub fn free(mounted_at: &str) -> Option<u64> {
        let info = gio::File::for_path(mounted_at)
            .query_filesystem_info("filesystem::free", gio::Cancellable::NONE)
            .ok()?;
        Some(info.attribute_uint64("filesystem::free"))
    }
}

fn options() -> Properties {
    HashMap::new()
}

async fn call(path: &str, interface: &str, method: &str, args: Option<glib::Variant>) -> Result<glib::Variant, glib::Error> {
    let bus = gio::bus_get_future(gio::BusType::System).await?;
    // No time limit: it may be asking the user for a password, or saving what was still in memory
    bus.call_future(
        Some(SERVICE),
        path,
        interface,
        method,
        args.as_ref(),
        None,
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
        i32::MAX,
    )
    .await
}

fn explain(e: glib::Error) -> String {
    let kind = gio::DBusError::remote_error(&e).unwrap_or_default();
    let text = e.message().to_string();
    match kind.rsplit('.').next().unwrap_or_default() {
        "DeviceBusy" => "Otro programa la está usando".into(),
        "NotAuthorized" | "NotAuthorizedCanObtain" | "NotAuthorizedDismissed" => "Hace falta permiso".into(),
        _ if text.contains("busy") => "Otro programa la está usando".into(),
        _ if text.contains("No key available") || text.contains("Incorrect passphrase") => "Esa no es la contraseña".into(),
        _ if text.contains("unknown filesystem type") => "No se reconoce su formato".into(),
        _ => text.rsplit(": ").next().unwrap_or("No se pudo.").trim().to_string(),
    }
}

/// The volumes the user can take away, in a stable order.
fn volumes_in(objects: &Objects) -> Vec<Volume> {
    let of = |path: &str, interface: &str| {
        objects.iter().find(|(p, _)| p.as_str() == path).and_then(|(_, i)| i.get(interface))
    };
    let mut found: Vec<Volume> = objects
        .iter()
        .filter_map(|(path, interfaces)| {
            let block = interfaces.get(BLOCK)?;
            let files = interfaces.get(FILESYSTEM);
            let locked = files.is_none() && text(block, "IdType") == "crypto_LUKS";
            if (files.is_none() && !locked) || flag(block, "HintIgnore") {
                return None;
            }
            // Unlocked already: its files are in another object
            if locked && interfaces.get(ENCRYPTED).is_some_and(|e| text(e, "CleartextDevice").len() > 1) {
                return None;
            }
            // What is encrypted hangs from the partition that has it
            let backing = Some(text(block, "CryptoBackingDevice")).filter(|b| b.len() > 1);
            let parent = backing.as_deref().and_then(|b| of(b, BLOCK)).unwrap_or(block);
            let image = interfaces.get(LOOP).filter(|l| !bytes(l.get("BackingFile")).is_empty());
            let drive_path = text(parent, "Drive");
            let drive = of(&drive_path, DRIVE);
            let outside = drive.is_some_and(|d| {
                flag(d, "Removable") || flag(d, "Ejectable") || matches!(text(d, "ConnectionBus").as_str(), "usb" | "sdio" | "ieee1394")
            });
            if flag(parent, "HintSystem") && image.is_none() || !outside && image.is_none() {
                return None;
            }
            let mounted_at = files
                .and_then(|f| f.get("MountPoints"))
                .and_then(|v| v.iter().next().map(|m| bytes(Some(&m))));
            // An image used by the system (snap, containers...)
            if image.is_some() && mounted_at.as_deref().is_some_and(|m| !m.starts_with("/run/media/") && !m.starts_with("/media/")) {
                return None;
            }
            let size = number(block, "Size");
            let (icon, release) = match drive {
                _ if image.is_some() => ("media-optical-symbolic", Release::Forget),
                Some(d) if flag(d, "Optical") => ("media-optical-symbolic", Release::Eject),
                Some(d) => {
                    let model = format!("{} {}", text(d, "Media"), text(d, "Model")).to_lowercase();
                    let card = ["flash_", "sd/mmc", "card", "multi-reader"].iter().any(|k| model.contains(k));
                    let release = if flag(d, "Ejectable") || flag(d, "MediaRemovable") {
                        Release::Eject
                    } else if flag(d, "CanPowerOff") {
                        Release::PowerOff
                    } else {
                        Release::Nothing
                    };
                    let icon = match (card, flag(d, "MediaRemovable")) {
                        (true, _) => "media-flash-symbolic",
                        (_, true) => "drive-removable-media-usb-symbolic",
                        _ => "drive-harddisk-usb-symbolic",
                    };
                    (icon, release)
                }
                None => ("drive-removable-media-symbolic", Release::Nothing),
            };
            let label = text(block, "IdLabel");
            let name = if !label.trim().is_empty() {
                label.trim().to_string()
            } else if let Some(l) = image {
                bytes(l.get("BackingFile")).rsplit('/').next().unwrap_or("Imagen de disco").to_string()
            } else if icon == "media-flash-symbolic" {
                format!("Tarjeta de {}", size_text(size))
            } else {
                let model = drive.map(|d| text(d, "Model")).unwrap_or_default();
                if model.trim().is_empty() { format!("Unidad de {}", size_text(size)) } else { model.trim().to_string() }
            };
            Some(Volume { path: path.as_str().to_string(), drive: drive_path, backing, release, name, icon, size, mounted_at, locked })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn flag(p: &Properties, name: &str) -> bool {
    p.get(name).and_then(|v| v.get::<bool>()).unwrap_or(false)
}

fn number(p: &Properties, name: &str) -> u64 {
    p.get(name).and_then(|v| v.get::<u64>()).unwrap_or(0)
}

/// Strings and object paths.
fn text(p: &Properties, name: &str) -> String {
    p.get(name).and_then(|v| v.str().map(str::to_string)).unwrap_or_default()
}

/// Paths of files come as bytes ending in 0.
fn bytes(v: Option<&glib::Variant>) -> String {
    let raw = v.and_then(|v| v.get::<Vec<u8>>()).unwrap_or_default();
    String::from_utf8_lossy(raw.strip_suffix(&[0]).unwrap_or(&raw)).into_owned()
}

/// Sizes the way they are printed on the device: 16 GB are 16 thousand millions.
pub fn size_text(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut n = bytes as f64;
    let mut unit = 0;
    while n >= 1000.0 && unit < units.len() - 1 {
        n /= 1000.0;
        unit += 1;
    }
    if n < 10.0 && unit > 2 {
        format!("{n:.1} {}", units[unit])
    } else {
        format!("{n:.0} {}", units[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(list: &[(&str, glib::Variant)]) -> Properties {
        list.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    fn path(p: &str) -> glib::Variant {
        ObjectPath::try_from(p.to_string()).unwrap().to_variant()
    }

    fn at(points: &[&str]) -> glib::Variant {
        points.iter().map(|p| [p.as_bytes(), &[0]].concat()).collect::<Vec<Vec<u8>>>().to_variant()
    }

    fn objects(list: &[(&str, &[(&str, Properties)])]) -> Objects {
        list.iter()
            .map(|(p, i)| (ObjectPath::try_from(p.to_string()).unwrap(), i.iter().map(|(n, p)| (n.to_string(), p.clone())).collect()))
            .collect()
    }

    fn block(drive: &str, system: bool, more: &[(&str, glib::Variant)]) -> Properties {
        let mut b = props(&[
            ("Drive", path(drive)),
            ("HintSystem", system.to_variant()),
            ("CryptoBackingDevice", path("/")),
            ("Size", 15_521_021_952u64.to_variant()),
        ]);
        b.extend(props(more));
        b
    }

    #[test]
    fn only_what_can_be_taken_away() {
        let reader = props(&[
            ("Model", "SD/MMC/MS PRO".to_variant()),
            ("Removable", true.to_variant()),
            ("MediaRemovable", true.to_variant()),
            ("Ejectable", true.to_variant()),
            ("CanPowerOff", true.to_variant()),
            ("ConnectionBus", "usb".to_variant()),
        ]);
        let hdd = props(&[
            ("Model", "My Passport".to_variant()),
            ("CanPowerOff", true.to_variant()),
            ("ConnectionBus", "usb".to_variant()),
        ]);
        let inside = props(&[("Model", "KINGSTON".to_variant())]);
        let all = objects(&[
            ("/d/reader", &[(DRIVE, reader)]),
            ("/d/hdd", &[(DRIVE, hdd)]),
            ("/d/inside", &[(DRIVE, inside)]),
            ("/b/sda6", &[(BLOCK, block("/d/inside", true, &[])), (FILESYSTEM, props(&[("MountPoints", at(&["/", "/home"]))]))]),
            ("/b/sdc", &[(BLOCK, block("/d/reader", false, &[]))]),
            ("/b/sdc1", &[(BLOCK, block("/d/reader", false, &[])), (FILESYSTEM, props(&[("MountPoints", at(&[]))]))]),
            (
                "/b/sdd1",
                &[
                    (BLOCK, block("/d/hdd", false, &[("IdLabel", "Respaldo".to_variant())])),
                    (FILESYSTEM, props(&[("MountPoints", at(&["/run/media/yo/Respaldo"]))])),
                ],
            ),
        ]);
        let v = volumes_in(&all);
        assert_eq!(v.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Tarjeta de 16 GB", "Respaldo"]);
        // Turning the reader off would leave the computer without it until it restarts
        assert_eq!((v[0].release, v[1].release), (Release::Eject, Release::PowerOff));
        assert_eq!((v[0].mounted_at.as_deref(), v[1].mounted_at.as_deref()), (None, Some("/run/media/yo/Respaldo")));
    }

    #[test]
    fn encrypted_ones_show_once() {
        let usb = props(&[("Ejectable", true.to_variant()), ("ConnectionBus", "usb".to_variant()), ("MediaRemovable", true.to_variant())]);
        let luks = block("/d/u", false, &[("IdType", "crypto_LUKS".to_variant())]);
        let locked = objects(&[
            ("/d/u", &[(DRIVE, usb.clone())]),
            ("/b/sdb1", &[(BLOCK, luks.clone()), (ENCRYPTED, props(&[("CleartextDevice", path("/"))]))]),
        ]);
        let v = volumes_in(&locked);
        assert_eq!((v.len(), v[0].locked), (1, true));
        let open = objects(&[
            ("/d/u", &[(DRIVE, usb)]),
            ("/b/sdb1", &[(BLOCK, luks), (ENCRYPTED, props(&[("CleartextDevice", path("/b/dm_2d0"))]))]),
            (
                "/b/dm_2d0",
                &[
                    (BLOCK, block("/", true, &[("CryptoBackingDevice", path("/b/sdb1"))])),
                    (FILESYSTEM, props(&[("MountPoints", at(&["/run/media/yo/x"]))])),
                ],
            ),
        ]);
        let v = volumes_in(&open);
        assert_eq!((v.len(), v[0].locked, v[0].backing.as_deref()), (1, false, Some("/b/sdb1")));
    }

    #[test]
    fn sizes() {
        assert_eq!(size_text(15_521_021_952), "16 GB");
        assert_eq!(size_text(2_000_398_934_016), "2.0 TB");
        assert_eq!(size_text(734_003_200), "734 MB");
    }
}
