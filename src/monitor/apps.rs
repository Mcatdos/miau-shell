//! Turns a list of processes into the applications a person knows: with their name, their icon, and
//! what the ones of the system are for.

use crate::monitor::sysinfo::{Load, ProcessInfo};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// Opened by the user from the menu.
    App,
    Background,
    System,
    /// Threads of Linux itself.
    Kernel,
}

/// Processes that make up one application or service.
#[derive(Clone, Debug)]
pub struct Group {
    /// The same between readings.
    pub key: Arc<str>,
    pub name: Arc<str>,
    pub icon: Arc<str>,
    pub kind: Kind,
    /// Its categories in the menu, `A;B;`.
    pub kinds: Arc<str>,
    /// Positions in the list of processes; the first is the one that started the others.
    pub members: Vec<usize>,
    pub own_bytes: u64,
    pub load: Load,
}

/// What an installed application says about itself.
#[derive(Debug)]
struct Entry {
    name: Arc<str>,
    icon: Arc<str>,
    kinds: Arc<str>,
    /// It shows in the menu, and not to run inside a terminal.
    in_menu: bool,
}

/// Installed applications by everything one of their processes may be called.
pub struct AppIndex {
    entries: Vec<Entry>,
    by_key: HashMap<String, usize>,
}

/// Programs that run others: their name says nothing about which.
const RUNNERS: [&str; 22] = [
    "env", "sh", "bash", "zsh", "fish", "dash", "python", "python3", "node", "electron", "java", "perl", "ruby", "wine",
    "flatpak", "steam", "waydroid", "gtk-launch", "xdg-open", "pkexec", "sudo", "gjs",
];

/// The windows of the shell are the same program with a word behind, and each one calls its process in its own way.
fn part_of_the_shell(exec: &str) -> Option<String> {
    let (program, word) = exec.trim().rsplit_once(' ').map(|(p, w)| if w.starts_with('%') { p.rsplit_once(' ').unwrap_or((p, w)) } else { (p, w) })?;
    let ours = program.trim_end_matches('"').ends_with("/miau-shell");
    let name = [(crate::monitor::WORD, "miaunitor"), (crate::photos::WORD, "miau-fotos"), (crate::tv::WORD, "miau-tv")].into_iter().find(|(w, _)| *w == word)?.1;
    ours.then(|| name.into())
}

/// Start of the key of the groups that are an application from the menu.
const APP: &str = "app:";

