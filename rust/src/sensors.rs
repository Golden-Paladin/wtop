//! GPU adapters (DXGI), GPU temperatures (D3DKMT, NVML), and CPU temperatures
//! from HWiNFO shared memory, Core Temp shared memory, and LibreHardwareMonitor / OpenHardwareMonitor over WMI.

use crate::win::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

pub struct Adapter {
    pub luid: String,
    pub luid_raw: (u32, u32),
    pub name: String,
    pub vram: u64,
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut u32) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *mut u64) -> i32;
}

/// GPU temperature from the graphics kernel (the Task Manager source). Works for any vendor whose
/// driver reports it (WDDM 2.4+), without loading vendor libraries. Returns the adapter handle too.
pub fn kmt_open(luid: (u32, u32)) -> Option<u32> {
    // D3DKMT_OPENADAPTERFROMLUID { LUID AdapterLuid; D3DKMT_HANDLE hAdapter }
    let mut p = [luid.0, luid.1, 0];
    (unsafe { D3DKMTOpenAdapterFromLuid(p.as_mut_ptr()) } == 0).then_some(p[2])
}

pub fn kmt_temp(adapter: u32) -> Option<f64> {
    // D3DKMT_ADAPTER_PERFDATA: Temperature (deci-°C) at offset 56, 64 bytes in all
    let mut perf = [0u64; 8];
    // D3DKMT_QUERYADAPTERINFO { hAdapter; Type = KMTQAITYPE_ADAPTERPERFDATA (62); pData; DataSize }
    let mut q = [0u64; 3];
    q[0] = adapter as u64 | (62u64 << 32);
    q[1] = perf.as_mut_ptr() as u64;
    q[2] = 64;
    if unsafe { D3DKMTQueryAdapterInfo(q.as_mut_ptr()) } != 0 {
        return None;
    }
    let deci = (perf[7] & 0xFFFF_FFFF) as u32;
    (deci > 0 && deci < 2000).then(|| deci as f64 / 10.0)
}

/// Hardware GPUs from DXGI, with the LUID written the way PDH counter instances spell it.
pub fn list_gpu_adapters() -> Vec<Adapter> {
    let mut out: Vec<Adapter> = Vec::new();
    unsafe {
        let lib = LoadLibraryW(wide("dxgi.dll").as_ptr());
        if lib.is_null() {
            return out;
        }
        let f = GetProcAddress(lib, c"CreateDXGIFactory1".as_ptr() as *const u8);
        if f.is_null() {
            return out;
        }
        let create: unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32 = std::mem::transmute(f);
        let iid = GUID { a: 0x770AAE78, b: 0xF26F, c: 0x4DBA, d: [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87] };
        let mut fac = null_mut();
        if create(&iid, &mut fac) != 0 || fac.is_null() {
            return out;
        }
        let enum1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(vtbl(fac, 12));
        for i in 0..16 {
            let mut ad = null_mut();
            if enum1(fac, i, &mut ad) != 0 || ad.is_null() {
                break;
            }
            let mut d = [0u64; 39]; // DXGI_ADAPTER_DESC1, 312 bytes
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32 = std::mem::transmute(vtbl(ad, 10));
            let ok = get_desc1(ad, d.as_mut_ptr()) == 0;
            com_release(ad);
            if !ok {
                continue;
            }
            let p = d.as_ptr() as *const u8;
            let desc = from_wide(std::slice::from_raw_parts(p as *const u16, 128));
            let vram = *(p.add(272) as *const usize) as u64;
            let luid_low = *(p.add(296) as *const u32);
            let luid_high = *(p.add(300) as *const u32);
            let flags = *(p.add(304) as *const u32);
            if flags & 2 != 0 {
                continue; // software adapter (Microsoft Basic Render Driver)
            }
            let luid = format!("luid_0x{luid_high:08x}_0x{luid_low:08x}");
            if out.iter().all(|o| o.luid != luid) {
                out.push(Adapter { luid, luid_raw: (luid_low, luid_high), name: desc, vram });
            }
        }
        com_release(fac);
    }
    out
}

pub fn short_gpu_name(name: &str) -> String {
    let mut n = name.to_string();
    for junk in ["NVIDIA ", "GeForce ", "AMD ", "Intel(R) ", "(TM)", "(R)", " Laptop GPU", " Graphics", " GPU"] {
        n = n.replace(junk, "");
    }
    let n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        name.to_string()
    } else {
        n
    }
}

// ------------------------------------------------------------------------- //
//  NVML (nvml.dll ships with the NVIDIA driver)
// ------------------------------------------------------------------------- //

type NvTemp = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;

pub struct Nvml {
    devs: Vec<(String, usize)>,
    get_temp: NvTemp,
}

unsafe impl Send for Nvml {}

