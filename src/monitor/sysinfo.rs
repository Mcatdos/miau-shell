use crate::monitor::apps::{AppIndex, Group};
use crate::monitor::net_diag::tcp_traffic;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct CpuCoreInfo {
    pub usage_pct: f64,
    pub freq_mhz: f64,
}

#[derive(Clone, Debug, Default)]
pub struct CpuSnapshot {
    pub model: String,
    pub total_pct: f64,
    pub user_pct: f64,
    pub sys_pct: f64,
    pub iowait_pct: f64,
    pub avg_freq_mhz: f64,
    pub cores: Vec<CpuCoreInfo>,
    pub load_avg: (f64, f64, f64),
    pub uptime_secs: u64,
    pub total_tasks: usize,
}

#[derive(Clone, Debug, Default)]
pub struct ZramInfo {
    pub present: bool,
    pub algorithm: String,
    pub orig_bytes: u64,
    pub mem_used_bytes: u64,
    pub ratio: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ZswapInfo {
    pub enabled: bool,
    pub compressor: String,
    pub max_pool_pct: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SwapDeviceInfo {
    pub name: String,
    pub size_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MemSnapshot {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub cached_bytes: u64,
    pub buffers_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_avail_bytes: u64,
    pub used_pct: f64,
    pub swap_pct: f64,
    pub zram: ZramInfo,
    pub zswap: ZswapInfo,
    pub swap_devices: Vec<SwapDeviceInfo>,
    /// Memory of the programs that is in use right now, without what was compressed or sent to the disk.
    pub programs_bytes: u64,
    /// Files in `/tmp` and the like, and memory several programs share.
    pub shared_bytes: u64,
    /// What zswap takes. What zram takes is in `zram`.
    pub zswap_bytes: u64,
}

impl MemSnapshot {
    /// Memory taken by what was compressed to make room. It belongs to no process.
    pub fn compressed_bytes(&self) -> u64 {
        self.zram.mem_used_bytes + self.zswap_bytes
    }

    /// What is in use and is nothing of the above: Linux itself and its drivers.
    pub fn system_bytes(&self) -> u64 {
        self.used_bytes.saturating_sub(self.programs_bytes + self.shared_bytes + self.compressed_bytes())
    }
}

#[derive(Clone, Debug, Default)]
pub struct GpuSnapshot {
    pub name: String,
    pub cur_freq_mhz: u32,
    pub min_freq_mhz: u32,
    pub max_freq_mhz: u32,
    pub busy_pct: f64,
    pub available: bool,
}

#[derive(Clone, Debug, Default)]
pub struct NetIfaceSnapshot {
    pub name: String,
    pub state: String,
    pub ipv4: String,
    pub rx_bytes_sec: f64,
    pub tx_bytes_sec: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Clone, Debug, Default)]
pub struct DiskIoSnapshot {
    pub name: String,
    /// Share of the time with something to do, like the "active time" of Windows.
    pub active_pct: f64,
    pub read_bytes_sec: f64,
    pub write_bytes_sec: f64,
    pub iops: f64,
    pub read_total: u64,
    pub write_total: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MountSnapshot {
    pub device: String,
    pub mount_point: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub avail_bytes: u64,
    pub used_pct: f64,
}

#[derive(Clone, Debug)]
pub enum SensorKind {
    Temp { celsius: f64, crit: Option<f64> },
    Fan { rpm: u32, max_rpm: Option<u32> },
    Power { watts: f64 },
}

#[derive(Clone, Debug)]
pub struct SensorReading {
    pub chip: String,
    pub label: String,
    pub kind: SensorKind,
}

#[derive(Clone, Debug, Default)]
pub struct BatterySnapshot {
    pub present: bool,
    pub status: String,
    pub capacity_pct: u32,
    pub power_watts: f64,
    pub voltage_v: f64,
    pub current_a: f64,
    pub health_pct: f64,
    pub cycles: u32,
    pub model: String,
}

#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: i32,
    /// Kernel start time (clock ticks since boot). `(pid, start_time)` is unique, `pid` alone is not.
    pub start_time: u64,
    pub ppid: i32,
    pub name: Arc<str>,
    pub cmdline: Arc<str>,
    pub cgroup: Arc<str>,
    pub user: Arc<str>,
    pub uid: u32,
    pub state: char,
    pub threads: u32,
    pub nice: i32,
    /// Memory only this process uses. What it shares with others is in `rss_bytes` too.
    pub own_bytes: u64,
    pub rss_bytes: u64,
    /// Averaged over the last seconds: the rows would jump all the time otherwise.
    pub load: Load,
}

impl ProcessInfo {
    pub fn id(&self) -> (i32, u64) {
        (self.pid, self.start_time)
    }

    pub fn is_kernel(&self) -> bool {
        self.pid == 2 || self.ppid == 2
    }
}

/// What a process, or several together, take from the computer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// Percentage of the whole processor.
    pub cpu: f64,
    pub gpu: f64,
    /// Bytes per second.
    pub disk: f64,
    pub net: f64,
}

impl Load {
    pub fn add(&mut self, other: &Load) {
        self.cpu += other.cpu;
        self.gpu = (self.gpu + other.gpu).min(100.0);
        self.disk += other.disk;
        self.net += other.net;
    }