impl AppIndex {
    pub fn new() -> Self {
        let mut index = Self { entries: Vec::new(), by_key: HashMap::new() };
        let mut folders = Vec::new();
        if let Some(home) = dirs::home_dir() {
            folders.push(home.join(".local/share/applications"));
            folders.push(home.join(".local/share/flatpak/exports/share/applications"));
        }
        folders.extend(
            ["/usr/local/share/applications", "/usr/share/applications", "/var/lib/flatpak/exports/share/applications"]
                .map(PathBuf::from),
        );
        for folder in folders {
            for file in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = file.path();
                if path.extension().is_none_or(|e| e != "desktop") {
                    continue;
                }
                let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
                if let Ok(text) = fs::read_to_string(&path) {
                    index.add(id, &text);
                }
            }
        }
        index
    }

    fn add(&mut self, id: &str, text: &str) {
        let mut fields: HashMap<&str, &str> = HashMap::new();
        let body = text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1);
        for line in body.take_while(|l| !l.starts_with('[')) {
            if let Some((key, value)) = line.split_once('=') {
                fields.entry(key.trim()).or_insert(value.trim());
            }
        }
        let field = |key: &str| fields.get(key).copied().unwrap_or_default();
        let name = ["Name[es_MX]", "Name[es]", "Name"].map(field).into_iter().find(|n| !n.is_empty());
        let (Some(name), exec) = (name, field("Exec")) else {
            return;
        };
        let yes = |key: &str| field(key) == "true";
        let entry = self.entries.len();
        self.entries.push(Entry {
            name: name.into(),
            icon: field("Icon").into(),
            kinds: field("Categories").into(),
            in_menu: !yes("NoDisplay") && !yes("Hidden") && !yes("Terminal"),
        });
        let mut keys = vec![id.to_lowercase()];
        // A web page installed from the browser runs as the browser
        if !exec.contains("--app-id=") {
            keys.extend(id.rsplit('.').next().map(str::to_lowercase));
            keys.push(field("StartupWMClass").to_lowercase());
            if let Some(program) = part_of_the_shell(exec).or_else(|| program_of(exec)) {
                keys.extend(program.rsplit_once('.').map(|(stem, _)| stem.to_string()));
                keys.push(program);
            }
        }
        for key in keys {
            if key.len() >= 2 && !RUNNERS.contains(&key.as_str()) {
                self.by_key.entry(key).or_insert(entry);
            }
        }
    }

    fn find(&self, key: &str) -> Option<usize> {
        self.by_key.get(&key.to_lowercase()).copied()
    }

    /// Application a process belongs to by its own name or program.
    fn of_process(&self, p: &ProcessInfo) -> Option<usize> {
        self.find(&p.name).or_else(|| self.find(&program_of(&p.cmdline)?))
    }

    /// Applications and services, each with its processes.
    pub fn group(&self, processes: &[ProcessInfo], my_uid: u32) -> Vec<Group> {
        let position: HashMap<i32, usize> = processes.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
        let entry_of: Vec<Option<usize>> = processes.iter().map(|p| self.of_process(p)).collect();
        // What a unit is: the application systemd started, or its oldest process
        let mut units: HashMap<&str, usize> = HashMap::new();
        for (i, p) in processes.iter().enumerate() {
            let first = units.entry(&p.cgroup).or_insert(i);
            if p.start_time < processes[*first].start_time {
                *first = i;
            }
        }
        let unit_entry: HashMap<&str, Option<usize>> = units
            .iter()
            .map(|(cgroup, first)| (*cgroup, self.of_unit(cgroup).or(entry_of[*first])))
            .collect();

        // Where each process goes: with the nearest application among the ones that started it, or with
        // its unit
        let mut key_of: Vec<Option<Rc<str>>> = vec![None; processes.len()];
        for i in 0..processes.len() {
            let mut path = vec![i];
            let mut seen = HashSet::from([i]);
            let key = loop {
                let here = *path.last().unwrap_or(&i);
                if let Some(key) = &key_of[here] {
                    break key.clone();
                }
                let p = &processes[here];
                if p.is_kernel() {
                    break "kernel".into();
                }
                let parent = position.get(&p.ppid).copied().filter(|&j| processes[j].cgroup == p.cgroup);
                let unit = leaf(&p.cgroup);
                // Opened several times it is still one application
                let opened = (unit.starts_with("app-") && !unit.contains("@autostart")) || unit.starts_with("session-");
                let its_own = entry_of[here].filter(|&e| opened && self.entries[e].in_menu);
                if let Some(e) = its_own {
                    break format!("{APP}{}", self.entries[e].name).into();
                }
                match parent.filter(|&j| seen.insert(j)) {
                    Some(j) => path.push(j),
                    None => {
                        let whole = unit_entry.get(&*p.cgroup).copied().flatten();
                        break match whole.filter(|&e| opened && self.entries[e].in_menu) {
                            Some(e) => format!("{APP}{}", self.entries[e].name).into(),
                            None if shared_unit(unit) => format!("{}#{}", p.cgroup, p.name).into(),
                            None => (*p.cgroup).into(),
                        };
                    }
                }
            };
            for j in path {
                key_of[j] = Some(key.clone());
            }
        }

        let mut groups: HashMap<Rc<str>, Vec<usize>> = HashMap::new();
        for (i, key) in key_of.into_iter().enumerate() {
            groups.entry(key.unwrap_or_else(|| "".into())).or_default().push(i);
        }
        groups
            .into_iter()
            .map(|(key, mut members)| {
                members.sort_by_key(|&i| (processes[i].start_time, processes[i].pid));
                self.describe(&key, members, processes, &entry_of, my_uid)
            })
            .collect()
    }

    /// Application whose name is in the one of a systemd unit.
    fn of_unit(&self, cgroup: &str) -> Option<usize> {
        let id = app_id(leaf(cgroup))?;
        // miau-shell and others add a number at the end
        self.find(&id).or_else(|| self.find(id.rsplit_once('-')?.0))
    }

    fn describe(
        &self,
        key: &str,
        members: Vec<usize>,
        processes: &[ProcessInfo],
        entry_of: &[Option<usize>],
        my_uid: u32,
    ) -> Group {
        let main = &processes[members[0]];
        let app = key.strip_prefix(APP);
        let entry = match app {
            Some(name) => self.entries.iter().position(|e| e.in_menu && &*e.name == name),
            None if key.contains('#') => entry_of[members[0]],
            None => self.of_unit(&main.cgroup).or(entry_of[members[0]]),
        };
        let kind = if main.is_kernel() {
            Kind::Kernel
        } else if main.uid != my_uid || !main.cgroup.contains("/user@") && !main.cgroup.contains("/session-") {
            Kind::System
        } else if app.is_some() {
            Kind::App
        } else {
            Kind::Background
        };
        let (name, icon) = match entry {
            _ if kind == Kind::Kernel => ("Núcleo de Linux".into(), "".into()),
            Some(e) => {
                let entry = &self.entries[e];
                // The ones hidden from the menu have names such as "Portal"
                let known = friendly_name(&main.name).filter(|_| !entry.in_menu);
                (known.map_or_else(|| entry.name.clone(), Into::into), entry.icon.clone())
            }
            None => (friendly_name(&main.name).map_or_else(|| main.name.clone(), Into::into), "".into()),
        };
        let mut group = Group {
            key: key.into(),
            name,
            icon,
            kind,
            kinds: entry.map_or_else(|| "".into(), |e| self.entries[e].kinds.clone()),
            own_bytes: 0,
            load: Load::default(),
            members,
        };
        group.add_up(processes);
        group
    }
}

