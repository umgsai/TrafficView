//! AF_PACKET 进程流量归属：纯解析、映射与聚合。
//!
//! 该模块不打开任何特权资源，可完全用 fixture 测试；真正的 `CAP_NET_RAW`
//! 抓包与 system D-Bus 服务位于 `bin/trafficviewd-ebpf.rs`。

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use trafficview_core::ProcessTrafficSample;

/// socket 表与 inode→PID 的默认刷新周期。
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Protocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Rx,
    Tx,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketEntry {
    pub protocol: Protocol,
    pub local_port: u16,
    pub remote_port: u16,
    pub inode: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketFlow {
    pub protocol: Protocol,
    pub src_port: u16,
    pub dst_port: u16,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessMeta {
    pub pid: u32,
    pub name: String,
    pub uid: u32,
    pub start_time: u64,
}

/// 带 UID 的内部样本；对外返回前会按调用者 UID 过滤。
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedSample {
    pub uid: u32,
    pub sample: ProcessTrafficSample,
}

/// 解析 `/proc/net/{tcp,udp,tcp6,udp6}`；跳过表头与 inode=0 的项。
pub fn parse_proc_net(text: &str, protocol: Protocol) -> Vec<SocketEntry> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 || !fields[0].ends_with(':') {
                return None;
            }
            Some(SocketEntry {
                protocol,
                local_port: parse_hex_port(fields[1])?,
                remote_port: parse_hex_port(fields[2])?,
                inode: fields[9].parse().ok()?,
            })
        })
        .filter(|entry| entry.inode != 0)
        .collect()
}

fn parse_hex_port(field: &str) -> Option<u16> {
    let (_, port) = field.rsplit_once(':')?;
    u16::from_str_radix(port, 16).ok()
}

/// 从包帧中提取 TCP/UDP 端口；支持 Ethernet、单层 VLAN、IPv4 与 IPv6。
pub fn parse_packet(frame: &[u8]) -> Option<PacketFlow> {
    if frame.len() < 14 {
        return None;
    }
    let bytes = frame.len() as u64;
    let mut offset = 12;
    let mut ethertype = u16::from_be_bytes([frame[offset], frame[offset + 1]]);
    offset += 2;
    while ethertype == 0x8100 || ethertype == 0x88a8 {
        let header = frame.get(offset..offset + 4)?;
        ethertype = u16::from_be_bytes([header[2], header[3]]);
        offset += 4;
    }
    match ethertype {
        0x0800 => parse_ipv4(frame.get(offset..)?, bytes),
        0x86dd => parse_ipv6(frame.get(offset..)?, bytes),
        _ => None,
    }
}

fn parse_ipv4(header: &[u8], bytes: u64) -> Option<PacketFlow> {
    if header.len() < 20 || header[0] >> 4 != 4 {
        return None;
    }
    let ihl = usize::from(header[0] & 0x0f) * 4;
    if ihl < 20 || header.len() < ihl {
        return None;
    }
    // 非首片没有完整端口；丢弃以免把流量记到错误进程。
    let fragment = u16::from_be_bytes([header[6], header[7]]);
    if fragment & 0x1fff != 0 {
        return None;
    }
    let protocol = match header[9] {
        6 => Protocol::Tcp,
        17 => Protocol::Udp,
        _ => return None,
    };
    let ports = header.get(ihl..ihl + 4)?;
    Some(PacketFlow {
        protocol,
        src_port: u16::from_be_bytes([ports[0], ports[1]]),
        dst_port: u16::from_be_bytes([ports[2], ports[3]]),
        bytes,
    })
}

fn parse_ipv6(header: &[u8], bytes: u64) -> Option<PacketFlow> {
    if header.len() < 44 || header[0] >> 4 != 6 {
        return None;
    }
    // 仅处理无扩展头的 TCP/UDP；其余保守地归入 unattributed。
    let protocol = match header[6] {
        6 => Protocol::Tcp,
        17 => Protocol::Udp,
        _ => return None,
    };
    Some(PacketFlow {
        protocol,
        src_port: u16::from_be_bytes([header[40], header[41]]),
        dst_port: u16::from_be_bytes([header[42], header[43]]),
        bytes,
    })
}

/// 本地端口到 inode 的索引；收到/发出按端口方向判定。
#[derive(Debug, Clone, Default)]
pub struct PortIndex {
    by_port: HashMap<(Protocol, u16), u64>,
}