impl Nvml {
    pub fn new() -> Option<Nvml> {
        unsafe {
            let lib = LoadLibraryW(wide("nvml.dll").as_ptr());
            if lib.is_null() {
                return None;
            }
            let sym = |n: &std::ffi::CStr| GetProcAddress(lib, n.as_ptr() as *const u8);
            let (init, count, handle, name, temp) = (
                sym(c"nvmlInit_v2"), sym(c"nvmlDeviceGetCount_v2"), sym(c"nvmlDeviceGetHandleByIndex_v2"),
                sym(c"nvmlDeviceGetName"), sym(c"nvmlDeviceGetTemperature"),
            );
            if [init, count, handle, name, temp].iter().any(|p| p.is_null()) {
                return None;
            }
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init);
            let count: unsafe extern "C" fn(*mut u32) -> i32 = std::mem::transmute(count);
            let handle: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(handle);
            let name: unsafe extern "C" fn(*mut c_void, *mut u8, u32) -> i32 = std::mem::transmute(name);
            if init() != 0 {
                return None;
            }
            let mut n = 0u32;
            count(&mut n);
            let mut devs = Vec::new();
            for i in 0..n {
                let mut h = null_mut();
                if handle(i, &mut h) == 0 {
                    let mut nm = [0u8; 96];
                    name(h, nm.as_mut_ptr(), 96);
                    let end = nm.iter().position(|&c| c == 0).unwrap_or(nm.len());
                    devs.push((String::from_utf8_lossy(&nm[..end]).into_owned(), h as usize));
                }
            }
            Some(Nvml { devs, get_temp: std::mem::transmute::<*const c_void, NvTemp>(temp) })
        }
    }

    pub fn temp(&self, name: &str) -> Option<f64> {
        for (nm, h) in &self.devs {
            if nm == name || name.contains(nm.as_str()) || nm.contains(name) {
                let mut t = 0u32;
                if unsafe { (self.get_temp)(*h as *mut c_void, 0, &mut t) } == 0 {
                    return Some(t as f64);
                }
            }
        }
        None
    }
}

// ------------------------------------------------------------------------- //
//  CPU topology & shared temperature parsing
// ------------------------------------------------------------------------- //

#[derive(Clone, Debug)]
pub struct CoreTopology {
    pub nphys: usize,
    /// Maps logical processor index 0..ncpu to physical core index 0..nphys.
    pub core_map: Vec<usize>,
    /// Physical core indices for performance vs efficiency tiers (populated on hybrid CPUs).
    pub p_cores: Vec<usize>,
    pub e_cores: Vec<usize>,
}

impl CoreTopology {
    pub fn detect(ncpu: usize) -> CoreTopology {
        let ncpu = ncpu.max(1);
        let raw = unsafe { read_processor_cores() };
        Self::from_groups(ncpu, &raw)
    }

    /// Build physical core mapping from `(efficiency_class, logical_cpu_indices)` entries.
    pub fn from_groups(ncpu: usize, cores: &[(u8, Vec<usize>)]) -> CoreTopology {
        let ncpu = ncpu.max(1);
        if cores.is_empty() {
            return CoreTopology {
                nphys: ncpu,
                core_map: (0..ncpu).collect(),
                p_cores: Vec::new(),
                e_cores: Vec::new(),
            };
        }
        let nphys = cores.len();
        let mut core_map: Vec<usize> = (0..ncpu).map(|i| (i * nphys) / ncpu).collect();
        for (phys_idx, (_, lps)) in cores.iter().enumerate() {
            for &lp in lps {
                if lp < ncpu {
                    core_map[lp] = phys_idx;
                }
            }
        }
        let min_eff = cores.iter().map(|(e, _)| *e).min().unwrap_or(0);
        let max_eff = cores.iter().map(|(e, _)| *e).max().unwrap_or(0);
        let (mut p_cores, mut e_cores) = (Vec::new(), Vec::new());
        if max_eff > min_eff {
            for (phys_idx, (eff, _)) in cores.iter().enumerate() {
                if *eff == max_eff {
                    p_cores.push(phys_idx);
                } else {
                    e_cores.push(phys_idx);
                }
            }
        }
        CoreTopology { nphys, core_map, p_cores, e_cores }
    }
}