    fn towards(&self, new: &Load) -> Load {
        let mix = |old: f64, new: f64| if new < 0.05 && old < 0.05 { 0.0 } else { old * 0.5 + new * 0.5 };
        Load {
            cpu: mix(self.cpu, new.cpu),
            gpu: mix(self.gpu, new.gpu),
            disk: mix(self.disk, new.disk),
            net: mix(self.net, new.net),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProcessDetail {
    pub exe_path: String,
    pub open_fds: usize,
    pub pss_kb: u64,
    pub swap_kb: u64,
    pub io_read_total: u64,
    pub io_write_total: u64,
}

#[derive(Clone, Debug)]
pub struct ServiceInfo {
    pub unit: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    pub cpu: CpuSnapshot,
    pub mem: MemSnapshot,
    pub gpu: GpuSnapshot,
    pub net_ifaces: Vec<NetIfaceSnapshot>,
    pub total_rx_sec: f64,
    pub total_tx_sec: f64,
    pub disks: Vec<DiskIoSnapshot>,
    pub mounts: Vec<MountSnapshot>,
    pub sensors: Vec<SensorReading>,
    pub primary_temp_c: Option<f64>,
    pub primary_fan_rpm: Option<u32>,
    pub battery: BatterySnapshot,
    /// Empty while nobody is looking at the processes: reading them is most of the work.
    pub processes: Vec<ProcessInfo>,
    pub groups: Vec<Group>,
    pub hostname: String,
    pub kernel: String,
    pub my_uid: u32,
}

#[derive(Clone, Copy, Default)]
struct RawCpuTicks {
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl RawCpuTicks {
    fn total(&self) -> u64 {
        self.user + self.nice + self.system + self.idle + self.iowait + self.irq + self.softirq + self.steal
    }
    fn idle_all(&self) -> u64 {
        self.idle + self.iowait
    }
}

/// What is remembered of each process between two readings.
struct Known {
    start_time: u64,
    comm: String,
    name: Arc<str>,
    cmdline: Arc<str>,
    cgroup: Arc<str>,
    user: Arc<str>,
    uid: u32,
    ticks: u64,
    io_bytes: u64,
    gpu_ns: u64,
    load: Load,
    /// Open files of the graphics card, one per client, and sockets.
    gpu_fds: Vec<u32>,
    sockets: Vec<u64>,
    files: u32,
    readings: u32,
}

pub struct SystemCollector {
    prev_total_cpu: RawCpuTicks,
    prev_core_cpu: Vec<RawCpuTicks>,
    known: HashMap<i32, Known>,
    /// Processor time and moment of the last reading of the processes: not every sample has one.
    prev_proc_cpu: u64,
    prev_proc_time: Instant,
    prev_tcp: HashMap<u64, u64>,
    prev_net: HashMap<String, (u64, u64)>,
    prev_disk: HashMap<String, RawDisk>,
    cached_mounts: Vec<MountSnapshot>,
    mounts_tick: u32,
    prev_rc6_ms: Option<u64>,
    prev_time: Instant,
    users: HashMap<u32, Arc<str>>,
    cpu_model: String,
    hostname: String,
    kernel: String,
    my_uid: u32,
    index: AppIndex,
}

#[derive(Clone, Copy, Default)]
struct RawDisk {
    read_sectors: u64,
    write_sectors: u64,
    ios: u64,
    busy_ms: u64,
}

impl SystemCollector {
    pub fn new() -> Self {
        let cpu_model = read_cpu_model();
        let hostname = fs::read_to_string("/proc/sys/kernel/hostname")
            .unwrap_or_else(|_| "linux".into())
            .trim()
            .to_string();
        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .unwrap_or_else(|_| "Linux".into())
            .trim()
            .to_string();
        let my_uid = unsafe { libc::geteuid() };

        let (prev_total_cpu, prev_core_cpu) = read_raw_cpu_ticks();
        Self {
            prev_total_cpu,
            prev_core_cpu,
            known: HashMap::new(),
            prev_proc_cpu: prev_total_cpu.total(),
            prev_proc_time: Instant::now(),
            prev_tcp: HashMap::new(),
            prev_net: read_raw_net_dev(),
            prev_disk: read_raw_diskstats(),
            cached_mounts: Vec::new(),
            mounts_tick: 0,
            prev_rc6_ms: read_intel_rc6_ms(),
            prev_time: Instant::now(),
            users: load_users(),
            cpu_model,
            hostname,
            kernel,
            my_uid,
            index: AppIndex::new(),
        }
    }

    /// Reads the state of the computer, with its processes only if someone wants them.
    pub fn collect(&mut self, with_processes: bool) -> SystemSnapshot {
        let now = Instant::now();
        let dt = now.duration_since(self.prev_time).as_secs_f64().max(0.05);
        self.prev_time = now;

        // 1. CPU
        let (cur_total, cur_cores) = read_raw_cpu_ticks();
        let (total_pct, user_pct, sys_pct, iowait_pct) =
            calc_cpu_delta(&self.prev_total_cpu, &cur_total);
        let cpu_time = cur_total.total();
        self.prev_total_cpu = cur_total;

        let mut cores = Vec::with_capacity(cur_cores.len());
        let mut freq_sum = 0.0;
        let mut freq_cnt = 0;
        for (i, cur) in cur_cores.iter().enumerate() {
            let prev = self.prev_core_cpu.get(i).copied().unwrap_or_default();
            let (usage_pct, ..) = calc_cpu_delta(&prev, cur);
            let freq = read_core_freq_mhz(i);
            if freq > 0.0 {
                freq_sum += freq;
                freq_cnt += 1;
            }
            cores.push(CpuCoreInfo {
                usage_pct,
                freq_mhz: freq,
            });
        }
        self.prev_core_cpu = cur_cores;
        let avg_freq_mhz = if freq_cnt > 0 {
            freq_sum / freq_cnt as f64
        } else {
            0.0
        };

        let load_avg = read_loadavg();
        let uptime_secs = read_uptime_secs();

        // 2. Memory + ZRAM
        let mem = read_mem_snapshot();

        // 3. GPU (Intel / AMD DRM sysfs)
        let gpu = self.read_gpu_snapshot(dt);

        // 4. Network
        let cur_net = read_raw_net_dev();
        let ipv4_map = get_iface_ipv4s();
        let mut net_ifaces = Vec::new();
        let mut total_rx_sec = 0.0;
        let mut total_tx_sec = 0.0;
        for (name, (rx, tx)) in &cur_net {
            if name == "lo" {
                continue;
            }
            let (prx, ptx) = self.prev_net.get(name).copied().unwrap_or((*rx, *tx));
            let r_sec = rx.saturating_sub(prx) as f64 / dt;
            let t_sec = tx.saturating_sub(ptx) as f64 / dt;
            total_rx_sec += r_sec;
            total_tx_sec += t_sec;
            let state = fs::read_to_string(format!("/sys/class/net/{name}/operstate"))
                .unwrap_or_else(|_| "unknown".into())
                .trim()
                .to_string();
            let ipv4 = ipv4_map.get(name).cloned().unwrap_or_default();
            net_ifaces.push(NetIfaceSnapshot {
                name: name.clone(),
                state,
                ipv4,
                rx_bytes_sec: r_sec,
                tx_bytes_sec: t_sec,
                rx_total: *rx,
                tx_total: *tx,
            });
        }
        net_ifaces.sort_by(|a, b| {
            let a_up = a.state == "up";
            let b_up = b.state == "up";
            b_up.cmp(&a_up).then_with(|| a.name.cmp(&b.name))
        });
        self.prev_net = cur_net;

        // 5. Disk I/O
        let cur_disk = read_raw_diskstats();
        let mut disks = Vec::new();
        for (name, now) in &cur_disk {
            let old = self.prev_disk.get(name).copied().unwrap_or(*now);
            let rb = now.read_sectors.saturating_sub(old.read_sectors) as f64 * 512.0 / dt;
            let wb = now.write_sectors.saturating_sub(old.write_sectors) as f64 * 512.0 / dt;
            let iops = now.ios.saturating_sub(old.ios) as f64 / dt;
            let busy = now.busy_ms.saturating_sub(old.busy_ms) as f64 / (dt * 10.0);
            disks.push(DiskIoSnapshot {
                name: name.clone(),
                read_bytes_sec: rb,
                write_bytes_sec: wb,
                iops,
                active_pct: busy.clamp(0.0, 100.0),
                read_total: now.read_sectors * 512,
                write_total: now.write_sectors * 512,
            });
        }
        disks.sort_by(|a, b| a.name.cmp(&b.name));
        self.prev_disk = cur_disk;

        // 6. Mounts (refresh every 3 ticks — mounts rarely change, avoids statvfs spam at 0.5s!)
        if self.cached_mounts.is_empty() || self.mounts_tick.is_multiple_of(3) {
            self.cached_mounts = read_mounts();
        }
        self.mounts_tick = self.mounts_tick.wrapping_add(1);
        let mounts = self.cached_mounts.clone();

        // 7. Sensors & Battery
        let sensors = read_hwmon_sensors();
        let primary_temp_c = find_primary_temp(&sensors);
        let primary_fan_rpm = find_primary_fan(&sensors);
        let battery = read_battery();

        // 8. Processes, together by application
        let processes = if with_processes { self.collect_processes(cpu_time) } else { Vec::new() };
        let total_tasks = if with_processes { processes.len() } else { count_processes() };
        let groups = self.index.group(&processes, self.my_uid);

        SystemSnapshot {
            cpu: CpuSnapshot {
                model: self.cpu_model.clone(),
                total_pct,
                user_pct,
                sys_pct,
                iowait_pct,
                avg_freq_mhz,
                cores,
                load_avg,
                uptime_secs,
                total_tasks,
            },
            mem,
            gpu,
            net_ifaces,
            total_rx_sec,
            total_tx_sec,
            disks,
            mounts,
            sensors,
            primary_temp_c,
            primary_fan_rpm,
            battery,
            processes,
            groups,
            hostname: self.hostname.clone(),
            kernel: self.kernel.clone(),
            my_uid: self.my_uid,
        }
    }

    fn read_gpu_snapshot(&mut self, dt: f64) -> GpuSnapshot {
        // Check DRM cards (card0, card1...)
        let Ok(rd) = fs::read_dir("/sys/class/drm") else {
            return GpuSnapshot::default();
        };
        let mut cards: Vec<String> = rd
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("card") && !n.contains('-') {
                    Some(n)
                } else {
                    None
                }
            })
            .collect();
        cards.sort();

        for card in cards {
            let base = format!("/sys/class/drm/{card}");
            // Intel i915 / xe sysfs
            let act = read_u32_file(&format!("{base}/gt_act_freq_mhz"))
                .or_else(|| read_u32_file(&format!("{base}/gt_cur_freq_mhz")));
            let max = read_u32_file(&format!("{base}/gt_max_freq_mhz"))
                .or_else(|| read_u32_file(&format!("{base}/gt_RP0_freq_mhz")));
            let min = read_u32_file(&format!("{base}/gt_min_freq_mhz"))
                .or_else(|| read_u32_file(&format!("{base}/gt_RPn_freq_mhz")))
                .unwrap_or(0);

            if let (Some(cur_f), Some(max_f)) = (act, max) {
                // If RC6 residency exists, busy % = 100 - (delta_rc6_ms / (dt * 1000)) * 100
                let cur_rc6 = read_intel_rc6_ms();
                let busy = if let (Some(prev_r), Some(now_r)) = (self.prev_rc6_ms, cur_rc6) {
                    let dr = now_r.saturating_sub(prev_r) as f64;
                    let idle_frac = (dr / (dt * 1000.0)).clamp(0.0, 1.0);
                    ((1.0 - idle_frac) * 100.0).clamp(0.0, 100.0)
                } else if max_f > min {
                    ((cur_f.saturating_sub(min) as f64 / (max_f - min) as f64) * 100.0)
                        .clamp(0.0, 100.0)
                } else {
                    0.0
                };
                self.prev_rc6_ms = cur_rc6;

                return GpuSnapshot {
                    name: "Gráficos Intel integrados".into(),
                    cur_freq_mhz: cur_f,
                    min_freq_mhz: min,
                    max_freq_mhz: max_f,
                    busy_pct: busy,
                    available: true,
                };
            }

            // AMD gpu_busy_percent fallback
            if let Some(busy) = read_u32_file(&format!("{base}/device/gpu_busy_percent")) {
                return GpuSnapshot {
                    name: "Gráficos AMD Radeon".into(),
                    cur_freq_mhz: 0,
                    min_freq_mhz: 0,
                    max_freq_mhz: 0,
                    busy_pct: (busy as f64).clamp(0.0, 100.0),
                    available: true,
                };
            }
        }
        GpuSnapshot::default()
    }

    fn collect_processes(&mut self, cpu_time: u64) -> Vec<ProcessInfo> {
        let now = Instant::now();
        let dt = now.duration_since(self.prev_proc_time).as_secs_f64().max(0.05);
        let cpu_delta = cpu_time.saturating_sub(self.prev_proc_cpu).max(1) as f64;
        self.prev_proc_time = now;
        self.prev_proc_cpu = cpu_time;

        let tcp = tcp_traffic();
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
        let mut before = std::mem::take(&mut self.known);
        let mut list = Vec::with_capacity(before.len() + 16);
        for pid in process_ids() {
            let Some(stat) = read_proc_stat(pid) else {
                continue;
            };
            let ticks = stat.utime.saturating_add(stat.stime);
            // The same number may be another process by now
            let old = before.remove(&pid).filter(|k| k.start_time == stat.start_time);
            let first_time = old.is_none();
            let Some(mut known) = old.or_else(|| self.meet(pid, &stat)) else {
                continue;
            };
            // It rarely changes: a process that starts another program, or that systemd moves to its
            // own group a moment after starting
            let turn = known.readings.wrapping_add(pid as u32);
            known.readings = known.readings.wrapping_add(1);
            if known.comm != stat.comm || known.readings == 2 || known.readings == 5 || turn % 32 == 0 {
                known.look_again(pid, &stat.comm);
            }

            let mine = known.uid == self.my_uid;
            let mut load = Load {
                cpu: (ticks.saturating_sub(known.ticks) as f64 / cpu_delta * 100.0).clamp(0.0, 100.0),
                ..Load::default()
            };
            known.ticks = ticks;
            if mine {
                // Following every open file is the most expensive part: some have tens of thousands
                if first_time || turn % (if known.files > 2000 { 64 } else { 8 }) == 0 {
                    known.look_at_files(pid);
                }
                let io = read_proc_io_bytes(pid).map_or(known.io_bytes, |(r, w)| r + w);
                let gpu: u64 = known.gpu_fds.iter().filter_map(|fd| read_gpu_client(pid, *fd)).map(|(_, ns)| ns).sum();
                if !first_time {
                    load.disk = io.saturating_sub(known.io_bytes) as f64 / dt;
                    if known.gpu_ns > 0 {
                        load.gpu = (gpu.saturating_sub(known.gpu_ns) as f64 / (dt * 1e7)).clamp(0.0, 100.0);
                    }
                }
                (known.io_bytes, known.gpu_ns) = (io, gpu);
                load.net = known
                    .sockets
                    .iter()
                    .filter_map(|inode| Some(tcp.get(inode)?.saturating_sub(*self.prev_tcp.get(inode)?)))
                    .sum::<u64>() as f64
                    / dt;
            }
            if first_time {
                load.cpu = 0.0;
            }
            known.load = if first_time { load } else { known.load.towards(&load) };

            let (resident, shared) = read_proc_statm(pid).unwrap_or_default();
            list.push(ProcessInfo {
                pid,
                start_time: stat.start_time,
                ppid: stat.ppid,
                name: known.name.clone(),
                cmdline: known.cmdline.clone(),
                cgroup: known.cgroup.clone(),
                user: known.user.clone(),
                uid: known.uid,
                state: stat.state,
                threads: stat.threads,
                nice: stat.nice,
                own_bytes: resident.saturating_sub(shared) * page,
                rss_bytes: resident * page,
                load: known.load,
            });
            self.known.insert(pid, known);
        }
        self.prev_tcp = tcp;
        list
    }

    fn meet(&mut self, pid: i32, stat: &ProcStat) -> Option<Known> {
        // A process that ends right now is skipped instead of being shown as root
        let uid = read_proc_uid(pid)?;
        let user = self.users.entry(uid).or_insert_with(|| uid.to_string().into()).clone();
        let mut known = Known {
            start_time: stat.start_time,
            comm: String::new(),
            name: "".into(),
            cmdline: "".into(),
            cgroup: "".into(),
            user,
            uid,
            ticks: stat.utime.saturating_add(stat.stime),
            io_bytes: 0,
            gpu_ns: 0,
            load: Load::default(),
            gpu_fds: Vec::new(),
            sockets: Vec::new(),
            files: 0,
            readings: 0,
        };
        known.look_again(pid, &stat.comm);
        Some(known)
    }
}

impl Known {
    fn look_again(&mut self, pid: i32, comm: &str) {
        let cmdline = read_proc_cmdline(pid);
        self.name = process_name(comm, &cmdline).into();
        if *self.cmdline != *cmdline {
            self.cmdline = cmdline.into();
        }
        let cgroup = read_proc_cgroup(pid);
        if *self.cgroup != *cgroup {
            self.cgroup = cgroup.into();
        }
        self.comm = comm.to_string();
    }

    fn look_at_files(&mut self, pid: i32) {
        self.gpu_fds.clear();
        self.sockets.clear();
        self.files = 0;
        let mut clients = HashSet::new();
        for_each_open_file(pid, |fd, target| {
            self.files += 1;
            if let Some(inode) = target.strip_prefix("socket:[").and_then(|t| t.strip_suffix(']')) {
                self.sockets.extend(inode.parse::<u64>());
            } else if target.starts_with("/dev/dri/") {
                // The same client may have several files open
                if let Some((client, _)) = read_gpu_client(pid, fd) {
                    if clients.insert(client) {
                        self.gpu_fds.push(fd);
                    }
                }
            }
        });
    }
}

/// The kernel cuts names to 15 letters: the command has them whole.
fn process_name(comm: &str, cmdline: &str) -> String {
    let program = cmdline.split(' ').next().unwrap_or("").rsplit('/').next().unwrap_or("");
    if comm.len() >= 15 && program.starts_with(comm) {
        program.to_string()
    } else {
        comm.to_string()
    }
}

fn process_ids() -> impl Iterator<Item = i32> {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
}

fn count_processes() -> usize {
    process_ids().count()
}

/// Calls `each` with the number and the target of every open file, without building any path: this
/// runs over tens of thousands of files.
fn for_each_open_file(pid: i32, mut each: impl FnMut(u32, &str)) {
    let Ok(folder) = fs::File::open(format!("/proc/{pid}/fd")) else {
        return;
    };
    let Ok(files) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return;
    };
    let mut target = [0u8; 64];
    for file in files.flatten() {
        let name = file.file_name();
        let Some(fd) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(c_name) = CString::new(name.as_encoded_bytes()) else {
            continue;
        };
        let n = unsafe {
            libc::readlinkat(folder.as_raw_fd(), c_name.as_ptr(), target.as_mut_ptr().cast(), target.len())
        };
        if let Some(target) = usize::try_from(n).ok().and_then(|n| std::str::from_utf8(&target[..n]).ok()) {
            each(fd, target);
        }
    }
}

/// Reads detailed live info for a single inspected process (smaps_rollup, exe, cwd, fds, total I/O).
pub fn inspect_process(pid: i32) -> Option<ProcessDetail> {
    let base = format!("/proc/{pid}");
    if !Path::new(&base).exists() {
        return None;
    }
    let program = fs::read_link(format!("{base}/exe"));
    let smaps = fs::read_to_string(format!("{base}/smaps_rollup")).unwrap_or_default();
    let field = |name: &str| smaps.lines().find_map(|l| parse_kb_line(l, name)).unwrap_or(0);
    let (io_read_total, io_write_total) = read_proc_io_bytes(pid).unwrap_or((0, 0));
    Some(ProcessDetail {
        exe_path: program.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        open_fds: fs::read_dir(format!("{base}/fd")).map_or(0, |r| r.count()),
        pss_kb: field("Pss:"),
        swap_kb: field("Swap:"),
        io_read_total,
        io_write_total,
    })
}

pub fn is_alive(pid: i32, start_time: u64) -> bool {
    verify_identity(pid, start_time).is_ok_and(|s| s.state != 'Z')
}

/// Sends a POSIX signal to the exact process seen in a snapshot.
/// Rejects `pid <= 1` so `kill(0)` / `kill(-1)` / init can NEVER nuke the session, and checks
/// `start_time` so a PID recycled since the snapshot is never signalled by mistake.
pub fn send_signal(pid: i32, start_time: u64, sig: i32) -> Result<(), String> {
    if pid <= 1 {
        return Err(format!("PID protegido o inválido ({pid})"));
    }
    // The pidfd pins the process *before* the identity check, so nothing can be recycled in between.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 {
        let err = std::io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::ESRCH) => format!("El proceso {pid} ya terminó"),
            _ => err.to_string(),
        });
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    verify_identity(pid, start_time)?;
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// Adds `delta` to the *live* nice value (clamped to -20..19) and returns the new value.
pub fn adjust_process_nice(pid: i32, start_time: u64, delta: i32) -> Result<i32, String> {
    if pid <= 1 {
        return Err(format!("PID protegido o inválido ({pid})"));
    }
    let current = verify_identity(pid, start_time)?.nice;
    let target = (current + delta).clamp(-20, 19);
    let rc = unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, target) };
    if rc == 0 {
        Ok(target)
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

fn verify_identity(pid: i32, start_time: u64) -> Result<ProcStat, String> {
    match read_proc_stat(pid) {
        Some(st) if st.start_time == start_time => Ok(st),
        _ => Err(format!("El proceso {pid} ya terminó")),
    }
}

/// Lists systemd services (`--user` or system).
pub fn list_systemd_services(user_scope: bool) -> Vec<ServiceInfo> {
    let mut cmd = Command::new("systemctl");
    cmd.env("LC_ALL", "C");
    if user_scope {
        cmd.arg("--user");
    }
    cmd.args([
        "list-units",
        "--type=service",
        "--all",
        "--no-pager",
        "--no-legend",
        "--plain",
    ]);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut list = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(unit) = parts.next() else { continue };
        let Some(load) = parts.next() else { continue };
        let Some(active) = parts.next() else { continue };
        let Some(sub) = parts.next() else { continue };
        let desc: String = parts.collect::<Vec<_>>().join(" ");
        list.push(ServiceInfo {
            unit: unit.to_string(),
            load: load.to_string(),
            active: active.to_string(),
            sub: sub.to_string(),
            description: desc,
        });
    }
    list.sort_by(|a, b| {
        let a_act = a.active == "active";
        let b_act = b.active == "active";
        b_act.cmp(&a_act).then_with(|| a.unit.cmp(&b.unit))
    });
    list
}

