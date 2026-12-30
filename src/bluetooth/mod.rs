//! Bluetooth, through BlueZ: what is known, what is around, and linking with it. While its panel is
//! closed nothing is asked nor searched.

pub mod panel;

use gtk4::gio::prelude::*;
use gtk4::glib::variant::ObjectPath;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const AGENT_PATH: &str = "/dev/obed/MiauShell/Bluetooth";
/// Searching takes battery and makes the sound of the headphones stutter.
const SEARCH: Duration = Duration::from_secs(120);

/// How BlueZ asks for what only the user can see or decide.
const AGENT_XML: &str = r#"
<node>
  <interface name='org.bluez.Agent1'>
    <method name='Release'/>
    <method name='RequestPinCode'><arg type='o' direction='in'/><arg type='s' direction='out'/></method>
    <method name='DisplayPinCode'><arg type='o' direction='in'/><arg type='s' direction='in'/></method>
    <method name='RequestPasskey'><arg type='o' direction='in'/><arg type='u' direction='out'/></method>
    <method name='DisplayPasskey'><arg type='o' direction='in'/><arg type='u' direction='in'/><arg type='q' direction='in'/></method>
    <method name='RequestConfirmation'><arg type='o' direction='in'/><arg type='u' direction='in'/></method>
    <method name='RequestAuthorization'><arg type='o' direction='in'/></method>
    <method name='AuthorizeService'><arg type='o' direction='in'/><arg type='s' direction='in'/></method>
    <method name='Cancel'/>
  </interface>
</node>
"#;

type Properties = HashMap<String, glib::Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    path: String,
    pub name: String,
    pub icon: &'static str,
    /// "Audífonos", "Teclado"... Empty if it does not say.
    pub kind: &'static str,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
    /// It is being heard right now.
    near: bool,
}

impl Device {
    /// Its address, if it has buttons to press.
    pub fn buttons(&self) -> Option<String> {
        let address = self.path.rsplit_once("/dev_")?.1.replace('_', ":");
        let pressed = ["Teclado", "Control", ""].contains(&self.kind) && self.connected;
        pressed.then_some(address)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    adapter: String,
    pub powered: bool,
    /// Switched off by the key of the keyboard or by the other settings: it has to be allowed first.
    blocked: bool,
    /// The ones of the user.
    pub known: Vec<Device>,
    /// The rest that say their name.
    others: Vec<Device>,
}

impl Snapshot {
    pub fn available(&self) -> bool {
        !self.adapter.is_empty()
    }

    pub fn connected(&self) -> usize {
        self.known.iter().filter(|d| d.connected).count()
    }

    fn read(objects: &Objects) -> Self {
        let get = |properties: &Properties, key: &str| properties.get(key).and_then(|v| v.get::<bool>()).unwrap_or(false);
        let adapter = objects
            .iter()
            .filter_map(|(path, faces)| Some((path.as_str().to_string(), faces.get(ADAPTER)?)))
            .min_by_key(|(path, p)| (!get(p, "Powered"), path.clone()));
        let Some((adapter, about)) = adapter else {
            return Self::default();
        };
        let mut now = Self {
            powered: get(about, "Powered"),
            blocked: about.get("PowerState").and_then(|v| v.str()) == Some("off-blocked"),
            ..Default::default()
        };
        for (path, faces) in objects {
            let Some(p) = faces.get(DEVICE).filter(|_| path.starts_with(&format!("{adapter}/"))) else {
                continue;
            };
            let text = |key: &str| p.get(key).and_then(|v| v.str()).unwrap_or_default();
            let (paired, connected) = (get(p, "Paired"), get(p, "Connected"));
            // Without a name there is only a number: the beacons of the neighbours
            if text("Name").is_empty() && !paired && !connected {
                continue;
            }
            let (icon, kind) = looks(text("Icon"));
            let battery = faces.get(BATTERY).and_then(|b| b.get("Percentage")).and_then(|v| v.get::<u8>());
            let device = Device {
                path: path.as_str().into(),
                name: text("Alias").into(),
                icon,
                kind,
                paired,
                connected,
                battery,
                near: p.contains_key("RSSI"),
            };
            let list = if paired || connected { &mut now.known } else { &mut now.others };
            list.push(device);
        }
        now.known.sort_by_key(|d| (!d.connected, d.name.to_lowercase(), d.path.clone()));
        now.others.sort_by_key(|d| (d.kind.is_empty(), d.name.to_lowercase(), d.path.clone()));
        now.adapter = adapter;
        now
    }
}

fn looks(icon: &str) -> (&'static str, &'static str) {
    match icon {
        "audio-headset" => ("audio-headset-symbolic", "Audífonos con micrófono"),
        "audio-headphones" => ("audio-headphones-symbolic", "Audífonos"),
        "audio-card" | "multimedia-player" => ("audio-speakers-symbolic", "Sonido"),
        "input-keyboard" => ("input-keyboard-symbolic", "Teclado"),
        "input-mouse" => ("input-mouse-symbolic", "Ratón"),
        "input-gaming" => ("input-gaming-symbolic", "Control"),
        "input-tablet" => ("input-tablet-symbolic", "Tableta de dibujo"),
        "phone" => ("phone-symbolic", "Teléfono"),
        "computer" => ("computer-symbolic", "Computadora"),
        "video-display" => ("video-display-symbolic", "Pantalla"),
        "camera-photo" | "camera-video" => ("camera-photo-symbolic", "Cámara"),
        "printer" => ("printer-symbolic", "Impresora"),
        _ => ("network-bluetooth-activated-symbolic", ""),
    }
}

/// For the icon of the taskbar. It waits for the answer: not to be called from the main thread.
pub fn read_now() -> Snapshot {
    let answer = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).and_then(|bus| {
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.call_sync(Some(SERVICE), "/", OBJECTS, "GetManagedObjects", None, None, flags, 1500, gio::Cancellable::NONE)
    });
    answer.ok().and_then(|a| a.child_value(0).get::<Objects>()).map(|o| Snapshot::read(&o)).unwrap_or_default()
}