impl PortIndex {
    pub fn build(sockets: &[SocketEntry]) -> Self {
        let mut by_port = HashMap::new();
        for socket in sockets {
            if socket.local_port != 0 {
                by_port.insert((socket.protocol, socket.local_port), socket.inode);
            }
        }
        Self { by_port }
    }

    pub fn direction(&self, flow: &PacketFlow) -> Option<(Direction, u64)> {
        if let Some(&inode) = self.by_port.get(&(flow.protocol, flow.dst_port)) {
            return Some((Direction::Rx, inode));
        }
        self.by_port
            .get(&(flow.protocol, flow.src_port))
            .map(|&inode| (Direction::Tx, inode))
    }

    /// 索引中的「协议 × 本地端口」条目数。
    pub fn len(&self) -> usize {
        self.by_port.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_port.is_empty()
    }

    /// 索引中全部 socket inode，用于检查 inode→PID 映射的覆盖率。
    pub fn inodes(&self) -> impl Iterator<Item = u64> + '_ {
        self.by_port.values().copied()
    }
}

pub fn parse_socket_link(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// 一次 `/proc/<pid>/fd` 扫描的结果。
#[derive(Debug, Default)]
pub struct InodeScan {
    pub inode_pid: HashMap<u64, u32>,
    /// 因权限不足无法读取 fd 目录的进程数；这类进程的流量都无法归属。
    pub denied: usize,
}

/// 扫描 `/proc/<pid>/fd` 建立 inode→PID 映射，并统计无权读取的进程。
pub fn scan_inode_pids_detailed(proc_root: &Path) -> InodeScan {
    let mut scan = InodeScan::default();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return scan;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let fds = match fs::read_dir(entry.path().join("fd")) {
            Ok(fds) => fds,
            // 进程刚退出时目录会消失，不算权限问题。
            Err(error) => {
                if error.kind() == std::io::ErrorKind::PermissionDenied {
                    scan.denied += 1;
                }
                continue;
            }
        };
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            if let Some(inode) = parse_socket_link(&link.to_string_lossy()) {
                scan.inode_pid.insert(inode, pid);
            }
        }
    }
    scan
}

/// 扫描 `/proc/<pid>/fd` 建立 inode→PID 映射（短周期刷新）。
pub fn scan_inode_pids(proc_root: &Path) -> HashMap<u64, u32> {
    scan_inode_pids_detailed(proc_root).inode_pid
}

/// 读取进程 UID、comm 与 starttime；starttime 用于识别 PID 重用。
pub fn read_process_meta(proc_root: &Path, pid: u32) -> Option<ProcessMeta> {
    let dir = proc_root.join(pid.to_string());
    let status = fs::read_to_string(dir.join("status")).ok()?;
    let uid = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let stat = fs::read_to_string(dir.join("stat")).ok()?;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat[open + 1..close].to_owned();
    let start_time = stat[close + 1..].split_whitespace().nth(19)?.parse().ok()?;
    Some(ProcessMeta {
        pid,
        name,
        uid,
        start_time,
    })
}

/// 读取可执行文件路径；进程已退出或无权读取时返回 `None`。
pub fn read_process_exe(proc_root: &Path, pid: u32) -> Option<String> {
    fs::read_link(proc_root.join(pid.to_string()).join("exe"))
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
}

/// 回环网卡的序号集合；sysfs 不可读时返回空集合。
///
/// 每个网卡目录下的 `ifindex` 是序号，`flags` 是十六进制的接口标志，
/// bit 3（`IFF_LOOPBACK`，0x8）标记回环。
pub fn loopback_indices(net_root: &Path) -> HashSet<u32> {
    let mut result = HashSet::new();
    let Ok(entries) = fs::read_dir(net_root) else {
        return result;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let (Ok(index), Ok(flags)) = (
            fs::read_to_string(dir.join("ifindex")),
            fs::read_to_string(dir.join("flags")),
        ) else {
            continue;
        };
        let Some(index) = index.trim().parse().ok() else {
            continue;
        };
        let hex = flags.trim().trim_start_matches("0x");
        if u32::from_str_radix(hex, 16).is_ok_and(|value| value & 0x8 != 0) {
            result.insert(index);
        }
    }
    result
}

/// 内核/helper 计数器可能 reset；倒退时返回 `None`，只重建基线。
pub fn counter_delta(previous: u64, current: u64) -> Option<u64> {
    current.checked_sub(previous)
}

#[derive(Debug, Clone)]
struct Tracked {
    start_time: u64,
    name: String,
    uid: u32,
    rx_total: u64,
    tx_total: u64,
}