pub fn control_user_service(unit: &str, action: &str) -> Result<(), String> {
    let out = Command::new("systemctl")
        .env("LC_ALL", "C")
        .args(["--user", action, "--", unit])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn read_service_logs(unit: &str, user_scope: bool) -> String {
    let mut cmd = Command::new("journalctl");
    if user_scope {
        cmd.arg("--user");
    }
    cmd.args(["-q", "-u", unit, "-n", "35", "--no-pager", "-o", "short-iso"]);
    match cmd.output() {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            if s.trim().is_empty() {
                "(Sin registros recientes)".into()
            } else {
                s
            }
        }
        Err(e) => format!("Error leyendo journalctl: {e}"),
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn read_raw_cpu_ticks() -> (RawCpuTicks, Vec<RawCpuTicks>) {
    let mut total = RawCpuTicks::default();
    let mut cores = Vec::new();
    let Ok(text) = fs::read_to_string("/proc/stat") else {
        return (total, cores);
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("cpu ") {
            total = parse_cpu_line(rest);
        } else if line.starts_with("cpu") {
            let mut it = line.split_whitespace();
            let label = it.next().unwrap_or("");
            if label[3..].chars().all(|c| c.is_ascii_digit()) {
                let rest = line[label.len()..].trim();
                cores.push(parse_cpu_line(rest));
            }
        }
    }
    (total, cores)
}

fn parse_cpu_line(s: &str) -> RawCpuTicks {
    let nums: Vec<u64> = s
        .split_whitespace()
        .filter_map(|w| w.parse::<u64>().ok())
        .collect();
    RawCpuTicks {
        user: *nums.first().unwrap_or(&0),
        nice: *nums.get(1).unwrap_or(&0),
        system: *nums.get(2).unwrap_or(&0),
        idle: *nums.get(3).unwrap_or(&0),
        iowait: *nums.get(4).unwrap_or(&0),
        irq: *nums.get(5).unwrap_or(&0),
        softirq: *nums.get(6).unwrap_or(&0),
        steal: *nums.get(7).unwrap_or(&0),
    }
}

fn calc_cpu_delta(prev: &RawCpuTicks, cur: &RawCpuTicks) -> (f64, f64, f64, f64) {
    let dt = cur.total().saturating_sub(prev.total()) as f64;
    if dt <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let di = cur.idle_all().saturating_sub(prev.idle_all()) as f64;
    let du = (cur.user + cur.nice).saturating_sub(prev.user + prev.nice) as f64;
    let ds = (cur.system + cur.irq + cur.softirq + cur.steal)
        .saturating_sub(prev.system + prev.irq + prev.softirq + prev.steal) as f64;
    let diow = cur.iowait.saturating_sub(prev.iowait) as f64;
    (
        ((dt - di) / dt * 100.0).clamp(0.0, 100.0),
        (du / dt * 100.0).clamp(0.0, 100.0),
        (ds / dt * 100.0).clamp(0.0, 100.0),
        (diow / dt * 100.0).clamp(0.0, 100.0),
    )
}

fn read_core_freq_mhz(core_id: usize) -> f64 {
    let path = format!("/sys/devices/system/cpu/cpu{core_id}/cpufreq/scaling_cur_freq");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|khz| khz / 1000.0)
        .unwrap_or(0.0)
}

fn read_cpu_model() -> String {
    let Ok(txt) = fs::read_to_string("/proc/cpuinfo") else {
        return "CPU".into();
    };
    for line in txt.lines() {
        if let Some(rest) = line.strip_prefix("model name") {
            if let Some((_, val)) = rest.split_once(':') {
                return val.trim().to_string();
            }
        }
    }
    "CPU".into()
}

fn read_loadavg() -> (f64, f64, f64) {
    let Ok(txt) = fs::read_to_string("/proc/loadavg") else {
        return (0.0, 0.0, 0.0);
    };
    let mut it = txt.split_whitespace();
    let a = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let b = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let c = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    (a, b, c)
}

fn read_uptime_secs() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|v| v as u64)
        .unwrap_or(0)
}