/// What has to be asked or shown while linking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Whether the device shows this same code.
    Same(String),
    /// This has to be typed in the device.
    Type(String),
    /// The code that the device has, or comes with it.
    Tell { only_digits: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Link,
    Connect,
    Disconnect,
    Forget,
}

#[derive(Default)]
struct Inner {
    /// GLib closes the system bus, and forgets the subscriptions, when nobody holds it.
    bus: RefCell<Option<gio::DBusConnection>>,
    now: RefCell<Snapshot>,
    asking: Cell<bool>,
    /// Its panel is open.
    open: Cell<bool>,
    listening: RefCell<Vec<gio::SignalSubscription>>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
    telling: Cell<bool>,
    /// Which search is going on, if any.
    search: Cell<Option<u32>>,
    searches: Cell<u32>,
    /// Found by this search, in the order they came: they do not move under the pointer.
    found: RefCell<Vec<String>>,
    searched: Cell<bool>,
    task: RefCell<Option<(Task, Device)>>,
    question: RefCell<Option<Question>>,
    answer: RefCell<Option<gio::DBusMethodInvocation>>,
    cancelled: Cell<bool>,
    result: RefCell<String>,
    has_agent: Cell<bool>,
}

#[derive(Clone, Default)]
pub struct Bluetooth(Rc<Inner>);

impl Bluetooth {
    /// Its panel is going to open: `ready` when there is something to show, `changed` from then on.
    pub fn open(&self, ready: impl FnOnce() + 'static, changed: impl Fn() + 'static) {
        self.0.open.set(true);
        self.0.result.take();
        *self.0.on_change.borrow_mut() = None;
        let me = self.clone();
        glib::spawn_future_local(async move {
            if me.0.bus.borrow().is_none() {
                let bus = gio::bus_get_future(gio::BusType::System).await.ok();
                me.0.bus.replace(bus);
            }
            me.listen();
            me.read().await;
            if me.0.open.get() {
                ready();
                *me.0.on_change.borrow_mut() = Some(Rc::new(changed));
            }
        });
    }

    /// Its panel has closed. What is being linked goes on, unless it needed an answer.
    pub fn rest(&self) {
        if !self.0.open.replace(false) {
            return;
        }
        *self.0.on_change.borrow_mut() = None;
        self.0.listening.borrow_mut().clear();
        self.stop_search();
        self.0.searched.set(false);
        self.0.found.borrow_mut().clear();
        if self.0.answer.borrow().is_some() {
            self.cancel();
        }
    }

