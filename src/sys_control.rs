use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

// ═══════════════════════════════════════════════════════════════════════════════
//  AUDIO (PipeWire / PulseAudio via `pactl -f json`)
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub struct AudioDevice {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub port_desc: Option<String>,
    pub volume_pct: u32,
    pub muted: bool,
    pub is_default: bool,
    pub icon_name: String,
}

#[derive(Clone, Debug)]
pub struct AppAudioStream {
    pub index: u32,
    pub app_name: String,
    pub media_name: String,
    pub icon_name: String,
    pub sink_index: u32,
    pub volume_pct: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AudioSnapshot {
    pub default_sink: String,
    pub default_source: String,
    pub sinks: Vec<AudioDevice>,
    pub sources: Vec<AudioDevice>,
    pub app_streams: Vec<AppAudioStream>,
}

fn run_cmd_stdout(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Splits one `nmcli -t` line into `n` fields, honoring its `\:` and `\\` escapes.
fn split_nmcli_terse(line: &str, n: usize) -> Option<Vec<String>> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        let last = fields.last_mut()?;
        match c {
            '\\' => last.extend(chars.next()),
            ':' => fields.push(String::new()),
            _ => last.push(c),
        }
    }
    (fields.len() == n).then_some(fields)
}

fn spawn_detached_cmd(prog: &str, args: &[String]) {
    let p = prog.to_string();
    let a = args.to_vec();
    std::thread::spawn(move || {
        let _ = Command::new(&p)
            .args(&a)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

fn parse_volume_pct(vol_obj: Option<&Value>) -> u32 {
    let Some(map) = vol_obj.and_then(|v| v.as_object()) else {
        return 100;
    };
    let mut sum = 0u32;
    let mut count = 0u32;
    for ch in map.values() {
        if let Some(pct_str) = ch.get("value_percent").and_then(|s| s.as_str()) {
            let digits = pct_str.trim().trim_end_matches('%');
            if let Ok(n) = digits.parse::<u32>() {
                sum = sum.saturating_add(n);
                count += 1;
            }
        }
    }
    if count > 0 {
        (sum / count).min(150)
    } else {
        100
    }
}

fn parse_active_port_desc(item: &Value) -> Option<String> {
    let active = item.get("active_port")?.as_str()?;
    let ports = item.get("ports")?.as_array()?;
    for p in ports {
        if p.get("name").and_then(|v| v.as_str()) == Some(active) {
            if let Some(desc) = p.get("description").and_then(|v| v.as_str()) {
                if !desc.trim().is_empty() {
                    return Some(desc.trim().to_string());
                }
            }
        }
    }
    None
}

fn guess_device_icon(desc: &str, port: Option<&str>, is_source: bool) -> String {
    let hay = format!(
        "{} {}",
        desc.to_lowercase(),
        port.unwrap_or("").to_lowercase()
    );
    if is_source {
        return "audio-input-microphone".into();
    }
    if hay.contains("headphone") || hay.contains("auricular") || hay.contains("headset") {
        "audio-headphones".into()
    } else if hay.contains("hdmi") || hay.contains("displayport") || hay.contains("tv") {
        "video-display".into()
    } else if hay.contains("bluetooth") || hay.contains("bluez") {
        "audio-headset".into()
    } else {
        "audio-speakers".into()
    }
}

pub fn fetch_audio_snapshot() -> AudioSnapshot {
    let default_sink = run_cmd_stdout("pactl", &["get-default-sink"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let default_source = run_cmd_stdout("pactl", &["get-default-source"])
        .unwrap_or_default()
        .trim()
        .to_string();

    let mut sinks = Vec::new();
    if let Some(raw) = run_cmd_stdout("pactl", &["-f", "json", "list", "sinks"]) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
            for item in arr {
                let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut description = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&name)
                    .trim()
                    .to_string();
                if description.is_empty() {
                    description = name.clone();
                }
                let port_desc = parse_active_port_desc(&item);
                let volume_pct = parse_volume_pct(item.get("volume"));
                let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
                let is_default = !default_sink.is_empty() && name == default_sink;
                let icon_name = guess_device_icon(&description, port_desc.as_deref(), false);
                sinks.push(AudioDevice {
                    index,
                    name,
                    description,
                    port_desc,
                    volume_pct,
                    muted,
                    is_default,
                    icon_name,
                });
            }
        }
    }

    let mut sources = Vec::new();
    if let Some(raw) = run_cmd_stdout("pactl", &["-f", "json", "list", "sources"]) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
            for item in arr {
                let name = item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                // Skip loopback monitor sources so only real microphones appear
                if name.ends_with(".monitor") {
                    continue;
                }
                let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let mut description = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&name)
                    .trim()
                    .to_string();
                if description.is_empty() {
                    description = name.clone();
                }
                let port_desc = parse_active_port_desc(&item);
                let volume_pct = parse_volume_pct(item.get("volume"));
                let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
                let is_default = !default_source.is_empty() && name == default_source;
                let icon_name = guess_device_icon(&description, port_desc.as_deref(), true);
                sources.push(AudioDevice {
                    index,
                    name,
                    description,
                    port_desc,
                    volume_pct,
                    muted,
                    is_default,
                    icon_name,
                });
            }
        }
    }

    let mut app_streams = Vec::new();
    if let Some(raw) = run_cmd_stdout("pactl", &["-f", "json", "list", "sink-inputs"]) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
            for item in arr {
                let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let sink_index = item.get("sink").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let volume_pct = parse_volume_pct(item.get("volume"));
                let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
                let props = item.get("properties").and_then(|v| v.as_object());
                let prop = |k: &str| -> String {
                    props
                        .and_then(|m| m.get(k))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string()
                };
                let mut app_name = prop("application.name");
                if app_name.is_empty() {
                    app_name = prop("node.name");
                }
                if app_name.is_empty() {
                    app_name = format!("App #{index}");
                }
                let media_name = prop("media.name");
                let mut icon_name = prop("application.icon_name");
                if icon_name.is_empty() {
                    let bin = prop("application.process.binary").to_lowercase();
                    if bin.contains("brave") {
                        icon_name = "brave-browser".into();
                    } else if bin.contains("discord") || app_name.to_lowercase().contains("discord")
                    {
                        icon_name = "discord".into();
                    } else if bin.contains("firefox") {
                        icon_name = "firefox".into();
                    } else if bin.contains("spotify") {
                        icon_name = "spotify".into();
                    } else if !bin.is_empty() {
                        icon_name = bin;
                    } else {
                        icon_name = "multimedia-volume-control".into();
                    }
                }
                app_streams.push(AppAudioStream {
                    index,
                    app_name,
                    media_name,
                    icon_name,
                    sink_index,
                    volume_pct,
                    muted,
                });
            }
        }
    }

    AudioSnapshot {
        default_sink,
        default_source,
        sinks,
        sources,
        app_streams,
    }
}