unsafe fn read_processor_cores() -> Vec<(u8, Vec<usize>)> {
    let mut len = 0u32;
    GetLogicalProcessorInformationEx(0, null_mut(), &mut len);
    if len == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    if GetLogicalProcessorInformationEx(0, buf.as_mut_ptr() as *mut u8, &mut len) == 0 {
        return Vec::new();
    }
    let group_cnt = GetActiveProcessorGroupCount().max(1) as usize;
    let mut group_bases = Vec::with_capacity(group_cnt);
    let mut base = 0usize;
    for g in 0..group_cnt {
        group_bases.push(base);
        base += GetActiveProcessorCount(g as u16) as usize;
    }

    let ga_stride = std::mem::size_of::<usize>() + 8;
    let p = buf.as_ptr() as *const u8;
    let (mut off, mut out) = (0usize, Vec::new());
    while off + 32 <= len as usize {
        let size = *(p.add(off + 4) as *const u32) as usize;
        if size < 32 || off + size > len as usize {
            break;
        }
        let eff = *p.add(off + 9);
        let gc = *(p.add(off + 30) as *const u16) as usize;
        if 32 + gc * ga_stride <= size {
            let mut lps = Vec::new();
            for g in 0..gc {
                let ga = p.add(off + 32 + g * ga_stride);
                let mask = std::ptr::read_unaligned(ga as *const usize);
                let group = std::ptr::read_unaligned(ga.add(std::mem::size_of::<usize>()) as *const u16) as usize;
                if let Some(&gbase) = group_bases.get(group) {
                    for b in 0..(usize::BITS as usize) {
                        if (mask >> b) & 1 != 0 {
                            lps.push(gbase + b);
                        }
                    }
                }
            }
            out.push((eff, lps));
        }
        off += size;
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuTemps {
    pub package: Option<f64>,
    pub cores: HashMap<usize, f64>,
}

impl CpuTemps {
    fn finalize(mut self, topo: &CoreTopology) -> Self {
        if self.cores.len() == 1 && topo.nphys > 1 {
            // A single core sensor on a multi-core CPU is a die/package proxy, not per-core.
            if self.package.is_none() {
                self.package = self.cores.values().next().copied();
            }
            self.cores.clear();
        }
        if self.package.is_none() && !self.cores.is_empty() {
            self.package = self.cores.values().copied().reduce(f64::max);
        }
        self
    }
}

/// Choose the richest reading available: prefer any source with per-core temps, else package, else ACPI.
pub fn select_cpu_temps(sources: &[Option<CpuTemps>], acpi: Option<f64>) -> CpuTemps {
    let mut best: Option<CpuTemps> = None;
    for cand in sources.iter().flatten() {
        if cand.package.is_none() && cand.cores.is_empty() {
            continue;
        }
        let replace = match &best {
            None => true,
            Some(cur) => cur.cores.is_empty() && !cand.cores.is_empty(),
        };
        if replace {
            best = Some(cand.clone());
        }
    }
    best.unwrap_or_else(|| CpuTemps {
        package: acpi.filter(|t| valid_temp(*t)),
        cores: HashMap::new(),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoreKind {
    Any,
    P,
    E,
}

fn valid_temp(c: f64) -> bool {
    c.is_finite() && c > 0.0 && c < 150.0
}

fn strip_any_prefix<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| s.strip_prefix(p))
}

pub fn parse_core_label(label: &str) -> Option<(CoreKind, usize)> {
    let low = label.trim().to_lowercase();
    const BLOCKED: &[&str] = &[
        "distance", "tjmax", "limit", "threshold", "throttle", "offset", "average", "avg",
        "max", "min", "thread", "vid", "clock", "power", "load", "usage", "voltage",
        "effective", "ratio", "hotspot", "package",
    ];
    if BLOCKED.iter().any(|b| low.contains(b)) {
        return None;
    }
    let mut s = low.as_str();
    for _ in 0..2 {
        let mut changed = false;
        for suf in ["(tctl/tdie)", "(tdie)", "(tctl)", "(dts)", "temperature", "temp", "tdie", "tctl", "dts"] {
            if let Some(trimmed) = s.strip_suffix(suf) {
                s = trimmed.trim();
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    let s = s.strip_prefix("cpu ").unwrap_or(s).trim();
    let (kind, rest) = if let Some(r) = strip_any_prefix(s, &["p-core", "pcore", "performance core"]) {
        (CoreKind::P, r)
    } else if let Some(r) = strip_any_prefix(s, &["e-core", "ecore", "efficient core"]) {
        (CoreKind::E, r)
    } else {
        (CoreKind::Any, s.strip_prefix("core")?)
    };
    let tail = rest.trim();
    let tail = tail.strip_prefix('#').unwrap_or(tail).trim();
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((kind, tail.parse().ok()?))
}

pub fn parse_pkg_rank(label: &str) -> Option<u8> {
    match label.trim().to_lowercase().as_str() {
        "cpu package" | "cpu (tctl/tdie)" | "core (tctl/tdie)" => Some(0),
        "cpu (tdie)" | "core (tdie)" | "tdie" => Some(1),
        "cpu die (average)" | "core max" | "cpu core max" => Some(2),
        "cpu (tctl)" | "core (tctl)" | "tctl" | "core average" | "cpu ia cores" => Some(3),
        "cpu" | "ccd1 (tdie)" | "cpu ccd1 (tdie)" => Some(4),
        _ => None,
    }
}

fn fill_core_bucket(out: &mut HashMap<usize, f64>, items: &[(usize, f64, bool)], targets: &[usize],
                    one_based_default: bool) {
    if items.is_empty() || targets.is_empty() {
        return;
    }
    let has_zero = items.iter().any(|&(n, _, _)| n == 0);
    let min_n = items.iter().map(|&(n, _, _)| n).min();
    let max_n = items.iter().map(|&(n, _, _)| n).max();
    let base = if has_zero {
        0
    } else if one_based_default || (min_n == Some(1) && max_n == Some(targets.len())) {
        1
    } else {
        0
    };
    for want_pref in [true, false] {
        for &(n, val, pref) in items {
            if pref != want_pref || n < base {
                continue;
            }
            if let Some(&phys) = targets.get(n - base) {
                out.entry(phys).or_insert(val);
            }
        }
    }
}

pub fn resolve_core_temps(entries: &[(CoreKind, usize, f64, bool)], topo: &CoreTopology,
                          one_based_default: bool) -> HashMap<usize, f64> {
    let mut any = Vec::new();
    let mut p_items = Vec::new();
    let mut e_items = Vec::new();
    for &(kind, n, val, pref) in entries {
        match kind {
            CoreKind::Any => any.push((n, val, pref)),
            CoreKind::P => p_items.push((n, val, pref)),
            CoreKind::E => e_items.push((n, val, pref)),
        }
    }
    let mut out = HashMap::new();
    let all_targets: Vec<usize> = (0..topo.nphys).collect();
    fill_core_bucket(&mut out, &any, &all_targets, one_based_default);
    if !p_items.is_empty() || !e_items.is_empty() {
        if !topo.p_cores.is_empty() && !topo.e_cores.is_empty() {
            fill_core_bucket(&mut out, &p_items, &topo.p_cores, one_based_default);
            fill_core_bucket(&mut out, &e_items, &topo.e_cores, one_based_default);
        } else {
            fill_core_bucket(&mut out, &p_items, &all_targets, one_based_default);
            let p_used = p_items.iter().map(|&(n, _, _)| n).max().map_or(0, |m| {
                let p_has_zero = p_items.iter().any(|&(n, _, _)| n == 0);
                if p_has_zero || !one_based_default { m + 1 } else { m }
            });
            let e_targets: Vec<usize> = (p_used..topo.nphys).collect();
            fill_core_bucket(&mut out, &e_items, &e_targets, one_based_default);
        }
    }
    out
}

// ------------------------------------------------------------------------- //
//  Shared memory helpers (HWiNFO & Core Temp)
// ------------------------------------------------------------------------- //

struct MappedShmem {
    _map: Handle,
    ptr: *const u8,
    len: usize,
}

impl MappedShmem {
    fn open(names: &[&str]) -> Option<MappedShmem> {
        for name in names {
            let h = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, wide(name).as_ptr()) };
            if h.is_null() {
                continue;
            }
            let map = Handle(h);
            let ptr = unsafe { MapViewOfFile(map.0, FILE_MAP_READ, 0, 0, 0) };
            if ptr.is_null() {
                continue;
            }
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let got = unsafe {
                VirtualQuery(ptr, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>())
            };
            if got == 0 || mbi.region_size == 0 {
                unsafe { UnmapViewOfFile(ptr) };
                continue;
            }
            return Some(MappedShmem { _map: map, ptr: ptr as *const u8, len: mbi.region_size });
        }
        None
    }

    fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for MappedShmem {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { UnmapViewOfFile(self.ptr as *const c_void) };
        }
    }
}

struct MutexGuard {
    _handle: Handle,
    locked: bool,
}

impl MutexGuard {
    fn try_lock(names: &[&str], timeout_ms: u32) -> Option<MutexGuard> {
        for name in names {
            let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide(name).as_ptr()) };
            if h.is_null() {
                continue;
            }
            let r = unsafe { WaitForSingleObject(h, timeout_ms) };
            let locked = r == WAIT_OBJECT_0 || r == 0x80; // WAIT_OBJECT_0 | WAIT_ABANDONED
            return Some(MutexGuard { _handle: Handle(h), locked });
        }
        None
    }
}

impl Drop for MutexGuard {
    fn drop(&mut self) {
        if self.locked {
            unsafe { ReleaseMutex(self._handle.0) };
        }
    }
}

fn rd_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

fn rd_f32(buf: &[u8], off: usize) -> f32 {
    f32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

fn rd_f64(buf: &[u8], off: usize) -> f64 {
    f64::from_le_bytes(buf[off..off + 8].try_into().unwrap())
}

fn cstr_lossy(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn is_hwinfo_cpu_sensor(name: &str) -> bool {
    let low = name.trim().to_lowercase();
    if low.starts_with("gpu") {
        return false;
    }
    if low.starts_with("cpu [#") || low.starts_with("cpu [") || low.starts_with("cpu:") || low.starts_with("cpu ") {
        return true;
    }
    const EXCLUDE: &[&str] = &[
        "geforce", "rtx", "gtx", "radeon graphics", "nvme", "s.m.a.r.t", "drive",
        "dimm", "pch", "motherboard", "nuvoton", "ite ", "asus", "msi", "gigabyte",
    ];
    if EXCLUDE.iter().any(|k| low.contains(k)) {
        return false;
    }
    ["amd ryzen", "amd threadripper", "amd epyc", "amd athlon",
     "intel core", "intel pentium", "intel celeron", "intel xeon", "intel ultra"]
        .iter()
        .any(|k| low.contains(k))
}

fn to_celsius_unit(val: f64, unit_bytes: &[u8]) -> f64 {
    let end = unit_bytes.iter().position(|&b| b == 0).unwrap_or(unit_bytes.len());
    let last_alpha = unit_bytes[..end].iter().rfind(|b| b.is_ascii_alphabetic()).copied();
    match last_alpha {
        Some(b'F' | b'f') => (val - 32.0) * 5.0 / 9.0,
        Some(b'K' | b'k') => val - 273.15,
        _ => val,
    }
}

pub fn parse_hwinfo_bytes(buf: &[u8], topo: &CoreTopology) -> Option<CpuTemps> {
    const HWINFO_SIG: u32 = 0x5369_5748; // "HWiS"
    const SENSOR_TYPE_TEMP: u32 = 1;
    if buf.len() < 44 || rd_u32(buf, 0) != HWINFO_SIG || rd_u32(buf, 4) == 0 {
        return None;
    }
    let sensor_off = rd_u32(buf, 20) as usize;
    let sensor_size = rd_u32(buf, 24) as usize;
    let sensor_num = rd_u32(buf, 28) as usize;
    let reading_off = rd_u32(buf, 32) as usize;
    let reading_size = rd_u32(buf, 36) as usize;
    let reading_num = rd_u32(buf, 40) as usize;
    if sensor_size < 264 || reading_size < 316 {
        return None;
    }
    let sensor_end = sensor_num.checked_mul(sensor_size)?.checked_add(sensor_off)?;
    let reading_end = reading_num.checked_mul(reading_size)?.checked_add(reading_off)?;
    if sensor_end > buf.len() || reading_end > buf.len() {
        return None;
    }

    let mut cpu_sensors = Vec::with_capacity(sensor_num);
    for i in 0..sensor_num {
        let off = sensor_off + i * sensor_size;
        let orig = cstr_lossy(&buf[off + 8..off + 136]);
        let user = cstr_lossy(&buf[off + 136..off + 264]);
        let is_cpu = is_hwinfo_cpu_sensor(&orig) || (orig.is_empty() && is_hwinfo_cpu_sensor(&user));
        let is_dts = orig.to_lowercase().contains(": dts");
        cpu_sensors.push((is_cpu, is_dts));
    }

    let mut core_entries = Vec::new();
    let mut best_pkg: Option<(u8, bool, f64)> = None;
    for i in 0..reading_num {
        let off = reading_off + i * reading_size;
        if rd_u32(buf, off) != SENSOR_TYPE_TEMP {
            continue;
        }
        let sidx = rd_u32(buf, off + 4) as usize;
        let Some(&(is_cpu, is_dts)) = cpu_sensors.get(sidx) else { continue };
        if !is_cpu {
            continue;
        }
        let val = to_celsius_unit(rd_f64(buf, off + 284), &buf[off + 268..off + 284]);
        if !valid_temp(val) {
            continue;
        }
        let orig = cstr_lossy(&buf[off + 12..off + 140]);
        let label = if orig.is_empty() { cstr_lossy(&buf[off + 140..off + 268]) } else { orig };
        if let Some((kind, idx)) = parse_core_label(&label) {
            core_entries.push((kind, idx, val, is_dts));
        } else if let Some(rank) = parse_pkg_rank(&label) {
            let better = match best_pkg {
                None => true,
                Some((r, d, _)) => rank < r || (rank == r && is_dts && !d),
            };
            if better {
                best_pkg = Some((rank, is_dts, val));
            }
        }
    }
    let cores = resolve_core_temps(&core_entries, topo, false);
    let out = CpuTemps { package: best_pkg.map(|(_, _, v)| v), cores }.finalize(topo);
    (out.package.is_some() || !out.cores.is_empty()).then_some(out)
}

pub fn read_hwinfo(topo: &CoreTopology) -> Option<CpuTemps> {
    let shmem = MappedShmem::open(&["Global\\HWiNFO_SENS_SM2", "HWiNFO_SENS_SM2", "Local\\HWiNFO_SENS_SM2"])?;
    let _guard = MutexGuard::try_lock(&["Global\\HWiNFO_SM2_MUTEX", "HWiNFO_SM2_MUTEX"], 15);
    parse_hwinfo_bytes(shmem.as_slice(), topo)
}

pub fn parse_coretemp_bytes(buf: &[u8], topo: &CoreTopology) -> Option<CpuTemps> {
    if buf.len() < 2686 {
        return None;
    }
    let core_cnt = rd_u32(buf, 1536) as usize;
    let cpu_cnt = rd_u32(buf, 1540) as usize;
    if !(1..=256).contains(&core_cnt) || !(1..=128).contains(&cpu_cnt) {
        return None;
    }
    let uc_fahrenheit = buf[2684] != 0;
    let uc_delta = buf[2685] != 0;
    let mut vals = Vec::with_capacity(core_cnt);
    for i in 0..core_cnt {
        let raw = rd_f32(buf, 1544 + i * 4) as f64;
        if !raw.is_finite() {
            continue;
        }
        let c = if uc_delta {
            let cpu_idx = (i * cpu_cnt) / core_cnt;
            let tjmax = rd_u32(buf, 1024 + cpu_idx * 4) as f64;
            if tjmax <= 0.0 || tjmax > 150.0 {
                continue;
            }
            if uc_fahrenheit { tjmax - raw * 5.0 / 9.0 } else { tjmax - raw }
        } else if uc_fahrenheit {
            (raw - 32.0) * 5.0 / 9.0
        } else {
            raw
        };
        if valid_temp(c) {
            vals.push((i, c));
        }
    }
    if vals.is_empty() {
        return None;
    }
    if core_cnt == 1 && topo.nphys > 1 {
        return Some(CpuTemps { package: Some(vals[0].1), cores: HashMap::new() });
    }
    let mut cores = HashMap::new();
    for (i, c) in vals {
        if i < topo.nphys {
            cores.insert(i, c);
        }
    }
    let out = CpuTemps { package: None, cores }.finalize(topo);
    (out.package.is_some() || !out.cores.is_empty()).then_some(out)
}

pub fn read_coretemp(topo: &CoreTopology) -> Option<CpuTemps> {
    let shmem = MappedShmem::open(&[
        "CoreTempMappingObjectEx",
        "CoreTempMappingObject",
        "Global\\CoreTempMappingObjectEx",
        "Global\\CoreTempMappingObject",
    ])?;
    parse_coretemp_bytes(shmem.as_slice(), topo)
}

// ------------------------------------------------------------------------- //
//  LibreHardwareMonitor / OpenHardwareMonitor over WMI
// ------------------------------------------------------------------------- //

#[derive(Default)]
pub struct HwState {
    /// None = still checking, Some(false) = not available, Some(true) = working
    pub ok: Option<bool>,
    pub package: Option<f64>,
    pub cores: HashMap<usize, f64>,
}

/// Polls the WMI sensor list every 2 seconds on its own thread, so the collector never waits on WMI.
pub struct HwMon {
    pub state: Arc<Mutex<HwState>>,
}

impl HwMon {
    pub fn start(topo: CoreTopology) -> HwMon {
        let state = Arc::new(Mutex::new(HwState::default()));
        let st = state.clone();
        let spawned = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                hwmon_thread(&st, &topo);
                st.lock().unwrap().ok = Some(false);
            });
        if spawned.is_err() {
            state.lock().unwrap().ok = Some(false);
        }
        HwMon { state }
    }
}

pub fn parse_lhm_rows(rows: &[(&str, &str, f64)], topo: &CoreTopology) -> CpuTemps {
    let mut core_entries = Vec::new();
    let mut best_pkg: Option<(u8, f64)> = None;
    for &(name, ident, val) in rows {
        if !ident.to_lowercase().contains("cpu") || !valid_temp(val) {
            continue;
        }
        if let Some((kind, idx)) = parse_core_label(name) {
            core_entries.push((kind, idx, val, false));
        } else if let Some(rank) = parse_pkg_rank(name) {
            if best_pkg.is_none_or(|(r, _)| rank < r) {
                best_pkg = Some((rank, val));
            }
        }
    }
    let cores = resolve_core_temps(&core_entries, topo, true);
    CpuTemps { package: best_pkg.map(|(_, v)| v), cores }.finalize(topo)
}

fn hwmon_connect() -> Option<Wmi> {
    for ns in ["ROOT\\LibreHardwareMonitor", "ROOT\\OpenHardwareMonitor"] {
        if let Some(w) = Wmi::connect(ns) {
            if !w.query("SELECT Name FROM Sensor", &["Name"]).is_empty() {
                return Some(w);
            }
        }
    }
    None
}

fn hwmon_thread(st: &Mutex<HwState>, topo: &CoreTopology) {
    loop {
        let Some(wmi) = hwmon_connect() else {
            {
                let mut s = st.lock().unwrap();
                s.ok = Some(false);
                s.package = None;
                s.cores.clear();
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        };
        let mut empty_polls = 0u32;
        loop {
            let raw_rows = wmi.query("SELECT Name, Identifier, Value FROM Sensor WHERE SensorType='Temperature'",
                                     &["Name", "Identifier", "Value"]);
            if raw_rows.is_empty() {
                empty_polls += 1;
                if empty_polls >= 3 {
                    break; // monitor exited or WMI namespace emptied; reconnect cleanly
                }
            } else {
                empty_polls = 0;
                let owned: Vec<(String, String, f64)> = raw_rows.iter()
                    .filter_map(|r| Some((r[0].as_str(), r[1].as_str(), r[2].num()?)))
                    .collect();
                let refs: Vec<(&str, &str, f64)> = owned.iter()
                    .map(|(n, i, v)| (n.as_str(), i.as_str(), *v))
                    .collect();
                let parsed = parse_lhm_rows(&refs, topo);
                let mut s = st.lock().unwrap();
                s.cores = parsed.cores;
                s.package = parsed.package;
                s.ok = Some(true);
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    }
}

pub enum WVal {
    Str(String),
    Num(f64),
    None,
}

impl WVal {
    fn as_str(&self) -> String {
        match self {
            WVal::Str(s) => s.clone(),
            WVal::Num(n) => n.to_string(),
            WVal::None => String::new(),
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            WVal::Num(n) => Some(*n),
            _ => None,
        }
    }
}

struct Bstr(*mut u16);

impl Bstr {
    fn new(s: &str) -> Bstr {
        Bstr(unsafe { SysAllocString(wide(s).as_ptr()) })
    }
}

impl Drop for Bstr {
    fn drop(&mut self) {
        unsafe { SysFreeString(self.0) };
    }
}

/// A connected IWbemServices for one namespace (raw COM through vtables).
pub struct Wmi {
    svc: *mut c_void,
}

impl Wmi {
    pub fn connect(namespace: &str) -> Option<Wmi> {
        unsafe {
            CoInitializeEx(null_mut(), 0); // COINIT_MULTITHREADED
            let clsid = GUID { a: 0x4590f811, b: 0x1d3a, c: 0x11d0, d: [0x89, 0x1f, 0x00, 0xaa, 0x00, 0x4b, 0x2e, 0x24] };
            let iid = GUID { a: 0xdc12a687, b: 0x737f, c: 0x11cf, d: [0x88, 0x4d, 0x00, 0xaa, 0x00, 0x4b, 0x2e, 0x24] };
            let mut loc = null_mut();
            if CoCreateInstance(&clsid, null_mut(), 1, &iid, &mut loc) < 0 || loc.is_null() {
                return None;
            }
            type Connect = unsafe extern "system" fn(*mut c_void, *mut u16, *mut u16, *mut u16, *mut u16, i32,
                                                     *mut u16, *mut c_void, *mut *mut c_void) -> i32;
            let connect: Connect = std::mem::transmute(vtbl(loc, 3));
            let ns = Bstr::new(namespace);
            let mut svc = null_mut();
            let hr = connect(loc, ns.0, null_mut(), null_mut(), null_mut(), 0, null_mut(), null_mut(), &mut svc);
            com_release(loc);
            if hr < 0 || svc.is_null() {
                return None;
            }
            // RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE
            CoSetProxyBlanket(svc, 10, 0, std::ptr::null(), 3, 3, null_mut(), 0);
            Some(Wmi { svc })
        }
    }

    /// Run a WQL query and read the named properties of each row.
    pub fn query(&self, wql: &str, fields: &[&str]) -> Vec<Vec<WVal>> {
        let mut rows = Vec::new();
        unsafe {
            type Exec = unsafe extern "system" fn(*mut c_void, *mut u16, *mut u16, i32, *mut c_void,
                                                  *mut *mut c_void) -> i32;
            let exec: Exec = std::mem::transmute(vtbl(self.svc, 20));
            let (lang, q) = (Bstr::new("WQL"), Bstr::new(wql));
            let mut en = null_mut();
            // WBEM_FLAG_RETURN_IMMEDIATELY | WBEM_FLAG_FORWARD_ONLY
            if exec(self.svc, lang.0, q.0, 0x30, null_mut(), &mut en) < 0 || en.is_null() {
                return rows;
            }
            type Next = unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void, *mut u32) -> i32;
            type Get = unsafe extern "system" fn(*mut c_void, *const u16, i32, *mut VARIANT, *mut i32, *mut i32) -> i32;
            let next: Next = std::mem::transmute(vtbl(en, 4));
            let wfields: Vec<Vec<u16>> = fields.iter().map(|f| wide(f)).collect();
            loop {
                let mut obj = null_mut();
                let mut got = 0u32;
                if next(en, 5000, 1, &mut obj, &mut got) != 0 || got == 0 || obj.is_null() {
                    break;
                }
                let get: Get = std::mem::transmute(vtbl(obj, 4));
                let mut row = Vec::with_capacity(fields.len());
                for f in &wfields {
                    let mut v: VARIANT = std::mem::zeroed();
                    let val = if get(obj, f.as_ptr(), 0, &mut v, null_mut(), null_mut()) >= 0 {
                        let p = v.data.as_ptr() as *const u8;
                        match v.vt {
                            8 => WVal::Str(from_wide_ptr(*(p as *const *const u16))),
                            4 => WVal::Num(*(p as *const f32) as f64),
                            5 => WVal::Num(*(p as *const f64)),
                            3 => WVal::Num(*(p as *const i32) as f64),
                            19 => WVal::Num(*(p as *const u32) as f64),
                            _ => WVal::None,
                        }
                    } else {
                        WVal::None
                    };
                    VariantClear(&mut v);
                    row.push(val);
                }
                com_release(obj);
                rows.push(row);
            }
            com_release(en);
        }
        rows
    }
}

impl Drop for Wmi {
    fn drop(&mut self) {
        unsafe { com_release(self.svc) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u32(buf: &mut [u8], off: usize, v: u32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_f32(buf: &mut [u8], off: usize, v: f32) {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_f64(buf: &mut [u8], off: usize, v: f64) {
        buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    fn put_str(buf: &mut [u8], off: usize, max: usize, s: &[u8]) {
        let n = s.len().min(max.saturating_sub(1));
        buf[off..off + n].copy_from_slice(&s[..n]);
    }

    fn make_hwinfo_buf(sensors: &[&str], readings: &[(u32, u32, &str, &[u8], f64)]) -> Vec<u8> {
        let hdr_sz = 44usize;
        let sens_sz = 264usize;
        let read_sz = 316usize;
        let sens_off = hdr_sz;
        let read_off = sens_off + sensors.len() * sens_sz;
        let mut buf = vec![0u8; read_off + readings.len() * read_sz];
        put_u32(&mut buf, 0, 0x5369_5748);
        put_u32(&mut buf, 4, 1);
        put_u32(&mut buf, 8, 1);
        put_u32(&mut buf, 20, sens_off as u32);
        put_u32(&mut buf, 24, sens_sz as u32);
        put_u32(&mut buf, 28, sensors.len() as u32);
        put_u32(&mut buf, 32, read_off as u32);
        put_u32(&mut buf, 36, read_sz as u32);
        put_u32(&mut buf, 40, readings.len() as u32);
        for (i, s) in sensors.iter().enumerate() {
            let o = sens_off + i * sens_sz;
            put_str(&mut buf, o + 8, 128, s.as_bytes());
        }
        for (i, &(typ, sidx, label, unit, val)) in readings.iter().enumerate() {
            let o = read_off + i * read_sz;
            put_u32(&mut buf, o, typ);
            put_u32(&mut buf, o + 4, sidx);
            put_str(&mut buf, o + 12, 128, label.as_bytes());
            put_str(&mut buf, o + 268, 16, unit);
            put_f64(&mut buf, o + 284, val);
        }
        buf
    }

    #[test]
    fn hybrid_topology_maps_p_and_e_cores() {
        // 2 P-cores (threads 0..4, eff=1) + 4 E-cores (threads 4..8, eff=0)
        let topo = CoreTopology::from_groups(
            8,
            &[
                (1, vec![0, 1]),
                (1, vec![2, 3]),
                (0, vec![4]),
                (0, vec![5]),
                (0, vec![6]),
                (0, vec![7]),
            ],
        );
        assert_eq!(topo.nphys, 6);
        assert_eq!(topo.core_map, vec![0, 0, 1, 1, 2, 3, 4, 5]);
        assert_eq!(topo.p_cores, vec![0, 1]);
        assert_eq!(topo.e_cores, vec![2, 3, 4, 5]);
    }

    #[test]
    fn core_label_parsing_accepts_cores_and_rejects_noise() {
        assert_eq!(parse_core_label("Core #1"), Some((CoreKind::Any, 1)));
        assert_eq!(parse_core_label("CPU Core #4"), Some((CoreKind::Any, 4)));
        assert_eq!(parse_core_label("Core 0"), Some((CoreKind::Any, 0)));
        assert_eq!(parse_core_label("Core0"), Some((CoreKind::Any, 0)));
        assert_eq!(parse_core_label("Core #2 (Tdie)"), Some((CoreKind::Any, 2)));
        assert_eq!(parse_core_label("P-core 3"), Some((CoreKind::P, 3)));
        assert_eq!(parse_core_label("E-core #2"), Some((CoreKind::E, 2)));
        assert_eq!(parse_core_label("Core 0 Distance to TjMax"), None);
        assert_eq!(parse_core_label("Core (Tctl/Tdie)"), None);
        assert_eq!(parse_core_label("Core Max"), None);
        assert_eq!(parse_core_label("Core Average"), None);
        assert_eq!(parse_core_label("CPU Package"), None);
        assert_eq!(parse_core_label("Core 0 T0"), None);
    }

    #[test]
    fn hwinfo_parses_hybrid_cores_rejects_tjmax_and_converts_f() {
        let topo = CoreTopology::from_groups(
            6,
            &[(1, vec![0, 1]), (1, vec![2, 3]), (0, vec![4]), (0, vec![5])],
        );
        let buf = make_hwinfo_buf(
            &[
                "CPU [#0]: Intel Core i5-13600K: DTS",
                "GPU [#0]: NVIDIA GeForce RTX 4070",
            ],
            &[
                (1, 0, "P-core 0", b"\xb0C", 51.0),
                (1, 0, "P-core 1", b"\xb0C", 54.0),
                (1, 0, "E-core 0", b"\xb0F", 104.0), // 40 C
                (1, 0, "E-core 1", b"\xb0C", 42.0),
                (1, 0, "Core 0 Distance to TjMax", b"\xb0C", 49.0),
                (1, 0, "CPU Package", b"\xb0C", 56.0),
                (1, 1, "Core 0", b"\xb0C", 77.0), // GPU sensor must be ignored
                (2, 0, "Core 0", b"V", 1.2),     // non-temp reading must be ignored
            ],
        );
        let t = parse_hwinfo_bytes(&buf, &topo).expect("hwinfo parsed");
        assert_eq!(t.package, Some(56.0));
        assert_eq!(t.cores.get(&0), Some(&51.0));
        assert_eq!(t.cores.get(&1), Some(&54.0));
        assert!((t.cores[&2] - 40.0).abs() < 1e-6);
        assert_eq!(t.cores.get(&3), Some(&42.0));
        assert_eq!(t.cores.len(), 4);
    }

    #[test]
    fn hwinfo_ryzen_apu_with_radeon_name_still_matches_cpu() {
        let topo = CoreTopology::from_groups(4, &[(0, vec![0, 1]), (0, vec![2, 3])]);
        let buf = make_hwinfo_buf(
            &["CPU [#0]: AMD Ryzen 9 6900HX with Radeon Graphics"],
            &[(1, 0, "CPU (Tctl/Tdie)", b"\xb0C", 63.5)],
        );
        let t = parse_hwinfo_bytes(&buf, &topo).expect("ryzen pkg parsed");
        assert_eq!(t.package, Some(63.5));
        assert!(t.cores.is_empty());
    }

    #[test]
    fn hwinfo_rejects_truncated_or_bad_magic() {
        let topo = CoreTopology::from_groups(2, &[(0, vec![0]), (0, vec![1])]);
        assert!(parse_hwinfo_bytes(&[0u8; 20], &topo).is_none());
        let mut buf = make_hwinfo_buf(&["CPU [#0]"], &[(1, 0, "Core 0", b"C", 45.0)]);
        put_u32(&mut buf, 40, 999); // out-of-bounds reading count
        assert!(parse_hwinfo_bytes(&buf, &topo).is_none());
    }

    #[test]
    fn coretemp_parses_delta_to_tjmax_and_single_sensor_ryzen() {
        let topo = CoreTopology::from_groups(4, &[(0, vec![0, 1]), (0, vec![2, 3])]);
        let mut buf = vec![0u8; 4740];
        put_u32(&mut buf, 1024, 100); // TjMax = 100 C
        put_u32(&mut buf, 1536, 2);   // 2 cores
        put_u32(&mut buf, 1540, 1);   // 1 CPU
        put_f32(&mut buf, 1544, 45.0);
        put_f32(&mut buf, 1548, 38.0);
        buf[2684] = 0; // Celsius
        buf[2685] = 1; // Delta to TjMax
        let t = parse_coretemp_bytes(&buf, &topo).expect("coretemp parsed");
        assert_eq!(t.cores.get(&0), Some(&55.0));
        assert_eq!(t.cores.get(&1), Some(&62.0));
        assert_eq!(t.package, Some(62.0));

        // AMD Ryzen where Core Temp exposes 1 composite sensor (uiCoreCnt=1) on multi-core CPU
        put_u32(&mut buf, 1536, 1);
        buf[2685] = 0;
        put_f32(&mut buf, 1544, 67.0);
        let t2 = parse_coretemp_bytes(&buf, &topo).expect("single sensor coretemp");
        assert_eq!(t2.package, Some(67.0));
        assert!(t2.cores.is_empty());
    }

    #[test]
    fn ryzen_package_sensor_requires_a_valid_reading() {
        let groups: Vec<_> = (0..16).map(|i| (0, vec![i * 2, i * 2 + 1])).collect();
        let topo = CoreTopology::from_groups(32, &groups);
        let read = |value| parse_lhm_rows(
            &[("Core (Tctl/Tdie)", "/amdcpu/0/temperature/2", value)], &topo);
        let unavailable = read(0.0);
        assert_eq!(unavailable.package, None);
        assert!(unavailable.cores.is_empty());
        let available = read(63.5);
        assert_eq!(available.package, Some(63.5));
        assert!(available.cores.is_empty());
        assert_eq!(select_cpu_temps(&[Some(available.clone())], None), available);
    }

    #[test]
    fn lhm_rows_and_source_selection() {
        let topo = CoreTopology::from_groups(4, &[(0, vec![0, 1]), (0, vec![2, 3])]);
        let lhm = parse_lhm_rows(
            &[
                ("CPU Package", "/intelcpu/0/temperature/2", 61.0),
                ("CPU Core #1", "/intelcpu/0/temperature/0", 58.0),
                ("CPU Core #2", "/intelcpu/0/temperature/1", 60.0),
                ("GPU Core", "/gpu-nvidia/0/temperature/0", 70.0),
            ],
            &topo,
        );
        assert_eq!(lhm.package, Some(61.0));
        assert_eq!(lhm.cores.get(&0), Some(&58.0));
        assert_eq!(lhm.cores.get(&1), Some(&60.0));

        let pkg_only = CpuTemps { package: Some(50.0), cores: HashMap::new() };
        let chosen = select_cpu_temps(&[Some(pkg_only), Some(lhm.clone()), None], Some(40.0));
        assert_eq!(chosen, lhm);
        let acpi_only = select_cpu_temps(&[None, None], Some(44.0));
        assert_eq!(acpi_only.package, Some(44.0));
        assert!(acpi_only.cores.is_empty());
    }

    #[test]
    fn live_core_topology_has_valid_bounds() {
        let topo = CoreTopology::detect(16);
        assert!(topo.nphys >= 1 && topo.nphys <= 16);
        assert_eq!(topo.core_map.len(), 16);
        assert!(topo.core_map.iter().all(|&c| c < topo.nphys));
    }
}