/// 把每周期字节增量转换为 bps 与累计值；进程退出即删除，PID 重用则清零。
pub struct RateTracker {
    last: Instant,
    entries: HashMap<u32, Tracked>,
}

impl RateTracker {
    pub fn new(now: Instant) -> Self {
        Self {
            last: now,
            entries: HashMap::new(),
        }
    }

    pub fn tick(&mut self, now: Instant, deltas: &[(ProcessMeta, u64, u64)]) -> Vec<TaggedSample> {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        let elapsed = elapsed.max(1e-9);
        let mut seen = HashSet::new();
        let mut samples = Vec::with_capacity(deltas.len());
        for (meta, rx_delta, tx_delta) in deltas {
            seen.insert(meta.pid);
            let tracked = self.entries.entry(meta.pid).or_insert_with(|| Tracked {
                start_time: meta.start_time,
                name: meta.name.clone(),
                uid: meta.uid,
                rx_total: 0,
                tx_total: 0,
            });
            if tracked.start_time != meta.start_time {
                *tracked = Tracked {
                    start_time: meta.start_time,
                    name: meta.name.clone(),
                    uid: meta.uid,
                    rx_total: 0,
                    tx_total: 0,
                };
            }
            tracked.name.clone_from(&meta.name);
            tracked.uid = meta.uid;
            tracked.rx_total = tracked.rx_total.saturating_add(*rx_delta);
            tracked.tx_total = tracked.tx_total.saturating_add(*tx_delta);
            samples.push(TaggedSample {
                uid: meta.uid,
                sample: ProcessTrafficSample {
                    pid: meta.pid,
                    name: meta.name.clone(),
                    rx_bps: to_bps(*rx_delta, elapsed),
                    tx_bps: to_bps(*tx_delta, elapsed),
                    rx_total: tracked.rx_total,
                    tx_total: tracked.tx_total,
                },
            });
        }
        self.entries.retain(|pid, _| seen.contains(pid));
        self.last = now;
        samples.sort_by(|left, right| {
            let left_total = left.sample.rx_bps + left.sample.tx_bps;
            let right_total = right.sample.rx_bps + right.sample.tx_bps;
            right_total
                .cmp(&left_total)
                .then_with(|| left.sample.pid.cmp(&right.sample.pid))
        });
        samples
    }
}

fn to_bps(bytes: u64, seconds: f64) -> u64 {
    (bytes as f64 / seconds) as u64
}

/// 只保留调用者 UID 的进程；root（uid 0）可取全部。
pub fn filter_by_uid(samples: Vec<TaggedSample>, caller_uid: u32) -> Vec<ProcessTrafficSample> {
    samples
        .into_iter()
        .filter(|tagged| caller_uid == 0 || tagged.uid == caller_uid)
        .map(|tagged| tagged.sample)
        .collect()
}

/// 「进程 × 网卡」的累计计数器；进程存活期间只增不减，供守护进程做每日累计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CounterRow {
    pub pid: u32,
    pub start_time: u64,
    pub name: String,
    /// 可执行文件路径；读取失败时为空字符串。
    pub exe: String,
    pub uid: u32,
    pub ifindex: u32,
    pub rx_total: u64,
    pub tx_total: u64,
}

impl CounterRow {
    fn new(proc_root: &Path, meta: &ProcessMeta, ifindex: u32) -> Self {
        Self {
            pid: meta.pid,
            start_time: meta.start_time,
            name: meta.name.clone(),
            exe: read_process_exe(proc_root, meta.pid).unwrap_or_default(),
            uid: meta.uid,
            ifindex,
            rx_total: 0,
            tx_total: 0,
        }
    }
}

/// AF_PACKET 聚合器：帧归属、周期差分与总量维护。
///
/// `ingest` 按「进程 × 网卡」暂存字节；`refresh`/`settle` 把暂存字节并入
/// 当前速率（`RateTracker`）与累计计数器（`counter_rows`）。
pub struct Aggregator {
    proc_root: PathBuf,
    net_root: PathBuf,
    tracker: RateTracker,
    port_index: PortIndex,
    inode_pid: HashMap<u64, u32>,
    pending: HashMap<(u32, u32), (u64, u64)>,
    counters: HashMap<(u32, u32), CounterRow>,
    last_tables: Instant,
    refresh_interval: Duration,
    unattributed: u64,
    /// 收到的帧数（含回环之外的全部帧），用于确认抓包在工作。
    frames: u64,
    /// 最近一次扫描中无权读取 fd 目录的进程数。
    fd_scan_denied: usize,
    /// 成功解析出 TCP/UDP 端口的帧数。
    parsed_frames: u64,
    /// 端口在本地 socket 表中命中的帧数。
    port_matched_frames: u64,
    /// socket inode 已对应到 PID 的帧数。
    inode_matched_frames: u64,
}

