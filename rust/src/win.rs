//! Hand-written bindings for the small slice of the Windows API wtop uses.
//! `raw-dylib` means no import libraries are needed at link time.
#![allow(non_snake_case, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;
use std::ptr::null_mut;

pub type HANDLE = *mut c_void;
pub type BOOL = i32;

pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const WAIT_OBJECT_0: u32 = 0;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct COORD {
    pub x: i16,
    pub y: i16,
}

#[repr(C)]
#[derive(Default)]
pub struct CSBI {
    pub size: COORD,
    pub cursor: COORD,
    pub attr: u16,
    pub left: i16,
    pub top: i16,
    pub right: i16,
    pub bottom: i16,
    pub max: COORD,
}

#[repr(C)]
#[derive(Default)]
pub struct MEMORYSTATUSEX {
    pub length: u32,
    pub load: u32,
    pub total_phys: u64,
    pub avail_phys: u64,
    pub total_page: u64,
    pub avail_page: u64,
    pub total_virt: u64,
    pub avail_virt: u64,
    pub avail_ext: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SYSTEMTIME {
    pub year: u16,
    pub month: u16,
    pub dow: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct SYSTEM_POWER_STATUS {
    pub ac: u8,
    pub flag: u8,
    pub percent: u8,
    pub saver: u8,
    pub life: u32,
    pub full: u32,
}

#[repr(C)]
pub struct SP_DEVICE_INTERFACE_DATA {
    pub cb_size: u32,
    pub interface_class_guid: GUID,
    pub flags: u32,
    pub reserved: usize,
}

#[repr(C)]
#[derive(Default)]
pub struct PDH_FMT_COUNTERVALUE {
    pub status: u32,
    pub _pad: u32,
    pub value: f64,
}

#[repr(C)]
pub struct GUID {
    pub a: u32,
    pub b: u16,
    pub c: u16,
    pub d: [u8; 8],
}

#[repr(C)]
pub struct VARIANT {
    pub vt: u16,
    pub r1: u16,
    pub r2: u16,
    pub r3: u16,
    pub data: [u64; 2],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct MINMAXINFO {
    pub reserved: POINT,
    pub max_size: POINT,
    pub max_position: POINT,
    pub min_track_size: POINT,
    pub max_track_size: POINT,
}

#[repr(C)]
#[derive(Default)]
pub struct MSG {
    pub hwnd: HANDLE,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    pub time: u32,
    pub pt: POINT,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HANDLE,
    pub erase: BOOL,
    pub paint: RECT,
    pub restore: BOOL,
    pub inc_update: BOOL,
    pub reserved: [u8; 32],
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cb_size: u32,
    pub style: u32,
    pub wnd_proc: unsafe extern "system" fn(HANDLE, u32, usize, isize) -> isize,
    pub cls_extra: i32,
    pub wnd_extra: i32,
    pub instance: HANDLE,
    pub icon: HANDLE,
    pub cursor: HANDLE,
    pub background: HANDLE,
    pub menu_name: *const u16,
    pub class_name: *const u16,
    pub icon_sm: HANDLE,
}

#[repr(C)]
#[derive(Default)]
pub struct TEXTMETRICW {
    pub height: i32,
    pub ascent: i32,
    pub descent: i32,
    pub internal_leading: i32,
    pub external_leading: i32,
    pub ave_char_width: i32,
    pub max_char_width: i32,
    pub weight: i32,
    pub overhang: i32,
    pub digitized_aspect_x: i32,
    pub digitized_aspect_y: i32,
    pub first_char: u16,
    pub last_char: u16,
    pub default_char: u16,
    pub break_char: u16,
    pub italic: u8,
    pub underlined: u8,
    pub struck_out: u8,
    pub pitch_and_family: u8,
    pub char_set: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct MEMORY_BASIC_INFORMATION {
    pub base_address: usize,
    pub allocation_base: usize,
    pub allocation_protect: u32,
    #[cfg(target_pointer_width = "64")]
    pub partition_id: u16,
    pub region_size: usize,
    pub state: u32,
    pub protect: u32,
    pub typ: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetStdHandle(n: u32) -> HANDLE;
    pub fn SetStdHandle(n: u32, h: HANDLE) -> BOOL;
    pub fn GetFileType(h: HANDLE) -> u32;
    pub fn AttachConsole(pid: u32) -> BOOL;
    pub fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *const c_void,
                       disp: u32, flags: u32, tmpl: HANDLE) -> HANDLE;
    pub fn DeviceIoControl(h: HANDLE, code: u32, in_buf: *const c_void, in_len: u32,
                           out_buf: *mut c_void, out_len: u32, bytes_ret: *mut u32,
                           overlapped: *mut c_void) -> BOOL;
    pub fn GetModuleHandleW(name: *const u16) -> HANDLE;
    pub fn MulDiv(n: i32, num: i32, den: i32) -> i32;
    pub fn GetConsoleMode(h: HANDLE, mode: *mut u32) -> BOOL;
    pub fn SetConsoleMode(h: HANDLE, mode: u32) -> BOOL;
    pub fn SetConsoleOutputCP(cp: u32) -> BOOL;
    pub fn GetConsoleOutputCP() -> u32;
    pub fn SetConsoleTitleW(title: *const u16) -> BOOL;
    pub fn GetConsoleTitleW(title: *mut u16, size: u32) -> u32;
    pub fn GetConsoleScreenBufferInfo(h: HANDLE, info: *mut CSBI) -> BOOL;
    pub fn GetNumberOfConsoleInputEvents(h: HANDLE, n: *mut u32) -> BOOL;
    pub fn ReadConsoleInputW(h: HANDLE, buf: *mut [u32; 5], len: u32, read: *mut u32) -> BOOL;
    pub fn SetConsoleCtrlHandler(f: Option<unsafe extern "system" fn(u32) -> BOOL>, add: BOOL) -> BOOL;
    pub fn CreateEventW(attr: *const c_void, manual: BOOL, initial: BOOL, name: *const u16) -> HANDLE;
    pub fn SetEvent(h: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn WaitForMultipleObjects(n: u32, h: *const HANDLE, all: BOOL, ms: u32) -> u32;
    pub fn GetTickCount64() -> u64;
    pub fn GlobalMemoryStatusEx(m: *mut MEMORYSTATUSEX) -> BOOL;
    pub fn GetLogicalProcessorInformationEx(rel: u32, buf: *mut u8, len: *mut u32) -> BOOL;
    pub fn GetActiveProcessorGroupCount() -> u16;
    pub fn GetActiveProcessorCount(group: u16) -> u32;
    pub fn OpenFileMappingW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
    pub fn MapViewOfFile(h: HANDLE, access: u32, off_hi: u32, off_lo: u32, bytes: usize) -> *const c_void;
    pub fn UnmapViewOfFile(addr: *const c_void) -> BOOL;
    pub fn VirtualQuery(addr: *const c_void, buf: *mut MEMORY_BASIC_INFORMATION, len: usize) -> usize;
    pub fn OpenMutexW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
    pub fn ReleaseMutex(h: HANDLE) -> BOOL;
    pub fn GetSystemPowerStatus(s: *mut SYSTEM_POWER_STATUS) -> BOOL;
    pub fn GetLogicalDriveStringsW(len: u32, buf: *mut u16) -> u32;
    pub fn GetDriveTypeW(root: *const u16) -> u32;
    pub fn GetVolumeInformationW(root: *const u16, vol: *mut u16, vol_len: u32, serial: *mut u32,
                                 maxc: *mut u32, flags: *mut u32, fs: *mut u16, fs_len: u32) -> BOOL;
    pub fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> BOOL;
    pub fn SetErrorMode(mode: u32) -> u32;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    pub fn GetLastError() -> u32;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: *mut u16, len: *mut u32) -> BOOL;
    pub fn GetPriorityClass(h: HANDLE) -> u32;
    pub fn GetLocalTime(t: *mut SYSTEMTIME);
    pub fn FileTimeToSystemTime(ft: *const u64, st: *mut SYSTEMTIME) -> BOOL;
    pub fn SystemTimeToTzSpecificLocalTime(tz: *const c_void, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME) -> BOOL;
    pub fn LoadLibraryW(name: *const u16) -> HANDLE;
    pub fn GetProcAddress(m: HANDLE, name: *const u8) -> *const c_void;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    pub fn OpenProcessToken(h: HANDLE, access: u32, tok: *mut HANDLE) -> BOOL;
    pub fn GetTokenInformation(t: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> BOOL;
    pub fn GetLengthSid(sid: *const c_void) -> u32;
    pub fn LookupAccountSidW(sys: *const u16, sid: *const c_void, name: *mut u16, nlen: *mut u32,
                             dom: *mut u16, dlen: *mut u32, usage: *mut u32) -> BOOL;
    pub fn RegOpenKeyExW(key: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
    pub fn RegQueryValueExW(key: isize, name: *const u16, res: *mut u32, typ: *mut u32, data: *mut u8,
                            len: *mut u32) -> i32;
    pub fn RegCloseKey(key: isize) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    pub fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    pub fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

#[link(name = "pdh", kind = "raw-dylib")]
extern "system" {
    pub fn PdhOpenQueryW(src: *const u16, user: usize, q: *mut isize) -> u32;
    pub fn PdhAddEnglishCounterW(q: isize, path: *const u16, user: usize, c: *mut isize) -> u32;
    pub fn PdhCollectQueryData(q: isize) -> u32;
    pub fn PdhGetFormattedCounterValue(c: isize, fmt: u32, typ: *mut u32, v: *mut PDH_FMT_COUNTERVALUE) -> u32;
    pub fn PdhGetFormattedCounterArrayW(c: isize, fmt: u32, size: *mut u32, n: *mut u32, buf: *mut u8) -> u32;
}

#[link(name = "iphlpapi", kind = "raw-dylib")]
extern "system" {
    pub fn GetAdaptersAddresses(family: u32, flags: u32, res: *mut c_void, buf: *mut u8, len: *mut u32) -> u32;
    pub fn GetIfEntry2(row: *mut u8) -> u32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    pub fn CoInitializeEx(res: *mut c_void, flags: u32) -> i32;
    pub fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID,
                            out: *mut *mut c_void) -> i32;
    pub fn CoSetProxyBlanket(proxy: *mut c_void, authn: u32, authz: u32, name: *const u16, level: u32,
                             imp: u32, auth: *mut c_void, caps: u32) -> i32;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, cls: *const u16, title: *const u16, style: u32,
                           x: i32, y: i32, w: i32, h: i32, parent: HANDLE, menu: HANDLE,
                           inst: HANDLE, param: *const c_void) -> HANDLE;
    pub fn ShowWindow(hwnd: HANDLE, cmd: i32) -> BOOL;
    pub fn UpdateWindow(hwnd: HANDLE) -> BOOL;
    pub fn DestroyWindow(hwnd: HANDLE) -> BOOL;
    pub fn DefWindowProcW(hwnd: HANDLE, msg: u32, wp: usize, lp: isize) -> isize;
    pub fn PostQuitMessage(code: i32);
    pub fn PostMessageW(hwnd: HANDLE, msg: u32, wp: usize, lp: isize) -> BOOL;
    pub fn SendMessageW(hwnd: HANDLE, msg: u32, wp: usize, lp: isize) -> isize;
    pub fn GetMessageW(msg: *mut MSG, hwnd: HANDLE, min: u32, max: u32) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> isize;
    pub fn BeginPaint(hwnd: HANDLE, ps: *mut PAINTSTRUCT) -> HANDLE;
    pub fn EndPaint(hwnd: HANDLE, ps: *const PAINTSTRUCT) -> BOOL;
    pub fn GetDC(hwnd: HANDLE) -> HANDLE;
    pub fn ReleaseDC(hwnd: HANDLE, hdc: HANDLE) -> i32;
    pub fn InvalidateRect(hwnd: HANDLE, rect: *const RECT, erase: BOOL) -> BOOL;
    pub fn GetClientRect(hwnd: HANDLE, rect: *mut RECT) -> BOOL;
    pub fn GetWindowRect(hwnd: HANDLE, rect: *mut RECT) -> BOOL;
    pub fn FillRect(hdc: HANDLE, rect: *const RECT, brush: HANDLE) -> i32;
    pub fn ScreenToClient(hwnd: HANDLE, pt: *mut POINT) -> BOOL;
    pub fn LoadIconW(inst: HANDLE, name: *const u16) -> HANDLE;
    pub fn LoadCursorW(inst: HANDLE, name: *const u16) -> HANDLE;
    pub fn LoadImageW(inst: HANDLE, name: *const u16, typ: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
    pub fn GetSystemMetrics(idx: i32) -> i32;
    pub fn SetTimer(hwnd: HANDLE, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(hwnd: HANDLE, id: usize) -> BOOL;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> BOOL;
    pub fn SetProcessDPIAware() -> BOOL;
    pub fn SetWindowLongPtrW(hwnd: HANDLE, idx: i32, val: isize) -> isize;
    pub fn GetWindowLongPtrW(hwnd: HANDLE, idx: i32) -> isize;
    pub fn SetWindowPos(hwnd: HANDLE, after: HANDLE, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    pub fn CreateCompatibleDC(hdc: HANDLE) -> HANDLE;
    pub fn DeleteDC(hdc: HANDLE) -> BOOL;
    pub fn CreateCompatibleBitmap(hdc: HANDLE, w: i32, h: i32) -> HANDLE;
    pub fn SelectObject(hdc: HANDLE, obj: HANDLE) -> HANDLE;
    pub fn DeleteObject(obj: HANDLE) -> BOOL;
    pub fn BitBlt(dst: HANDLE, x: i32, y: i32, w: i32, h: i32, src: HANDLE, sx: i32, sy: i32, rop: u32) -> BOOL;
    pub fn PatBlt(hdc: HANDLE, x: i32, y: i32, w: i32, h: i32, rop: u32) -> BOOL;
    pub fn CreateFontW(h: i32, w: i32, esc: i32, ori: i32, weight: i32, italic: u32, ul: u32,
                       strike: u32, cs: u32, out_p: u32, clip_p: u32, qual: u32, pf: u32,
                       face: *const u16) -> HANDLE;
    pub fn CreateSolidBrush(color: u32) -> HANDLE;
    pub fn CreatePen(style: i32, width: i32, color: u32) -> HANDLE;
    pub fn GetStockObject(obj: i32) -> HANDLE;
    pub fn SetDCPenColor(hdc: HANDLE, color: u32) -> u32;
    pub fn SetDCBrushColor(hdc: HANDLE, color: u32) -> u32;
    pub fn GetTextMetricsW(hdc: HANDLE, tm: *mut TEXTMETRICW) -> BOOL;
    pub fn GetTextFaceW(hdc: HANDLE, c: i32, name: *mut u16) -> i32;
    pub fn SetTextColor(hdc: HANDLE, color: u32) -> u32;
    pub fn SetBkMode(hdc: HANDLE, mode: i32) -> i32;
    pub fn ExtTextOutW(hdc: HANDLE, x: i32, y: i32, opts: u32, rc: *const RECT, s: *const u16,
                       len: u32, dx: *const i32) -> BOOL;
    pub fn MoveToEx(hdc: HANDLE, x: i32, y: i32, pt: *mut POINT) -> BOOL;
    pub fn LineTo(hdc: HANDLE, x: i32, y: i32) -> BOOL;
    pub fn PolyBezier(hdc: HANDLE, pts: *const POINT, cnt: u32) -> BOOL;
    pub fn Polygon(hdc: HANDLE, pts: *const POINT, cnt: u32) -> BOOL;
}

#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    pub fn CallNtPowerInformation(level: i32, in_buf: *const c_void, in_len: u32,
                                  out_buf: *mut c_void, out_len: u32) -> i32;
}

#[link(name = "setupapi", kind = "raw-dylib")]
extern "system" {
    pub fn SetupDiGetClassDevsW(guid: *const GUID, enumerator: *const u16,
                                hwnd: HANDLE, flags: u32) -> HANDLE;
    pub fn SetupDiEnumDeviceInterfaces(info: HANDLE, dev: *const c_void, guid: *const GUID,
                                       index: u32, data: *mut SP_DEVICE_INTERFACE_DATA) -> BOOL;
    pub fn SetupDiGetDeviceInterfaceDetailW(info: HANDLE, data: *mut SP_DEVICE_INTERFACE_DATA,
                                            detail: *mut u8, detail_sz: u32,
                                            req_sz: *mut u32, dev_info: *mut c_void) -> BOOL;
    pub fn SetupDiDestroyDeviceInfoList(info: HANDLE) -> BOOL;
}

#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    pub fn SysAllocString(s: *const u16) -> *mut u16;
    pub fn SysFreeString(s: *mut u16);
    pub fn VariantClear(v: *mut VARIANT) -> i32;
}

// ------------------------------------------------------------------------- //
//  Small helpers
// ------------------------------------------------------------------------- //

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Read a NUL-terminated UTF-16 string.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Call a COM method by vtable index.
pub unsafe fn vtbl(obj: *mut c_void, index: usize) -> *const c_void {
    let vt = *(obj as *const *const *const c_void);
    *vt.add(index)
}

pub unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(vtbl(obj, 2));
        f(obj);
    }
}

pub fn reg_read(path: &str, name: &str) -> Option<Vec<u8>> {
    const HKLM: isize = 0x8000_0002u32 as i32 as isize;
    unsafe {
        let mut key = 0isize;
        if RegOpenKeyExW(HKLM, wide(path).as_ptr(), 0, 0x20019, &mut key) != 0 {
            return None;
        }
        let n = wide(name);
        let mut len = 0u32;
        let mut typ = 0u32;
        let mut out = None;
        if RegQueryValueExW(key, n.as_ptr(), null_mut(), &mut typ, null_mut(), &mut len) == 0 && len > 0 {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(key, n.as_ptr(), null_mut(), &mut typ, buf.as_mut_ptr(), &mut len) == 0 {
                buf.truncate(len as usize);
                out = Some(buf);
            }
        }
        RegCloseKey(key);
        out
    }
}

pub fn local_time() -> SYSTEMTIME {
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    t
}

/// Unix seconds -> local SYSTEMTIME.
pub fn unix_to_local(secs: f64) -> Option<SYSTEMTIME> {
    let ft = ((secs + 11_644_473_600.0) * 1e7) as u64;
    let mut utc = SYSTEMTIME::default();
    let mut loc = SYSTEMTIME::default();
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0 {
            return None;
        }
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0 {
            return None;
        }
    }
    Some(loc)
}

pub fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub struct Handle(pub HANDLE);

impl Handle {
    pub fn open_process(access: u32, pid: u32) -> Option<Handle> {
        let h = unsafe { OpenProcess(access, 0, pid) };
        if h.is_null() {
            None
        } else {
            Some(Handle(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

pub const PROCESS_TERMINATE: u32 = 0x0001;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const FILE_MAP_READ: u32 = 0x0004;
pub const SYNCHRONIZE: u32 = 0x0010_0000;

// ------------------------------------------------------------------------- //
//  PDH: performance counters (the Task Manager data source)
// ------------------------------------------------------------------------- //

const PDH_MORE_DATA: u32 = 0x8000_07D2;
const PDH_FMT_DOUBLE_NOCAP: u32 = 0x200 | 0x8000;

pub struct Pdh {
    q: isize,
}

// The query handle is only ever used from one thread at a time.
unsafe impl Send for Pdh {}

impl Pdh {
    pub fn new() -> Option<Pdh> {
        let mut q = 0isize;
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } != 0 {
            return None;
        }
        Some(Pdh { q })
    }

    pub fn add(&self, path: &str) -> Option<isize> {
        let mut h = 0isize;
        if unsafe { PdhAddEnglishCounterW(self.q, wide(path).as_ptr(), 0, &mut h) } != 0 {
            return None;
        }
        Some(h)
    }

    pub fn collect(&self) {
        unsafe { PdhCollectQueryData(self.q) };
    }

    pub fn value(&self, h: Option<isize>) -> Option<f64> {
        let h = h?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        let r = unsafe { PdhGetFormattedCounterValue(h, PDH_FMT_DOUBLE_NOCAP, null_mut(), &mut v) };
        if r != 0 || v.status > 1 {
            return None;
        }
        Some(v.value)
    }

    pub fn array(&self, h: Option<isize>) -> Vec<(String, f64)> {
        let Some(h) = h else { return Vec::new() };
        unsafe {
            let mut size = 0u32;
            let mut n = 0u32;
            let r = PdhGetFormattedCounterArrayW(h, PDH_FMT_DOUBLE_NOCAP, &mut size, &mut n, null_mut());
            if r != PDH_MORE_DATA || size == 0 {
                return Vec::new();
            }
            // items are 24 bytes and contain pointers: keep the buffer 8-byte aligned
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let r = PdhGetFormattedCounterArrayW(h, PDH_FMT_DOUBLE_NOCAP, &mut size, &mut n,
                                                 buf.as_mut_ptr() as *mut u8);
            if r != 0 {
                return Vec::new();
            }
            let base = buf.as_ptr() as *const u8;
            let mut out = Vec::with_capacity(n as usize);
            for i in 0..n as usize {
                let item = base.add(i * 24);
                let name = *(item as *const *const u16);
                let status = *(item.add(8) as *const u32);
                let value = *(item.add(16) as *const f64);
                if status <= 1 {
                    out.push((from_wide_ptr(name), value));
                }
            }
            out
        }
    }
}