impl Group {
    /// Takes the numbers from its members again.
    pub fn add_up(&mut self, processes: &[ProcessInfo]) {
        self.own_bytes = 0;
        self.load = Load::default();
        for &i in &self.members {
            self.own_bytes += processes[i].own_bytes;
            self.load.add(&processes[i].load);
        }
    }
}

fn leaf(cgroup: &str) -> &str {
    cgroup.rsplit('/').next().unwrap_or("")
}

/// Units where unrelated processes live together: everything from the login, or started by D-Bus.
fn shared_unit(unit: &str) -> bool {
    unit.is_empty() || unit.starts_with("session-") || unit == "init.scope"
}

/// Name of the application in a unit such as `app-flatpak-com.spotify.Client-1234.scope` or
/// `app-org.kde.dolphin@0a1b.service`.
fn app_id(unit: &str) -> Option<String> {
    let id = unit.strip_prefix("app-")?;
    let id = id.strip_prefix("flatpak-").unwrap_or(id);
    let id = match id.strip_suffix(".scope") {
        Some(id) => id.rsplit_once('-').map_or(id, |(id, _)| id),
        None => id.strip_suffix(".service")?.split('@').next()?,
    };
    Some(id.replace("\\x2d", "-"))
}

/// The program that a command really runs, in lowercase and without its folder.
fn program_of(command: &str) -> Option<String> {
    let mut words = command.split_whitespace().map(|w| w.trim_matches(['"', '\'']));
    let program = words.find(|w| !w.contains('=') && *w != "env")?;
    let name = |w: &str| w.rsplit('/').next().unwrap_or(w).to_lowercase();
    let program = name(program);
    if !RUNNERS.contains(&program.as_str()) {
        return Some(program);
    }
    // The script, or what flatpak was asked for
    words.find_map(|w| match w.strip_prefix("--command=") {
        Some(inside) => Some(name(inside)),
        None => (!w.starts_with('-') && w != "run" && !w.contains(':')).then(|| name(w)),
    })
}