/// 归属链路各环节的计数，供排查「没有可归属到应用的流量」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AttributionStats {
    /// 抓到的帧数。
    pub frames: u64,
    /// 无法归属到进程的字节数。
    pub unattributed_bytes: u64,
    /// `/proc/net` 中的 socket 条目数。
    pub sockets: usize,
    /// 已建立映射的 socket inode 数。
    pub inode_pids: usize,
    /// 无权读取 fd 目录的进程数。
    pub fd_scan_denied: usize,
    /// 成功解析出 TCP/UDP 端口的帧数。
    pub parsed_frames: u64,
    /// 端口在本地 socket 表中命中的帧数。
    pub port_matched_frames: u64,
    /// socket inode 已对应到 PID 的帧数。
    pub inode_matched_frames: u64,
    /// 端口索引中的 socket inode 有多少已对应到 PID。
    pub socket_inodes_mapped: usize,
}

impl Aggregator {
    pub fn new(proc_root: PathBuf, now: Instant) -> Self {
        let net_root = proc_root.join("net");
        Self::with_refresh(proc_root, net_root, now, REFRESH_INTERVAL)
    }

    pub fn with_refresh(
        proc_root: PathBuf,
        net_root: PathBuf,
        now: Instant,
        refresh_interval: Duration,
    ) -> Self {
        let mut aggregator = Self {
            proc_root,
            net_root,
            tracker: RateTracker::new(now),
            port_index: PortIndex::default(),
            inode_pid: HashMap::new(),
            pending: HashMap::new(),
            counters: HashMap::new(),
            last_tables: now,
            refresh_interval,
            unattributed: 0,
            frames: 0,
            fd_scan_denied: 0,
            parsed_frames: 0,
            port_matched_frames: 0,
            inode_matched_frames: 0,
        };
        aggregator.reload_tables();
        aggregator
    }

    fn reload_tables(&mut self) {
        let mut sockets = Vec::new();
        for (name, protocol) in [
            ("tcp", Protocol::Tcp),
            ("tcp6", Protocol::Tcp),
            ("udp", Protocol::Udp),
            ("udp6", Protocol::Udp),
        ] {
            if let Ok(text) = fs::read_to_string(self.net_root.join(name)) {
                sockets.extend(parse_proc_net(&text, protocol));
            }
        }
        self.port_index = PortIndex::build(&sockets);
        let scan = scan_inode_pids_detailed(&self.proc_root);
        self.inode_pid = scan.inode_pid;
        self.fd_scan_denied = scan.denied;
    }

    /// 喂入一帧；无法归属的字节单独累计，绝不分配给随机 PID。
    pub fn ingest(&mut self, frame: &[u8], now: Instant) {
        self.ingest_on(frame, 0, now);
    }

    /// 喂入带网卡序号的一帧；序号 0 表示未知网卡。
    pub fn ingest_on(&mut self, frame: &[u8], ifindex: u32, now: Instant) {
        self.frames += 1;
        if now.saturating_duration_since(self.last_tables) >= self.refresh_interval {
            self.reload_tables();
            self.last_tables = now;
        }
        let Some(flow) = parse_packet(frame) else {
            self.unattributed += frame.len() as u64;
            return;
        };
        self.parsed_frames += 1;
        let Some((direction, inode)) = self.port_index.direction(&flow) else {
            self.unattributed += flow.bytes;
            return;
        };
        self.port_matched_frames += 1;
        let Some(&pid) = self.inode_pid.get(&inode) else {
            self.unattributed += flow.bytes;
            return;
        };
        self.inode_matched_frames += 1;
        let entry = self.pending.entry((pid, ifindex)).or_insert((0, 0));
        match direction {
            Direction::Rx => entry.0 = entry.0.saturating_add(flow.bytes),
            Direction::Tx => entry.1 = entry.1.saturating_add(flow.bytes),
        }
    }