    fn listen(&self) {
        let bus = self.0.bus.borrow().clone();
        let Some(bus) = bus.filter(|_| self.0.open.get() && self.0.listening.borrow().is_empty()) else {
            return;
        };
        let on = |interface: &str, arg0: Option<&str>| {
            let me = Rc::downgrade(&self.0);
            bus.subscribe_to_signal(Some(SERVICE), Some(interface), None, None, arg0, gio::DBusSignalFlags::NONE, move |_| {
                if let Some(inner) = me.upgrade() {
                    Bluetooth(inner).read_soon();
                }
            })
        };
        *self.0.listening.borrow_mut() =
            vec![on(OBJECTS, None), on(PROPERTIES, Some(ADAPTER)), on(PROPERTIES, Some(DEVICE)), on(PROPERTIES, Some(BATTERY))];
    }

    /// Every device around says something several times per second.
    fn read_soon(&self) {
        if self.0.asking.replace(true) {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(Duration::from_millis(250)).await;
            me.0.asking.set(false);
            if me.0.open.get() && me.read().await {
                me.changed();
            }
        });
    }

    /// Says whether something is different.
    async fn read(&self) -> bool {
        let objects = self.call("/", OBJECTS, "GetManagedObjects", None, 5000).await.ok();
        let now = objects.and_then(|a| a.child_value(0).get::<Objects>()).map(|o| Snapshot::read(&o)).unwrap_or_default();
        if self.0.search.get().is_some() {
            let mut found = self.0.found.borrow_mut();
            for d in now.others.iter().filter(|d| d.near) {
                if !found.contains(&d.path) {
                    found.push(d.path.clone());
                }
            }
        }
        let same = *self.0.now.borrow() == now;
        self.0.now.replace(now);
        !same
    }

    /// Later: the button that was clicked is still in use, and will not be there afterwards.
    fn changed(&self) {
        if self.0.telling.replace(true) {
            return;
        }
        let me = self.clone();
        glib::idle_add_local_once(move || {
            me.0.telling.set(false);
            let cb = me.0.on_change.borrow().clone();
            if let Some(cb) = cb {
                cb();
            }
        });
    }

    async fn call(&self, path: &str, interface: &str, method: &str, args: Option<glib::Variant>, ms: i32) -> Result<glib::Variant, String> {
        let bus = self.0.bus.borrow().clone();
        let Some(bus) = bus else {
            return Err(String::new());
        };
        let flags = gio::DBusCallFlags::NO_AUTO_START;
        bus.call_future(Some(SERVICE), path, interface, method, args.as_ref(), None, flags, ms)
            .await
            // "GDBus.Error:org.bluez.Error.AuthenticationFailed: ..."
            .map_err(|e| e.message().to_string())
    }

    async fn set(&self, path: &str, interface: &str, name: &str, value: bool) -> Result<glib::Variant, String> {
        self.call(path, PROPERTIES, "Set", Some((interface, name, value.to_variant()).to_variant()), 10_000).await
    }

    // ------------------------------------------------------------- what to show

    pub fn now(&self) -> Snapshot {
        self.0.now.borrow().clone()
    }

    pub fn found(&self) -> Vec<Device> {
        let (now, found) = (self.0.now.borrow(), self.0.found.borrow());
        found.iter().filter_map(|path| now.others.iter().find(|d| d.path == *path)).cloned().collect()
    }

    pub fn searching(&self) -> bool {
        self.0.search.get().is_some()
    }

    /// There was a search since the panel opened.
    pub fn searched(&self) -> bool {
        self.0.searched.get()
    }

    /// What is being done, and with which device.
    pub fn task(&self) -> Option<(Task, Device)> {
        self.0.task.borrow().clone()
    }

    pub fn question(&self) -> Option<Question> {
        self.0.question.borrow().clone()
    }

    /// How the last thing ended.
    pub fn result(&self) -> String {
        self.0.result.borrow().clone()
    }

    // ----------------------------------------------------------------- actions

    pub fn set_power(&self, on: bool) {
        let me = self.clone();
        let now = self.now();
        glib::spawn_future_local(async move {
            me.0.result.take();
            if !on {
                me.stop_search();
            }
            if on && now.blocked {
                let allow = || crate::state::user_command("rfkill").args(["unblock", "bluetooth"]).status();
                let _ = gio::spawn_blocking(allow).await;
                glib::timeout_future(Duration::from_millis(400)).await;
            }
            let mut done = me.set(&now.adapter, ADAPTER, "Powered", on).await;
            // Just allowed, it may still be starting
            if on && now.blocked && done.is_err() {
                glib::timeout_future(Duration::from_millis(1200)).await;
                done = me.set(&now.adapter, ADAPTER, "Powered", on).await;
            }
            if done.is_err() {
                me.0.result.replace(format!("No se pudo {}", if on { "encender" } else { "apagar" }));
            }
            me.read().await;
            me.changed();
        });
    }

    pub fn search(&self) {
        if self.searching() || !self.0.now.borrow().powered {
            return;
        }
        let turn = self.0.searches.get() + 1;
        self.0.searches.set(turn);
        self.0.search.set(Some(turn));
        self.0.searched.set(true);
        self.0.result.take();
        self.0.found.borrow_mut().clear();
        self.changed();
        let me = self.clone();
        let adapter = self.0.now.borrow().adapter.clone();
        glib::spawn_future_local(async move {
            let started = me.call(&adapter, ADAPTER, "StartDiscovery", None, 10_000).await;
            if me.0.search.get() != Some(turn) {
                // They changed their mind before it started, when there was still nothing to stop
                if started.is_ok() && !me.searching() {
                    let _ = me.call(&adapter, ADAPTER, "StopDiscovery", None, 10_000).await;
                }
                return;
            }
            if let Some(e) = started.err().filter(|e| !e.contains("InProgress")) {
                eprintln!("[bluetooth] {e}");
                me.0.search.set(None);
                me.0.result.replace("No se pudo buscar".into());
                return me.changed();
            }
            me.read().await;
            me.changed();
            glib::timeout_future(SEARCH).await;
            if me.0.search.get() == Some(turn) {
                me.stop_search();
                me.changed();
            }
        });
    }

    pub fn stop_search(&self) {
        if self.0.search.take().is_none() {
            return;
        }
        let me = self.clone();
        let adapter = self.0.now.borrow().adapter.clone();
        glib::spawn_future_local(async move {
            let _ = me.call(&adapter, ADAPTER, "StopDiscovery", None, 10_000).await;
        });
    }

    /// One thing at a time: the radio cannot do more.
    pub fn start(&self, task: Task, device: Device) {
        if self.0.task.borrow().is_some() {
            return;
        }
        *self.0.task.borrow_mut() = Some((task, device.clone()));
        self.0.cancelled.set(false);
        self.0.result.take();
        // Searching at the same time makes connecting fail
        self.stop_search();
        self.changed();
        let me = self.clone();
        glib::spawn_future_local(async move {
            let result = match task {
                Task::Link => me.link(&device).await,
                Task::Connect => me.connect(&device).await,
                Task::Disconnect => me.call(&device.path, DEVICE, "Disconnect", None, 20_000).await.map(|_| String::new()),
                Task::Forget => {
                    let adapter = me.0.now.borrow().adapter.clone();
                    let args = ObjectPath::try_from(device.path.clone()).ok().map(|p| (p,).to_variant());
                    me.call(&adapter, ADAPTER, "RemoveDevice", args, 20_000).await.map(|_| format!("{} olvidado", device.name))
                }
            };
            let text = result.unwrap_or_else(|e| {
                eprintln!("[bluetooth] {task:?}: {e}");
                if me.0.cancelled.get() { "Vinculación cancelada".into() } else { explain(task, &e, &device.name) }
            });
            me.0.result.replace(text);
            me.0.question.take();
            me.0.answer.take();
            me.0.task.take();
            me.read().await;
            me.changed();
        });
    }

    async fn connect(&self, device: &Device) -> Result<String, String> {
        self.call(&device.path, DEVICE, "Connect", None, 40_000).await.map(|_| String::new())
    }

    async fn link(&self, device: &Device) -> Result<String, String> {
        self.serve_agent();
        let path = ObjectPath::try_from(AGENT_PATH).map_err(|e| e.to_string())?;
        // Only for what is linked from here: whoever answers for the rest of the system stays
        let known = self.call("/org/bluez", "org.bluez.AgentManager1", "RegisterAgent", Some((path.clone(), "KeyboardDisplay").to_variant()), 5000).await;
        if let Some(e) = known.err().filter(|e| !e.contains("AlreadyExists")) {
            return Err(e);
        }
        let linked = self.call(&device.path, DEVICE, "Pair", None, 90_000).await;
        self.0.question.take();
        self.0.answer.take();
        let linked = match linked {
            Err(e) if !e.contains("AlreadyExists") => Err(e),
            _ => {
                // It is one of the user's now, and the list shows them again
                self.0.searched.set(false);
                self.0.found.borrow_mut().clear();
                self.read().await;
                self.changed();
                // It can come back by itself from now on
                let _ = self.set(&device.path, DEVICE, "Trusted", true).await;
                Ok(match self.connect(device).await {
                    Ok(_) => format!("{} listo para usar", device.name),
                    // Some phones have nothing to connect to
                    Err(_) => format!("{} vinculado, sin conectar", device.name),
                })
            }
        };
        let _ = self.call("/org/bluez", "org.bluez.AgentManager1", "UnregisterAgent", Some((path,).to_variant()), 5000).await;
        linked
    }

    /// `text` is what was typed, when a code was asked.
    pub fn reply(&self, text: &str) {
        let digits = self.0.question.borrow().clone() == Some(Question::Tell { only_digits: true });
        let number = text.trim().parse::<u32>().ok().filter(|n| *n < 1_000_000);
        let tells = matches!(*self.0.question.borrow(), Some(Question::Tell { .. }));
        // BlueZ takes from 1 to 16 letters
        if tells && (text.trim().is_empty() || text.trim().len() > 16 || digits && number.is_none()) {
            return;
        }
        let Some(call) = self.0.answer.take() else {
            return;
        };
        match number {
            _ if !tells => call.return_value(None),
            Some(n) if digits => call.return_value(Some(&(n,).to_variant())),
            _ => call.return_value(Some(&(text.trim(),).to_variant())),
        }
        self.0.question.take();
        self.changed();
    }

    /// Stops linking.
    pub fn cancel(&self) {
        self.0.cancelled.set(true);
        self.0.question.take();
        if let Some(call) = self.0.answer.take() {
            call.return_dbus_error("org.bluez.Error.Rejected", "No");
        }
        if let Some((Task::Link, device)) = self.task() {
            let me = self.clone();
            glib::spawn_future_local(async move {
                let _ = me.call(&device.path, DEVICE, "CancelPairing", None, 10_000).await;
            });
        }
        self.changed();
    }

    // ------------------------------------------------------------------- agent

    fn serve_agent(&self) {
        let info = gio::DBusNodeInfo::for_xml(AGENT_XML).ok().and_then(|n| n.lookup_interface("org.bluez.Agent1"));
        let bus = self.0.bus.borrow().clone();
        let (Some(info), Some(bus)) = (info, bus.filter(|_| !self.0.has_agent.get())) else {
            return;
        };
        let me = Rc::downgrade(&self.0);
        let served = bus
            .register_object(AGENT_PATH, &info)
            .method_call(move |_, _, _, _, method, args, call| match me.upgrade() {
                Some(inner) => Bluetooth(inner).asked(method, &args, call),
                None => call.return_dbus_error("org.bluez.Error.Rejected", "No"),
            })
            .build();
        self.0.has_agent.set(served.is_ok());
    }

    fn asked(&self, method: &str, args: &glib::Variant, call: gio::DBusMethodInvocation) {
        if matches!(method, "Cancel" | "Release") {
            self.0.question.take();
            self.0.answer.take();
            call.return_value(None);
            return self.changed();
        }
        // Nobody else gets in while the user links something
        let who = args.try_child_value(0).and_then(|v| v.str().map(str::to_string));
        let ours = self.task().is_some_and(|(task, d)| task == Task::Link && Some(d.path) == who);
        if !ours {
            return call.return_dbus_error("org.bluez.Error.Rejected", "No");
        }
        let Some(question) = question(method, args) else {
            // Without a code there is nothing to compare: the click on the device was the permission
            return call.return_value(None);
        };
        // Nobody would see it
        if !self.0.open.get() && !matches!(question, Question::Type(_)) {
            self.0.cancelled.set(true);
            return call.return_dbus_error("org.bluez.Error.Rejected", "No");
        }
        let shown = matches!(question, Question::Type(_));
        let same = self.0.question.replace(Some(question.clone())) == Some(question);
        if shown {
            call.return_value(None);
        } else {
            self.0.answer.replace(Some(call));
        }
        // It is told again with every key that is typed
        if !same {
            self.changed();
        }
    }
}