/// What a process of an application is for, when its command says so (browsers and the like).
pub fn role(cmdline: &str) -> Option<&'static str> {
    let has = |what: &str| cmdline.contains(what);
    if has("--type=renderer") {
        Some(if has("--extension-process") { "Extensión" } else { "Pestaña o ventana" })
    } else if has("--type=gpu-process") {
        Some("Gráficos")
    } else if has("NetworkService") {
        Some("Red")
    } else if has("AudioService") {
        Some("Sonido")
    } else if has("StorageService") {
        Some("Almacenamiento")
    } else if has("--type=zygote") || has("--type=utility") || has("crashpad") {
        Some("Auxiliar")
    } else if has("-contentproc") {
        Some(if cmdline.ends_with(" tab") { "Pestaña" } else { "Auxiliar" })
    } else {
        None
    }
}

/// Names and explanations of processes everybody has and few recognize.
const KNOWN: [(&str, &str, &str); 50] = [
    ("systemd", "systemd", "Arranca y vigila todo lo demás. No se debe cerrar."),
    ("kwin_wayland", "KWin (ventanas)", "Dibuja las ventanas y los efectos. Cerrarlo cierra la sesión."),
    ("kwin_wayland_wrapper", "KWin (ventanas)", "Dibuja las ventanas y los efectos, y vuelve a abrirse si falla. Cerrarlo cierra la sesión."),
    ("Xwayland", "Xwayland (apps X11)", "Permite usar programas hechos para X11."),
    ("miau-shell", "MiauShell", "La barra, el cajón de apps y los widgets del escritorio."),
    ("miaunitor", "Administrador de tareas", "Este mismo programa."),
    ("miau-fotos", "Fotos", "El visor de imágenes de miau-shell."),
    ("miau-tv", "Modo TV", "Los juegos en grande de miau-shell."),
    ("ksmserver", "Sesión de Plasma", "Abre y cierra la sesión de Plasma."),
    ("startplasma-wayland", "Inicio de Plasma", "Mantiene abierta la sesión de Plasma."),
    ("plasmashell", "Escritorio de Plasma", "Panel y escritorio de KDE."),
    ("kded6", "Servicios de KDE", "Pequeñas tareas de KDE: teclado, pantallas, avisos."),
    ("kactivitymanagerd", "Actividades de KDE", "Recuerda qué archivos y apps usas en cada actividad."),
    ("kglobalacceld", "Atajos de teclado", "Atiende los atajos globales."),
    ("org_kde_powerdevil", "Energía", "Brillo, suspensión y batería."),
    ("kscreen_backend_launcher", "Pantallas", "Configura los monitores."),
    ("polkit-kde-authentication-agent-1", "Pedir contraseña", "La ventana que pide tu contraseña de administrador."),
    ("baloo_file", "Buscador de archivos", "Hace la lista de tus archivos para encontrarlos al instante."),
    ("baloo_file_extractor", "Buscador de archivos", "Lee el contenido de los archivos para poder buscar en ellos."),
    ("kwalletd6", "Contraseñas", "Guarda las contraseñas de tus programas."),
    ("ksecretd", "Contraseñas", "Guarda las contraseñas de tus programas."),
    ("gnome-keyring-daemon", "Contraseñas", "Guarda las contraseñas de tus programas."),
    ("xdg-desktop-portal", "Permisos de apps", "Abre archivos y comparte pantalla para las apps."),
    ("xdg-desktop-portal-kde", "Permisos de apps (KDE)", "Las ventanas de KDE para elegir archivos o compartir pantalla."),
    ("xdg-desktop-portal-gtk", "Permisos de apps (GTK)", "Lo mismo, para programas de GNOME."),
    ("xdg-document-portal", "Archivos para Flatpak", "Presta archivos a las apps instaladas con Flatpak."),
    ("xdg-permission-store", "Permisos guardados", "Recuerda los permisos que diste a cada app."),
    ("pipewire", "Sonido y video", "Por aquí pasa todo el sonido del equipo."),
    ("pipewire-pulse", "Sonido (compatibilidad)", "Sonido para programas hechos para PulseAudio."),
    ("wireplumber", "Sonido (conexiones)", "Decide a qué altavoz o micrófono va cada app."),
    ("dbus-broker", "Mensajes entre apps", "Lleva los avisos de unos programas a otros."),
    ("dbus-broker-launch", "Mensajes entre apps", "Prepara los avisos entre programas."),
    ("dbus-daemon", "Mensajes entre apps", "Lleva los avisos de unos programas a otros."),
    ("at-spi2-registryd", "Accesibilidad", "Ayuda a los lectores de pantalla."),
    ("at-spi-bus-launcher", "Accesibilidad", "Ayuda a los lectores de pantalla."),
    ("NetworkManager", "Red", "Conecta el wifi y el cable."),
    ("wpa_supplicant", "Wifi", "Se identifica en las redes wifi."),
    ("bluetoothd", "Bluetooth", "Conecta los aparatos Bluetooth."),
    ("cupsd", "Impresoras", "Atiende la cola de impresión."),
    ("polkitd", "Permisos del sistema", "Decide quién puede hacer cambios de administrador."),
    ("rtkit-daemon", "Prioridad del sonido", "Evita que el sonido se corte."),
    ("udisksd", "Discos y memorias USB", "Monta las unidades que conectas."),
    ("upowerd", "Batería", "Informa del estado de la batería."),
    ("power-profiles-daemon", "Perfil de energía", "Cambia entre ahorro y rendimiento."),
    ("sddm", "Pantalla de inicio", "Donde escribes tu contraseña al encender."),
    ("systemd-journald", "Registro del sistema", "Guarda los mensajes de todos los programas."),
    ("systemd-udevd", "Dispositivos", "Reconoce lo que conectas al equipo."),
    ("systemd-logind", "Sesiones", "Sabe quién ha iniciado sesión."),
    ("systemd-resolved", "Direcciones de internet", "Traduce los nombres de las páginas."),
    ("systemd-timesyncd", "Hora", "Mantiene el reloj en hora."),
];