fn read_mem_snapshot() -> MemSnapshot {
    let mut m = MemSnapshot::default();
    let Ok(txt) = fs::read_to_string("/proc/meminfo") else {
        return m;
    };
    let mut swap_free = 0u64;
    for line in txt.lines() {
        if let Some(v) = parse_kb_line(line, "MemTotal:") {
            m.total_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "MemAvailable:") {
            m.available_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "Buffers:") {
            m.buffers_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "Cached:") {
            m.cached_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "SwapTotal:") {
            m.swap_total_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "SwapFree:") {
            swap_free = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "AnonPages:") {
            m.programs_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "Shmem:") {
            m.shared_bytes = v * 1024;
        } else if let Some(v) = parse_kb_line(line, "Zswap:") {
            m.zswap_bytes = v * 1024;
        }
    }
    m.used_bytes = m.total_bytes.saturating_sub(m.available_bytes);
    m.swap_used_bytes = m.swap_total_bytes.saturating_sub(swap_free);
    m.swap_avail_bytes = swap_free;
    if m.total_bytes > 0 {
        m.used_pct = (m.used_bytes as f64 / m.total_bytes as f64 * 100.0).clamp(0.0, 100.0);
    }
    if m.swap_total_bytes > 0 {
        m.swap_pct = (m.swap_used_bytes as f64 / m.swap_total_bytes as f64 * 100.0).clamp(0.0, 100.0);
    }

    // Parse /proc/swaps for every swap device (/dev/zram0, /swap/swapfile, etc.)
    let mut zram_swap_size = 0u64;
    if let Ok(swaps_txt) = fs::read_to_string("/proc/swaps") {
        for line in swaps_txt.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() >= 5 {
                let name = cols[0].to_string();
                let size_b = cols[2].parse::<u64>().unwrap_or(0) * 1024;
                let used_b = cols[3].parse::<u64>().unwrap_or(0) * 1024;
                if name.contains("zram0") {
                    zram_swap_size = size_b;
                }
                m.swap_devices.push(SwapDeviceInfo {
                    name,
                    size_bytes: size_b,
                    used_bytes: used_b,
                });
            }
        }
    }

    // ZRAM real compression stats (/sys/block/zram0/mm_stat + disksize + comp_algorithm)
    let disksize = read_u64_file("/sys/block/zram0/disksize").unwrap_or(zram_swap_size);
    if disksize > 0 {
        let algo = fs::read_to_string("/sys/block/zram0/comp_algorithm")
            .ok()
            .and_then(|s| {
                s.split_whitespace()
                    .find(|w| w.starts_with('[') && w.ends_with(']'))
                    .map(|w| w.trim_matches(|c| c == '[' || c == ']').to_string())
            })
            .unwrap_or_else(|| "zstd".into());
        let (orig, compr, mem_used) = if let Ok(z) = fs::read_to_string("/sys/block/zram0/mm_stat") {
            let nums: Vec<u64> = z
                .split_whitespace()
                .filter_map(|w| w.parse::<u64>().ok())
                .collect();
            if nums.len() >= 3 {
                (nums[0], nums[1].max(1), nums[2])
            } else {
                (0, 1, 0)
            }
        } else {
            (0, 1, 0)
        };
        let ratio = if orig > 0 {
            orig as f64 / compr.max(1) as f64
        } else {
            1.0
        };
        m.zram = ZramInfo {
            present: true,
            algorithm: algo,
            orig_bytes: orig,
            mem_used_bytes: mem_used,
            ratio,
        };
    }

    // ZSwap kernel module parameters (/sys/module/zswap/parameters/)
    let zswap_enabled = fs::read_to_string("/sys/module/zswap/parameters/enabled")
        .map(|s| s.trim().eq_ignore_ascii_case("Y") || s.trim() == "1")
        .unwrap_or(false);
    let zswap_comp = fs::read_to_string("/sys/module/zswap/parameters/compressor")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "zstd".into());
    let zswap_pool = read_u32_file("/sys/module/zswap/parameters/max_pool_percent").unwrap_or(20);
    m.zswap = ZswapInfo {
        enabled: zswap_enabled,
        compressor: zswap_comp,
        max_pool_pct: zswap_pool,
    };
    m
}