    /// 刷新映射表，把暂存字节并入累计计数器；返回仍存活进程的跨网卡合计增量。
    ///
    /// 返回值只包含「本周期有流量或仍持有 socket」的进程，供速率计算使用。
    fn settle(&mut self, now: Instant) -> Vec<(ProcessMeta, u64, u64)> {
        if now.saturating_duration_since(self.last_tables) >= self.refresh_interval {
            self.reload_tables();
            self.last_tables = now;
        }
        let mut socket_pids: HashSet<u32> = self.pending.keys().map(|key| key.0).collect();
        socket_pids.extend(self.inode_pid.values().copied());
        let mut all_pids = socket_pids.clone();
        all_pids.extend(self.counters.keys().map(|key| key.0));
        let mut alive = HashSet::new();
        let mut deltas = Vec::with_capacity(socket_pids.len());
        for pid in all_pids {
            let Some(meta) = read_process_meta(&self.proc_root, pid) else {
                continue;
            };
            alive.insert(pid);
            let keys: Vec<(u32, u32)> = self
                .pending
                .keys()
                .filter(|key| key.0 == pid)
                .copied()
                .collect();
            let mut rx = 0u64;
            let mut tx = 0u64;
            for key in keys {
                let Some((delta_rx, delta_tx)) = self.pending.remove(&key) else {
                    continue;
                };
                self.add_counter(&meta, key.1, delta_rx, delta_tx);
                rx = rx.saturating_add(delta_rx);
                tx = tx.saturating_add(delta_tx);
            }
            if socket_pids.contains(&pid) {
                deltas.push((meta, rx, tx));
            }
        }
        self.pending.clear();
        self.counters.retain(|key, _| alive.contains(&key.0));
        deltas
    }

    fn add_counter(&mut self, meta: &ProcessMeta, ifindex: u32, rx: u64, tx: u64) {
        let key = (meta.pid, ifindex);
        let entry = self
            .counters
            .entry(key)
            .or_insert_with(|| CounterRow::new(&self.proc_root, meta, ifindex));
        // PID 被复用：视为新进程，从 0 重新累计。
        if entry.start_time != meta.start_time {
            *entry = CounterRow::new(&self.proc_root, meta, ifindex);
        }
        entry.name.clone_from(&meta.name);
        entry.uid = meta.uid;
        entry.rx_total = entry.rx_total.saturating_add(rx);
        entry.tx_total = entry.tx_total.saturating_add(tx);
    }

    /// 产出本周期样本；仅包含当前仍存活且仍持有 socket 的进程。
    pub fn refresh(&mut self, now: Instant) -> Vec<TaggedSample> {
        let deltas = self.settle(now);
        self.tracker.tick(now, &deltas)
    }

    /// 只把暂存字节并入累计计数器，不改动速率状态。
    pub fn settle_counters(&mut self, now: Instant) {
        let _ = self.settle(now);
    }

    /// 全部进程的累计计数器，按进程号与网卡序号排序。
    pub fn counter_rows(&self) -> Vec<CounterRow> {
        let mut rows: Vec<CounterRow> = self.counters.values().cloned().collect();
        rows.sort_by(|left, right| {
            left.pid
                .cmp(&right.pid)
                .then_with(|| left.ifindex.cmp(&right.ifindex))
        });
        rows
    }

    pub fn unattributed_bytes(&self) -> u64 {
        self.unattributed
    }