pub fn set_sink_volume(name: &str, pct: u32) {
    let p = pct.min(150);
    spawn_detached_cmd(
        "pactl",
        &[
            "set-sink-volume".into(),
            name.to_string(),
            format!("{p}%"),
        ],
    );
}

pub fn toggle_sink_mute(name: &str) {
    spawn_detached_cmd(
        "pactl",
        &["set-sink-mute".into(), name.to_string(), "toggle".into()],
    );
}

pub fn set_default_sink(name: &str) {
    spawn_detached_cmd("pactl", &["set-default-sink".into(), name.to_string()]);
}

pub fn bump_default_sink_volume(delta_pct: i32) {
    // Clamp upward adjustments at 150% so wheel scroll never blasts speakers
    // One read-modify-write at a time, or fast wheel events would overwrite each other
    static BUMP: std::sync::Mutex<()> = std::sync::Mutex::new(());
    std::thread::spawn(move || {
        let _guard = BUMP.lock().unwrap_or_else(|e| e.into_inner());
        let cur = fetch_default_volume_fast().0 as i32;
        let target = (cur + delta_pct).clamp(0, 150);
        let _ = Command::new("pactl")
            .args([
                "set-sink-volume",
                "@DEFAULT_SINK@",
                &format!("{target}%"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

pub fn toggle_default_sink_mute() {
    spawn_detached_cmd(
        "pactl",
        &[
            "set-sink-mute".into(),
            "@DEFAULT_SINK@".into(),
            "toggle".into(),
        ],
    );
}

pub fn set_source_volume(name: &str, pct: u32) {
    let p = pct.min(150);
    spawn_detached_cmd(
        "pactl",
        &[
            "set-source-volume".into(),
            name.to_string(),
            format!("{p}%"),
        ],
    );
}

pub fn toggle_source_mute(name: &str) {
    spawn_detached_cmd(
        "pactl",
        &["set-source-mute".into(), name.to_string(), "toggle".into()],
    );
}

pub fn set_default_source(name: &str) {
    spawn_detached_cmd("pactl", &["set-default-source".into(), name.to_string()]);
}

pub fn set_app_volume(input_index: u32, pct: u32) {
    let p = pct.min(150);
    spawn_detached_cmd(
        "pactl",
        &[
            "set-sink-input-volume".into(),
            input_index.to_string(),
            format!("{p}%"),
        ],
    );
}

pub fn toggle_app_mute(input_index: u32) {
    spawn_detached_cmd(
        "pactl",
        &[
            "set-sink-input-mute".into(),
            input_index.to_string(),
            "toggle".into(),
        ],
    );
}

/// Routes an individual application audio stream (e.g. Discord or Brave) to a specific output sink!
pub fn move_app_to_sink(input_index: u32, sink_name: &str) {
    spawn_detached_cmd(
        "pactl",
        &[
            "move-sink-input".into(),
            input_index.to_string(),
            sink_name.to_string(),
        ],
    );
}

pub fn fetch_default_volume_fast() -> (u32, bool) {
    let vol_out = run_cmd_stdout("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]).unwrap_or_default();
    let mute_out = run_cmd_stdout("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
    let muted = mute_out.to_lowercase().contains("yes") || mute_out.to_lowercase().contains("sí");
    let mut pct = 50u32;
    for tok in vol_out.split_whitespace() {
        if let Some(num) = tok.strip_suffix('%') {
            if let Ok(v) = num.parse::<u32>() {
                pct = v.min(150);
                break;
            }
        }
    }
    (pct, muted)
}

// ═══════════════════════════════════════════════════════════════════════════════
//  NETWORK (NetworkManager via `nmcli`)
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub struct NetDevice {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

#[derive(Clone, Debug)]
pub struct WifiNetwork {
    pub in_use: bool,
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkSnapshot {
    pub wifi_enabled: bool,
    pub devices: Vec<NetDevice>,
    pub wifi_networks: Vec<WifiNetwork>,
    pub active_summary: String,
    pub ip_address: String,
    pub vpns: Vec<Vpn>,
}

/// One entry per SSID: networks with several access points keep the strongest signal, and count as
/// in use if any of their access points is.
fn parse_wifi_list(out: &str) -> Vec<WifiNetwork> {
    let mut list: Vec<WifiNetwork> = Vec::new();
    for line in out.lines() {
        let Some(parts) = split_nmcli_terse(line, 4) else {
            continue;
        };
        let in_use = parts[0].trim() == "*";
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0);
        // Kept verbatim: spaces are part of an SSID and `nmcli dev wifi connect` needs them
        let ssid = parts[1].clone();
        if ssid.trim().is_empty() {
            continue;
        }
        if let Some(known) = list.iter_mut().find(|w| w.ssid == ssid) {
            known.in_use |= in_use;
            known.signal = known.signal.max(signal);
            continue;
        }
        list.push(WifiNetwork {
            in_use,
            ssid,
            signal,
            security: parts[3].trim().to_string(),
        });
    }
    list
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vpn {
    pub name: String,
    pub uuid: String,
    pub active: bool,
}

fn parse_vpns(out: &str) -> Vec<Vpn> {
    let mut list: Vec<Vpn> = out
        .lines()
        .filter_map(|l| split_nmcli_terse(l, 4))
        .filter(|p| p[2] == "vpn" || p[2] == "wireguard")
        .map(|p| Vpn { name: p[0].clone(), uuid: p[1].clone(), active: p[3] == "activated" })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

/// Connects or disconnects a VPN. If it needs a password, KDE asks for it.
pub fn set_vpn(uuid: &str, on: bool, on_done: impl FnOnce(Result<(), String>) + Send + 'static) {
    let uuid = uuid.to_string();
    std::thread::spawn(move || {
        let done = Command::new("nmcli")
            .args(["connection", if on { "up" } else { "down" }, "uuid", &uuid])
            .stdin(Stdio::null())
            .output();
        on_done(match done {
            Ok(o) if o.status.success() => Ok(()),
            _ => Err("No se pudo cambiar la VPN".into()),
        });
    });
}

pub fn fetch_network_snapshot(rescan: bool) -> NetworkSnapshot {
    let wifi_enabled = run_cmd_stdout("nmcli", &["radio", "wifi"])
        .map(|s| s.trim().eq_ignore_ascii_case("enabled"))
        .unwrap_or(false);

    let mut devices = Vec::new();
    let mut active_eth: Option<String> = None;
    let mut active_wifi: Option<String> = None;

    if let Some(out) = run_cmd_stdout("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "dev"])
    {
        for line in out.lines() {
            let Some(parts) = split_nmcli_terse(line, 4) else {
                continue;
            };
            let kind = parts[1].as_str();
            if kind != "wifi" && kind != "ethernet" {
                continue;
            }
            let state = parts[2].to_string();
            let conn = parts[3].to_string();
            if state == "connected" {
                if kind == "ethernet" {
                    active_eth = Some(conn.clone());
                } else if kind == "wifi" {
                    active_wifi = Some(conn.clone());
                }
            }
            devices.push(NetDevice {
                device: parts[0].to_string(),
                kind: kind.to_string(),
                state,
                connection: conn,
            });
        }
    }

    let mut wifi_networks = Vec::new();
    if wifi_enabled {
        let rescan_arg = if rescan { "yes" } else { "no" };
        if let Some(out) = run_cmd_stdout(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "dev",
                "wifi",
                "list",
                "--rescan",
                rescan_arg,
            ],
        ) {
            wifi_networks = parse_wifi_list(&out);
            wifi_networks.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)));
            wifi_networks.truncate(16);
        }
    }

    let ip_address = run_cmd_stdout("nmcli", &["-t", "-f", "IP4.ADDRESS", "dev", "show"])
        .and_then(|out| {
            out.lines()
                .filter_map(|l| l.strip_prefix("IP4.ADDRESS[1]:"))
                .find(|ip| !ip.starts_with("127."))
                .map(|ip| ip.split('/').next().unwrap_or(ip).to_string())
        })
        .unwrap_or_default();

    let active_summary = match (&active_eth, &active_wifi) {
        (Some(e), Some(w)) => format!("Cable ({e}) + Wi-Fi ({w})"),
        (Some(e), None) => format!("Ethernet · {e}"),
        (None, Some(w)) => format!("Wi-Fi · {w}"),
        (None, None) => "Sin conexión".into(),
    };

    NetworkSnapshot {
        wifi_enabled,
        devices,
        wifi_networks,
        active_summary,
        ip_address,
        vpns: run_cmd_stdout("nmcli", &["-t", "-f", "NAME,UUID,TYPE,STATE", "connection", "show"])
            .map(|out| parse_vpns(&out))
            .unwrap_or_default(),
    }
}

pub fn set_wifi_enabled(enabled: bool) {
    spawn_detached_cmd(
        "nmcli",
        &[
            "radio".into(),
            "wifi".into(),
            if enabled { "on" } else { "off" }.into(),
        ],
    );
}

pub fn connect_wifi_async(ssid: String, password: Option<String>, on_done: impl FnOnce(Result<(), String>) + Send + 'static) {
    std::thread::spawn(move || {
        // First try existing saved connection if no password was explicitly given
        if password.as_deref().unwrap_or("").is_empty() {
            let try_up = Command::new("nmcli")
                .args(["connection", "up", "id", &ssid])
                .stdin(Stdio::null())
                .output();
            if let Ok(o) = try_up {
                if o.status.success() {
                    on_done(Ok(()));
                    return;
                }
            }
        }
        let mut cmd = Command::new("nmcli");
        cmd.args(["dev", "wifi", "connect", &ssid]);
        if let Some(pw) = password {
            if !pw.is_empty() {
                cmd.args(["password", &pw]);
            }
        }
        match cmd.stdin(Stdio::null()).output() {
            Ok(o) if o.status.success() => on_done(Ok(())),
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                let msg = if err.is_empty() {
                    String::from_utf8_lossy(&o.stdout).trim().to_string()
                } else {
                    err
                };
                on_done(Err(if msg.is_empty() {
                    "No se pudo conectar (¿requiere contraseña?)".into()
                } else {
                    msg
                }));
            }
            Err(e) => on_done(Err(e.to_string())),
        }
    });
}

pub fn disconnect_device(dev: &str) {
    spawn_detached_cmd("nmcli", &["dev".into(), "disconnect".into(), dev.to_string()]);
}

// ═══════════════════════════════════════════════════════════════════════════════
//  BATTERY, PERFORMANCE PROFILES & BRIGHTNESS
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub struct BatteryInfo {
    pub present: bool,
    pub capacity: u32,
    pub status: String,
    pub ac_online: bool,
    pub power_watts: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct PowerSnapshot {
    pub battery: BatteryInfo,
    pub active_profile: String,
    pub profiles: Vec<String>,
    pub brightness_pct: Option<u32>,
    pub night: Option<NightLight>,
}

fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

pub fn read_battery_fast() -> BatteryInfo {
    let base = Path::new("/sys/class/power_supply");
    let mut ac_online = false;
    let mut bat_dir = None;

    if let Ok(rd) = fs::read_dir(base) {
        for entry in rd.flatten() {
            let p = entry.path();
            let kind = read_trim(&p.join("type")).unwrap_or_default();
            // scope=Device are mouse / headset / gamepad batteries, not the laptop's
            if read_trim(&p.join("scope")).as_deref() == Some("Device") {
                continue;
            }
            // USB-C chargers show up as "USB"
            if kind == "Mains" || kind == "USB" {
                if read_trim(&p.join("online")).as_deref() == Some("1") {
                    ac_online = true;
                }
            } else if kind == "Battery" && bat_dir.is_none() {
                bat_dir = Some(p);
            }
        }
    }

    let Some(bd) = bat_dir else {
        return BatteryInfo {
            present: false,
            capacity: 100,
            status: "AC".into(),
            ac_online: true,
            power_watts: None,
        };
    };

    let capacity = read_trim(&bd.join("capacity"))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(100)
        .min(100);
    let status = read_trim(&bd.join("status")).unwrap_or_else(|| "Unknown".into());

    let power_watts = read_trim(&bd.join("power_now"))
        .and_then(|s| s.parse::<f64>().ok())
        .map(|uw| (uw / 1_000_000.0) as f32)
        .or_else(|| {
            let cur = read_trim(&bd.join("current_now"))?.parse::<f64>().ok()?;
            let volt = read_trim(&bd.join("voltage_now"))?.parse::<f64>().ok()?;
            Some(((cur * volt) / 1_000_000_000_000.0) as f32)
        });

    BatteryInfo {
        present: true,
        capacity,
        status,
        ac_online,
        power_watts,
    }
}

pub fn read_brightness_pct() -> Option<u32> {
    let base = Path::new("/sys/class/backlight");
    let rd = fs::read_dir(base).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        let cur = read_trim(&p.join("brightness"))?.parse::<f64>().ok()?;
        let max = read_trim(&p.join("max_brightness"))?.parse::<f64>().ok()?;
        if max > 0.0 {
            return Some(((cur / max) * 100.0).round().clamp(1.0, 100.0) as u32);
        }
    }
    None
}

pub fn fetch_power_snapshot() -> PowerSnapshot {
    let battery = read_battery_fast();
    let (active_profile, profiles) = power_profiles().unwrap_or_default();
    let brightness_pct = read_brightness_pct();
    PowerSnapshot {
        battery,
        active_profile,
        profiles,
        brightness_pct,
        night: night_light(),
    }
}

const PROFILES: (&str, &str) = ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles");

fn property(bus: gio::BusType, service: &str, path: &str, interface: &str, name: &str) -> Option<glib::Variant> {
    let conn = gio::bus_get_sync(bus, gio::Cancellable::NONE).ok()?;
    let args = (interface, name).to_variant();
    let reply = conn
        .call_sync(
            Some(service),
            path,
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )
        .ok()?;
    reply.child_value(0).as_variant()
}

/// The active one and the ones there are. `powerprofilesctl` says the same, but starting it takes a
/// tenth of a second of processor.
fn power_profiles() -> Option<(String, Vec<String>)> {
    let get = |name: &str| property(gio::BusType::System, PROFILES.0, PROFILES.1, PROFILES.0, name);
    let active = get("ActiveProfile")?.get::<String>()?;
    let list = get("Profiles")?.get::<Vec<std::collections::HashMap<String, glib::Variant>>>()?;
    let names = list.iter().filter_map(|p| p.get("Profile")?.get::<String>());
    Some((active, names.collect()))
}

pub fn set_power_profile(profile: &str) {
    let args = (PROFILES.0, "ActiveProfile", profile.to_variant()).to_variant();
    std::thread::spawn(move || {
        let Ok(bus) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE) else {
            return;
        };
        let _ = bus.call_sync(
            Some(PROFILES.0),
            PROFILES.1,
            "org.freedesktop.DBus.Properties",
            "Set",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            3000,
            gio::Cancellable::NONE,
        );
    });
}

/// When KWin takes the blue out of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NightMode {
    Off,
    /// From sunset to sunrise.
    AtNight,
    Always,
}

#[derive(Clone, Copy, Debug)]
pub struct NightLight {
    pub mode: NightMode,
    /// In kelvin: the lower, the warmer.
    pub temperature: u32,
}

const NIGHT: (&str, &str, &str) = ("org.kde.KWin", "/org/kde/KWin/NightLight", "org.kde.KWin.NightLight");
/// Warmest and coldest the user can choose.
pub const WARMTH: (u32, u32) = (2000, 6000);

/// `None` if this screen cannot do it.
fn night_light() -> Option<NightLight> {
    let get = |name: &str| property(gio::BusType::Session, NIGHT.0, NIGHT.1, NIGHT.2, name);
    if !get("available")?.get::<bool>()? {
        return None;
    }
    let mode = match (get("enabled")?.get::<bool>()?, get("mode").and_then(|v| v.get::<u32>())) {
        (false, _) => NightMode::Off,
        (true, Some(1)) => NightMode::Always,
        (true, _) => NightMode::AtNight,
    };
    let saved = fs::read_to_string(dirs::config_dir()?.join("kwinrc")).unwrap_or_default();
    let temperature = ini_value(&saved, "NightColor", "NightTemperature").and_then(|t| t.parse().ok()).unwrap_or(4500);
    Some(NightLight { mode, temperature })
}

fn ini_value<'a>(text: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let header = format!("[{group}]");
    text.lines()
        .map(str::trim)
        .skip_while(|l| *l != header)
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim()))
}

pub fn set_night_mode(mode: NightMode) {
    let on = if mode == NightMode::Off { "false" } else { "true" };
    let mut keys = vec![("Active", on.to_string())];
    match mode {
        NightMode::Off => {}
        NightMode::AtNight => keys.push(("Mode", "DarkLight".into())),
        NightMode::Always => keys.push(("Mode", "Constant".into())),
    }
    write_kwin("NightColor", keys);
}

pub fn set_night_temperature(kelvin: u32) {
    write_kwin("NightColor", vec![("NightTemperature", kelvin.clamp(WARMTH.0, WARMTH.1).to_string())]);
}

/// Changes settings of KWin, which notices by itself.
fn write_kwin(group: &'static str, keys: Vec<(&'static str, String)>) {
    std::thread::spawn(move || {
        for (key, value) in keys {
            let _ = Command::new("kwriteconfig6")
                .args(["--notify", "--file", "kwinrc", "--group", group, "--key", key, &value])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

// ═══════════════════════════════════════════════════════════════════════════════
//  WHO IS LISTENING OR WATCHING
// ═══════════════════════════════════════════════════════════════════════════════

/// Programs using the microphone right now. It only starts another program if someone is.
fn microphone_users() -> Vec<String> {
    let recording = fs::read_dir("/proc/asound").into_iter().flatten().flatten().any(|card| {
        let name = card.file_name();
        name.to_string_lossy().starts_with("card")
            && fs::read_dir(card.path()).into_iter().flatten().flatten().any(|pcm| {
                // pcm0c is a capture device, pcm0p a playback one
                pcm.file_name().to_string_lossy().ends_with('c')
                    && fs::read_dir(pcm.path()).into_iter().flatten().flatten().any(|sub| {
                        fs::read_to_string(sub.path().join("status")).is_ok_and(|s| s.starts_with("state: RUNNING"))
                    })
            })
    });
    if !recording {
        return Vec::new();
    }
    let list = run_cmd_stdout("pactl", &["-f", "json", "list", "source-outputs"]).unwrap_or_default();
    listeners(&serde_json::from_str(&list).unwrap_or_default())
}

fn listeners(list: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for stream in list.as_array().into_iter().flatten() {
        let p = &stream["properties"];
        let text = |key: &str| p[key].as_str().unwrap_or_default();
        // The ones that only move the needle of a volume meter
        if text("media.name").contains("Peak detect") || text("node.name") == "miau-shell" {
            continue;
        }
        let name = [text("application.name"), text("application.process.binary"), text("node.name")]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or("Un programa")
            .to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Whether the light of the webcam is on: the driver puts it to sleep when nobody looks through it.
fn camera_in_use() -> bool {
    fs::read_dir("/sys/class/video4linux").into_iter().flatten().flatten().any(|cam| {
        // The power of the USB device, not of the channel
        let usb = cam.path().join("device/../power");
        read_trim(&usb.join("control")).as_deref() == Some("auto")
            && read_trim(&usb.join("runtime_status")).as_deref() == Some("active")
    })
}

pub fn set_brightness_pct(pct: u32) {
    let p = pct.clamp(2, 100);
    spawn_detached_cmd("brightnessctl", &["set".into(), format!("{p}%")]);
}

pub fn run_session_action(action: &str) {
    match action {
        "lock" => spawn_detached_cmd("loginctl", &["lock-session".into()]),
        "suspend" => spawn_detached_cmd("systemctl", &["suspend".into()]),
        "logout" => log_out(),
        // logind stops everything, with a time limit for each program
        "reboot" | "poweroff" => spawn_detached_cmd("systemctl", &[action.to_string()]),
        _ => {}
    }
}

fn is_desktop(name: &str) -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case(name)))
}

/// Does at once what Plasma does as its last step. Its own way (`org.kde.Shutdown`) first waits, with no
/// time limit, until every window has closed: a single one that stays open blocks it for good.
fn log_out() {
    if is_desktop("Hyprland") {
        spawn_detached_cmd("hyprctl", &["dispatch".into(), "exit".into()]);
        return;
    }
    // "auto" is the graphical session of this user when we run as a systemd service
    let session = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".into());
    if !is_desktop("KDE") {
        spawn_detached_cmd("loginctl", &["terminate-session".into(), session]);
        return;
    }
    // In a unit of its own, because the shell is part of what is being stopped. If the session is
    // still there after that, it is ended from outside.
    let script = "timeout 8 systemctl --user stop graphical-session.target; sleep 2; \
                  exec loginctl terminate-session \"$1\"";
    let args = ["--user", "--collect", "--quiet", "--expand-environment=no", "--", "sh", "-c", script, "sh", &session];
    spawn_detached_cmd("systemd-run", &args.map(String::from));
}

// ═══════════════════════════════════════════════════════════════════════════════
//  BLUETOOTH (`bluetoothctl`)
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub struct BtDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BluetoothSnapshot {
    pub available: bool,
    pub powered: bool,
    pub devices: Vec<BtDevice>,
}

pub fn fetch_bluetooth_snapshot() -> BluetoothSnapshot {
    let Some(show) = run_cmd_stdout("bluetoothctl", &["show"]) else {
        return BluetoothSnapshot::default();
    };
    let powered = show
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("Powered: yes"));

    if !powered {
        return BluetoothSnapshot {
            available: true,
            powered: false,
            devices: Vec::new(),
        };
    }

    let mut connected_macs = std::collections::HashSet::new();
    if let Some(conn) = run_cmd_stdout("bluetoothctl", &["devices", "Connected"]) {
        for line in conn.lines() {
            let parts: Vec<&str> = line.splitn(3, ' ').collect();
            if parts.len() >= 2 && parts[0] == "Device" {
                connected_macs.insert(parts[1].to_string());
            }
        }
    }

    let mut devices = Vec::new();
    if let Some(paired) = run_cmd_stdout("bluetoothctl", &["devices", "Paired"]) {
        for line in paired.lines() {
            let parts: Vec<&str> = line.splitn(3, ' ').collect();
            if parts.len() >= 3 && parts[0] == "Device" {
                let mac = parts[1].to_string();
                let name = parts[2].trim().to_string();
                let connected = connected_macs.contains(&mac);
                devices.push(BtDevice {
                    mac,
                    name,
                    connected,
                });
            }
        }
    }
    devices.sort_by(|a, b| b.connected.cmp(&a.connected).then(a.name.cmp(&b.name)));

    BluetoothSnapshot {
        available: true,
        powered,
        devices,
    }
}

fn fetch_bt_summary_fast() -> (bool, bool, usize) {
    let Some(show) = run_cmd_stdout("bluetoothctl", &["show"]) else {
        return (false, false, 0);
    };
    let powered = show
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("Powered: yes"));
    if !powered {
        return (true, false, 0);
    }
    let connected = run_cmd_stdout("bluetoothctl", &["devices", "Connected"])
        .map(|s| s.lines().filter(|l| l.starts_with("Device ")).count())
        .unwrap_or(0);
    (true, true, connected)
}

pub fn set_bt_power(on: bool) {
    spawn_detached_cmd(
        "bluetoothctl",
        &["power".into(), if on { "on" } else { "off" }.into()],
    );
}

pub fn bt_toggle_connect(mac: &str, connect: bool) {
    spawn_detached_cmd(
        "bluetoothctl",
        &[
            if connect { "connect" } else { "disconnect" }.into(),
            mac.to_string(),
        ],
    );
}

// ═══════════════════════════════════════════════════════════════════════════════
//  MPRIS MEDIA CONTROLS (D-Bus native — 0 child processes!)
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub bus_name: String,
    pub player_name: String,
    pub status: String,
    pub title: String,
    pub artist: String,
}

pub fn fetch_mpris_info() -> Option<MediaInfo> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = conn
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ListNames",
            None,
            None,
            gio::DBusCallFlags::NONE,
            300,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let names_var = reply.child_value(0);
    let mut players: Vec<String> = Vec::new();
    for i in 0..names_var.n_children() {
        if let Some(n) = names_var.child_value(i).str() {
            if n.starts_with("org.mpris.MediaPlayer2.") && !n.contains("playerctld") {
                players.push(n.to_string());
            }
        }
    }
    if players.is_empty() {
        return None;
    }

    let mut fallback: Option<MediaInfo> = None;
    for bus in players {
        let status = get_dbus_prop(&conn, &bus, "org.mpris.MediaPlayer2.Player", "PlaybackStatus")
            .and_then(|v| v.str().map(|s| s.to_string()))
            .unwrap_or_else(|| "Stopped".into());
        let meta = get_dbus_prop(&conn, &bus, "org.mpris.MediaPlayer2.Player", "Metadata");
        let (title, artist) = parse_mpris_meta(meta.as_ref());
        if title.is_empty() && status == "Stopped" {
            continue;
        }
        let player_name = bus
            .strip_prefix("org.mpris.MediaPlayer2.")
            .unwrap_or(&bus)
            .split('.')
            .next()
            .unwrap_or("Media")
            .to_string();
        let info = MediaInfo {
            bus_name: bus,
            player_name,
            status: status.clone(),
            title,
            artist,
        };
        if status == "Playing" {
            return Some(info);
        }
        if fallback.is_none() {
            fallback = Some(info);
        }
    }
    fallback
}