fn read_intel_rc6_ms() -> Option<u64> {
    for p in [
        "/sys/class/drm/card1/gt/gt0/rc6_residency_ms",
        "/sys/class/drm/card0/gt/gt0/rc6_residency_ms",
        "/sys/class/drm/card1/power/rc6_residency_ms",
        "/sys/class/drm/card0/power/rc6_residency_ms",
    ] {
        if let Ok(s) = fs::read_to_string(p) {
            if let Ok(v) = s.trim().parse::<u64>() {
                return Some(v);
            }
        }
    }
    None
}

fn read_raw_net_dev() -> HashMap<String, (u64, u64)> {
    let mut map = HashMap::new();
    let Ok(txt) = fs::read_to_string("/proc/net/dev") else {
        return map;
    };
    for line in txt.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        let cols: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|w| w.parse::<u64>().ok())
            .collect();
        if cols.len() >= 9 {
            map.insert(iface.trim().to_string(), (cols[0], cols[8]));
        }
    }
    map
}

fn get_iface_ipv4s() -> HashMap<String, String> {
    let mut map = HashMap::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return map;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name)
                    .to_string_lossy()
                    .to_string();
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                map.insert(name, ip.to_string());
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(ifap);
    }
    map
}

fn read_raw_diskstats() -> HashMap<String, RawDisk> {
    let mut map = HashMap::new();
    let Ok(txt) = fs::read_to_string("/proc/diskstats") else {
        return map;
    };
    for line in txt.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 14 {
            continue;
        }
        let name = cols[2];
        let is_whole = is_whole_disk(name);
        if !is_whole {
            continue;
        }
        let number = |i: usize| cols[i].parse::<u64>().unwrap_or(0);
        map.insert(
            name.to_string(),
            RawDisk {
                read_sectors: number(5),
                write_sectors: number(9),
                ios: number(3) + number(7),
                busy_ms: number(12),
            },
        );
    }
    map
}