/// What to ask the user for a call of BlueZ, if there is something.
fn question(method: &str, args: &glib::Variant) -> Option<Question> {
    let code = || args.try_child_value(1).and_then(|v| v.get::<u32>()).map(|n| format!("{:03} {:03}", n / 1000, n % 1000));
    match method {
        "RequestConfirmation" => Some(Question::Same(code()?)),
        "DisplayPasskey" => Some(Question::Type(code()?)),
        "DisplayPinCode" => Some(Question::Type(args.try_child_value(1)?.str()?.to_string())),
        "RequestPinCode" => Some(Question::Tell { only_digits: false }),
        "RequestPasskey" => Some(Question::Tell { only_digits: true }),
        _ => None,
    }
}

fn explain(task: Task, error: &str, name: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|w| error.contains(w));
    match task {
        Task::Link if has(&["AuthenticationRejected", "AuthenticationCanceled"]) => format!("{name} no aceptó vincularse"),
        Task::Link if has(&["AuthenticationFailed"]) => "El código no coincide, o el dispositivo ya no está en modo de vinculación".into(),
        Task::Link | Task::Connect if has(&["Timeout", "timeout", "NoReply", "ConnectionAttemptFailed", "UnknownObject", "page-timeout", "not available"]) => {
            format!("{name} no responde: ¿está encendido y cerca?")
        }
        Task::Link => format!("No se pudo vincular {name}"),
        Task::Connect => format!("No se pudo conectar {name}"),
        Task::Disconnect => format!("No se pudo desconectar {name}"),
        Task::Forget => format!("No se pudo olvidar {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(properties: &[(&str, glib::Variant)]) -> HashMap<String, Properties> {
        HashMap::from([(DEVICE.to_string(), properties.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())])
    }

    #[test]
    fn mine_and_the_ones_around() {
        let at = |path: &str| ObjectPath::try_from(path.to_string()).unwrap();
        let yes = true.to_variant();
        let mut headphones = device(&[("Alias", "Mis audífonos".to_variant()), ("Name", "WH".to_variant()), ("Paired", yes.clone()), ("Connected", yes.clone()), ("Icon", "audio-headset".to_variant())]);
        headphones.insert(BATTERY.into(), HashMap::from([("Percentage".to_string(), 80u8.to_variant())]));
        let objects: Objects = HashMap::from([
            (at("/org/bluez/hci0"), HashMap::from([(ADAPTER.to_string(), HashMap::from([("Powered".to_string(), false.to_variant())]))])),
            (at("/org/bluez/hci1"), HashMap::from([(ADAPTER.to_string(), HashMap::from([("Powered".to_string(), yes.clone())]))])),
            (at("/org/bluez/hci1/dev_A"), device(&[("Alias", "Control".to_variant()), ("Paired", yes.clone())])),
            (at("/org/bluez/hci1/dev_B"), headphones),
            (at("/org/bluez/hci1/dev_C"), device(&[("Alias", "11-22".to_variant()), ("RSSI", (-40i16).to_variant())])),
            (at("/org/bluez/hci1/dev_D"), device(&[("Alias", "Teclado".to_variant()), ("Name", "Teclado".to_variant()), ("RSSI", (-40i16).to_variant())])),
            (at("/org/bluez/hci0/dev_E"), device(&[("Alias", "Otro".to_variant()), ("Paired", yes)])),
        ]);
        // As it comes from the bus
        let objects = objects.to_variant().get::<Objects>().unwrap();
        let now = Snapshot::read(&objects);
        assert!(now.available() && now.powered && now.connected() == 1);
        let names = |list: &[Device]| list.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&now.known), ["Mis audífonos", "Control"]);
        assert_eq!((now.known[0].battery, now.known[0].kind), (Some(80), "Audífonos con micrófono"));
        assert_eq!(names(&now.others), ["Teclado"]);
        assert!(!Snapshot::read(&HashMap::new()).available());
    }

    #[test]
    fn what_bluez_asks() {
        let d = ObjectPath::try_from("/a".to_string()).unwrap();
        assert_eq!(question("RequestConfirmation", &(d.clone(), 42u32).to_variant()), Some(Question::Same("000 042".into())));
        assert_eq!(question("DisplayPasskey", &(d.clone(), 123456u32, 0u16).to_variant()), Some(Question::Type("123 456".into())));
        assert_eq!(question("DisplayPinCode", &(d.clone(), "0000").to_variant()), Some(Question::Type("0000".into())));
        assert_eq!(question("RequestAuthorization", &(d,).to_variant()), None);
        let e = "GDBus.Error:org.bluez.Error.ConnectionAttemptFailed: Page Timeout";
        assert_eq!(explain(Task::Link, e, "U1"), "U1 no responde: ¿está encendido y cerca?");
    }
}
