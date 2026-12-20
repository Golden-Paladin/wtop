//! Data collection. `Collector` owns the OS handles and runs on a worker thread; it gathers a
//! sample without holding the lock, then commits it to `Shared`, which the UI draws from.

use crate::sensors::{
    list_gpu_adapters, read_coretemp, read_hwinfo, select_cpu_temps, short_gpu_name, CoreTopology, CpuTemps, HwMon,
    Nvml,
};
use crate::win::*;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HIST: usize = 1200;
const EPOCH_DIFF: f64 = 11_644_473_600.0; // seconds between 1601-01-01 and 1970-01-01

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub user: String,
    pub threads: u32,
    pub mem: u64,
    pub mem_pct: f64,
    pub cpu: f64,
    pub ctime: f64,
    pub suspended: bool,
}

pub struct Gpu {
    pub name: String,
    pub short: String,
    pub luid: String,
    pub kmt: Option<u32>,
    /// built-in graphics: less than 1 GiB of dedicated VRAM (a carve-out of system memory)
    pub integrated: bool,
    pub util: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub temp: Option<f64>,
    pub hist: VecDeque<f64>,
}

#[derive(Default)]
pub struct Detail {
    pub pid: u32,
    pub name: String,
    pub dead: bool,
    pub status: String,
    pub exe: String,
    pub cmd: String,
    pub user: String,
    pub cpu: f64,
    pub mem: u64,
    pub mem_pct: f64,
    pub threads: u32,
    pub ctime: f64,
    pub prio: Option<String>,
    pub parent: String,
    pub hist: VecDeque<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: f64,
    pub plugged: bool,
    pub charging: bool,
    pub discharging: bool,
    pub rate_w: Option<f64>,
    pub rem_wh: Option<f64>,
    pub full_wh: Option<f64>,
    pub design_wh: Option<f64>,
    pub health_pct: Option<f64>,
    pub voltage_v: Option<f64>,
    pub cycles: Option<u32>,
    pub time_left: Option<u32>,
    pub temp_c: Option<f64>,
}

pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub used: u64,
    pub percent: f64,
}

/// Everything the UI draws. Guarded by one mutex.
pub struct Shared {
    pub ncpu: usize,
    pub nphys: usize,
    pub core_map: Vec<usize>,
    pub cpu_name: String,
    pub boot: f64,
    pub cpu_hist: VecDeque<f64>,
    pub core_hist: Vec<VecDeque<f64>>,
    pub cores: Vec<f64>,
    pub cpu_total: f64,
    pub freq_mhz: Option<f64>,
    pub load: (f64, f64, f64),
    pub has_load: bool,
    pub battery: Option<Battery>,

    pub mem_total: u64,
    pub mem_avail: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub swap_pct: f64,

    pub disks: Vec<Disk>,
    pub disk_r: f64,
    pub disk_w: f64,

    pub nic_names: Vec<String>,
    pub nic_idx: usize,
    pub nic_want: Option<String>,
    pub net_prev: Option<(u64, u64)>,
    pub net_down: VecDeque<f64>,
    pub net_up: VecDeque<f64>,
    pub net_rate: (f64, f64),
    pub net_top: (f64, f64),
    pub net_total: (u64, u64),

    pub procs: Vec<Proc>,
    pub detail_pid: Option<u32>,
    pub detail: Option<Detail>,

    pub gpus: Vec<Gpu>,
    pub cpu_temp: Option<f64>,
    pub core_temps: HashMap<usize, f64>,

    // flags set by the UI
    pub per_core: bool,
    pub want_temps: bool,
}

impl Shared {
    pub fn nic(&self) -> String {
        self.nic_names[self.nic_idx % self.nic_names.len()].clone()
    }

    pub fn cycle_nic(&mut self, step: i32) {
        let n = self.nic_names.len() as i32;
        self.nic_idx = (self.nic_idx as i32 + step).rem_euclid(n) as usize;
        self.net_prev = None;
        self.net_down.clear();
        self.net_up.clear();
        self.net_top = (0.0, 0.0);
        self.net_rate = (0.0, 0.0);
    }

    fn commit_net(&mut self, counters: &[(String, u64, u64)], dt: f64) {
        let mut nics: Vec<&(String, u64, u64)> =
            counters.iter().filter(|c| !c.0.to_lowercase().starts_with("loopback")).collect();
        nics.sort_by(|a, b| a.0.cmp(&b.0));
        let cur = self.nic();
        self.nic_names = std::iter::once("all".to_string()).chain(nics.iter().map(|c| c.0.clone())).collect();
        if let Some(i) = self.nic_names.iter().position(|n| *n == cur) {
            self.nic_idx = i;
        } else {
            self.nic_idx = 0;
            self.net_prev = None;
        }
        if let Some(want) = self.nic_want.take() {
            if let Some(i) = self.nic_names.iter().position(|n| *n == want) {
                self.nic_idx = i;
                self.cycle_nic(0);
            }
        }
        let (recv, sent) = if self.nic_idx == 0 {
            nics.iter().fold((0, 0), |a, c| (a.0 + c.1, a.1 + c.2))
        } else {
            let c = nics[self.nic_idx - 1];
            (c.1, c.2)
        };
        if let Some((pr, ps)) = self.net_prev {
            let down = ((recv as f64 - pr as f64) / dt).max(0.0);
            let up = ((sent as f64 - ps as f64) / dt).max(0.0);
            push(&mut self.net_down, down, HIST);
            push(&mut self.net_up, up, HIST);
            self.net_rate = (down, up);
            self.net_top.0 = self.net_top.0.max(down);
            self.net_top.1 = self.net_top.1.max(up);
        }
        self.net_prev = Some((recv, sent));
        self.net_total = (recv, sent);
    }
}

pub fn push(d: &mut VecDeque<f64>, v: f64, cap: usize) {
    if d.len() >= cap {
        d.pop_front();
    }
    d.push_back(v);
}

// ------------------------------------------------------------------------- //
//  Fast process snapshot: one NtQuerySystemInformation call for all processes
// ------------------------------------------------------------------------- //

struct RawProc {
    pid: u32,
    ppid: u32,
    name: String,
    threads: u32,
    cputime: u64,
    wset: u64,
    create: i64,
    suspended: bool,
}

struct NtSnap {
    buf: Vec<u64>,
}