/// Only whole disks (sda, nvme0n1, mmcblk0, zram0); skips loop/dm and partitions like sda1.
fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("hd") {
        name.chars().all(|c| c.is_ascii_alphabetic())
    } else if name.starts_with("nvme") {
        !name.contains('p')
    } else if let Some(rest) = name.strip_prefix("mmcblk") {
        // mmcblk0 yes; mmcblk0p1 / mmcblk0boot0 / mmcblk0rpmb no
        !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
    } else {
        name.starts_with("zram")
    }
}

/// Decodes the octal escapes the kernel writes in /proc/mounts (`\040`, `\011`, `\012`, `\134`).
fn unescape_mount_field(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            let v = b[i + 1..i + 4]
                .iter()
                .fold(0u32, |acc, c| acc * 8 + u32::from(c - b'0'));
            if let Ok(byte) = u8::try_from(v) {
                out.push(byte);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_mounts() -> Vec<MountSnapshot> {
    let mut list = Vec::new();
    let Ok(txt) = fs::read_to_string("/proc/mounts") else {
        return list;
    };
    let mut seen_dev = std::collections::HashSet::new();
    for line in txt.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let dev = cols[0];
        let mp = unescape_mount_field(cols[1]);
        let fstype = cols[2];
        // The folders that live in memory are not in any device
        if !(dev.starts_with("/dev/") || fstype == "tmpfs") || fstype == "squashfs" || fstype == "autofs" {
            continue;
        }
        if !seen_dev.insert(format!("{dev}:{mp}")) {
            continue;
        }
        let Ok(cpath) = CString::new(mp.as_str()) else {
            continue;
        };
        unsafe {
            let mut st: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(cpath.as_ptr(), &mut st) == 0 && st.f_blocks > 0 {
                let frsize = st.f_frsize as u64;
                let total = st.f_blocks as u64 * frsize;
                let avail = st.f_bavail as u64 * frsize;
                let free = st.f_bfree as u64 * frsize;
                let used = total.saturating_sub(free);
                let pct = if total > 0 {
                    (used as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                list.push(MountSnapshot {
                    device: dev.to_string(),
                    mount_point: mp,
                    fs_type: fstype.to_string(),
                    total_bytes: total,
                    avail_bytes: avail,
                    used_pct: pct,
                });
            }
        }
    }
    list.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
    list
}

fn read_hwmon_sensors() -> Vec<SensorReading> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir("/sys/class/hwmon") else {
        return out;
    };
    let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();

    for dir in dirs {
        let chip = fs::read_to_string(dir.join("name"))
            .unwrap_or_else(|_| "sensor".into())
            .trim()
            .to_string();

        // Temps 1..16
        for i in 1..=16 {
            let inp = dir.join(format!("temp{i}_input"));
            let Ok(raw) = fs::read_to_string(&inp) else {
                continue;
            };
            let Ok(milli) = raw.trim().parse::<i64>() else {
                continue;
            };
            let celsius = milli as f64 / 1000.0;
            if celsius <= -40.0 || celsius > 150.0 {
                continue;
            }
            let label = fs::read_to_string(dir.join(format!("temp{i}_label")))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("Temp {i}"));
            let crit = fs::read_to_string(dir.join(format!("temp{i}_crit")))
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .map(|v| v as f64 / 1000.0);
            out.push(SensorReading {
                chip: chip.clone(),
                label,
                kind: SensorKind::Temp { celsius, crit },
            });
        }

        // Fans 1..8
        for i in 1..=8 {
            let inp = dir.join(format!("fan{i}_input"));
            let Ok(raw) = fs::read_to_string(&inp) else {
                continue;
            };
            let Ok(rpm) = raw.trim().parse::<u32>() else {
                continue;
            };
            let label = fs::read_to_string(dir.join(format!("fan{i}_label")))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("Ventilador {i}"));
            let max_rpm = fs::read_to_string(dir.join(format!("fan{i}_max")))
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            out.push(SensorReading {
                chip: chip.clone(),
                label,
                kind: SensorKind::Fan { rpm, max_rpm },
            });
        }

        // Power inputs (microwatts)
        for i in 1..=4 {
            let inp = dir.join(format!("power{i}_input"));
            let Ok(raw) = fs::read_to_string(&inp) else {
                continue;
            };
            let Ok(uw) = raw.trim().parse::<u64>() else {
                continue;
            };
            let label = fs::read_to_string(dir.join(format!("power{i}_label")))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("Potencia {i}"));
            out.push(SensorReading {
                chip: chip.clone(),
                label,
                kind: SensorKind::Power {
                    watts: uw as f64 / 1_000_000.0,
                },
            });
        }
    }
    out
}