fn get_dbus_prop(
    conn: &gio::DBusConnection,
    bus: &str,
    iface: &str,
    prop: &str,
) -> Option<glib::Variant> {
    let params = (iface, prop).to_variant();
    let res = conn
        .call_sync(
            Some(bus),
            "/org/mpris/MediaPlayer2",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some(&params),
            None,
            gio::DBusCallFlags::NONE,
            250,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let inner = res.child_value(0);
    Some(inner.as_variant().unwrap_or(inner))
}

fn parse_mpris_meta(v: Option<&glib::Variant>) -> (String, String) {
    let Some(meta) = v else {
        return (String::new(), String::new());
    };
    let dict = glib::VariantDict::new(Some(meta));
    let title = dict
        .lookup::<String>("xesam:title")
        .ok()
        .flatten()
        .unwrap_or_default();
    let artist = dict
        .lookup::<Vec<String>>("xesam:artist")
        .ok()
        .flatten()
        .map(|a| a.join(", "))
        .unwrap_or_default();
    (title, artist)
}

pub fn mpris_action(bus_name: &str, method: &str) {
    let b = bus_name.to_string();
    let m = method.to_string();
    std::thread::spawn(move || {
        if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
            let _ = conn.call_sync(
                Some(&b),
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
                &m,
                None,
                None,
                gio::DBusCallFlags::NONE,
                300,
                gio::Cancellable::NONE,
            );
        }
    });
}