impl NtSnap {
    /// All processes, plus the number of threads that are running or ready to run.
    fn query(&mut self) -> Option<(Vec<RawProc>, u32)> {
        const MISMATCH: i32 = 0xC000_0004u32 as i32;
        let mut ret = 0u32;
        let mut ok = false;
        for _ in 0..8 {
            let size = (self.buf.len() * 8) as u32;
            let st = unsafe { NtQuerySystemInformation(5, self.buf.as_mut_ptr() as *mut c_void, size, &mut ret) };
            if st == MISMATCH {
                let want = (size as usize * 2).max(ret as usize + 65536);
                self.buf = vec![0u64; want / 8];
                continue;
            }
            ok = st == 0;
            break;
        }
        if !ok {
            return None;
        }
        let base = self.buf.as_ptr() as *const u8;
        let base_addr = base as usize;
        let total = ret as usize;
        let mut out = Vec::with_capacity(512);
        let mut runnable = 0u32;
        let mut off = 0usize;
        unsafe {
            loop {
                if off + 256 > total {
                    break;
                }
                let p = base.add(off);
                let rd32 = |o: usize| *(p.add(o) as *const u32);
                let rd64 = |o: usize| *(p.add(o) as *const u64);
                let next = rd32(0) as usize;
                let nthreads = rd32(4);
                let create = rd64(32) as i64;
                let cputime = rd64(40) + rd64(48);
                let nlen = *(p.add(56) as *const u16) as usize;
                let nptr = rd64(64) as usize;
                let pid = rd64(80) as u32;
                let ppid = rd64(88) as u32;
                let wset = rd64(144);

                let name = if nptr != 0 && nlen != 0 && nptr >= base_addr && nptr + nlen <= base_addr + total {
                    String::from_utf16_lossy(std::slice::from_raw_parts(nptr as *const u16, nlen / 2))
                } else if pid == 0 {
                    "System Idle Process".to_string()
                } else {
                    String::new()
                };
                // suspended = every thread waiting with WaitReason Suspended
                let mut suspended = nthreads > 0;
                for t in 0..nthreads as usize {
                    let tp = 256 + t * 80;
                    if off + tp + 80 > total {
                        suspended = false;
                        break;
                    }
                    let state = rd32(tp + 68);
                    let reason = rd32(tp + 72);
                    if !(state == 5 && reason == 5) {
                        suspended = false;
                    }
                    // ThreadState: 1 Ready, 2 Running, 7 DeferredReady (the idle process doesn't count)
                    if pid != 0 && matches!(state, 1 | 2 | 7) {
                        runnable += 1;
                    }
                }
                out.push(RawProc { pid, ppid, name, threads: nthreads, cputime, wset, create, suspended });
                if next == 0 {
                    break;
                }
                off += next;
            }
        }
        Some((out, runnable))
    }
}

// ------------------------------------------------------------------------- //
//  Static system info
// ------------------------------------------------------------------------- //