fn find_primary_temp(sensors: &[SensorReading]) -> Option<f64> {
    // Prefer coretemp Package id 0
    for s in sensors {
        if s.chip == "coretemp" && s.label.to_lowercase().contains("package") {
            if let SensorKind::Temp { celsius, .. } = s.kind {
                return Some(celsius);
            }
        }
    }
    for s in sensors {
        if s.chip == "coretemp" || s.chip == "k10temp" {
            if let SensorKind::Temp { celsius, .. } = s.kind {
                return Some(celsius);
            }
        }
    }
    for s in sensors {
        if let SensorKind::Temp { celsius, .. } = s.kind {
            return Some(celsius);
        }
    }
    None
}

fn find_primary_fan(sensors: &[SensorReading]) -> Option<u32> {
    for s in sensors {
        if let SensorKind::Fan { rpm, .. } = s.kind {
            return Some(rpm);
        }
    }
    None
}

fn read_battery() -> BatterySnapshot {
    let mut names: Vec<String> = fs::read_dir("/sys/class/power_supply")
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    for name in names {
        let base = format!("/sys/class/power_supply/{name}");
        let is = |file: &str, want: &str| {
            fs::read_to_string(format!("{base}/{file}")).is_ok_and(|s| s.trim() == want)
        };
        // scope=Device are mouse / headset / gamepad batteries, not the laptop's
        if !is("type", "Battery") || is("scope", "Device") {
            continue;
        }
        let capacity_pct = read_u32_file(&format!("{base}/capacity")).unwrap_or(0);
        let status = fs::read_to_string(format!("{base}/status"))
            .unwrap_or_else(|_| "Unknown".into())
            .trim()
            .to_string();
        let voltage_v = read_u64_file(&format!("{base}/voltage_now"))
            .or_else(|| read_u64_file(&format!("{base}/voltage_min_design")))
            .unwrap_or(0) as f64
            / 1_000_000.0;
        let current_a = read_u64_file(&format!("{base}/current_now")).unwrap_or(0) as f64
            / 1_000_000.0;
        let power_watts = if let Some(pw) = read_u64_file(&format!("{base}/power_now")) {
            pw as f64 / 1_000_000.0
        } else {
            voltage_v * current_a
        };
        let full = read_u64_file(&format!("{base}/charge_full"))
            .or_else(|| read_u64_file(&format!("{base}/energy_full")))
            .unwrap_or(0);
        let design = read_u64_file(&format!("{base}/charge_full_design"))
            .or_else(|| read_u64_file(&format!("{base}/energy_full_design")))
            .unwrap_or(0);
        let health_pct = if design > 0 {
            (full as f64 / design as f64 * 100.0).clamp(0.0, 100.0)
        } else {
            100.0
        };
        let cycles = read_u32_file(&format!("{base}/cycle_count")).unwrap_or(0);
        let mfr = fs::read_to_string(format!("{base}/manufacturer"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let mdl = fs::read_to_string(format!("{base}/model_name"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let model = format!("{mfr} {mdl}").trim().to_string();

        return BatterySnapshot {
            present: true,
            status,
            capacity_pct,
            power_watts,
            voltage_v,
            current_a,
            health_pct,
            cycles,
            model,
        };
    }
    BatterySnapshot::default()
}

struct ProcStat {
    comm: String,
    state: char,
    ppid: i32,
    utime: u64,
    stime: u64,
    nice: i32,
    threads: u32,
    start_time: u64,
}

/// Reads a /proc file whose content may include arbitrary bytes (process names are not always UTF-8).
fn read_lossy(path: &str) -> Option<String> {
    let raw = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn read_proc_stat(pid: i32) -> Option<ProcStat> {
    parse_proc_stat(&read_lossy(&format!("/proc/{pid}/stat"))?)
}

fn parse_proc_stat(s: &str) -> Option<ProcStat> {
    let lp = s.find('(')?;
    let rp = s.rfind(')')?;
    if rp <= lp {
        return None;
    }
    let comm = s.get(lp + 1..rp)?.to_string();
    let rest: Vec<&str> = s.get(rp + 2..)?.split_whitespace().collect();
    if rest.len() < 20 {
        return None;
    }
    Some(ProcStat {
        comm,
        state: rest[0].chars().next().unwrap_or('?'),
        ppid: rest[1].parse().unwrap_or(0),
        utime: rest[11].parse().unwrap_or(0),
        stime: rest[12].parse().unwrap_or(0),
        nice: rest[16].parse().unwrap_or(0),
        threads: rest[17].parse().unwrap_or(1),
        start_time: rest[19].parse().ok()?,
    })
}

fn read_proc_uid(pid: i32) -> Option<u32> {
    let text = read_lossy(&format!("/proc/{pid}/status"))?;
    text.lines().find_map(|l| l.strip_prefix("Uid:")?.split_whitespace().next()?.parse().ok())
}

/// Pages in memory, and how many of them are files or memory shared with others.
fn read_proc_statm(pid: i32) -> Option<(u64, u64)> {
    let text = fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let mut fields = text.split(' ').skip(1).map(|n| n.trim().parse().ok());
    Some((fields.next()??, fields.next()??))
}

fn read_proc_cmdline(pid: i32) -> String {
    let raw = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let parts: Vec<_> = raw
        .split(|&b| b == 0)
        .filter(|p| !p.is_empty())
        .map(String::from_utf8_lossy)
        .collect();
    parts.join(" ")
}

/// Path of its cgroup: "/user.slice/user-1000.slice/user@1000.service/app.slice/miau-shell.service".
fn read_proc_cgroup(pid: i32) -> String {
    read_lossy(&format!("/proc/{pid}/cgroup"))
        .and_then(|text| text.lines().find_map(|l| Some(l.strip_prefix("0::")?.trim().to_string())))
        .unwrap_or_default()
}

/// Bytes read from and written to the disks.
fn read_proc_io_bytes(pid: i32) -> Option<(u64, u64)> {
    let text = fs::read_to_string(format!("/proc/{pid}/io")).ok()?;
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.trim().parse::<u64>().ok());
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

/// Client of the graphics card behind an open file, and the time it has used in every engine.
fn read_gpu_client(pid: i32, fd: u32) -> Option<(u64, u64)> {
    let info = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")).ok()?;
    let mut client = None;
    let mut time = 0u64;
    for line in info.lines() {
        if let Some(id) = line.strip_prefix("drm-client-id:") {
            client = id.trim().parse().ok();
        } else if is_drm_engine_time(line) {
            let ns = line.split_once(':').and_then(|(_, v)| v.split_whitespace().next()?.parse::<u64>().ok());
            time = time.saturating_add(ns.unwrap_or(0));
        }
    }
    Some((client?, time))
}

/// `drm-engine-<name>: <n> ns` is busy time; `drm-engine-capacity-<name>: <n>` is an engine count.
fn is_drm_engine_time(line: &str) -> bool {
    line.starts_with("drm-engine-") && !line.starts_with("drm-engine-capacity-")
}

fn load_users() -> HashMap<u32, Arc<str>> {
    let mut map = HashMap::new();
    if let Ok(txt) = fs::read_to_string("/etc/passwd") {
        for line in txt.lines() {
            let cols: Vec<&str> = line.split(':').collect();
            if cols.len() >= 3 {
                if let Ok(uid) = cols[2].parse::<u32>() {
                    map.insert(uid, cols[0].into());
                }
            }
        }
    }
    map
}

fn parse_kb_line(line: &str, prefix: &str) -> Option<u64> {
    let rest = line.strip_prefix(prefix)?;
    rest.split_whitespace().next()?.parse::<u64>().ok()
}

fn read_u32_file(path: &str) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn read_u64_file(path: &str) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

pub fn format_bytes(bytes: u64) -> String {
    let (n, unit) = scaled(bytes as f64);
    match unit {
        "B" => format!("{n:.0} B"),
        "KB" => format!("{n:.0} KB"),
        "MB" if n >= 100.0 => format!("{n:.0} MB"),
        "MB" => format!("{n:.1} MB"),
        _ => format!("{n:.2} {unit}"),
    }
}

pub fn format_rate(bytes_per_sec: f64) -> String {
    let (n, unit) = scaled(bytes_per_sec);
    match unit {
        "B" => format!("{n:.0} B/s"),
        _ if n >= 100.0 => format!("{n:.0} {unit}/s"),
        _ => format!("{n:.1} {unit}/s"),
    }
}

fn scaled(bytes: f64) -> (f64, &'static str) {
    let mut n = bytes.max(0.0);
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1000.0 {
            return (n, unit);
        }
        n /= 1024.0;
    }
    (n, "TB")
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours:02}h {mins:02}m")
    } else {
        format!("{hours:02}h {mins:02}m")
    }
}

pub fn state_label(st: char) -> &'static str {
    match st {
        'R' => "Ejecutando",
        'S' | 'I' => "En espera",
        'D' => "Esperando al disco",
        'T' | 't' => "Pausado",
        'Z' => "Terminado (zombi)",
        _ => "Otro",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_hostile_comm() {
        let s = "42 (a) b (c) S 7 1 1 0 -1 0 0 0 0 0 11 22 0 0 20 -5 3 0 9876 1 2";
        let p = parse_proc_stat(s).unwrap();
        assert_eq!(p.comm, "a) b (c");
        assert_eq!((p.state, p.ppid, p.utime, p.stime), ('S', 7, 11, 22));
        assert_eq!((p.nice, p.threads, p.start_time), (-5, 3, 9876));
        assert!(parse_proc_stat("42 (x) S 1 2").is_none());
    }

    #[test]
    fn names_and_units() {
        assert_eq!(process_name("xdg-desktop-por", "/usr/lib/xdg-desktop-portal -r"), "xdg-desktop-portal");
        assert_eq!(process_name("Web Content", "/usr/lib/firefox"), "Web Content");
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1 KB");
        assert_eq!(format_bytes(300 << 20), "300 MB");
        assert_eq!(format_bytes(3 << 30), "3.00 GB");
        assert_eq!(format_rate(1536.0), "1.5 KB/s");
    }

    #[test]
    fn memory_parts_add_up_to_what_is_in_use() {
        let mut m = MemSnapshot { used_bytes: 5600, programs_bytes: 1800, shared_bytes: 400, zswap_bytes: 100, ..Default::default() };
        m.zram.mem_used_bytes = 2600;
        assert_eq!((m.compressed_bytes(), m.system_bytes()), (2700, 700));
        // The numbers are not all read at the same instant
        m.used_bytes = 4000;
        assert_eq!(m.system_bytes(), 0);
    }

    #[test]
    fn mount_escapes() {
        assert_eq!(unescape_mount_field(r"/run/a\040b\011c\134d"), "/run/a b\tc\\d");
        assert_eq!(unescape_mount_field(r"/x\04"), r"/x\04");
        assert_eq!(unescape_mount_field("/ñandú"), "/ñandú");
    }

    #[test]
    fn whole_disks() {
        for d in ["sda", "nvme0n1", "mmcblk0", "zram0", "vdb"] {
            assert!(is_whole_disk(d), "{d}");
        }
        for d in ["sda1", "nvme0n1p2", "mmcblk0p1", "mmcblk0boot0", "loop0", "dm-0"] {
            assert!(!is_whole_disk(d), "{d}");
        }
    }

    #[test]
    fn drm_capacity_is_not_time() {
        assert!(is_drm_engine_time("drm-engine-render:\t123 ns"));
        assert!(!is_drm_engine_time("drm-engine-capacity-video:\t2"));
    }

    #[test]
    fn signals_and_nice_require_matching_start_time() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let start = read_proc_stat(pid).unwrap().start_time;

        assert!(send_signal(pid, start + 1, libc::SIGKILL).is_err());
        assert!(adjust_process_nice(pid, start + 1, 1).is_err());
        assert!(child.try_wait().unwrap().is_none(), "wrong identity must not be signalled");

        let before = read_proc_stat(pid).unwrap().nice;
        assert_eq!(adjust_process_nice(pid, start, 1), Ok((before + 1).min(19)));
        assert_eq!(send_signal(pid, start, libc::SIGTERM), Ok(()));
        child.wait().unwrap();
        assert!(send_signal(pid, start, libc::SIGTERM).is_err());
        assert!(send_signal(1, 0, libc::SIGTERM).is_err());
        assert!(send_signal(-1, 0, libc::SIGTERM).is_err());
    }
}