    /// 归属链路各环节的计数。
    pub fn stats(&self) -> AttributionStats {
        AttributionStats {
            frames: self.frames,
            unattributed_bytes: self.unattributed,
            sockets: self.port_index.len(),
            inode_pids: self.inode_pid.len(),
            fd_scan_denied: self.fd_scan_denied,
            parsed_frames: self.parsed_frames,
            port_matched_frames: self.port_matched_frames,
            inode_matched_frames: self.inode_matched_frames,
            socket_inodes_mapped: self
                .port_index
                .inodes()
                .filter(|inode| self.inode_pid.contains_key(inode))
                .count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const TCP_FIXTURE: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0000000000000000 100 0 0 10 0\n";

    fn ethernet_tcp(src_port: u16, dst_port: u16, payload: usize) -> Vec<u8> {
        let mut frame = vec![0u8; 14 + 20 + 20 + payload];
        frame[12..14].copy_from_slice(&[0x08, 0x00]);
        frame[14] = 0x45;
        frame[23] = 6;
        frame[34..36].copy_from_slice(&src_port.to_be_bytes());
        frame[36..38].copy_from_slice(&dst_port.to_be_bytes());
        frame
    }

    fn fixture_process(root: &Path, pid: u32, name: &str, uid: u32, inode: u64) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(dir.join("fd")).unwrap();
        fs::write(
            dir.join("status"),
            format!("Name:\t{name}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
        )
        .unwrap();
        let stat = format!("{pid} ({name}) S{} 424242 22 1", " 1".repeat(18));
        fs::write(dir.join("stat"), stat).unwrap();
        symlink(format!("socket:[{inode}]"), dir.join("fd").join("3")).unwrap();
    }

    fn fixture_net(root: &Path) {
        fs::create_dir_all(root.join("net")).unwrap();
        fs::write(root.join("net/tcp"), TCP_FIXTURE).unwrap();
    }

    #[test]
    fn proc_net_and_socket_links_are_parsed() {
        let sockets = parse_proc_net(TCP_FIXTURE, Protocol::Tcp);
        assert_eq!(
            sockets,
            vec![SocketEntry {
                protocol: Protocol::Tcp,
                local_port: 8080,
                remote_port: 0,
                inode: 4242,
            }]
        );
        assert_eq!(parse_socket_link("socket:[4242]"), Some(4242));
        assert_eq!(parse_socket_link("pipe:[1]"), None);
    }

    #[test]
    fn packet_parser_handles_vlan_ipv4_and_ipv6() {
        let frame = ethernet_tcp(50000, 8080, 10);
        let flow = parse_packet(&frame).unwrap();
        assert_eq!(flow.protocol, Protocol::Tcp);
        assert_eq!(flow.src_port, 50000);
        assert_eq!(flow.dst_port, 8080);
        assert_eq!(flow.bytes, frame.len() as u64);

        let mut vlan = vec![0u8; 18];
        vlan[12..14].copy_from_slice(&[0x81, 0x00]);
        vlan[16..18].copy_from_slice(&[0x08, 0x00]);
        vlan.extend_from_slice(&frame[14..]);
        assert_eq!(parse_packet(&vlan).unwrap().dst_port, 8080);

        let mut ipv6 = vec![0u8; 14 + 40 + 4];
        ipv6[12..14].copy_from_slice(&[0x86, 0xdd]);
        ipv6[14] = 0x60;
        ipv6[20] = 17;
        ipv6[54..56].copy_from_slice(&5353u16.to_be_bytes());
        ipv6[56..58].copy_from_slice(&1000u16.to_be_bytes());
        let flow = parse_packet(&ipv6).unwrap();
        assert_eq!(flow.protocol, Protocol::Udp);
        assert_eq!(flow.dst_port, 1000);

        assert!(parse_packet(&[0u8; 10]).is_none());
    }

    #[test]
    fn port_index_maps_rx_and_tx_to_the_same_inode() {
        let index = PortIndex::build(&[SocketEntry {
            protocol: Protocol::Tcp,
            local_port: 8080,
            remote_port: 0,
            inode: 4242,
        }]);
        let rx = PacketFlow {
            protocol: Protocol::Tcp,
            src_port: 50000,
            dst_port: 8080,
            bytes: 10,
        };
        let tx = PacketFlow {
            protocol: Protocol::Tcp,
            src_port: 8080,
            dst_port: 50000,
            bytes: 10,
        };
        assert_eq!(index.direction(&rx), Some((Direction::Rx, 4242)));
        assert_eq!(index.direction(&tx), Some((Direction::Tx, 4242)));
    }

    #[test]
    fn process_meta_reads_uid_name_and_start_time() {
        let dir = tempfile::tempdir().unwrap();
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        let meta = read_process_meta(dir.path(), 123).unwrap();
        assert_eq!(meta.name, "demo");
        assert_eq!(meta.uid, 1000);
        assert_eq!(meta.start_time, 424242);
        assert!(read_process_meta(dir.path(), 999).is_none());
    }

    #[test]
    fn rate_tracker_reports_deltas_drops_exited_and_resets_reused_pids() {
        let base = Instant::now();
        let mut tracker = RateTracker::new(base);
        let meta = ProcessMeta {
            pid: 7,
            name: "demo".into(),
            uid: 1000,
            start_time: 100,
        };
        let first = tracker.tick(base + Duration::from_secs(2), &[(meta.clone(), 2048, 1024)]);
        assert_eq!(first[0].sample.rx_bps, 1024);
        assert_eq!(first[0].sample.tx_bps, 512);
        assert_eq!(first[0].sample.rx_total, 2048);

        let reused = ProcessMeta {
            start_time: 200,
            ..meta.clone()
        };
        let second = tracker.tick(base + Duration::from_secs(4), &[(reused, 100, 0)]);
        assert_eq!(
            second[0].sample.rx_total, 100,
            "PID reuse must reset totals"
        );

        let third = tracker.tick(base + Duration::from_secs(6), &[]);
        assert!(third.is_empty(), "exited processes must be removed");
    }

    #[test]
    fn counter_reset_is_not_reported_as_traffic() {
        assert_eq!(counter_delta(100, 160), Some(60));
        assert_eq!(counter_delta(160, 10), None);
    }

    #[test]
    fn uid_filter_hides_other_users_and_root_sees_all() {
        let samples = vec![
            TaggedSample {
                uid: 1000,
                sample: ProcessTrafficSample {
                    pid: 1,
                    name: "mine".into(),
                    rx_bps: 1,
                    tx_bps: 1,
                    rx_total: 1,
                    tx_total: 1,
                },
            },
            TaggedSample {
                uid: 1001,
                sample: ProcessTrafficSample {
                    pid: 2,
                    name: "other".into(),
                    rx_bps: 1,
                    tx_bps: 1,
                    rx_total: 1,
                    tx_total: 1,
                },
            },
        ];
        let mine = filter_by_uid(samples.clone(), 1000);
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].pid, 1);
        assert_eq!(filter_by_uid(samples, 0).len(), 2);
    }