fn cpu_name() -> String {
    let mut name = reg_read("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString")
        .map(|b| {
            let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            from_wide(&w)
        })
        .unwrap_or_else(|| "CPU".to_string());
    for junk in ["(R)", "(TM)", "(tm)", "(r)", " CPU", " Processor"] {
        name = name.replace(junk, "");
    }
    name = name.split('@').next().unwrap_or("").to_string();
    for tail in ["with Radeon Graphics", "w/ Radeon", "-Core"] {
        if let Some(i) = name.find(tail) {
            name.truncate(i);
        }
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn base_mhz() -> Option<f64> {
    let b = reg_read("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "~MHz")?;
    (b.len() >= 4).then(|| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64)
}

/// Per-core (busy, total) times in 100 ns units.
fn cpu_times() -> Vec<(u64, u64)> {
    let mut buf = vec![0u64; 6 * 256]; // 48 bytes per processor
    let mut ret = 0u32;
    let st = unsafe {
        NtQuerySystemInformation(8, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut ret)
    };
    if st != 0 {
        return Vec::new();
    }
    (0..ret as usize / 48)
        .map(|i| {
            let (idle, kernel, user) = (buf[i * 6], buf[i * 6 + 1], buf[i * 6 + 2]);
            let total = kernel + user;
            (total.saturating_sub(idle), total)
        })
        .collect()
}

#[derive(Default, Clone, Debug)]
struct SysBatteryState {
    ac_online: bool,
    present: bool,
    charging: bool,
    discharging: bool,
    max_cap: u32,
    rem_cap: u32,
    rate_mw: i32,
    est_time: u32,
}

#[derive(Default, Clone, Debug)]
struct BatIoctlAgg {
    count: usize,
    relative: bool,
    on_line: bool,
    charging: bool,
    discharging: bool,
    rem_mwh: u64,
    full_mwh: u64,
    design_mwh: u64,
    rate_mw: Option<i32>,
    voltage_v: Option<f64>,
    cycles: Option<u32>,
    est_time: Option<u32>,
    temp_c: Option<f64>,
}

fn query_system_battery_state() -> Option<SysBatteryState> {
    let mut buf = [0u8; 32];
    let st = unsafe { CallNtPowerInformation(5, null_mut(), 0, buf.as_mut_ptr() as *mut c_void, 32) };
    if st != 0 {
        return None;
    }
    Some(SysBatteryState {
        ac_online: buf[0] != 0,
        present: buf[1] != 0,
        charging: buf[2] != 0,
        discharging: buf[3] != 0,
        max_cap: u32::from_le_bytes(buf[8..12].try_into().unwrap()),
        rem_cap: u32::from_le_bytes(buf[12..16].try_into().unwrap()),
        rate_mw: i32::from_le_bytes(buf[16..20].try_into().unwrap()),
        est_time: u32::from_le_bytes(buf[20..24].try_into().unwrap()),
    })
}

fn list_battery_paths() -> Vec<Vec<u16>> {
    const GUID_BATTERY: GUID =
        GUID { a: 0x7263_1e54, b: 0x78A4, c: 0x11d0, d: [0xbc, 0xf7, 0x00, 0xaa, 0x00, 0xb7, 0xb3, 0x2a] };
    const DIGCF_PRESENT_INTERFACE: u32 = 0x12;
    let mut out = Vec::new();
    unsafe {
        let hdev = SetupDiGetClassDevsW(&GUID_BATTERY, null_mut(), null_mut(), DIGCF_PRESENT_INTERFACE);
        if hdev.is_null() || hdev == (-1isize as HANDLE) {
            return out;
        }
        let mut did = SP_DEVICE_INTERFACE_DATA {
            cb_size: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            interface_class_guid: GUID_BATTERY,
            flags: 0,
            reserved: 0,
        };
        for idx in 0..8u32 {
            if SetupDiEnumDeviceInterfaces(hdev, null_mut(), &GUID_BATTERY, idx, &mut did) == 0 {
                break;
            }
            let mut req = 0u32;
            SetupDiGetDeviceInterfaceDetailW(hdev, &mut did, null_mut(), 0, &mut req, null_mut());
            if req < 8 || req > 4096 {
                continue;
            }
            let mut buf = vec![0u8; req as usize];
            let cb_detail: u32 = if std::mem::size_of::<usize>() == 8 { 8 } else { 6 };
            buf[..4].copy_from_slice(&cb_detail.to_le_bytes());
            if SetupDiGetDeviceInterfaceDetailW(hdev, &mut did, buf.as_mut_ptr(), req, &mut req, null_mut()) != 0 {
                let wlen = (buf.len() - 4) / 2;
                let mut path: Vec<u16> = (0..wlen)
                    .map(|i| u16::from_le_bytes([buf[4 + i * 2], buf[4 + i * 2 + 1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                if !path.is_empty() {
                    path.push(0);
                    out.push(path);
                }
            }
        }
        SetupDiDestroyDeviceInfoList(hdev);
    }
    out
}

fn query_battery_ioctls(paths: &[Vec<u16>]) -> Option<BatIoctlAgg> {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_RW: u32 = 0x0001 | 0x0002;
    const OPEN_EXISTING: u32 = 3;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const IOCTL_QUERY_TAG: u32 = 0x0029_4040;
    const IOCTL_QUERY_INFO: u32 = 0x0029_4044;
    const IOCTL_QUERY_STATUS: u32 = 0x0029_404C;
    const CAP_RELATIVE: u32 = 0x4000_0000;
    const UNKNOWN_CAP: u32 = 0xFFFF_FFFF;
    const UNKNOWN_RATE: i32 = i32::MIN;

    let mut agg = BatIoctlAgg::default();
    let mut volt_sum = 0.0f64;
    let mut volt_cnt = 0usize;
    let mut temp_sum = 0.0f64;
    let mut temp_cnt = 0usize;
    let mut rate_sum = 0i64;
    let mut have_rate = false;

    for path in paths {
        let h = unsafe {
            CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_RW, null_mut(), OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL, null_mut())
        };
        if h.is_null() || h == (-1isize as HANDLE) {
            continue;
        }
        let _guard = Handle(h);
        let mut wait = 0u32;
        let mut tag = 0u32;
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(h, IOCTL_QUERY_TAG, &mut wait as *mut u32 as *const c_void, 4,
                            &mut tag as *mut u32 as *mut c_void, 4, &mut ret, null_mut())
        };
        if ok == 0 || tag == 0 {
            continue;
        }
        agg.count += 1;

        let mut bqi = [tag, 0u32, 0u32]; // BatteryInformation = 0
        let mut bi = [0u8; 36];
        if unsafe {
            DeviceIoControl(h, IOCTL_QUERY_INFO, bqi.as_ptr() as *const c_void, 12,
                            bi.as_mut_ptr() as *mut c_void, 36, &mut ret, null_mut())
        } != 0 && ret >= 36 {
            let caps = u32::from_le_bytes(bi[0..4].try_into().unwrap());
            let design = u32::from_le_bytes(bi[12..16].try_into().unwrap());
            let full = u32::from_le_bytes(bi[16..20].try_into().unwrap());
            let cycles = u32::from_le_bytes(bi[32..36].try_into().unwrap());
            if caps & CAP_RELATIVE != 0 {
                agg.relative = true;
            }
            if design != UNKNOWN_CAP && design > 0 {
                agg.design_mwh += design as u64;
            }
            if full != UNKNOWN_CAP && full > 0 {
                agg.full_mwh += full as u64;
            }
            if cycles > 0 {
                agg.cycles = Some(agg.cycles.unwrap_or(0).max(cycles));
            }
        }

        let mut bws = [tag, 0u32, 0u32, 0u32, 0u32];
        let mut bs = [0u8; 16];
        if unsafe {
            DeviceIoControl(h, IOCTL_QUERY_STATUS, bws.as_mut_ptr() as *const c_void, 20,
                            bs.as_mut_ptr() as *mut c_void, 16, &mut ret, null_mut())
        } != 0 && ret >= 16 {
            let pst = u32::from_le_bytes(bs[0..4].try_into().unwrap());
            let cap = u32::from_le_bytes(bs[4..8].try_into().unwrap());
            let volt = u32::from_le_bytes(bs[8..12].try_into().unwrap());
            let rate = i32::from_le_bytes(bs[12..16].try_into().unwrap());
            agg.on_line |= pst & 0x01 != 0;
            agg.discharging |= pst & 0x02 != 0;
            agg.charging |= pst & 0x04 != 0;
            if cap != UNKNOWN_CAP {
                agg.rem_mwh += cap as u64;
            }
            if volt != UNKNOWN_CAP && volt > 0 && volt < 100_000 {
                volt_sum += volt as f64 / 1000.0;
                volt_cnt += 1;
            }
            if rate != UNKNOWN_RATE {
                let signed = if pst & 0x04 != 0 {
                    rate.unsigned_abs() as i64
                } else if pst & 0x02 != 0 {
                    -(rate.unsigned_abs() as i64)
                } else {
                    rate as i64
                };
                rate_sum += signed;
                have_rate = true;
            }
        }

        bqi[1] = 2; // BatteryTemperature
        let mut temp_dk = 0u32;
        if unsafe {
            DeviceIoControl(h, IOCTL_QUERY_INFO, bqi.as_ptr() as *const c_void, 12,
                            &mut temp_dk as *mut u32 as *mut c_void, 4, &mut ret, null_mut())
        } != 0 && ret >= 4 && temp_dk > 2000 && temp_dk < 4500 {
            temp_sum += temp_dk as f64 / 10.0 - 273.15;
            temp_cnt += 1;
        }

        bqi[1] = 3; // BatteryEstimatedTime
        let mut est = 0u32;
        if unsafe {
            DeviceIoControl(h, IOCTL_QUERY_INFO, bqi.as_ptr() as *const c_void, 12,
                            &mut est as *mut u32 as *mut c_void, 4, &mut ret, null_mut())
        } != 0 && ret >= 4 && est != UNKNOWN_CAP && est > 0 {
            agg.est_time = Some(agg.est_time.unwrap_or(0).max(est));
        }
    }

    if agg.count == 0 {
        return None;
    }
    if have_rate {
        agg.rate_mw = i32::try_from(rate_sum).ok();
    }
    if volt_cnt > 0 {
        agg.voltage_v = Some(volt_sum / volt_cnt as f64);
    }
    if temp_cnt > 0 {
        agg.temp_c = Some(temp_sum / temp_cnt as f64);
    }
    Some(agg)
}

fn normalize_rate_w(rate_mw: i32, charging: bool, discharging: bool) -> Option<f64> {
    if rate_mw == i32::MIN || rate_mw.unsigned_abs() > 500_000 {
        return None;
    }
    if charging {
        Some(rate_mw.unsigned_abs() as f64 / 1000.0)
    } else if discharging {
        Some(-(rate_mw.unsigned_abs() as f64 / 1000.0))
    } else {
        Some(rate_mw as f64 / 1000.0)
    }
}

fn combine_battery(sps: Option<&SYSTEM_POWER_STATUS>, sys: Option<&SysBatteryState>,
                   ioctl: Option<&BatIoctlAgg>) -> Option<Battery> {
    const UNKNOWN: u32 = 0xFFFF_FFFF;
    let sps_present = sps.is_some_and(|s| s.flag != 128 && s.flag != 255 && s.percent != 255);
    let sys_present = sys.is_some_and(|s| s.present);
    let io_present = ioctl.is_some_and(|i| i.count > 0);
    if !(sps_present || sys_present || io_present) {
        return None;
    }

    let plugged = sps.is_some_and(|s| s.ac == 1)
        || sys.is_some_and(|s| s.ac_online)
        || ioctl.is_some_and(|i| i.on_line);
    let charging = sps.is_some_and(|s| s.flag & 8 != 0)
        || sys.is_some_and(|s| s.charging)
        || ioctl.is_some_and(|i| i.charging);
    let discharging = sys.is_some_and(|s| s.discharging)
        || ioctl.is_some_and(|i| i.discharging)
        || (!plugged && !charging);

    let relative = ioctl.is_some_and(|i| i.relative);
    let full_mwh = ioctl.and_then(|i| (i.full_mwh > 0).then_some(i.full_mwh))
        .or_else(|| sys.and_then(|s| (s.max_cap != UNKNOWN && s.max_cap > 0).then_some(s.max_cap as u64)));
    let rem_mwh = ioctl.and_then(|i| (i.rem_mwh > 0).then_some(i.rem_mwh))
        .or_else(|| sys.and_then(|s| (s.rem_cap != UNKNOWN).then_some(s.rem_cap as u64)));
    let design_mwh = ioctl.and_then(|i| (i.design_mwh > 0).then_some(i.design_mwh));

    let percent = if let Some(s) = sps.filter(|s| s.percent <= 100) {
        s.percent as f64
    } else if let (Some(r), Some(f)) = (rem_mwh, full_mwh.filter(|&f| f > 0)) {
        (r as f64 / f as f64 * 100.0).clamp(0.0, 100.0)
    } else {
        return None;
    };

    let rate_mw = sys.and_then(|s| (s.rate_mw != i32::MIN).then_some(s.rate_mw))
        .or_else(|| ioctl.and_then(|i| i.rate_mw));
    let rate_w = if relative { None } else { rate_mw.and_then(|r| normalize_rate_w(r, charging, discharging)) };

    let (rem_wh, full_wh, design_wh) = if relative {
        (None, None, None)
    } else {
        (rem_mwh.map(|v| v as f64 / 1000.0),
         full_mwh.map(|v| v as f64 / 1000.0),
         design_mwh.map(|v| v as f64 / 1000.0))
    };
    let health_pct = match (full_mwh, design_mwh) {
        (Some(f), Some(d)) if d > 0 => Some((f as f64 / d as f64 * 100.0).clamp(0.0, 150.0)),
        _ => None,
    };

    let time_left = if !charging && discharging {
        sys.and_then(|s| (s.est_time != UNKNOWN && s.est_time > 0).then_some(s.est_time))
            .or_else(|| ioctl.and_then(|i| i.est_time))
            .or_else(|| sps.and_then(|s| (s.life != UNKNOWN && s.life > 0).then_some(s.life)))
            .or_else(|| match (rem_wh, rate_w) {
                (Some(r), Some(w)) if r > 0.0 && w < -0.5 => Some((r / -w * 3600.0) as u32),
                _ => None,
            })
    } else {
        None
    };

    Some(Battery {
        percent,
        plugged,
        charging,
        discharging,
        rate_w,
        rem_wh,
        full_wh,
        design_wh,
        health_pct,
        voltage_v: ioctl.and_then(|i| i.voltage_v),
        cycles: ioctl.and_then(|i| i.cycles),
        time_left,
        temp_c: ioctl.and_then(|i| i.temp_c),
    })
}

fn battery(paths: &[Vec<u16>]) -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    let sps_ok = unsafe { GetSystemPowerStatus(&mut s) } != 0;
    let sys = query_system_battery_state();
    let ioctl = if paths.is_empty() { None } else { query_battery_ioctls(paths) };
    combine_battery(sps_ok.then_some(&s), sys.as_ref(), ioctl.as_ref())
}

fn partitions() -> Vec<String> {
    let mut buf = [0u16; 512];
    let n = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
    let mut out = Vec::new();
    for root in buf[..n.min(buf.len())].split(|&c| c == 0).filter(|s| !s.is_empty()) {
        let mut w = root.to_vec();
        w.push(0);
        let typ = unsafe { GetDriveTypeW(w.as_ptr()) };
        if typ != 2 && typ != 3 {
            continue; // only removable and fixed drives (no cdrom, network, ramdisk)
        }
        let mut fs = [0u16; 64];
        let ok = unsafe {
            GetVolumeInformationW(w.as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 64)
        };
        if ok != 0 && fs[0] != 0 {
            out.push(String::from_utf16_lossy(root));
        }
    }
    out
}

fn disk_usage(mount: &str) -> Option<Disk> {
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(wide(mount).as_ptr(), &mut avail, &mut total, &mut free) } == 0 || total == 0 {
        return None;
    }
    let used = total - free;
    Some(Disk {
        mount: mount.trim_end_matches('\\').to_string(),
        total,
        used,
        percent: (used as f64 / total as f64 * 1000.0).round() / 10.0,
    })
}

/// (friendly name, interface index) of each network adapter. Slow-ish, so it is cached.
fn net_adapters() -> Vec<(String, u32)> {
    let mut out = Vec::new();
    unsafe {
        let mut len = 16 * 1024u32;
        let mut buf: Vec<u64>;
        let mut tries = 0;
        loop {
            buf = vec![0u64; (len as usize).div_ceil(8)];
            // skip unicast, anycast, multicast and dns server addresses: only the names are needed
            let r = GetAdaptersAddresses(0, 0x0F, null_mut(), buf.as_mut_ptr() as *mut u8, &mut len);
            if r == 111 && tries < 4 {
                tries += 1;
                continue;
            }
            if r != 0 {
                return out;
            }
            break;
        }
        let mut p = buf.as_ptr() as *const u8;
        while !p.is_null() {
            let index = *(p.add(4) as *const u32);
            if index != 0 {
                out.push((from_wide_ptr(*(p.add(72) as *const *const u16)), index));
            }
            p = *(p.add(8) as *const *const u8);
        }
    }
    out
}

/// Bytes (received, sent) of one interface, or None if it is gone.
fn if_bytes(index: u32) -> Option<(u64, u64)> {
    let mut row = [0u64; 1352 / 8]; // MIB_IF_ROW2
    row[1] = index as u64; // InterfaceIndex at offset 8
    (unsafe { GetIfEntry2(row.as_mut_ptr() as *mut u8) } == 0).then(|| (row[1208 / 8], row[1280 / 8]))
}

fn mem_status() -> MEMORYSTATUSEX {
    let mut m = MEMORYSTATUSEX { length: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) };
    m
}

fn username(pid: u32, sids: &mut HashMap<Vec<u8>, String>) -> String {
    let Some(h) = Handle::open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid) else { return String::new() };
    unsafe {
        let mut tok = null_mut();
        if OpenProcessToken(h.0, 8, &mut tok) == 0 {
            return String::new();
        }
        let tok = Handle(tok);
        let mut buf = [0u64; 64];
        let mut ret = 0u32;
        if GetTokenInformation(tok.0, 1, buf.as_mut_ptr() as *mut c_void, 512, &mut ret) == 0 {
            return String::new();
        }
        let sid = buf[0] as *const c_void; // TOKEN_USER.User.Sid
        let key = std::slice::from_raw_parts(sid as *const u8, GetLengthSid(sid) as usize).to_vec();
        if let Some(n) = sids.get(&key) {
            return n.clone();
        }
        let mut name = [0u16; 256];
        let mut dom = [0u16; 256];
        let (mut nl, mut dl, mut usage) = (256u32, 256u32, 0u32);
        let n = if LookupAccountSidW(std::ptr::null(), sid, name.as_mut_ptr(), &mut nl, dom.as_mut_ptr(), &mut dl,
                                     &mut usage) != 0 {
            from_wide(&name)
        } else {
            String::new()
        };
        sids.insert(key, n.clone());
        n
    }
}

fn process_exe(h: &Handle) -> String {
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn process_cmdline(h: &Handle) -> String {
    unsafe {
        let mut ret = 0u32;
        NtQueryInformationProcess(h.0, 60, null_mut(), 0, &mut ret);
        if ret == 0 || ret > 1 << 20 {
            return String::new();
        }
        let mut buf = vec![0u64; (ret as usize).div_ceil(8) + 1];
        if NtQueryInformationProcess(h.0, 60, buf.as_mut_ptr() as *mut c_void, ret, &mut ret) != 0 {
            return String::new();
        }
        // UNICODE_STRING { u16 Length, u16 MaxLength, PWSTR Buffer }
        let p = buf.as_ptr() as *const u8;
        let len = *(p as *const u16) as usize / 2;
        let s = *(p.add(8) as *const *const u16);
        if s.is_null() {
            return String::new();
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(s, len)).trim().to_string()
    }
}

fn priority_name(class: u32) -> Option<String> {
    Some(match class {
        0x40 => "idle",
        0x4000 => "below normal",
        0x20 => "normal",
        0x8000 => "above normal",
        0x80 => "high",
        0x100 => "realtime",
        _ => return None,
    }.to_string())
}

/// Refresh the details panel for `detail_pid` from the process list plus a few per-process queries.
pub fn update_detail(sh: &mut Shared) {
    let Some(pid) = sh.detail_pid else {
        sh.detail = None;
        return;
    };
    let entry = sh.procs.iter().find(|e| e.pid == pid).cloned();
    let Some(e) = entry else {
        if sh.detail.as_ref().is_none_or(|d| d.pid != pid) {
            sh.detail = Some(Detail { pid, name: "?".into(), ..Default::default() });
        }
        if let Some(d) = sh.detail.as_mut() {
            d.dead = true;
        }
        return;
    };
    let (exe, cmd, prio) = match Handle::open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid) {
        Some(h) => (process_exe(&h), process_cmdline(&h), priority_name(unsafe { GetPriorityClass(h.0) })),
        None => (String::new(), String::new(), None),
    };
    let parent = sh.procs.iter().find(|p| p.pid == e.ppid)
        .map(|p| format!("{} ({})", p.name, p.pid))
        .unwrap_or_else(|| e.ppid.to_string());
    let mut hist = match sh.detail.take() {
        Some(d) if d.pid == pid => d.hist,
        _ => VecDeque::new(),
    };
    push(&mut hist, e.cpu, 400);
    sh.detail = Some(Detail {
        pid,
        name: e.name.clone(),
        dead: false,
        status: if e.suspended { "stopped" } else { "running" }.into(),
        exe,
        cmd,
        user: e.user.clone(),
        cpu: e.cpu,
        mem: e.mem,
        mem_pct: e.mem_pct,
        threads: e.threads,
        ctime: e.ctime,
        prio,
        parent,
        hist,
    });
}

pub enum KillResult {
    Ok,
    Gone,
    Denied,
}

pub fn terminate(pid: u32) -> KillResult {
    match Handle::open_process(PROCESS_TERMINATE, pid) {
        None => {
            if unsafe { GetLastError() } == 5 {
                KillResult::Denied
            } else {
                KillResult::Gone
            }
        }
        Some(h) => {
            if unsafe { TerminateProcess(h.0, 1) } != 0 {
                KillResult::Ok
            } else if unsafe { GetLastError() } == 5 {
                KillResult::Denied
            } else {
                KillResult::Gone
            }
        }
    }
}

// ------------------------------------------------------------------------- //
//  Collector
// ------------------------------------------------------------------------- //

struct Counters {
    gpu_eng: Option<isize>,
    gpu_mem: Option<isize>,
    thermal: Option<isize>,
    paging: Option<isize>,
    disk_r: Option<isize>,
    disk_w: Option<isize>,
    perf: Option<isize>,
}

pub struct Collector {
    pub shared: Arc<Mutex<Shared>>,
    nt: NtSnap,
    nt_t: Option<Instant>,
    nt_prev: HashMap<(u32, i64), u64>,
    users: HashMap<(u32, i64), String>,
    sids: HashMap<Vec<u8>, String>,
    cpu_prev: Vec<(u64, u64)>,
    pdh: Option<Pdh>,
    c: Counters,
    /// GPU engine counters have one instance per process and engine: costly, so they get their
    /// own query refreshed at most once a second
    gpu_pdh: Option<Pdh>,
    gpu_t: Option<Instant>,
    adapters: Vec<(String, u32)>,
    nvml: Option<Nvml>,
    nvml_tried: bool,
    hwmon: Option<HwMon>,
    topo: CoreTopology,
    base_mhz: Option<f64>,
    t_last: Instant,
    tick: u64,
    partitions: Vec<String>,
    bat_paths: Vec<Vec<u16>>,
}

impl Collector {
    pub fn new() -> Collector {
        unsafe { SetErrorMode(0x0001 | 0x8000) }; // no "insert a disk" dialogs
        let cpu_prev = cpu_times();
        let ncpu = cpu_prev.len().max(1);
        let topo = CoreTopology::detect(ncpu);
        let nphys = topo.nphys;
        let pdh = Pdh::new();
        let gpu_pdh = Pdh::new();
        let add = |p: &str| pdh.as_ref().and_then(|q| q.add(p));
        let gadd = |p: &str| gpu_pdh.as_ref().and_then(|q| q.add(p));
        let c = Counters {
            gpu_eng: gadd("\\GPU Engine(*)\\Utilization Percentage"),
            gpu_mem: gadd("\\GPU Adapter Memory(*)\\Dedicated Usage"),
            thermal: add("\\Thermal Zone Information(*)\\High Precision Temperature"),
            paging: add("\\Paging File(_Total)\\% Usage"),
            disk_r: add("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"),
            disk_w: add("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"),
            perf: add("\\Processor Information(_Total)\\% Processor Performance"),
        };
        for q in [&pdh, &gpu_pdh].into_iter().flatten() {
            q.collect();
        }
        let gpus: Vec<Gpu> = list_gpu_adapters()
            .into_iter()
            .map(|a| Gpu {
                short: short_gpu_name(&a.name),
                name: a.name,
                luid: a.luid,
                kmt: crate::sensors::kmt_open(a.luid_raw),
                integrated: a.vram < 1 << 30,
                util: 0.0,
                mem_used: 0,
                mem_total: a.vram,
                temp: None,
                hist: VecDeque::new(),
            })
            .collect();
        let m = mem_status();
        let shared = Shared {
            ncpu,
            nphys,
            core_map: topo.core_map.clone(),
            cpu_name: cpu_name(),
            boot: unix_now() - unsafe { GetTickCount64() } as f64 / 1000.0,
            cpu_hist: VecDeque::new(),
            core_hist: vec![VecDeque::new(); ncpu],
            cores: vec![0.0; ncpu],
            cpu_total: 0.0,
            freq_mhz: None,
            load: (0.0, 0.0, 0.0),
            has_load: true,
            battery: None,
            mem_total: m.total_phys,
            mem_avail: m.avail_phys,
            mem_used: m.total_phys - m.avail_phys,
            swap_total: 0,
            swap_used: 0,
            swap_pct: 0.0,
            disks: Vec::new(),
            disk_r: 0.0,
            disk_w: 0.0,
            nic_names: vec!["all".into()],
            nic_idx: 0,
            nic_want: None,
            net_prev: None,
            net_down: VecDeque::new(),
            net_up: VecDeque::new(),
            net_rate: (0.0, 0.0),
            net_top: (0.0, 0.0),
            net_total: (0, 0),
            procs: Vec::new(),
            detail_pid: None,
            detail: None,
            gpus,
            cpu_temp: None,
            core_temps: HashMap::new(),
            per_core: false,
            want_temps: true,
        };
        Collector {
            shared: Arc::new(Mutex::new(shared)),
            nt: NtSnap { buf: vec![0u64; (1 << 20) / 8] },
            nt_t: None,
            nt_prev: HashMap::new(),
            users: HashMap::new(),
            sids: HashMap::new(),
            cpu_prev,
            pdh,
            c,
            gpu_pdh,
            gpu_t: None,
            adapters: Vec::new(),
            nvml: None,
            nvml_tried: false,
            hwmon: None,
            topo,
            base_mhz: base_mhz(),
            t_last: Instant::now(),
            tick: 0,
            partitions: Vec::new(),
            bat_paths: list_battery_paths(),
        }
    }

    pub fn update(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.t_last).as_secs_f64().max(1e-3);
        self.t_last = now;
        let (per_core, want_temps, total_mem_prev) = {
            let s = self.shared.lock().unwrap();
            (s.per_core, s.want_temps, s.mem_total)
        };

        // cpu
        let times = cpu_times();
        let cores: Vec<f64> = times
            .iter()
            .zip(self.cpu_prev.iter())
            .map(|(&(b, t), &(pb, pt))| {
                let dtot = t.saturating_sub(pt);
                if dtot == 0 { 0.0 } else { (b.saturating_sub(pb) as f64 / dtot as f64 * 100.0).clamp(0.0, 100.0) }
            })
            .collect();
        if !times.is_empty() {
            self.cpu_prev = times;
        }

        // performance counters
        let mut swap_pct = None;
        let (mut disk_r, mut disk_w, mut perf, mut acpi) = (0.0, 0.0, None, None);
        let mut gpu_util: HashMap<String, f64> = HashMap::new();
        let mut gpu_mem: HashMap<String, f64> = HashMap::new();
        let mut have_gpu = false;
        if let Some(q) = &self.pdh {
            q.collect();
            swap_pct = q.value(self.c.paging);
            disk_r = q.value(self.c.disk_r).unwrap_or(0.0).max(0.0);
            disk_w = q.value(self.c.disk_w).unwrap_or(0.0).max(0.0);
            perf = q.value(self.c.perf);
            // ACPI thermal zone: tenths of kelvin, no admin needed. Usually tracks the CPU.
            acpi = q.array(self.c.thermal).into_iter().map(|(_, v)| v).filter(|v| *v > 2000.0)
                .reduce(f64::max).map(|v| v / 10.0 - 273.15);
        }
        let gpu_due = self.gpu_t.is_none_or(|t| t.elapsed() >= Duration::from_millis(950));
        if let (Some(q), true) = (&self.gpu_pdh, gpu_due) {
            let has_gpus = !self.shared.lock().unwrap().gpus.is_empty();
            if has_gpus {
                q.collect();
                self.gpu_t = Some(Instant::now());
                have_gpu = true;
                let mut eng: HashMap<(String, String), f64> = HashMap::new();
                for (name, v) in q.array(self.c.gpu_eng) {
                    let low = name.to_lowercase();
                    let Some(i) = low.find("luid_") else { continue };
                    let Some(j) = low[i..].find("_phys_").map(|j| j + i) else { continue };
                    let Some(k) = low[j..].find("_eng_").map(|k| k + j) else { continue };
                    let e = low[k + 5..].split('_').next().unwrap_or("").to_string();
                    *eng.entry((low[i..j].to_string(), e)).or_default() += v;
                }
                for ((luid, _), v) in eng {
                    let u = gpu_util.entry(luid).or_default();
                    *u = u.max(v);
                }
                for (name, v) in q.array(self.c.gpu_mem) {
                    let low = name.to_lowercase();
                    let key = match low.find("_phys_") {
                        Some(j) if j > 0 => low[..j].to_string(),
                        _ => low,
                    };
                    *gpu_mem.entry(key).or_default() += v;
                }
            }
        }

        // temperatures
        if want_temps && self.hwmon.is_none() {
            self.hwmon = Some(HwMon::start(self.topo.clone()));
        }
        let (mut cpu_temp, mut core_temps) = (None, HashMap::new());
        if want_temps {
            let hwinfo = read_hwinfo(&self.topo);
            let need_more = hwinfo.as_ref().is_none_or(|t| t.cores.is_empty());
            let lhm = if need_more {
                self.hwmon.as_ref().and_then(|h| {
                    let s = h.state.lock().unwrap();
                    (s.ok == Some(true)).then(|| CpuTemps { package: s.package, cores: s.cores.clone() })
                })
            } else {
                None
            };
            let need_ct = need_more && lhm.as_ref().is_none_or(|t| t.cores.is_empty());
            let coretemp = if need_ct { read_coretemp(&self.topo) } else { None };
            let chosen = select_cpu_temps(&[hwinfo, lhm, coretemp], acpi);
            cpu_temp = chosen.package;
            core_temps = chosen.cores;
        }

        // memory
        let m = mem_status();
        let swap_total = m.total_page.saturating_sub(m.total_phys);
        let swap_pct = swap_pct.unwrap_or_else(|| {
            let used = (m.total_page - m.avail_page).saturating_sub(m.total_phys - m.avail_phys);
            if swap_total > 0 { used as f64 / swap_total as f64 * 100.0 } else { 0.0 }
        });

        // disks
        if self.tick % 10 == 0 || self.partitions.is_empty() {
            self.partitions = partitions();
        }
        let disks: Vec<Disk> = self.partitions.iter().filter_map(|p| disk_usage(p)).collect();

        if self.tick % 10 == 0 || self.adapters.is_empty() {
            self.adapters = net_adapters();
        }
        let mut net = Vec::with_capacity(self.adapters.len());
        let mut stale = false;
        for (name, index) in &self.adapters {
            match if_bytes(*index) {
                Some((r, s)) => net.push((name.clone(), r, s)),
                None => stale = true,
            }
        }
        if stale {
            self.adapters.clear(); // an adapter went away: list them again next time
        }
        if self.tick % 30 == 0 && self.tick > 0 {
            self.bat_paths = list_battery_paths();
        }
        let bat = battery(&self.bat_paths);

        // processes
        let snap = self.update_procs(per_core, if m.total_phys > 0 { m.total_phys } else { total_mem_prev });

        // commit
        let mut s = self.shared.lock().unwrap();
        if !cores.is_empty() {
            s.cpu_total = cores.iter().sum::<f64>() / cores.len() as f64;
            s.cores = cores;
        }
        let total = s.cpu_total;
        push(&mut s.cpu_hist, total, HIST);
        let n = s.ncpu.min(s.cores.len());
        for i in 0..n {
            let v = s.cores[i];
            push(&mut s.core_hist[i], v, 200);
        }
        s.freq_mhz = match (self.base_mhz, perf) {
            (Some(b), Some(p)) if p > 0.0 => Some(b * p / 100.0),
            (b, _) => b,
        };
        if let Some((_, runnable)) = &snap {
            // Windows has no load average: compute one like Unix does, from runnable threads.
            // Our own collector thread is always running while it samples, so leave it out.
            let cur = runnable.saturating_sub(1) as f64;
            let f = |period: f64| (-dt / period).exp();
            let (f1, f5, f15) = (f(60.0), f(300.0), f(900.0));
            let l = s.load;
            s.load = (l.0 * f1 + cur * (1.0 - f1), l.1 * f5 + cur * (1.0 - f5), l.2 * f15 + cur * (1.0 - f15));
        }
        s.battery = bat;
        for g in s.gpus.iter_mut() {
            if have_gpu {
                g.util = gpu_util.get(&g.luid).copied().unwrap_or(0.0).min(100.0);
                g.mem_used = gpu_mem.get(&g.luid).copied().unwrap_or(0.0) as u64;
            }
            let u = g.util;
            push(&mut g.hist, u, 1000);
        }
        s.cpu_temp = cpu_temp;
        s.core_temps = core_temps;
        for g in s.gpus.iter_mut() {
            g.temp = None;
            if !want_temps {
                continue;
            }
            g.temp = g.kmt.and_then(crate::sensors::kmt_temp);
            // NVML costs ~20 MB and a second of cpu to load: only when the driver doesn't report it
            if g.temp.is_none() && g.name.to_lowercase().contains("nvidia") {
                if !self.nvml_tried {
                    self.nvml_tried = true;
                    self.nvml = Nvml::new();
                }
                g.temp = self.nvml.as_ref().and_then(|n| n.temp(&g.name));
            }
        }
        s.mem_total = m.total_phys;
        s.mem_avail = m.avail_phys;
        s.mem_used = m.total_phys - m.avail_phys;
        s.swap_total = swap_total;
        s.swap_pct = swap_pct;
        s.swap_used = (swap_total as f64 * swap_pct / 100.0) as u64;
        s.disks = disks;
        s.disk_r = disk_r;
        s.disk_w = disk_w;
        s.commit_net(&net, dt);
        if let Some((p, _)) = snap {
            s.procs = p;
        }
        if s.detail_pid.is_some() {
            update_detail(&mut s);
        } else {
            s.detail = None;
        }
        self.tick += 1;
    }

    fn update_procs(&mut self, per_core: bool, total_mem: u64) -> Option<(Vec<Proc>, u32)> {
        let now = Instant::now();
        let (snap, runnable) = self.nt.query()?;
        let dt = self.nt_t.map(|t| now.duration_since(t).as_secs_f64().max(1e-3));
        self.nt_t = Some(now);
        let ncpu = self.shared.lock().unwrap().ncpu;
        let div = if per_core { 1.0 } else { ncpu as f64 };
        let scale = dt.map(|dt| 100.0 / (dt * 1e7 * div)).unwrap_or(0.0);
        let boot = unix_now() - unsafe { GetTickCount64() } as f64 / 1000.0;
        let total_mem = total_mem.max(1) as f64;
        let mut cur_times = HashMap::with_capacity(snap.len());
        let mut users = HashMap::with_capacity(snap.len());
        let mut out = Vec::with_capacity(snap.len());
        for r in snap {
            if r.pid == 0 {
                continue;
            }
            let key = (r.pid, r.create);
            cur_times.insert(key, r.cputime);
            let cpu = self.nt_prev.get(&key)
                .map(|&last| (r.cputime.saturating_sub(last)) as f64 * scale)
                .unwrap_or(0.0)
                .max(0.0);
            let user = match self.users.get(&key) {
                Some(u) => u.clone(),
                None => username(r.pid, &mut self.sids),
            };
            users.insert(key, user.clone());
            let ctime = if r.create > 0 { r.create as f64 / 1e7 - EPOCH_DIFF } else { boot };
            out.push(Proc {
                pid: r.pid,
                ppid: r.ppid,
                name: if r.name.is_empty() { "?".into() } else { r.name },
                user,
                threads: r.threads,
                mem: r.wset,
                mem_pct: r.wset as f64 / total_mem * 100.0,
                cpu,
                ctime,
                suspended: r.suspended,
            });
        }
        self.nt_prev = cur_times;
        self.users = users;
        Some((out, runnable))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_combines_charging_discharging_and_relative_units() {
        let sps_chg = SYSTEM_POWER_STATUS { ac: 1, flag: 8, percent: 76, saver: 0, life: u32::MAX, full: u32::MAX };
        let sys_chg = SysBatteryState {
            ac_online: true, present: true, charging: true, discharging: false,
            max_cap: 69310, rem_cap: 52680, rate_mw: 22851, est_time: u32::MAX,
        };
        let io_chg = BatIoctlAgg {
            count: 1, relative: false, on_line: true, charging: true, discharging: false,
            rem_mwh: 52680, full_mwh: 69310, design_mwh: 80000, rate_mw: Some(22851),
            voltage_v: Some(16.619), cycles: Some(256), est_time: None, temp_c: Some(31.5),
        };
        let b = combine_battery(Some(&sps_chg), Some(&sys_chg), Some(&io_chg)).expect("charging bat");
        assert!(b.charging && b.plugged && !b.discharging);
        assert!((b.rate_w.unwrap() - 22.851).abs() < 1e-6);
        assert!((b.rem_wh.unwrap() - 52.68).abs() < 1e-6);
        assert!((b.full_wh.unwrap() - 69.31).abs() < 1e-6);
        assert!((b.health_pct.unwrap() - (69310.0 / 80000.0 * 100.0)).abs() < 1e-6);
        assert_eq!(b.cycles, Some(256));
        assert_eq!(b.time_left, None);

        // Discharging with positive-magnitude driver rate should normalize negative
        let sps_dis = SYSTEM_POWER_STATUS { ac: 0, flag: 0, percent: 60, saver: 0, life: 5400, full: u32::MAX };
        let sys_dis = SysBatteryState {
            ac_online: false, present: true, charging: false, discharging: true,
            max_cap: 69310, rem_cap: 41586, rate_mw: 18400, est_time: u32::MAX,
        };
        let b_dis = combine_battery(Some(&sps_dis), Some(&sys_dis), None).expect("discharging bat");
        assert!(b_dis.discharging && !b_dis.charging);
        assert!((b_dis.rate_w.unwrap() + 18.4).abs() < 1e-6);
        assert_eq!(b_dis.time_left, Some(5400));

        // Relative capacity mode omits Wh and rate_w while keeping health% and voltage
        let io_rel = BatIoctlAgg {
            count: 1, relative: true, on_line: false, charging: false, discharging: true,
            rem_mwh: 60, full_mwh: 80, design_mwh: 100, rate_mw: Some(-15),
            voltage_v: Some(11.4), cycles: Some(42), est_time: None, temp_c: None,
        };
        let b_rel = combine_battery(Some(&sps_dis), None, Some(&io_rel)).expect("relative bat");
        assert_eq!(b_rel.rate_w, None);
        assert_eq!(b_rel.rem_wh, None);
        assert_eq!(b_rel.health_pct, Some(80.0));
        assert_eq!(b_rel.voltage_v, Some(11.4));

        // Desktop with no battery returns None
        let sps_none = SYSTEM_POWER_STATUS { ac: 1, flag: 128, percent: 255, saver: 0, life: u32::MAX, full: u32::MAX };
        assert!(combine_battery(Some(&sps_none), None, None).is_none());
    }
}