fn known(name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let name = name.trim_start_matches('(').trim_end_matches(')');
    KNOWN.iter().find(|(process, ..)| *process == name)
}

pub fn friendly_name(process: &str) -> Option<&'static str> {
    known(process).map(|(_, name, _)| *name)
}

pub fn explanation(process: &str) -> Option<&'static str> {
    known(process).map(|(.., what)| *what)
}

/// Ending any of these ends the session, or leaves it unusable.
pub fn holds_the_session(process: &str) -> bool {
    let vital = [
        "systemd", "kwin_wayland", "kwin_wayland_wrapper", "Xwayland", "startplasma-wayland", "ksmserver", "dbus-broker",
        "dbus-broker-launch", "dbus-daemon", "sddm", "sddm-helper", "miau-shell", "(sd-pam)",
    ];
    vital.contains(&process)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_of_the_shell_are_not_the_shell() {
        let of = |exec: &str| part_of_the_shell(exec).unwrap_or_default();
        assert_eq!(of("\"/a b/miau-shell\" tv"), "miau-tv");
        assert_eq!(of("\"/a/miau-shell\" fotos %F"), "miau-fotos");
        assert_eq!(of("/a/miau-shell tareas"), "miaunitor");
        assert_eq!((of("/a/miau-shell"), of("/usr/bin/otro tv"), of("dolphin %u")), Default::default());
    }

    const APPS: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/";

    fn index() -> AppIndex {
        let mut index = AppIndex { entries: Vec::new(), by_key: HashMap::new() };
        let mut add = |id: &str, name: &str, exec: &str, more: &str| {
            index.add(id, &format!("[Desktop Entry]\nName={name}\nExec={exec}\nIcon={name}\n{more}\n[Desktop Action x]\nName=No"));
        };
        add("brave-browser", "Brave", "brave %U", "");
        add("photopea", "Photopea", "brave --app-id=abc", "");
        add("org.kde.konsole", "Konsole", "konsole", "");
        add("vim", "Vim", "vim %F", "Terminal=true");
        add("com.spotify.Client", "Spotify", "/usr/bin/flatpak run --command=spotify com.spotify.Client", "");
        add("filmcraft", "FilmCraft", "env X=1 /home/miau/AppImages/filmcraft.appimage %F", "Name[es]=Editor");
        add("game", "Juego", "steam steam://rungameid/1", "");
        index
    }

    fn process(pid: i32, ppid: i32, name: &str, cmdline: &str, cgroup: &str, uid: u32) -> ProcessInfo {
        ProcessInfo {
            pid,
            start_time: pid as u64,
            ppid,
            name: name.into(),
            cmdline: cmdline.into(),
            cgroup: cgroup.into(),
            user: "x".into(),
            uid,
            state: 'S',
            threads: 1,
            nice: 0,
            own_bytes: 10,
            rss_bytes: 20,
            load: Load { cpu: 1.0, ..Load::default() },
        }
    }

    #[test]
    fn applications_are_recognized() {
        let konsole = format!("{APPS}app-org.kde.konsole-99.scope");
        let brave = format!("{APPS}app-brave\\x2dbrowser@0a1b.service");
        let shell = format!("{APPS}miau-shell.service");
        let list = [
            process(1, 0, "systemd", "/sbin/init", "/init.scope", 0),
            process(2, 0, "kthreadd", "", "/", 0),
            process(3, 2, "kworker/0:1", "", "/", 0),
            process(10, 1, "konsole", "/usr/bin/konsole", &konsole, 1000),
            process(11, 10, "fish", "/usr/bin/fish", &konsole, 1000),
            process(12, 11, "vim", "vim a", &konsole, 1000),
            // Opened from the terminal: an application of its own, with its children
            process(13, 11, "filmcraft", "/tmp/.mount_x/filmcraft", &konsole, 1000),
            process(14, 13, "python3", "python3 x.py", &konsole, 1000),
            process(20, 1, "brave", "/opt/brave/brave", &brave, 1000),
            process(21, 20, "brave", "/opt/brave/brave --type=renderer", &brave, 1000),
            process(30, 1, "miau-shell", "/x/miau-shell", &shell, 1000),
            process(40, 1, "NetworkManager", "/usr/bin/NetworkManager", "/system.slice/NetworkManager.service", 0),
        ];
        let groups = index().group(&list, 1000);
        let find = |name: &str| groups.iter().find(|g| &*g.name == name).unwrap_or_else(|| panic!("falta {name}"));
        let pids = |g: &Group| g.members.iter().map(|&i| list[i].pid).collect::<Vec<_>>();

        assert_eq!((find("Konsole").kind, pids(find("Konsole"))), (Kind::App, vec![10, 11, 12]));
        assert_eq!((find("Editor").kind, pids(find("Editor"))), (Kind::App, vec![13, 14]));
        assert_eq!((find("Brave").kind, pids(find("Brave"))), (Kind::App, vec![20, 21]));
        assert_eq!(find("Brave").load.cpu, 2.0);
        assert_eq!(find("MiauShell").kind, Kind::Background);
        assert_eq!(find("Red").kind, Kind::System);
        assert_eq!((find("Núcleo de Linux").kind, pids(find("Núcleo de Linux"))), (Kind::Kernel, vec![2, 3]));
        assert_eq!(groups.iter().map(|g| g.members.len()).sum::<usize>(), list.len());
    }

    #[test]
    fn names_inside_commands_and_units() {
        assert_eq!(program_of("env A=1 /x/Film.AppImage %F").as_deref(), Some("film.appimage"));
        assert_eq!(program_of("/usr/bin/flatpak run --branch=stable --command=spotify com.x").as_deref(), Some("spotify"));
        assert_eq!(program_of("python3 -u /x/tool.py").as_deref(), Some("tool.py"));
        assert_eq!(app_id("app-flatpak-com.spotify.Client-12.scope").as_deref(), Some("com.spotify.Client"));
        assert_eq!(app_id("app-org.kde.dolphin@0a.service").as_deref(), Some("org.kde.dolphin"));
        assert_eq!(app_id("app-brave\\x2dbrowser-3.scope").as_deref(), Some("brave-browser"));
        assert_eq!(app_id("pipewire.service"), None);
        assert_eq!(role("x --type=gpu-process"), Some("Gráficos"));
        assert_eq!(role("x --type"), None);
    }
}