// ═══════════════════════════════════════════════════════════════════════════════
//  LIGHTWEIGHT TASKBAR STATUS SUMMARY (polled gently in background thread)
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayStatusSummary {
    pub vol_pct: u32,
    pub vol_muted: bool,
    pub net_icon: String,
    pub net_tooltip: String,
    pub bat_present: bool,
    pub bat_pct: u32,
    pub bat_charging: bool,
    pub bat_tooltip: String,
    pub power_profile: String,
    pub bt_available: bool,
    pub bt_powered: bool,
    pub bt_connected_count: usize,
    pub microphone_users: Vec<String>,
    pub camera_in_use: bool,
}

impl Default for TrayStatusSummary {
    fn default() -> Self {
        Self {
            vol_pct: 50,
            vol_muted: false,
            net_icon: "network-wireless-signal-good-symbolic".into(),
            net_tooltip: "Red".into(),
            bat_present: false,
            bat_pct: 100,
            bat_charging: false,
            bat_tooltip: "Energía".into(),
            power_profile: "balanced".into(),
            bt_available: false,
            bt_powered: false,
            bt_connected_count: 0,
            microphone_users: Vec::new(),
            camera_in_use: false,
        }
    }
}

pub fn fetch_tray_status_summary() -> TrayStatusSummary {
    let (vol_pct, vol_muted) = fetch_default_volume_fast();
    let bat = read_battery_fast();
    let bat_charging = bat.status.eq_ignore_ascii_case("charging")
        || bat.status.eq_ignore_ascii_case("full")
        || bat.ac_online;
    let power_profile = property(gio::BusType::System, PROFILES.0, PROFILES.1, PROFILES.0, "ActiveProfile")
        .and_then(|v| v.get::<String>())
        .unwrap_or_else(|| "balanced".into());

    let prof_es = match power_profile.as_str() {
        "performance" => "Rendimiento",
        "power-saver" => "Ahorro de energía",
        _ => "Equilibrado",
    };
    let bat_tooltip = if bat.present {
        let st_es = match bat.status.as_str() {
            "Charging" => "Cargando",
            "Discharging" => "Descargando",
            "Full" => "Completa",
            other => other,
        };
        format!("Batería: {}% ({st_es}) · Modo: {prof_es}", bat.capacity)
    } else {
        format!("Alimentación AC · Modo: {prof_es}")
    };

    // Network quick status
    let mut eth_conn = None;
    let mut wifi_conn = None;
    if let Some(out) = run_cmd_stdout("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "dev"]) {
        for line in out.lines() {
            let Some(p) = split_nmcli_terse(line, 3) else {
                continue;
            };
            if p[1] == "connected" {
                if p[0] == "ethernet" {
                    eth_conn = Some(p[2].clone());
                } else if p[0] == "wifi" {
                    wifi_conn = Some(p[2].clone());
                }
            }
        }
    }
    let (net_icon, net_tooltip) = match (eth_conn, wifi_conn) {
        (Some(e), Some(w)) => (
            "network-wired-activated-symbolic".into(),
            format!("Internet: Ethernet ({e}) + Wi-Fi ({w})"),
        ),
        (Some(e), None) => (
            "network-wired-activated-symbolic".into(),
            format!("Ethernet: {e}"),
        ),
        (None, Some(w)) => (
            "network-wireless-signal-excellent-symbolic".into(),
            format!("Wi-Fi: {w}"),
        ),
        (None, None) => (
            "network-offline-symbolic".into(),
            "Sin conexión a Internet".into(),
        ),
    };

    let (bt_available, bt_powered, bt_connected_count) = fetch_bt_summary_fast();

    TrayStatusSummary {
        vol_pct,
        vol_muted,
        net_icon,
        net_tooltip,
        bat_present: bat.present,
        bat_pct: bat.capacity,
        bat_charging,
        bat_tooltip,
        power_profile,
        bt_available,
        bt_powered,
        bt_connected_count,
        microphone_users: microphone_users(),
        camera_in_use: camera_in_use(),
    }
}