    #[test]
    fn aggregator_attributes_frames_to_the_socket_owner() {
        let dir = tempfile::tempdir().unwrap();
        fixture_net(dir.path());
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        let base = Instant::now();
        let mut aggregator = Aggregator::with_refresh(
            dir.path().into(),
            dir.path().join("net"),
            base,
            REFRESH_INTERVAL,
        );

        let rx = ethernet_tcp(50000, 8080, 10);
        aggregator.ingest(&rx, base);
        let samples = aggregator.refresh(base + Duration::from_secs(2));
        let sample = samples
            .iter()
            .find(|tagged| tagged.sample.pid == 123)
            .expect("socket owner should be attributed");
        assert_eq!(sample.sample.rx_bps, rx.len() as u64 / 2);
        assert_eq!(sample.sample.tx_bps, 0);
        assert_eq!(
            aggregator.unattributed_bytes(),
            0,
            "fixture frames must all be attributed"
        );
        let stats = aggregator.stats();
        assert_eq!(stats.frames, 1);
        assert_eq!(stats.sockets, 1);
        assert_eq!(stats.inode_pids, 1);
        assert_eq!(stats.fd_scan_denied, 0);
        assert_eq!(stats.parsed_frames, 1);
        assert_eq!(stats.port_matched_frames, 1);
        assert_eq!(stats.inode_matched_frames, 1);
        assert_eq!(stats.socket_inodes_mapped, 1);

        let unknown = ethernet_tcp(50000, 9999, 10);
        aggregator.ingest(&unknown, base + Duration::from_secs(2));
        assert_eq!(
            aggregator.unattributed_bytes(),
            unknown.len() as u64,
            "unmatched ports must not be assigned to a random PID"
        );
    }