pub fn volume_icon_name(pct: u32, muted: bool) -> &'static str {
    if muted || pct == 0 {
        "audio-volume-muted-symbolic"
    } else if pct < 35 {
        "audio-volume-low-symbolic"
    } else if pct < 75 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

pub fn battery_icon_name(pct: u32, charging: bool) -> &'static str {
    if charging {
        if pct >= 95 {
            "battery-full-charged-symbolic"
        } else if pct >= 70 {
            "battery-good-charging-symbolic"
        } else if pct >= 35 {
            "battery-low-charging-symbolic"
        } else {
            "battery-caution-charging-symbolic"
        }
    } else if pct >= 90 {
        "battery-full-symbolic"
    } else if pct >= 60 {
        "battery-good-symbolic"
    } else if pct >= 25 {
        "battery-low-symbolic"
    } else {
        "battery-caution-symbolic"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nmcli_escapes() {
        assert_eq!(
            split_nmcli_terse(r"wlan0:wifi:connected:Casa\: 5G \\ x", 4).unwrap(),
            ["wlan0", "wifi", "connected", r"Casa: 5G \ x"]
        );
        assert!(split_nmcli_terse("a:b", 4).is_none());
    }

    #[test]
    fn only_vpns() {
        let l = parse_vpns("Casa:u1:802-11-wireless:activated\nTrabajo\\: A:u2:vpn:\nwg0:u3:wireguard:activated\n");
        assert_eq!(l.iter().map(|v| (v.name.as_str(), v.active)).collect::<Vec<_>>(), [("Trabajo: A", false), ("wg0", true)]);
    }

    #[test]
    fn who_listens() {
        let list = serde_json::json!([
            {"properties": {"application.name": "Discord", "media.name": "rec"}},
            {"properties": {"application.name": "Discord"}},
            {"properties": {"application.name": "pavucontrol", "media.name": "Peak detect"}},
            {"properties": {"node.name": "obs"}}
        ]);
        assert_eq!(listeners(&list), ["Discord", "obs"]);
    }

    #[test]
    fn values_of_a_settings_file() {
        let text = "[A]\nk=1\n\n[NightColor]\nActive=true\nNightTemperature=3900\n[B]\nMode=x\n";
        assert_eq!(ini_value(text, "NightColor", "NightTemperature"), Some("3900"));
        assert_eq!(ini_value(text, "NightColor", "Mode"), None);
    }

    #[test]
    fn wifi_access_points_are_merged() {
        let l = parse_wifi_list(" :Casa:80:WPA2\n*:Casa:60:WPA2\n ::50:WPA2\n :Bar\\:1:90:\n");
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].ssid.as_str(), l[0].in_use, l[0].signal), ("Casa", true, 80));
        assert_eq!((l[1].ssid.as_str(), l[1].in_use), ("Bar:1", false));
    }
}