    #[test]
    fn inode_scan_counts_processes_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        fixture_process(dir.path(), 456, "hidden", 1001, 4243);
        let hidden_fd = dir.path().join("456").join("fd");
        let mut permissions = fs::metadata(&hidden_fd).unwrap().permissions();
        let original = permissions.mode();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o000);
        fs::set_permissions(&hidden_fd, permissions.clone()).unwrap();
        // 测试以 root 运行时不受权限位影响。
        let unreadable = fs::read_dir(&hidden_fd).is_err();

        let scan = scan_inode_pids_detailed(dir.path());
        // 恢复权限，保证临时目录能被清理。
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, original);
        fs::set_permissions(&hidden_fd, permissions).unwrap();

        assert_eq!(scan.inode_pid, HashMap::from([(4242, 123)]));
        assert_eq!(scan.denied, usize::from(unreadable));
    }

    fn counter(aggregator: &Aggregator, ifindex: u32) -> Option<CounterRow> {
        aggregator
            .counter_rows()
            .into_iter()
            .find(|row| row.ifindex == ifindex)
    }

    #[test]
    fn counters_accumulate_per_interface_and_survive_idle_refreshes() {
        let dir = tempfile::tempdir().unwrap();
        fixture_net(dir.path());
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        let base = Instant::now();
        let mut aggregator = Aggregator::with_refresh(
            dir.path().into(),
            dir.path().join("net"),
            base,
            REFRESH_INTERVAL,
        );

        let rx = ethernet_tcp(50000, 8080, 10);
        aggregator.ingest_on(&rx, 2, base);
        aggregator.settle_counters(base + Duration::from_secs(1));
        let tx = ethernet_tcp(8080, 50000, 20);
        aggregator.ingest_on(&tx, 3, base + Duration::from_secs(1));
        aggregator.settle_counters(base + Duration::from_secs(2));

        let wifi = counter(&aggregator, 2).expect("packets on interface 2 are counted");
        assert_eq!(wifi.pid, 123);
        assert_eq!(wifi.uid, 1000);
        assert_eq!(wifi.name, "demo");
        assert_eq!(wifi.rx_total, rx.len() as u64);
        assert_eq!(wifi.tx_total, 0);
        let other = counter(&aggregator, 3).expect("packets on interface 3 are counted");
        assert_eq!(other.rx_total, 0);
        assert_eq!(other.tx_total, tx.len() as u64);

        // 没有流量的轮次不能清空累计值；仍存活的进程继续保留。
        aggregator.settle_counters(base + Duration::from_secs(3));
        aggregator.refresh(base + Duration::from_secs(4));
        assert_eq!(counter(&aggregator, 2).unwrap().rx_total, rx.len() as u64);
        assert_eq!(counter(&aggregator, 3).unwrap().tx_total, tx.len() as u64);
    }

    #[test]
    fn counter_reset_on_pid_reuse_and_removal_on_exit() {
        let dir = tempfile::tempdir().unwrap();
        fixture_net(dir.path());
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        let base = Instant::now();
        let mut aggregator = Aggregator::with_refresh(
            dir.path().into(),
            dir.path().join("net"),
            base,
            REFRESH_INTERVAL,
        );
        let frame = ethernet_tcp(50000, 8080, 10);
        aggregator.ingest_on(&frame, 2, base);
        aggregator.settle_counters(base + Duration::from_secs(1));
        assert_eq!(
            counter(&aggregator, 2).unwrap().rx_total,
            frame.len() as u64
        );

        // 同一 PID 换了启动时间：视为新进程，从 0 重新累计。
        let stat = format!("123 (demo) S{} 777777 22 1{}", " 1".repeat(18), "");
        fs::write(dir.path().join("123/stat"), stat).unwrap();
        aggregator.ingest_on(&frame, 2, base + Duration::from_secs(2));
        aggregator.settle_counters(base + Duration::from_secs(3));
        let row = counter(&aggregator, 2).unwrap();
        assert_eq!(row.start_time, 777777);
        assert_eq!(row.rx_total, frame.len() as u64);

        // 进程退出后不再出现在累计计数器里。
        fs::remove_dir_all(dir.path().join("123")).unwrap();
        aggregator.settle_counters(base + Duration::from_secs(4));
        assert!(aggregator.counter_rows().is_empty());
    }

    #[test]
    fn refresh_feeds_rates_and_counters_from_the_same_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fixture_net(dir.path());
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        let base = Instant::now();
        let mut aggregator = Aggregator::with_refresh(
            dir.path().into(),
            dir.path().join("net"),
            base,
            REFRESH_INTERVAL,
        );
        let frame = ethernet_tcp(50000, 8080, 10);
        aggregator.ingest_on(&frame, 2, base);
        let samples = aggregator.refresh(base + Duration::from_secs(2));
        assert_eq!(samples[0].sample.rx_bps, frame.len() as u64 / 2);
        assert_eq!(
            counter(&aggregator, 2).unwrap().rx_total,
            frame.len() as u64
        );
    }

    #[test]
    fn loopback_indices_follow_sysfs_flags() {
        let dir = tempfile::tempdir().unwrap();
        for (name, index, flags) in [("lo", 1, "0x9\n"), ("eth0", 2, "0x1003\n")] {
            let nic = dir.path().join(name);
            fs::create_dir_all(&nic).unwrap();
            fs::write(nic.join("ifindex"), index.to_string()).unwrap();
            fs::write(nic.join("flags"), flags).unwrap();
        }
        assert_eq!(loopback_indices(dir.path()), HashSet::from([1]));
        assert!(loopback_indices(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn process_exe_is_read_from_proc() {
        let dir = tempfile::tempdir().unwrap();
        fixture_process(dir.path(), 123, "demo", 1000, 4242);
        assert_eq!(read_process_exe(dir.path(), 123), None);
        symlink("/opt/demo/bin/demo", dir.path().join("123/exe")).unwrap();
        assert_eq!(
            read_process_exe(dir.path(), 123).as_deref(),
            Some("/opt/demo/bin/demo")
        );
    }
}
