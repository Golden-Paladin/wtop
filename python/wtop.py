#!/usr/bin/env python3
"""wtop: a btop-style resource monitor for the Windows terminal.

Run:  python wtop.py            (needs: pip install psutil)
Keys: press h inside the app for help.
"""

import argparse
import atexit
import ctypes
import datetime
import json
import math
import msvcrt
import os
import platform
import shutil
import struct
import sys
import threading
import time
from collections import deque
from functools import lru_cache
from itertools import islice

import psutil

VERSION = "1.0.0"

# --------------------------------------------------------------------------- #
#  Colors / theme
# --------------------------------------------------------------------------- #


def hex2rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


@lru_cache(maxsize=8192)
def S(fg=None, bg=None, bold=False):
    """Build an absolute SGR style string (always starts with a reset)."""
    codes = ["0"]
    if bold:
        codes.append("1")
    if fg is not None:
        r, g, b = fg if isinstance(fg, tuple) else hex2rgb(fg)
        codes.append(f"38;2;{r};{g};{b}")
    if bg is not None:
        r, g, b = bg if isinstance(bg, tuple) else hex2rgb(bg)
        codes.append(f"48;2;{r};{g};{b}")
    return "\x1b[" + ";".join(codes) + "m"


def make_gradient(*stops, n=101):
    rgb = [hex2rgb(s) for s in stops]
    out = []
    for i in range(n):
        t = i / (n - 1) * (len(rgb) - 1)
        k = min(int(t), len(rgb) - 2)
        f = t - k
        a, b = rgb[k], rgb[k + 1]
        out.append(tuple(round(a[j] + (b[j] - a[j]) * f) for j in range(3)))
    return out


def gat(grad, t):
    """Gradient color at t in [0, 1]."""
    if t != t:  # NaN guard
        t = 0
    return grad[int(max(0.0, min(1.0, t)) * (len(grad) - 1))]


class T:  # theme
    main_fg = "#cccccc"
    title = "#ffffff"
    hi_fg = "#e05a5a"
    dim = "#7a7a7a"
    inactive = "#40403e"
    meter_bg = "#3a3a38"
    div = "#30302e"
    sel_bg = "#6a2f2f"
    sel_fg = "#ffffff"
    cpu_box = "#3d7b46"
    mem_box = "#8a882e"
    net_box = "#423ba5"
    proc_box = "#923535"
    gpu_box = "#7a4a9c"
    g_cpu = make_gradient("#77ca9b", "#cbc06c", "#dc4c4c")
    g_used = make_gradient("#592b26", "#d65a4a", "#ff4769")
    g_avail = make_gradient("#4e3f0e", "#c9a73f", "#ffe6a2")
    g_swap = make_gradient("#163350", "#3a8fc0", "#74e6fc")
    g_disk = make_gradient("#384f21", "#7fb04e", "#b5e685")
    g_down = make_gradient("#291f75", "#4f43a3", "#b0a9de")
    g_up = make_gradient("#620665", "#7d4180", "#dcafde")
    g_proc = make_gradient("#80d0a3", "#dcd179", "#d45454")


# Each theme: flat colors, then gradients as lists of hex stops.
_THEME_KEYS = ("main_fg", "title", "hi_fg", "dim", "inactive", "meter_bg", "div",
               "sel_bg", "sel_fg", "cpu_box", "mem_box", "net_box", "proc_box")
THEMES = {
    "Default": dict(
        main_fg="#cccccc", title="#ffffff", hi_fg="#e05a5a", dim="#7a7a7a", inactive="#40403e",
        meter_bg="#3a3a38", div="#30302e", sel_bg="#6a2f2f", sel_fg="#ffffff",
        cpu_box="#3d7b46", mem_box="#8a882e", net_box="#423ba5", proc_box="#923535", gpu_box="#7a4a9c",
        g_cpu=("#77ca9b", "#cbc06c", "#dc4c4c"), g_used=("#592b26", "#d65a4a", "#ff4769"),
        g_avail=("#4e3f0e", "#c9a73f", "#ffe6a2"), g_swap=("#163350", "#3a8fc0", "#74e6fc"),
        g_disk=("#384f21", "#7fb04e", "#b5e685"), g_down=("#291f75", "#4f43a3", "#b0a9de"),
        g_up=("#620665", "#7d4180", "#dcafde"), g_proc=("#80d0a3", "#dcd179", "#d45454")),
    "Nord": dict(
        main_fg="#d8dee9", title="#eceff4", hi_fg="#88c0d0", dim="#616e88", inactive="#434c5e",
        meter_bg="#3b4252", div="#3b4252", sel_bg="#4c566a", sel_fg="#eceff4",
        cpu_box="#5e81ac", mem_box="#5e81ac", net_box="#5e81ac", proc_box="#5e81ac", gpu_box="#5e81ac",
        g_cpu=("#a3be8c", "#ebcb8b", "#bf616a"), g_used=("#4c566a", "#81a1c1", "#bf616a"),
        g_avail=("#4c566a", "#8fbcbb", "#a3be8c"), g_swap=("#4c566a", "#81a1c1", "#88c0d0"),
        g_disk=("#4c566a", "#a3be8c", "#a3be8c"), g_down=("#3b4252", "#5e81ac", "#88c0d0"),
        g_up=("#3b4252", "#b48ead", "#d8b7d1"), g_proc=("#a3be8c", "#ebcb8b", "#bf616a")),
    "Gruvbox": dict(
        main_fg="#ebdbb2", title="#fbf1c7", hi_fg="#fe8019", dim="#928374", inactive="#504945",
        meter_bg="#3c3836", div="#3c3836", sel_bg="#665c54", sel_fg="#fbf1c7",
        cpu_box="#98971a", mem_box="#d79921", net_box="#458588", proc_box="#cc241d", gpu_box="#b16286",
        g_cpu=("#b8bb26", "#fabd2f", "#fb4934"), g_used=("#504945", "#d65d0e", "#fb4934"),
        g_avail=("#504945", "#d79921", "#fabd2f"), g_swap=("#504945", "#458588", "#83a598"),
        g_disk=("#504945", "#98971a", "#b8bb26"), g_down=("#3c3836", "#458588", "#83a598"),
        g_up=("#3c3836", "#b16286", "#d3869b"), g_proc=("#b8bb26", "#fabd2f", "#fb4934")),
    "Dracula": dict(
        main_fg="#f8f8f2", title="#ffffff", hi_fg="#ff79c6", dim="#6272a4", inactive="#44475a",
        meter_bg="#44475a", div="#44475a", sel_bg="#6272a4", sel_fg="#ffffff",
        cpu_box="#50fa7b", mem_box="#f1fa8c", net_box="#8be9fd", proc_box="#ff79c6", gpu_box="#bd93f9",
        g_cpu=("#50fa7b", "#f1fa8c", "#ff5555"), g_used=("#44475a", "#ffb86c", "#ff5555"),
        g_avail=("#44475a", "#f1fa8c", "#f1fa8c"), g_swap=("#44475a", "#8be9fd", "#8be9fd"),
        g_disk=("#44475a", "#50fa7b", "#50fa7b"), g_down=("#44475a", "#bd93f9", "#d6bcfa"),
        g_up=("#44475a", "#ff79c6", "#ffb3e0"), g_proc=("#50fa7b", "#f1fa8c", "#ff5555")),
    "Monochrome": dict(
        main_fg="#c8c8c8", title="#ffffff", hi_fg="#ffffff", dim="#7a7a7a", inactive="#3a3a3a",
        meter_bg="#2e2e2e", div="#3a3a3a", sel_bg="#505050", sel_fg="#ffffff",
        cpu_box="#8a8a8a", mem_box="#8a8a8a", net_box="#8a8a8a", proc_box="#8a8a8a", gpu_box="#8a8a8a",
        g_cpu=("#606060", "#a0a0a0", "#ffffff"), g_used=("#404040", "#909090", "#ffffff"),
        g_avail=("#404040", "#909090", "#ffffff"), g_swap=("#404040", "#909090", "#ffffff"),
        g_disk=("#404040", "#909090", "#ffffff"), g_down=("#404040", "#909090", "#ffffff"),
        g_up=("#404040", "#909090", "#ffffff"), g_proc=("#808080", "#c0c0c0", "#ffffff")),
}


def apply_theme(name):
    th = THEMES.get(name, THEMES["Default"])
    for k, v in th.items():
        setattr(T, k, make_gradient(*v) if k.startswith("g_") else v)


BOX_CHARS = {True: "╭╮╰╯", False: "┌┐└┘"}
ROUNDED = [True]  # mutable flag set from the options menu


# --------------------------------------------------------------------------- #
#  Formatting helpers
# --------------------------------------------------------------------------- #

UNITS = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"]


def fmt_bytes(n, short=False):
    f = float(max(0, n))
    i = 0
    while f >= 1024 and i < len(UNITS) - 1:
        f /= 1024
        i += 1
    if short:
        u = UNITS[i][0]
        if i == 0:
            return f"{int(f)}B"
        return (f"{f:.0f}" if f >= 100 else f"{f:.1f}") + u
    if i == 0:
        return f"{int(f)} B"
    return (f"{f:.0f}" if f >= 100 else f"{f:.1f}" if f >= 10 else f"{f:.2f}") + " " + UNITS[i]


def fmt_rate(n, short=False):
    return fmt_bytes(n, short) + "/s"


def fmt_duration(secs):
    secs = int(max(0, secs))
    d, rem = divmod(secs, 86400)
    h, rem = divmod(rem, 3600)
    m, s = divmod(rem, 60)
    return (f"{d}d " if d else "") + f"{h:02d}:{m:02d}:{s:02d}"


def clip(text, width):
    if width <= 0:
        return ""
    if len(text) <= width:
        return text
    return text[: max(0, width - 1)] + "…" if width > 1 else text[:width]


def get_cpu_name():
    try:
        import winreg
        k = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE,
                           r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        name = winreg.QueryValueEx(k, "ProcessorNameString")[0]
    except OSError:
        name = platform.processor() or "CPU"
    for junk in ("(R)", "(TM)", "(tm)", "(r)", " CPU", " Processor"):
        name = name.replace(junk, "")
    name = name.split("@")[0]
    for tail in ("with Radeon Graphics", "w/ Radeon", "-Core"):
        if tail in name:
            name = name.split(tail)[0]
    return " ".join(name.split())


def _safe(fn, default):
    try:
        return fn()
    except (psutil.AccessDenied, psutil.ZombieProcess, OSError):
        return default


# --------------------------------------------------------------------------- #
#  Fast process snapshot: one NtQuerySystemInformation call for all processes
#  (psutil makes one such call *per process*, which is far too slow per tick).
# --------------------------------------------------------------------------- #

_IS_64 = ctypes.sizeof(ctypes.c_void_p) == 8
_EPOCH_DIFF = 11644473600  # seconds between 1601-01-01 and 1970-01-01


class NtProcSnapshot:
    STATUS_INFO_LENGTH_MISMATCH = 0xC0000004
    SystemProcessInformation = 5

    def __init__(self):
        self.ntdll = ctypes.WinDLL("ntdll")
        self.fn = self.ntdll.NtQuerySystemInformation
        self.fn.restype = ctypes.c_ulong
        self.size = 1 << 20
        self.buf = ctypes.create_string_buffer(self.size)

    def query(self):
        """Returns list of (pid, ppid, name, threads, cpu_time_100ns, working_set, create_unix)."""
        ret = ctypes.c_ulong(0)
        for _ in range(8):
            st = self.fn(self.SystemProcessInformation, self.buf, self.size, ctypes.byref(ret))
            if st == self.STATUS_INFO_LENGTH_MISMATCH:
                self.size = max(self.size * 2, ret.value + 65536)
                self.buf = ctypes.create_string_buffer(self.size)
                continue
            if st != 0:
                raise OSError(f"NtQuerySystemInformation failed: 0x{st:08x}")
            break
        base = ctypes.addressof(self.buf)
        data = ctypes.string_at(base, ret.value)
        unpack = struct.unpack_from
        out = []
        off = 0
        while True:
            nxt, nthreads = unpack("<II", data, off)
            create, user, kernel = unpack("<qqq", data, off + 32)
            nlen, = unpack("<H", data, off + 56)
            nptr, = unpack("<Q", data, off + 64)
            pid, ppid = unpack("<QQ", data, off + 80)
            wset, = unpack("<Q", data, off + 144)
            if nptr and nlen:
                s = nptr - base
                name = data[s:s + nlen].decode("utf-16-le", "replace")
            else:
                name = "System Idle Process" if pid == 0 else ""
            ctime = create / 1e7 - _EPOCH_DIFF if create > 0 else psutil.boot_time()
            out.append((pid, ppid, name, nthreads, user + kernel, wset, ctime))
            if nxt == 0:
                break
            off += nxt
        return out


# --------------------------------------------------------------------------- #
#  Cell buffer with diff rendering (flicker free)
# --------------------------------------------------------------------------- #


class Buffer:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.ch = [[" "] * w for _ in range(h)]
        self.st = [[""] * w for _ in range(h)]

    def put(self, x, y, text, style=""):
        if y < 0 or y >= self.h or x >= self.w:
            return
        rc, rs = self.ch[y], self.st[y]
        for i, c in enumerate(text):
            xx = x + i
            if xx >= self.w:
                break
            if xx >= 0:
                rc[xx] = c
                rs[xx] = style

    def fill(self, x, y, w, h, style=""):
        for yy in range(y, y + h):
            self.put(x, yy, " " * w, style)

    def plain(self):
        return "\n".join("".join(r) for r in self.ch)


def render_diff(cur, prev):
    out = []
    w = cur.w
    for y in range(cur.h):
        rc, rs = cur.ch[y], cur.st[y]
        if prev is not None:
            pc, ps = prev.ch[y], prev.st[y]
            if pc == rc and ps == rs:
                continue
        x = 0
        while x < w:
            if prev is not None and pc[x] == rc[x] and ps[x] == rs[x]:
                x += 1
                continue
            out.append(f"\x1b[{y + 1};{x + 1}H")
            last = None
            while x < w and (prev is None or pc[x] != rc[x] or ps[x] != rs[x]):
                s = rs[x] or "\x1b[0m"
                if s != last:
                    out.append(s)
                    last = s
                out.append(rc[x])
                x += 1
    if out:
        out.append("\x1b[0m")
    return "".join(out)


# --------------------------------------------------------------------------- #
#  Drawing primitives
# --------------------------------------------------------------------------- #

_LB = [0, 0x40, 0x44, 0x46, 0x47]  # left column, filled from bottom
_RB = [0, 0x80, 0xA0, 0xB0, 0xB8]
_LT = [0, 0x01, 0x03, 0x07, 0x47]  # left column, filled from top
_RT = [0, 0x08, 0x18, 0x38, 0xB8]


def draw_box(buf, x, y, w, h, color):
    st = S(color)
    tl, tr, bl, br = BOX_CHARS[ROUNDED[0]]
    buf.put(x, y, tl + "─" * (w - 2) + tr, st)
    for i in range(1, h - 1):
        buf.put(x, y + i, "│", st)
        buf.put(x + w - 1, y + i, "│", st)
    buf.put(x, y + h - 1, bl + "─" * (w - 2) + br, st)


def label_width(segs):
    return sum(len(t) for t, _ in segs) + 2


def draw_label(buf, x, y, segs, color):
    """Draw ┐segments┌ on a border line, returns x after the label."""
    st = S(color)
    buf.put(x, y, "┐", st)
    cx = x + 1
    for t, s in segs:
        buf.put(cx, y, t, s)
        cx += len(t)
    buf.put(cx, y, "┌", st)
    return cx + 1


def draw_labels_right(buf, right_x, y, labels, color, min_x):
    """Draw labels right-aligned ending at right_x, skipping ones that don't fit."""
    cx = right_x
    for segs in labels:
        lw = label_width(segs)
        if cx - lw < min_x:
            break
        cx -= lw
        draw_label(buf, cx, y, segs, color)
        cx -= 1


def meter(buf, x, y, w, pct, grad):
    if w <= 0:
        return
    filled = round(max(0.0, min(100.0, pct)) / 100 * w)
    for i in range(w):
        if i < filled:
            buf.put(x + i, y, "■", S(gat(grad, i / max(w - 1, 1))))
        else:
            buf.put(x + i, y, "■", S(T.meter_bg))


def _tail(values, n):
    ln = len(values)
    return list(islice(values, max(0, ln - n), ln))


def graph(buf, x, y, w, h, values, maxval, grad, invert=False):
    """Braille graph: 2 samples per cell horizontally, 4 dots per cell vertically."""
    if w <= 0 or h <= 0:
        return
    n = w * 2
    vals = _tail(values, n)
    dots = h * 4
    lv = [0] * (n - len(vals))
    for v in vals:
        if maxval <= 0 or v <= 0:
            lv.append(0)
        else:
            lv.append(min(dots, max(1, round(v / maxval * dots))))
    for r in range(h):
        if invert:
            base, L, R, t = r * 4, _LT, _RT, (r + 0.5) / h
        else:
            base, L, R, t = (h - 1 - r) * 4, _LB, _RB, (h - 1 - r + 0.5) / h
        chars = []
        for c in range(w):
            a = lv[2 * c] - base
            b = lv[2 * c + 1] - base
            a = 0 if a < 0 else 4 if a > 4 else a
            b = 0 if b < 0 else 4 if b > 4 else b
            code = L[a] | R[b]
            chars.append(chr(0x2800 | code) if code else " ")
        buf.put(x, y + r, "".join(chars), S(gat(grad, t)))


def mini_graph(buf, x, y, w, values, grad, maxval=100.0):
    """Single-row braille graph, each cell colored by its own value."""
    if w <= 0:
        return
    n = w * 2
    vals = _tail(values, n)
    vals = [0.0] * (n - len(vals)) + vals
    for c in range(w):
        a, b = vals[2 * c], vals[2 * c + 1]
        la = 0 if a <= 0 else min(4, max(1, round(a / maxval * 4)))
        lb = 0 if b <= 0 else min(4, max(1, round(b / maxval * 4)))
        code = _LB[la] | _RB[lb]
        buf.put(x + c, y, chr(0x2800 | code) if code else " ",
                S(gat(grad, max(a, b) / maxval)))


# --------------------------------------------------------------------------- #
#  Sensors: GPU usage (PDH + DXGI), temperatures (HWiNFO, Core Temp, LHM/OHM, ACPI, NVML)
# --------------------------------------------------------------------------- #

_PDH_MORE_DATA = 0x800007D2
_PDH_FMT_DOUBLE_NOCAP = 0x200 | 0x8000
_FILE_MAP_READ = 0x0004
_SYNCHRONIZE = 0x00100000


class CoreTopology:
    def __init__(self, nphys, core_map, p_cores, e_cores):
        self.nphys = nphys
        self.core_map = core_map
        self.p_cores = p_cores
        self.e_cores = e_cores

    @classmethod
    def from_groups(cls, ncpu, cores):
        ncpu = max(1, int(ncpu or 1))
        if not cores:
            return cls(ncpu, list(range(ncpu)), [], [])
        nphys = len(cores)
        core_map = [(i * nphys) // ncpu for i in range(ncpu)]
        for phys_idx, (_, lps) in enumerate(cores):
            for lp in lps:
                if 0 <= lp < ncpu:
                    core_map[lp] = phys_idx
        effs = [eff for eff, _ in cores]
        min_eff, max_eff = min(effs), max(effs)
        p_cores, e_cores = [], []
        if max_eff > min_eff:
            for phys_idx, (eff, _) in enumerate(cores):
                (p_cores if eff == max_eff else e_cores).append(phys_idx)
        return cls(nphys, core_map, p_cores, e_cores)


def _read_processor_cores():
    k32 = ctypes.WinDLL("kernel32")
    k32.GetLogicalProcessorInformationEx.argtypes = [ctypes.c_uint32, ctypes.c_void_p,
                                                     ctypes.POINTER(ctypes.c_uint32)]
    k32.GetLogicalProcessorInformationEx.restype = ctypes.c_int
    k32.GetActiveProcessorGroupCount.argtypes = []
    k32.GetActiveProcessorGroupCount.restype = ctypes.c_uint16
    k32.GetActiveProcessorCount.argtypes = [ctypes.c_uint16]
    k32.GetActiveProcessorCount.restype = ctypes.c_uint32

    length = ctypes.c_uint32(0)
    k32.GetLogicalProcessorInformationEx(0, None, ctypes.byref(length))
    if not length.value:
        return []
    buf = ctypes.create_string_buffer(length.value)
    if not k32.GetLogicalProcessorInformationEx(0, buf, ctypes.byref(length)):
        return []
    group_cnt = max(1, k32.GetActiveProcessorGroupCount())
    group_bases = []
    base = 0
    for g in range(group_cnt):
        group_bases.append(base)
        base += k32.GetActiveProcessorCount(g)

    data = buf.raw[:length.value]
    ptr_sz = ctypes.sizeof(ctypes.c_void_p)
    ga_stride = ptr_sz + 8
    mask_fmt = "<Q" if _IS_64 else "<I"
    mask_bits = 64 if _IS_64 else 32
    off, out = 0, []
    while off + 32 <= len(data):
        size, = struct.unpack_from("<I", data, off + 4)
        if size < 32 or off + size > len(data):
            break
        eff = data[off + 9]
        gc, = struct.unpack_from("<H", data, off + 30)
        if 32 + gc * ga_stride <= size:
            lps = []
            for g in range(gc):
                ga = off + 32 + g * ga_stride
                mask, = struct.unpack_from(mask_fmt, data, ga)
                group, = struct.unpack_from("<H", data, ga + ptr_sz)
                if group < len(group_bases):
                    gbase = group_bases[group]
                    for b in range(mask_bits):
                        if (mask >> b) & 1:
                            lps.append(gbase + b)
            out.append((eff, lps))
        off += size
    return out


def detect_core_topology(ncpu):
    try:
        cores = _read_processor_cores()
    except (OSError, AttributeError, struct.error):
        cores = []
    return CoreTopology.from_groups(ncpu, cores)


def _valid_temp(c):
    return isinstance(c, (int, float)) and not math.isnan(c) and not math.isinf(c) and 0.0 < c < 150.0


_BLOCKED_CORE_WORDS = (
    "distance", "tjmax", "limit", "threshold", "throttle", "offset", "average", "avg",
    "max", "min", "thread", "vid", "clock", "power", "load", "usage", "voltage",
    "effective", "ratio", "hotspot", "package",
)
_CORE_SUFFIXES = ("(tctl/tdie)", "(tdie)", "(tctl)", "(dts)", "temperature", "temp", "tdie", "tctl", "dts")


def parse_core_label(label):
    low = str(label).strip().lower()
    if any(b in low for b in _BLOCKED_CORE_WORDS):
        return None
    s = low
    for _ in range(2):
        for suf in _CORE_SUFFIXES:
            if s.endswith(suf):
                s = s[:-len(suf)].strip()
                break
        else:
            break
    if s.startswith("cpu "):
        s = s[4:].strip()
    kind = rest = None
    for pfx in ("p-core", "pcore", "performance core"):
        if s.startswith(pfx):
            kind, rest = "p", s[len(pfx):]
            break
    if kind is None:
        for pfx in ("e-core", "ecore", "efficient core"):
            if s.startswith(pfx):
                kind, rest = "e", s[len(pfx):]
                break
    if kind is None and s.startswith("core"):
        kind, rest = "any", s[4:]
    if kind is None:
        return None
    tail = rest.strip()
    if tail.startswith("#"):
        tail = tail[1:].strip()
    if not tail or not tail.isascii() or not tail.isdigit():
        return None
    return kind, int(tail)


_PKG_RANKS = {
    "cpu package": 0, "cpu (tctl/tdie)": 0, "core (tctl/tdie)": 0,
    "cpu (tdie)": 1, "core (tdie)": 1, "tdie": 1,
    "cpu die (average)": 2, "core max": 2, "cpu core max": 2,
    "cpu (tctl)": 3, "core (tctl)": 3, "tctl": 3, "core average": 3, "cpu ia cores": 3,
    "cpu": 4, "ccd1 (tdie)": 4, "cpu ccd1 (tdie)": 4,
}


def parse_pkg_rank(label):
    return _PKG_RANKS.get(str(label).strip().lower())


def _fill_core_bucket(out, items, targets, one_based_default):
    if not items or not targets:
        return
    nums = [n for n, _, _ in items]
    has_zero = 0 in nums
    if has_zero:
        base = 0
    elif one_based_default or (min(nums) == 1 and max(nums) == len(targets)):
        base = 1
    else:
        base = 0
    for want_pref in (True, False):
        for n, val, pref in items:
            if pref != want_pref or n < base:
                continue
            idx = n - base
            if 0 <= idx < len(targets):
                out.setdefault(targets[idx], val)


def resolve_core_temps(entries, topo, one_based_default):
    any_e = [(n, v, p) for k, n, v, p in entries if k == "any"]
    p_e = [(n, v, p) for k, n, v, p in entries if k == "p"]
    e_e = [(n, v, p) for k, n, v, p in entries if k == "e"]
    out = {}
    all_targets = list(range(topo.nphys))
    _fill_core_bucket(out, any_e, all_targets, one_based_default)
    if p_e or e_e:
        if topo.p_cores and topo.e_cores:
            _fill_core_bucket(out, p_e, topo.p_cores, one_based_default)
            _fill_core_bucket(out, e_e, topo.e_cores, one_based_default)
        else:
            _fill_core_bucket(out, p_e, all_targets, one_based_default)
            p_used = 0
            if p_e:
                p_nums = [n for n, _, _ in p_e]
                p_used = max(p_nums) + 1 if (0 in p_nums or not one_based_default) else max(p_nums)
            _fill_core_bucket(out, e_e, list(range(p_used, topo.nphys)), one_based_default)
    return out


def finalize_cpu_temps(package, cores, topo):
    cores = dict(cores)
    if len(cores) == 1 and topo.nphys > 1:
        if package is None:
            package = next(iter(cores.values()))
        cores.clear()
    if package is None and cores:
        package = max(cores.values())
    return package, cores


def select_cpu_temps(sources, acpi):
    best = None  # (package, cores, src)
    for cand in sources:
        if cand is None:
            continue
        pkg, cores, src = cand
        if pkg is None and not cores:
            continue
        if best is None or (not best[1] and cores):
            best = (pkg, cores, src)
    if best is not None:
        return best
    if _valid_temp(acpi):
        return float(acpi), {}, "acpi"
    return None, {}, ""


class _Mbi(ctypes.Structure):
    _fields_ = (
        [("BaseAddress", ctypes.c_void_p), ("AllocationBase", ctypes.c_void_p),
         ("AllocationProtect", ctypes.c_uint32), ("PartitionId", ctypes.c_uint16),
         ("RegionSize", ctypes.c_size_t), ("State", ctypes.c_uint32),
         ("Protect", ctypes.c_uint32), ("Type", ctypes.c_uint32)]
        if _IS_64 else
        [("BaseAddress", ctypes.c_void_p), ("AllocationBase", ctypes.c_void_p),
         ("AllocationProtect", ctypes.c_uint32), ("RegionSize", ctypes.c_size_t),
         ("State", ctypes.c_uint32), ("Protect", ctypes.c_uint32), ("Type", ctypes.c_uint32)]
    )


def _k32_shmem():
    k32 = ctypes.WinDLL("kernel32")
    k32.OpenFileMappingW.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_wchar_p]
    k32.OpenFileMappingW.restype = ctypes.c_void_p
    k32.MapViewOfFile.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32,
                                  ctypes.c_uint32, ctypes.c_size_t]
    k32.MapViewOfFile.restype = ctypes.c_void_p
    k32.UnmapViewOfFile.argtypes = [ctypes.c_void_p]
    k32.UnmapViewOfFile.restype = ctypes.c_int
    k32.VirtualQuery.argtypes = [ctypes.c_void_p, ctypes.POINTER(_Mbi), ctypes.c_size_t]
    k32.VirtualQuery.restype = ctypes.c_size_t
    k32.OpenMutexW.argtypes = [ctypes.c_uint32, ctypes.c_int, ctypes.c_wchar_p]
    k32.OpenMutexW.restype = ctypes.c_void_p
    k32.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    k32.WaitForSingleObject.restype = ctypes.c_uint32
    k32.ReleaseMutex.argtypes = [ctypes.c_void_p]
    k32.ReleaseMutex.restype = ctypes.c_int
    k32.CloseHandle.argtypes = [ctypes.c_void_p]
    k32.CloseHandle.restype = ctypes.c_int
    return k32


def _read_shmem(names, mutex_names=()):
    try:
        k32 = _k32_shmem()
    except (OSError, AttributeError):
        return None
    for name in names:
        h = k32.OpenFileMappingW(_FILE_MAP_READ, 0, name)
        if not h:
            continue
        ptr = None
        mtx = None
        locked = False
        try:
            ptr = k32.MapViewOfFile(h, _FILE_MAP_READ, 0, 0, 0)
            if not ptr:
                continue
            mbi = _Mbi()
            if not k32.VirtualQuery(ptr, ctypes.byref(mbi), ctypes.sizeof(mbi)) or not mbi.RegionSize:
                continue
            for mname in mutex_names:
                mtx = k32.OpenMutexW(_SYNCHRONIZE, 0, mname)
                if mtx:
                    r = k32.WaitForSingleObject(mtx, 15)
                    locked = r in (0, 0x80)
                    break
            return ctypes.string_at(ptr, mbi.RegionSize)
        finally:
            if locked and mtx:
                k32.ReleaseMutex(mtx)
            if mtx:
                k32.CloseHandle(mtx)
            if ptr:
                k32.UnmapViewOfFile(ptr)
            k32.CloseHandle(h)
    return None


def _cstr(raw):
    end = raw.find(b"\x00")
    return (raw if end < 0 else raw[:end]).decode("utf-8", "replace")


def _is_hwinfo_cpu_sensor(name):
    low = name.strip().lower()
    if low.startswith("gpu"):
        return False
    if low.startswith(("cpu [#", "cpu [", "cpu:", "cpu ")):
        return True
    exclude = ("geforce", "rtx", "gtx", "radeon graphics", "nvme", "s.m.a.r.t", "drive",
               "dimm", "pch", "motherboard", "nuvoton", "ite ", "asus", "msi", "gigabyte")
    if any(k in low for k in exclude):
        return False
    return any(k in low for k in ("amd ryzen", "amd threadripper", "amd epyc", "amd athlon",
                                  "intel core", "intel pentium", "intel celeron", "intel xeon", "intel ultra"))


def _to_celsius_unit(val, unit_raw):
    end = unit_raw.find(b"\x00")
    u = unit_raw if end < 0 else unit_raw[:end]
    for b in reversed(u):
        if (65 <= b <= 90) or (97 <= b <= 122):
            c = chr(b).lower()
            if c == "f":
                return (val - 32.0) * 5.0 / 9.0
            if c == "k":
                return val - 273.15
            break
    return val


def parse_hwinfo_bytes(buf, topo):
    if len(buf) < 44:
        return None
    sig, ver, _, _, s_off, s_sz, s_num, r_off, r_sz, r_num = struct.unpack_from("<IIIqIIIIII", buf, 0)
    if sig != 0x53695748 or ver == 0 or s_sz < 264 or r_sz < 316:
        return None
    if s_off + s_num * s_sz > len(buf) or r_off + r_num * r_sz > len(buf):
        return None
    cpu_sensors = []
    for i in range(s_num):
        o = s_off + i * s_sz
        orig = _cstr(buf[o + 8:o + 136])
        user = _cstr(buf[o + 136:o + 264])
        is_cpu = _is_hwinfo_cpu_sensor(orig) or (not orig and _is_hwinfo_cpu_sensor(user))
        cpu_sensors.append((is_cpu, ": dts" in orig.lower()))
    core_entries = []
    best_pkg = None  # (rank, is_dts, val)
    for i in range(r_num):
        o = r_off + i * r_sz
        typ, sidx = struct.unpack_from("<II", buf, o)
        if typ != 1 or sidx >= len(cpu_sensors):
            continue
        is_cpu, is_dts = cpu_sensors[sidx]
        if not is_cpu:
            continue
        raw_val, = struct.unpack_from("<d", buf, o + 284)
        val = _to_celsius_unit(raw_val, buf[o + 268:o + 284])
        if not _valid_temp(val):
            continue
        orig = _cstr(buf[o + 12:o + 140])
        label = orig or _cstr(buf[o + 140:o + 268])
        parsed = parse_core_label(label)
        if parsed is not None:
            core_entries.append((parsed[0], parsed[1], val, is_dts))
        else:
            rank = parse_pkg_rank(label)
            if rank is not None and (best_pkg is None or rank < best_pkg[0] or (rank == best_pkg[0] and is_dts and not best_pkg[1])):
                best_pkg = (rank, is_dts, val)
    cores = resolve_core_temps(core_entries, topo, False)
    pkg, cores = finalize_cpu_temps(best_pkg[2] if best_pkg else None, cores, topo)
    if pkg is None and not cores:
        return None
    return pkg, cores, "hwinfo"


def read_hwinfo(topo):
    buf = _read_shmem(("Global\\HWiNFO_SENS_SM2", "HWiNFO_SENS_SM2", "Local\\HWiNFO_SENS_SM2"),
                      ("Global\\HWiNFO_SM2_MUTEX", "HWiNFO_SM2_MUTEX"))
    return parse_hwinfo_bytes(buf, topo) if buf else None


def parse_coretemp_bytes(buf, topo):
    if len(buf) < 2686:
        return None
    core_cnt, cpu_cnt = struct.unpack_from("<II", buf, 1536)
    if not (1 <= core_cnt <= 256 and 1 <= cpu_cnt <= 128):
        return None
    uc_fahr = buf[2684] != 0
    uc_delta = buf[2685] != 0
    vals = []
    for i in range(core_cnt):
        raw, = struct.unpack_from("<f", buf, 1544 + i * 4)
        if math.isnan(raw) or math.isinf(raw):
            continue
        if uc_delta:
            cpu_idx = (i * cpu_cnt) // core_cnt
            tjmax, = struct.unpack_from("<I", buf, 1024 + cpu_idx * 4)
            if not (0 < tjmax <= 150):
                continue
            c = tjmax - raw * 5.0 / 9.0 if uc_fahr else tjmax - raw
        elif uc_fahr:
            c = (raw - 32.0) * 5.0 / 9.0
        else:
            c = raw
        if _valid_temp(c):
            vals.append((i, float(c)))
    if not vals:
        return None
    if core_cnt == 1 and topo.nphys > 1:
        return vals[0][1], {}, "coretemp"
    cores = {i: c for i, c in vals if i < topo.nphys}
    pkg, cores = finalize_cpu_temps(None, cores, topo)
    if pkg is None and not cores:
        return None
    return pkg, cores, "coretemp"


def read_coretemp(topo):
    buf = _read_shmem(("CoreTempMappingObjectEx", "CoreTempMappingObject",
                       "Global\\CoreTempMappingObjectEx", "Global\\CoreTempMappingObject"))
    return parse_coretemp_bytes(buf, topo) if buf else None


def parse_lhm_rows(rows, topo):
    core_entries = []
    best_pkg = None  # (rank, val)
    for name, ident, val in rows:
        if "cpu" not in str(ident).lower() or not _valid_temp(val):
            continue
        val = float(val)
        parsed = parse_core_label(name)
        if parsed is not None:
            core_entries.append((parsed[0], parsed[1], val, False))
        else:
            rank = parse_pkg_rank(name)
            if rank is not None and (best_pkg is None or rank < best_pkg[0]):
                best_pkg = (rank, val)
    cores = resolve_core_temps(core_entries, topo, True)
    return finalize_cpu_temps(best_pkg[1] if best_pkg else None, cores, topo)


class _PdhItem(ctypes.Structure):
    _fields_ = [("name", ctypes.c_wchar_p), ("status", ctypes.c_uint32), ("value", ctypes.c_double)]


class Pdh:
    """Tiny wrapper around a PDH query with wildcard counters (the Task Manager data source)."""

    def __init__(self):
        self.pdh = ctypes.windll.pdh
        self.q = ctypes.c_void_p()
        if self.pdh.PdhOpenQueryW(None, None, ctypes.byref(self.q)) != 0:
            raise OSError("PdhOpenQuery failed")

    def add(self, path):
        h = ctypes.c_void_p()
        if self.pdh.PdhAddEnglishCounterW(self.q, ctypes.c_wchar_p(path), None, ctypes.byref(h)) != 0:
            return None
        return h

    def collect(self):
        self.pdh.PdhCollectQueryData(self.q)

    def array(self, h):
        if h is None:
            return []
        size = ctypes.c_uint32(0)
        n = ctypes.c_uint32(0)
        r = self.pdh.PdhGetFormattedCounterArrayW(h, _PDH_FMT_DOUBLE_NOCAP, ctypes.byref(size),
                                                  ctypes.byref(n), None)
        if (r & 0xFFFFFFFF) != _PDH_MORE_DATA or not size.value:
            return []
        buf = (ctypes.c_byte * size.value)()
        r = self.pdh.PdhGetFormattedCounterArrayW(h, _PDH_FMT_DOUBLE_NOCAP, ctypes.byref(size),
                                                  ctypes.byref(n), buf)
        if r != 0:
            return []
        items = ctypes.cast(buf, ctypes.POINTER(_PdhItem))
        return [(items[i].name or "", items[i].value) for i in range(n.value)
                if items[i].status in (0, 1)]


class _DxgiDesc1(ctypes.Structure):
    _fields_ = [("Description", ctypes.c_wchar * 128), ("VendorId", ctypes.c_uint),
                ("DeviceId", ctypes.c_uint), ("SubSysId", ctypes.c_uint), ("Revision", ctypes.c_uint),
                ("DedicatedVideoMemory", ctypes.c_size_t), ("DedicatedSystemMemory", ctypes.c_size_t),
                ("SharedSystemMemory", ctypes.c_size_t), ("LuidLow", ctypes.c_uint32),
                ("LuidHigh", ctypes.c_int32), ("Flags", ctypes.c_uint)]


class _Guid(ctypes.Structure):
    _fields_ = [("a", ctypes.c_uint32), ("b", ctypes.c_uint16), ("c", ctypes.c_uint16),
                ("d", ctypes.c_ubyte * 8)]


def _com(obj, index, *argtypes):
    vtbl = ctypes.cast(obj, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
    return ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, *argtypes)(vtbl[index])


def list_gpu_adapters():
    """Hardware GPUs from DXGI: [(luid string as PDH writes it, name, dedicated VRAM bytes)]."""
    iid = _Guid(0x770AAE78, 0xF26F, 0x4DBA, (ctypes.c_ubyte * 8)(0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87))
    fac = ctypes.c_void_p()
    if ctypes.windll.dxgi.CreateDXGIFactory1(ctypes.byref(iid), ctypes.byref(fac)) != 0:
        return []
    out = []
    try:
        enum1 = _com(fac, 12, ctypes.c_uint, ctypes.POINTER(ctypes.c_void_p))  # EnumAdapters1
        for i in range(16):
            ad = ctypes.c_void_p()
            if enum1(fac, i, ctypes.byref(ad)) != 0:
                break
            d = _DxgiDesc1()
            _com(ad, 10, ctypes.POINTER(_DxgiDesc1))(ad, ctypes.byref(d))  # GetDesc1
            _com(ad, 2)(ad)  # Release
            if d.Flags & 2:  # software adapter (Microsoft Basic Render Driver)
                continue
            luid = f"luid_0x{d.LuidHigh & 0xFFFFFFFF:08x}_0x{d.LuidLow:08x}"
            if all(o[0] != luid for o in out):
                out.append((luid, d.Description, d.DedicatedVideoMemory))
    finally:
        _com(fac, 2)(fac)
    return out


def short_gpu_name(name):
    n = name
    for junk in ("NVIDIA ", "GeForce ", "AMD ", "Intel(R) ", "(TM)", "(R)", " Laptop GPU", " Graphics", " GPU"):
        n = n.replace(junk, "")
    n = " ".join(n.split())
    return n or name


class Nvml:
    """NVIDIA temperatures through nvml.dll (installed with the NVIDIA driver)."""

    def __init__(self):
        self.lib = ctypes.CDLL("nvml.dll")
        if self.lib.nvmlInit_v2() != 0:
            raise OSError("nvmlInit failed")
        n = ctypes.c_uint()
        self.lib.nvmlDeviceGetCount_v2(ctypes.byref(n))
        self.devs = []
        for i in range(n.value):
            h = ctypes.c_void_p()
            if self.lib.nvmlDeviceGetHandleByIndex_v2(i, ctypes.byref(h)) == 0:
                nm = ctypes.create_string_buffer(96)
                self.lib.nvmlDeviceGetName(h, nm, 96)
                self.devs.append((nm.value.decode(errors="replace"), h))

    def temp(self, name):
        for nm, h in self.devs:
            if nm == name or nm in name or name in nm:
                t = ctypes.c_uint()
                if self.lib.nvmlDeviceGetTemperature(h, 0, ctypes.byref(t)) == 0:
                    return float(t.value)
        return None


_LHM_SCRIPT = r"""
$ErrorActionPreference = 'SilentlyContinue'
$ns = $null
foreach ($n in 'root/LibreHardwareMonitor', 'root/OpenHardwareMonitor') {
    if (Get-CimInstance -Namespace $n -ClassName Sensor | Select-Object -First 1) { $ns = $n; break }
}
if (-not $ns) { 'none'; exit }
while ($true) {
    $s = @(Get-CimInstance -Namespace $ns -ClassName Sensor -Filter "SensorType='Temperature'" |
           ForEach-Object { @{ n = $_.Name; i = $_.Identifier; v = $_.Value } })
    ConvertTo-Json -Compress -InputObject $s
    [Console]::Out.Flush()
    Start-Sleep -Seconds 2
}
"""


class HwMonReader:
    """Reads CPU temperatures published over WMI by LibreHardwareMonitor / OpenHardwareMonitor.

    Runs one hidden PowerShell process that prints the sensor list every 2 seconds, so the
    UI thread never waits on WMI. Gives up quietly if neither program is running.
    """

    def __init__(self, topo=None):
        import subprocess
        import threading
        self.topo = topo or CoreTopology.from_groups(1, [])
        self.package = None
        self.cores = {}  # core index (0-based) -> temperature
        self.ok = None   # None = still checking, False = not available, True = working
        try:
            self.proc = subprocess.Popen(
                ["powershell", "-NoProfile", "-NonInteractive", "-Command", _LHM_SCRIPT],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL,
                creationflags=0x08000000, text=True, encoding="utf-8", errors="replace")
        except OSError:
            self.proc = None
            self.ok = False
            return
        atexit.register(self.stop)
        threading.Thread(target=self._reader, daemon=True).start()

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.kill()

    def _reader(self):
        for line in self.proc.stdout:
            line = line.strip()
            if line == "none":
                self.ok = False
                return
            try:
                sensors = json.loads(line)
            except ValueError:
                continue
            if isinstance(sensors, dict):
                sensors = [sensors]
            rows = [(str(s.get("n", "")), str(s.get("i", "")), s.get("v")) for s in sensors]
            pkg, cores = parse_lhm_rows(rows, self.topo)
            self.cores, self.package = cores, pkg
            self.ok = True
        self.ok = False


class Sensors:
    """GPU usage/VRAM/temperature and CPU temperatures, each source optional."""

    def __init__(self, topo=None):
        self.topo = topo or CoreTopology.from_groups(1, [])
        self.gpus = []          # [{name, short, luid, util, mem_used, mem_total, temp, hist}]
        self.cpu_temp = None    # package temperature, °C
        self.core_temps = {}    # physical core index -> °C
        self.cpu_temp_src = ""
        self.pdh = None
        self.c_eng = self.c_mem = self.c_tz = None
        self.nvml = None
        self.hwmon = None
        self.want_temps = True
        self.lock = threading.RLock()
        try:
            self.pdh = Pdh()
            self.c_eng = self.pdh.add(r"\GPU Engine(*)\Utilization Percentage")
            self.c_mem = self.pdh.add(r"\GPU Adapter Memory(*)\Dedicated Usage")
            self.c_tz = self.pdh.add(r"\Thermal Zone Information(*)\High Precision Temperature")
            self.pdh.collect()
        except (OSError, AttributeError):
            self.pdh = None
        try:
            for luid, name, vram in list_gpu_adapters():
                # built-in graphics: less than 1 GiB dedicated VRAM (a carve-out of system memory)
                self.gpus.append({"name": name, "short": short_gpu_name(name), "luid": luid,
                                  "util": 0.0, "mem_used": 0, "mem_total": vram, "temp": None,
                                  "integrated": vram < 1 << 30, "hist": deque(maxlen=1000)})
        except (OSError, AttributeError, ValueError):
            self.gpus = []
        if any("nvidia" in g["name"].lower() for g in self.gpus):
            try:
                self.nvml = Nvml()
            except (OSError, AttributeError):
                self.nvml = None

    def start_hwmon(self):
        if self.hwmon is None:
            self.hwmon = HwMonReader(self.topo)

    def update(self):
        if self.pdh is not None:
            self.pdh.collect()
            if self.gpus:
                eng = {}
                for name, v in self.pdh.array(self.c_eng):
                    low = name.lower()
                    i = low.find("luid_")
                    j = low.find("_phys_", i)
                    k = low.find("_eng_", j)
                    if i < 0 or j < 0 or k < 0:
                        continue
                    e = low[k + 5:].split("_", 1)[0]
                    key = (low[i:j], e)
                    eng[key] = eng.get(key, 0.0) + v
                util = {}
                for (luid, _), v in eng.items():
                    util[luid] = max(util.get(luid, 0.0), v)
                mem = {}
                for name, v in self.pdh.array(self.c_mem):
                    low = name.lower()
                    j = low.find("_phys_")
                    mem[low[:j] if j > 0 else low] = mem.get(low[:j] if j > 0 else low, 0) + v
                with self.lock:
                    for g in self.gpus:
                        g["util"] = min(100.0, util.get(g["luid"], 0.0))
                        g["mem_used"] = int(mem.get(g["luid"], 0))
                        g["hist"].append(g["util"])
            # ACPI thermal zone: tenths of kelvin, no admin needed. Usually tracks the CPU.
            tz = [v for _, v in self.pdh.array(self.c_tz) if v > 2000]
            acpi = max(tz) / 10 - 273.15 if tz else None
        else:
            acpi = None

        if not self.want_temps:
            self.cpu_temp, self.core_temps, self.cpu_temp_src = None, {}, ""
            for g in self.gpus:
                g["temp"] = None
            return
        hwinfo = read_hwinfo(self.topo)
        need_more = hwinfo is None or not hwinfo[1]
        hw = self.hwmon
        lhm = (hw.package, dict(hw.cores), "hwmon") if (need_more and hw is not None and hw.ok) else None
        need_ct = need_more and (lhm is None or not lhm[1])
        coretemp = read_coretemp(self.topo) if need_ct else None
        self.cpu_temp, self.core_temps, self.cpu_temp_src = select_cpu_temps((hwinfo, lhm, coretemp), acpi)
        if self.nvml is not None:
            for g in self.gpus:
                if "nvidia" in g["name"].lower():
                    g["temp"] = self.nvml.temp(g["name"])


# --------------------------------------------------------------------------- #
#  Data collection
# --------------------------------------------------------------------------- #


class BatteryInfo:
    def __init__(self, percent, plugged, charging=False, discharging=False, rate_w=None,
                 rem_wh=None, full_wh=None, design_wh=None, health_pct=None,
                 voltage_v=None, cycles=None, time_left=None, temp_c=None):
        self.percent = percent
        self.power_plugged = plugged
        self.charging = charging
        self.discharging = discharging
        self.rate_w = rate_w
        self.rem_wh = rem_wh
        self.full_wh = full_wh
        self.design_wh = design_wh
        self.health_pct = health_pct
        self.voltage_v = voltage_v
        self.cycles = cycles
        self.time_left = time_left
        self.temp_c = temp_c


class _SpDevIfData(ctypes.Structure):
    _fields_ = [("cbSize", ctypes.c_uint32), ("InterfaceClassGuid", _Guid),
                ("Flags", ctypes.c_uint32), ("Reserved", ctypes.c_void_p)]


def _query_system_battery_state():
    try:
        powr = ctypes.WinDLL("powrprof")
        powr.CallNtPowerInformation.argtypes = [ctypes.c_int32, ctypes.c_void_p, ctypes.c_uint32,
                                                ctypes.c_void_p, ctypes.c_uint32]
        powr.CallNtPowerInformation.restype = ctypes.c_int32
        buf = ctypes.create_string_buffer(32)
        if powr.CallNtPowerInformation(5, None, 0, buf, 32) != 0:
            return None
        ac, present, chg, dis, _, _, _, _, max_cap, rem_cap, rate, est, _, _ = struct.unpack(
            "<BBBBBBBBIIiIII", buf.raw[:32])
        return dict(ac=bool(ac), present=bool(present), charging=bool(chg), discharging=bool(dis),
                    max_cap=max_cap, rem_cap=rem_cap, rate_mw=rate, est_time=est)
    except (OSError, AttributeError, struct.error):
        return None


def _list_battery_paths():
    try:
        sa = ctypes.WinDLL("setupapi")
        sa.SetupDiGetClassDevsW.argtypes = [ctypes.POINTER(_Guid), ctypes.c_wchar_p, ctypes.c_void_p, ctypes.c_uint32]
        sa.SetupDiGetClassDevsW.restype = ctypes.c_void_p
        sa.SetupDiEnumDeviceInterfaces.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(_Guid),
                                                   ctypes.c_uint32, ctypes.POINTER(_SpDevIfData)]
        sa.SetupDiEnumDeviceInterfaces.restype = ctypes.c_int
        sa.SetupDiGetDeviceInterfaceDetailW.argtypes = [ctypes.c_void_p, ctypes.POINTER(_SpDevIfData),
                                                        ctypes.c_void_p, ctypes.c_uint32,
                                                        ctypes.POINTER(ctypes.c_uint32), ctypes.c_void_p]
        sa.SetupDiGetDeviceInterfaceDetailW.restype = ctypes.c_int
        sa.SetupDiDestroyDeviceInfoList.argtypes = [ctypes.c_void_p]
        sa.SetupDiDestroyDeviceInfoList.restype = ctypes.c_int
    except (OSError, AttributeError):
        return []

    guid = _Guid(0x72631e54, 0x78A4, 0x11d0, (ctypes.c_ubyte * 8)(0xbc, 0xf7, 0x00, 0xaa, 0x00, 0xb7, 0xb3, 0x2a))
    hdev = sa.SetupDiGetClassDevsW(ctypes.byref(guid), None, None, 0x12)
    invalid = ctypes.c_void_p(-1).value
    if not hdev or hdev == invalid:
        return []
    paths = []
    try:
        did = _SpDevIfData()
        did.cbSize = ctypes.sizeof(_SpDevIfData)
        cb_detail = 8 if _IS_64 else 6
        for idx in range(8):
            if not sa.SetupDiEnumDeviceInterfaces(hdev, None, ctypes.byref(guid), idx, ctypes.byref(did)):
                break
            req = ctypes.c_uint32(0)
            sa.SetupDiGetDeviceInterfaceDetailW(hdev, ctypes.byref(did), None, 0, ctypes.byref(req), None)
            if not (8 <= req.value <= 4096):
                continue
            buf = ctypes.create_string_buffer(req.value)
            struct.pack_into("<I", buf, 0, cb_detail)
            if sa.SetupDiGetDeviceInterfaceDetailW(hdev, ctypes.byref(did), buf, req.value, ctypes.byref(req), None):
                p = ctypes.wstring_at(ctypes.addressof(buf) + 4)
                if p:
                    paths.append(p)
    finally:
        sa.SetupDiDestroyDeviceInfoList(hdev)
    return paths


def _query_battery_ioctls(paths):
    if not paths:
        return None
    try:
        k32 = ctypes.WinDLL("kernel32")
        k32.CreateFileW.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p,
                                    ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p]
        k32.CreateFileW.restype = ctypes.c_void_p
        k32.DeviceIoControl.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_uint32,
                                        ctypes.c_void_p, ctypes.c_uint32, ctypes.POINTER(ctypes.c_uint32),
                                        ctypes.c_void_p]
        k32.DeviceIoControl.restype = ctypes.c_int
        k32.CloseHandle.argtypes = [ctypes.c_void_p]
        k32.CloseHandle.restype = ctypes.c_int
    except (OSError, AttributeError):
        return None

    invalid = ctypes.c_void_p(-1).value
    unknown_u32 = 0xFFFFFFFF
    unknown_rate = -0x80000000
    agg = dict(count=0, relative=False, on_line=False, charging=False, discharging=False,
               rem_mwh=0, full_mwh=0, design_mwh=0, rate_mw=None, voltage_v=None,
               cycles=None, est_time=None, temp_c=None)
    volts, temps, rate_sum, have_rate = [], [], 0, False

    for path in paths:
        h = k32.CreateFileW(path, 0x80000000, 3, None, 3, 0x80, None)
        if not h or h == invalid:
            continue
        try:
            wait = ctypes.c_uint32(0)
            tag = ctypes.c_uint32(0)
            ret = ctypes.c_uint32(0)
            if not k32.DeviceIoControl(h, 0x00294040, ctypes.byref(wait), 4, ctypes.byref(tag), 4,
                                       ctypes.byref(ret), None) or not tag.value:
                continue
            agg["count"] += 1

            bqi = ctypes.create_string_buffer(struct.pack("<III", tag.value, 0, 0))
            bi = ctypes.create_string_buffer(36)
            if k32.DeviceIoControl(h, 0x00294044, bqi, 12, bi, 36, ctypes.byref(ret), None) and ret.value >= 36:
                caps, _, _, _, _, _, design, full, _, _, _, cyc = struct.unpack("<IBBBB4sIIIIII", bi.raw[:36])
                if caps & 0x40000000:
                    agg["relative"] = True
                if design != unknown_u32 and design > 0:
                    agg["design_mwh"] += design
                if full != unknown_u32 and full > 0:
                    agg["full_mwh"] += full
                if cyc > 0:
                    agg["cycles"] = max(agg["cycles"] or 0, cyc)

            bws = ctypes.create_string_buffer(struct.pack("<IIIII", tag.value, 0, 0, 0, 0))
            bs = ctypes.create_string_buffer(16)
            if k32.DeviceIoControl(h, 0x0029404C, bws, 20, bs, 16, ctypes.byref(ret), None) and ret.value >= 16:
                pst, cap, volt, rate = struct.unpack("<IIIi", bs.raw[:16])
                agg["on_line"] |= bool(pst & 0x01)
                agg["discharging"] |= bool(pst & 0x02)
                agg["charging"] |= bool(pst & 0x04)
                if cap != unknown_u32:
                    agg["rem_mwh"] += cap
                if 0 < volt < 100000 and volt != unknown_u32:
                    volts.append(volt / 1000.0)
                if rate != unknown_rate:
                    signed = abs(rate) if (pst & 0x04) else (-abs(rate) if (pst & 0x02) else rate)
                    rate_sum += signed
                    have_rate = True

            bqi_t = ctypes.create_string_buffer(struct.pack("<III", tag.value, 2, 0))
            t_buf = ctypes.c_uint32(0)
            if k32.DeviceIoControl(h, 0x00294044, bqi_t, 12, ctypes.byref(t_buf), 4,
                                   ctypes.byref(ret), None) and ret.value >= 4:
                if 2000 < t_buf.value < 4500:
                    temps.append(t_buf.value / 10.0 - 273.15)

            bqi_e = ctypes.create_string_buffer(struct.pack("<III", tag.value, 3, 0))
            e_buf = ctypes.c_uint32(0)
            if k32.DeviceIoControl(h, 0x00294044, bqi_e, 12, ctypes.byref(e_buf), 4,
                                   ctypes.byref(ret), None) and ret.value >= 4:
                if e_buf.value not in (0, unknown_u32):
                    agg["est_time"] = max(agg["est_time"] or 0, e_buf.value)
        finally:
            k32.CloseHandle(h)

    if agg["count"] == 0:
        return None
    if have_rate:
        agg["rate_mw"] = rate_sum
    if volts:
        agg["voltage_v"] = sum(volts) / len(volts)
    if temps:
        agg["temp_c"] = sum(temps) / len(temps)
    return agg


def _normalize_rate_w(rate_mw, charging, discharging):
    if rate_mw is None or rate_mw == -0x80000000 or abs(rate_mw) > 500000:
        return None
    if charging:
        return abs(rate_mw) / 1000.0
    if discharging:
        return -abs(rate_mw) / 1000.0
    return rate_mw / 1000.0


def combine_battery(ps_bat, sys_bat, ioctl_bat):
    unknown = 0xFFFFFFFF
    ps_ok = ps_bat is not None
    sys_ok = sys_bat is not None and sys_bat["present"]
    io_ok = ioctl_bat is not None and ioctl_bat["count"] > 0
    if not (ps_ok or sys_ok or io_ok):
        return None

    plugged = ((ps_ok and bool(ps_bat.power_plugged))
               or (sys_bat is not None and sys_bat["ac"])
               or (ioctl_bat is not None and ioctl_bat["on_line"]))
    charging = ((sys_bat is not None and sys_bat["charging"])
                or (ioctl_bat is not None and ioctl_bat["charging"]))
    discharging = ((sys_bat is not None and sys_bat["discharging"])
                   or (ioctl_bat is not None and ioctl_bat["discharging"])
                   or (not plugged and not charging))
    relative = ioctl_bat is not None and ioctl_bat["relative"]

    full_mwh = None
    if ioctl_bat and ioctl_bat["full_mwh"] > 0:
        full_mwh = ioctl_bat["full_mwh"]
    elif sys_bat and sys_bat["max_cap"] not in (0, unknown):
        full_mwh = sys_bat["max_cap"]

    rem_mwh = None
    if ioctl_bat and ioctl_bat["rem_mwh"] > 0:
        rem_mwh = ioctl_bat["rem_mwh"]
    elif sys_bat and sys_bat["rem_cap"] != unknown:
        rem_mwh = sys_bat["rem_cap"]

    design_mwh = ioctl_bat["design_mwh"] if (ioctl_bat and ioctl_bat["design_mwh"] > 0) else None

    if ps_ok and ps_bat.percent is not None:
        percent = float(ps_bat.percent)
    elif rem_mwh is not None and full_mwh:
        percent = max(0.0, min(100.0, rem_mwh / full_mwh * 100.0))
    else:
        return None

    rate_mw = None
    if sys_bat and sys_bat["rate_mw"] != -0x80000000:
        rate_mw = sys_bat["rate_mw"]
    elif ioctl_bat:
        rate_mw = ioctl_bat["rate_mw"]
    rate_w = None if relative else _normalize_rate_w(rate_mw, charging, discharging)

    rem_wh = None if (relative or rem_mwh is None) else rem_mwh / 1000.0
    full_wh = None if (relative or full_mwh is None) else full_mwh / 1000.0
    design_wh = None if (relative or design_mwh is None) else design_mwh / 1000.0
    health_pct = (max(0.0, min(150.0, full_mwh / design_mwh * 100.0))
                  if (full_mwh and design_mwh) else None)

    time_left = None
    if not charging and discharging:
        if sys_bat and sys_bat["est_time"] not in (0, unknown):
            time_left = sys_bat["est_time"]
        elif ioctl_bat and ioctl_bat["est_time"]:
            time_left = ioctl_bat["est_time"]
        elif ps_ok and isinstance(ps_bat.secsleft, int) and ps_bat.secsleft > 0:
            time_left = ps_bat.secsleft
        elif rem_wh is not None and rate_w is not None and rem_wh > 0 and rate_w < -0.5:
            time_left = int(rem_wh / -rate_w * 3600.0)

    return BatteryInfo(
        percent=percent, plugged=plugged, charging=charging, discharging=discharging,
        rate_w=rate_w, rem_wh=rem_wh, full_wh=full_wh, design_wh=design_wh,
        health_pct=health_pct,
        voltage_v=ioctl_bat["voltage_v"] if ioctl_bat else None,
        cycles=ioctl_bat["cycles"] if ioctl_bat else None,
        time_left=time_left,
        temp_c=ioctl_bat["temp_c"] if ioctl_bat else None,
    )


class Stats:
    HIST = 1200

    def __init__(self):
        self.ncpu = psutil.cpu_count(logical=True) or 1
        self.topo = detect_core_topology(self.ncpu)
        self.nphys = self.topo.nphys
        self.core_map = self.topo.core_map
        self.cpu_name = get_cpu_name()
        self.cpu_hist = deque(maxlen=self.HIST)
        self.core_hist = [deque(maxlen=200) for _ in range(self.ncpu)]
        self.cores = [0.0] * self.ncpu
        self.cpu_total = 0.0
        self.freq = None
        self.boot = psutil.boot_time()
        self.battery = None
        self.load = (0.0, 0.0, 0.0)
        psutil.cpu_percent(percpu=True)
        try:
            psutil.getloadavg()  # starts the emulation thread on Windows
            self.has_load = True
        except Exception:
            self.has_load = False

        self.vm = psutil.virtual_memory()
        self.swap = psutil.swap_memory()

        self.partitions = []
        self.disks = []
        self.disk_prev = _safe(psutil.disk_io_counters, None)
        self.disk_r = self.disk_w = 0.0

        self.nic_names = ["all"]
        self.nic_idx = 0
        self.nic_want = None
        self.net_prev = None
        self.net_down = deque(maxlen=self.HIST)
        self.net_up = deque(maxlen=self.HIST)
        self.net_rate = (0.0, 0.0)
        self.net_top = [0.0, 0.0]
        self.net_total = (0, 0)

        self.procs = []
        self.proc_objs = {}
        self.user_cache = {}
        self.detail_pid = None
        self.detail = None
        self.detail_proc = None

        self.nt = None
        if _IS_64:
            try:
                self.nt = NtProcSnapshot()
                self.nt.query()
            except Exception:
                self.nt = None
        self.nt_t = None
        self.nt_prev = {}

        self.per_core = False  # process cpu% relative to one core instead of the whole cpu
        # Data is collected on a worker thread. The lock guards the short steps that change
        # graph histories / shared state; the UI thread holds it while drawing.
        self.lock = threading.RLock()
        try:
            self.sensors = Sensors(self.topo)
            self.sensors.lock = self.lock
        except Exception:
            self.sensors = None
        self.tick = 0
        self.t_last = time.monotonic()
        self.bat_paths = _list_battery_paths()

    # -- network ---------------------------------------------------------- #
    def cycle_nic(self, step=1):
        self.nic_idx = (self.nic_idx + step) % len(self.nic_names)
        self.net_prev = None
        self.net_down.clear()
        self.net_up.clear()
        self.net_top = [0.0, 0.0]
        self.net_rate = (0.0, 0.0)

    @property
    def nic(self):
        return self.nic_names[self.nic_idx % len(self.nic_names)]

    def _update_net(self, dt):
        counters = _safe(lambda: psutil.net_io_counters(pernic=True), {}) or {}
        with self.lock:
            self._commit_net(counters, dt)

    def _commit_net(self, counters, dt):
        nics = sorted(n for n in counters if not n.lower().startswith("loopback"))
        cur = self.nic
        self.nic_names = ["all"] + nics
        if cur in self.nic_names:
            self.nic_idx = self.nic_names.index(cur)
        else:
            self.nic_idx = 0
            self.net_prev = None
        if self.nic_want is not None:
            if self.nic_want in self.nic_names:
                self.nic_idx = self.nic_names.index(self.nic_want)
                self.cycle_nic(0)
            self.nic_want = None
        if self.nic == "all":
            recv = sum(counters[n].bytes_recv for n in nics)
            sent = sum(counters[n].bytes_sent for n in nics)
        else:
            c = counters[self.nic]
            recv, sent = c.bytes_recv, c.bytes_sent
        if self.net_prev is not None:
            down = max(0.0, (recv - self.net_prev[0]) / dt)
            up = max(0.0, (sent - self.net_prev[1]) / dt)
            self.net_down.append(down)
            self.net_up.append(up)
            self.net_rate = (down, up)
            self.net_top[0] = max(self.net_top[0], down)
            self.net_top[1] = max(self.net_top[1], up)
        self.net_prev = (recv, sent)
        self.net_total = (recv, sent)

    # -- disks ------------------------------------------------------------ #
    def _update_disks(self, dt):
        if self.tick % 10 == 0 or not self.partitions:
            parts = _safe(lambda: psutil.disk_partitions(all=False), [])
            self.partitions = [p.mountpoint for p in parts
                               if "cdrom" not in p.opts and p.fstype]
        disks = []
        for m in self.partitions:
            u = _safe(lambda: psutil.disk_usage(m), None)
            if u is not None and u.total > 0:
                disks.append((m.rstrip("\\"), u))
        self.disks = disks
        io = _safe(psutil.disk_io_counters, None)
        if io is not None and self.disk_prev is not None:
            self.disk_r = max(0.0, (io.read_bytes - self.disk_prev.read_bytes) / dt)
            self.disk_w = max(0.0, (io.write_bytes - self.disk_prev.write_bytes) / dt)
        self.disk_prev = io

    # -- processes -------------------------------------------------------- #
    def _username(self, key, pid):
        user = self.user_cache.get(key)
        if user is None:
            user = _safe(lambda: psutil.Process(pid).username(), "") or ""
            user = user.split("\\")[-1]
        return user

    def _update_procs(self):
        if self.nt is not None:
            try:
                return self._update_procs_nt()
            except Exception:
                self.nt = None  # fall back to psutil
        return self._update_procs_psutil()

    def _update_procs_nt(self):
        now = time.monotonic()
        snap = self.nt.query()
        dt = max(1e-3, now - self.nt_t) if self.nt_t else None
        self.nt_t = now
        total_mem = self.vm.total or 1
        div = 1 if self.per_core else self.ncpu
        scale = 100.0 / (dt * 1e7 * div) if dt else 0.0
        prev = self.nt_prev
        cur_times = {}
        users = {}
        procs = []
        for pid, ppid, name, threads, cputime, wset, ctime in snap:
            if pid == 0:
                continue
            key = (pid, round(ctime, 2))
            cur_times[key] = cputime
            last = prev.get(key)
            cpu = max(0.0, (cputime - last) * scale) if last is not None else 0.0
            user = self._username(key, pid)
            users[key] = user
            procs.append({
                "pid": pid, "name": name or "?", "user": user, "threads": threads,
                "mem": wset, "mem_pct": wset / total_mem * 100, "cpu": cpu,
                "ppid": ppid, "ctime": ctime,
            })
        self.nt_prev = cur_times
        self.user_cache = users
        self.procs = procs

    def _update_procs_psutil(self):
        procs = []
        objs = {}
        users = {}
        total_mem = self.vm.total or 1
        for p in psutil.process_iter():
            pid = p.pid
            if pid == 0:
                continue
            try:
                with p.oneshot():
                    name = p.name()
                    cpu = _safe(lambda: p.cpu_percent(None), 0.0) / (1 if self.per_core else self.ncpu)
                    mi = _safe(p.memory_info, None)
                    mem = mi.rss if mi else 0
                    threads = _safe(p.num_threads, 0)
                    ppid = _safe(p.ppid, 0)
                    ctime = _safe(p.create_time, 0.0)
            except (psutil.NoSuchProcess, psutil.ZombieProcess):
                continue
            except psutil.AccessDenied:
                continue
            user = self.user_cache.get(p)
            if user is None:
                user = _safe(p.username, "") or ""
                user = user.split("\\")[-1]
            users[p] = user
            objs[pid] = p
            procs.append({
                "pid": pid, "name": name or "?", "user": user, "threads": threads,
                "mem": mem, "mem_pct": mem / total_mem * 100, "cpu": cpu,
                "ppid": ppid, "ctime": ctime,
            })
        self.procs = procs
        self.proc_objs = objs
        self.user_cache = users

    def _update_detail(self):
        pid = self.detail_pid
        if pid is None:
            self.detail = None
            return
        entry = next((e for e in self.procs if e["pid"] == pid), None)
        p = self.proc_objs.get(pid)
        if p is None and entry is not None:
            dp = self.detail_proc
            if dp is None or dp.pid != pid:
                dp = _safe(lambda: psutil.Process(pid), None)
                self.detail_proc = dp
            p = dp
        if p is None or entry is None:
            if self.detail is None or self.detail.get("pid") != pid:
                self.detail = {"pid": pid, "name": "?"}
            self.detail["dead"] = True
            return
        try:
            with p.oneshot():
                status = _safe(p.status, "?")
                exe = _safe(p.exe, "")
                cmd = _safe(lambda: " ".join(p.cmdline()), "")
                prio = _safe(p.nice, None)
                mi = _safe(p.memory_info, None)
        except psutil.NoSuchProcess:
            self.detail = {"pid": pid, "name": entry["name"], "dead": True}
            return
        parent = next((e for e in self.procs if e["pid"] == entry["ppid"]), None)
        hist = (self.detail or {}).get("hist") if (self.detail or {}).get("pid") == pid else None
        hist = hist if hist is not None else deque(maxlen=400)
        hist.append(entry["cpu"])
        self.detail = {
            "pid": pid, "name": entry["name"], "status": status, "exe": exe,
            "cmd": cmd, "user": entry["user"], "cpu": entry["cpu"], "mem": entry["mem"],
            "mem_pct": entry["mem_pct"], "vms": mi.vms if mi else 0,
            "threads": entry["threads"], "ctime": entry["ctime"], "prio": prio,
            "parent": f"{parent['name']} ({parent['pid']})" if parent else str(entry["ppid"]),
            "hist": hist, "dead": False,
        }

    # -- main update ------------------------------------------------------ #
    def update(self):
        now = time.monotonic()
        dt = max(1e-3, now - self.t_last)
        self.t_last = now

        cores = psutil.cpu_percent(percpu=True)
        with self.lock:
            if cores:
                self.cores = cores
                self.cpu_total = sum(cores) / len(cores)
            self.cpu_hist.append(self.cpu_total)
            for i, v in enumerate(self.cores[: self.ncpu]):
                self.core_hist[i].append(v)
        self.freq = _safe(psutil.cpu_freq, None)
        if self.has_load:
            self.load = _safe(psutil.getloadavg, self.load)
        if self.tick > 0 and self.tick % 30 == 0:
            self.bat_paths = _list_battery_paths()
        self.battery = combine_battery(_safe(psutil.sensors_battery, None),
                                       _query_system_battery_state(),
                                       _query_battery_ioctls(self.bat_paths))
        if self.sensors is not None:
            try:
                self.sensors.update()
            except Exception:
                self.sensors = None

        self.vm = psutil.virtual_memory()
        self.swap = _safe(psutil.swap_memory, self.swap)
        self._update_disks(dt)
        self._update_net(dt)
        self._update_procs()
        if self.detail_pid is not None:
            with self.lock:
                self._update_detail()
        else:
            self.detail = None
        self.tick += 1


# --------------------------------------------------------------------------- #
#  UI
# --------------------------------------------------------------------------- #

_APPDATA = os.environ.get("APPDATA") or os.path.expanduser("~")
CONFIG_PATH = os.path.join(_APPDATA, "wtop", "wtop.json")
OLD_CONFIG_PATH = os.path.join(_APPDATA, "btop-win", "btop.json")  # before the rename


SORT_KEYS = ["pid", "name", "threads", "user", "mem", "cpu"]

DEFAULTS = {
    "theme": "Default", "update_ms": 1000, "rounded": True, "show_clock": True,
    "box_cpu": True, "box_mem": True, "box_net": True, "box_proc": True, "box_gpu": True,
    "gpu": True, "temps": True, "temp_unit": "celsius",
    "core_graphs": True, "cpu_freq": True, "battery": True, "uptime": True, "load": True,
    "swap": True, "disks": True, "disk_io": True,
    "net_iface": "all", "net_sync": False, "net_stats": True,
    "proc_sort": "cpu", "proc_reversed": False, "proc_tree": False, "per_core": False,
    "confirm_kill": True,
}

# (category, [(key, label, kind, description)]); kind = ("bool",) | ("int", lo, hi, step)
# | ("choice", [values]) | ("nic",) for the live list of network interfaces.
OPTIONS = [
    ("general", [
        ("theme", "Color theme", ("choice", list(THEMES)), "Color theme used for boxes, text and graphs."),
        ("update_ms", "Update ms", ("int", 100, 10000, 100),
         "Time between data updates, in milliseconds. Also changed with + and - in the main view. "
         "Press Enter to type a value."),
        ("rounded", "Rounded corners", ("bool",), "Draw boxes with rounded corners."),
        ("show_clock", "Show clock", ("bool",), "Show the current time in the top border of the cpu box."),
        ("box_cpu", "Show cpu box", ("bool",), "Show the cpu box. Also toggled with 1."),
        ("box_mem", "Show mem box", ("bool",), "Show the memory and disks box. Also toggled with 2."),
        ("box_net", "Show net box", ("bool",), "Show the network box. Also toggled with 3."),
        ("box_proc", "Show proc box", ("bool",), "Show the process list. Also toggled with 4."),
        ("box_gpu", "Show gpu box", ("bool",),
         "Show a box with a usage graph, VRAM and temperature for each graphics card. Also toggled with 5."),
    ]),
    ("cpu", [
        ("gpu", "Show GPU", ("bool",),
         "Show usage, VRAM and temperature for each graphics card at the bottom of the cpu box "
         "(only while the gpu box is hidden). "
         "Usage comes from the same counters Task Manager uses."),
        ("temps", "Show temperature", ("bool",),
         "Show cpu and gpu temperatures. Per-core cpu temperatures are read from HWiNFO (shared memory), "
         "Core Temp, or LibreHardwareMonitor / OpenHardwareMonitor (WMI) when running; otherwise the ACPI "
         "thermal zone is used for package temperature."),
        ("temp_unit", "Temperature unit", ("choice", ["celsius", "fahrenheit"]), "Unit for temperatures."),
        ("core_graphs", "Core graphs", ("bool",), "Show a small usage graph next to each core."),
        ("cpu_freq", "Show frequency", ("bool",), "Show the current cpu clock speed next to the total meter."),
        ("battery", "Show battery", ("bool",),
         "Show battery percentage, charge/discharge wattage, remaining time, capacity (Wh), voltage, health "
         "and cycle count in the cpu box border, if there is a battery."),
        ("uptime", "Show uptime", ("bool",), "Show system uptime in the bottom border of the cpu box."),
        ("load", "Show load average", ("bool",),
         "Show load average in the bottom border. Windows has no real load average; psutil estimates it."),
    ]),
    ("mem", [
        ("swap", "Show swap", ("bool",), "Show page file (swap) usage."),
        ("disks", "Show disks", ("bool",), "Show the disks section in the memory box."),
        ("disk_io", "Show disk IO", ("bool",), "Show total disk read and write speed above the disk list."),
    ]),
    ("net", [
        ("net_iface", "Interface", ("nic",),
         "Network interface to show, or 'all' for every interface added together. Also changed with n / N."),
        ("net_sync", "Sync scale", ("bool",), "Use the same scale for the download and upload graphs."),
        ("net_stats", "Show stats", ("bool",), "Show the current, top and total numbers beside the graphs."),
    ]),
    ("proc", [
        ("proc_sort", "Sort by", ("choice", SORT_KEYS), "Column to sort processes by. Also changed with ← →."),
        ("proc_reversed", "Reverse sort", ("bool",), "Reverse the sort order. Also toggled with r."),
        ("proc_tree", "Tree view", ("bool",), "Show processes as a tree under their parents. Also toggled with t."),
        ("per_core", "CPU% per core", ("bool",),
         "Show process cpu usage relative to one core (can go above 100%) instead of the whole cpu."),
        ("confirm_kill", "Confirm kill", ("bool",), "Ask before terminating a process with k."),
    ]),
]


def _valid(key, val):
    """Coerce a loaded value to the type of its default, or return the default."""
    d = DEFAULTS[key]
    try:
        if isinstance(d, bool):
            return bool(val)
        if isinstance(d, int):
            return max(100, min(10000, int(val))) if key == "update_ms" else int(val)
        val = str(val)
        if key == "theme" and val not in THEMES:
            return d
        if key == "proc_sort" and val not in SORT_KEYS:
            return d
        if key == "temp_unit" and val not in ("celsius", "fahrenheit"):
            return d
        return val
    except (TypeError, ValueError):
        return d


def load_config(ui):
    path = CONFIG_PATH if os.path.exists(CONFIG_PATH) else OLD_CONFIG_PATH
    try:
        with open(path, encoding="utf-8") as f:
            raw = json.load(f)
    except (OSError, ValueError):
        return
    if not isinstance(raw, dict):
        return
    # older versions stored a few keys under different names
    if "interval" in raw:
        raw.setdefault("update_ms", raw["interval"])
    if isinstance(raw.get("sort"), int):
        raw.setdefault("proc_sort", SORT_KEYS[raw["sort"] % len(SORT_KEYS)])
    raw.setdefault("proc_reversed", raw.get("reverse", False))
    raw.setdefault("proc_tree", raw.get("tree", False))
    for k, v in dict(raw.get("boxes") or {}).items():
        raw.setdefault("box_" + k, v)
    for k in DEFAULTS:
        if k in raw:
            ui.cfg[k] = _valid(k, raw[k])


def save_config(ui):
    ui.cfg["net_iface"] = ui.stats.nic if ui.stats.nic_names[1:] else ui.cfg["net_iface"]
    try:
        os.makedirs(os.path.dirname(CONFIG_PATH), exist_ok=True)
        with open(CONFIG_PATH, "w", encoding="utf-8") as f:
            json.dump(ui.cfg, f, indent=2)
    except OSError:
        pass


def apply_config(ui):
    """Push settings that live outside the UI object (theme, stats flags)."""
    apply_theme(ui.cfg["theme"])
    ROUNDED[0] = ui.cfg["rounded"]
    ui.stats.per_core = ui.cfg["per_core"]
    sens = ui.stats.sensors
    if sens is not None:
        sens.want_temps = ui.cfg["temps"]
        if ui.cfg["temps"]:
            sens.start_hwmon()
    if ui.stats.nic != ui.cfg["net_iface"]:
        ui.stats.nic_want = ui.cfg["net_iface"]


SORTS = [  # key, header, descending-by-default
    ("pid", "Pid", False),
    ("name", "Program", False),
    ("threads", "Threads", True),
    ("user", "User", False),
    ("mem", "MemB", True),
    ("cpu", "Cpu%", True),
]

HELP = [
    ("↑ ↓ PgUp PgDn", "select process"),
    ("Home End", "jump to top / bottom"),
    ("← →", "change sort column"),
    ("r", "reverse sort order"),
    ("t", "toggle tree view"),
    ("f  /", "filter processes"),
    ("Enter", "show / hide process details"),
    ("k", "terminate selected process"),
    ("n  N", "next / prev network interface"),
    ("+  -", "faster / slower updates"),
    ("Esc", "close details / clear filter"),
    ("1 2 3 4 5", "show / hide cpu, mem, net, proc, gpu"),
    ("m  Esc", "main menu (options, help, quit)"),
    ("o", "options"),
    ("mouse", "wheel scrolls, click selects / sorts"),
    ("h  ?", "toggle this help"),
    ("q", "quit"),
]


class UI:
    def __init__(self, stats, interval_ms):
        self.stats = stats
        self.cfg = dict(DEFAULTS)
        self.cfg["update_ms"] = interval_ms
        self.menu = None      # main menu: index of the highlighted item, or None when closed
        self.opts = None      # options screen state dict, or None when closed
        self.hits = []        # clickable regions of the open overlay: (x0, x1, y, action)
        self.filter = ""
        self.filter_mode = False
        self.sel = 0
        self.offset = 0
        self.page_rows = 10
        self.show_help = False
        self.confirm = None
        self.message = None
        self.message_until = 0.0
        self.quit = False
        self.visible = []
        self.list_geom = None
        self.header_cols = []
        self.gpu_box_on = False
        load_config(self)
        apply_config(self)

    # settings-backed attributes used throughout the drawing code
    @property
    def interval(self):
        return self.cfg["update_ms"]

    @interval.setter
    def interval(self, v):
        self.cfg["update_ms"] = max(100, min(10000, int(v)))

    @property
    def sort_idx(self):
        return SORT_KEYS.index(self.cfg["proc_sort"])

    @sort_idx.setter
    def sort_idx(self, i):
        self.cfg["proc_sort"] = SORT_KEYS[i % len(SORT_KEYS)]

    @property
    def reverse(self):
        return self.cfg["proc_reversed"]

    @reverse.setter
    def reverse(self, v):
        self.cfg["proc_reversed"] = bool(v)

    @property
    def tree(self):
        return self.cfg["proc_tree"]

    @tree.setter
    def tree(self, v):
        self.cfg["proc_tree"] = bool(v)

    @property
    def boxes(self):
        return {b: self.cfg["box_" + b] for b in ("cpu", "mem", "net", "proc", "gpu")}

    # -- input ------------------------------------------------------------ #
    def flash(self, msg, secs=3.0):
        self.message = msg
        self.message_until = time.monotonic() + secs

    # -- main menu & options --------------------------------------------- #
    MENU_ITEMS = ("Options", "Help", "Quit")

    def open_menu(self):
        self.menu = 0
        self.show_help = False

    def menu_activate(self, i):
        self.menu = None
        if i == 0:
            self.opts = {"cat": 0, "sel": 0, "off": 0, "edit": None}
        elif i == 1:
            self.show_help = True
        else:
            self.quit = True

    def _menu_key(self, k):
        n = len(self.MENU_ITEMS)
        if k in ("esc", "m", "M"):
            self.menu = None
        elif k in ("up", "shift-tab"):
            self.menu = (self.menu - 1) % n
        elif k in ("down", "tab"):
            self.menu = (self.menu + 1) % n
        elif k == "enter":
            self.menu_activate(self.menu)
        elif k in ("o", "O"):
            self.menu_activate(0)
        elif k in ("h", "H", "?", "f1"):
            self.menu_activate(1)
        elif k in ("q", "Q"):
            self.menu_activate(2)

    def _opt_items(self):
        return OPTIONS[self.opts["cat"]][1]

    def _opt_choices(self, kind):
        return self.stats.nic_names if kind[0] == "nic" else kind[1]

    def opt_get(self, key):
        return self.stats.nic if key == "net_iface" else self.cfg[key]

    def opt_set(self, key, val):
        self.cfg[key] = val
        if key == "net_iface" and val in self.stats.nic_names:
            self.stats.nic_idx = self.stats.nic_names.index(val)
            self.stats.cycle_nic(0)
        apply_config(self)

    def opt_change(self, idx, delta):
        key, _, kind, _ = self._opt_items()[idx]
        cur = self.opt_get(key)
        if kind[0] == "bool":
            self.opt_set(key, not cur)
        elif kind[0] == "int":
            _, lo, hi, step = kind
            self.opt_set(key, max(lo, min(hi, cur + delta * step)))
        else:
            vals = self._opt_choices(kind)
            i = vals.index(cur) if cur in vals else 0
            self.opt_set(key, vals[(i + delta) % len(vals)])

    def close_options(self):
        self.opts = None
        save_config(self)

    def _opts_key(self, k):
        o = self.opts
        items = self._opt_items()
        key, _, kind, _ = items[o["sel"]]
        if o["edit"] is not None:  # typing a number
            if k == "enter":
                try:
                    _, lo, hi, _ = kind
                    self.opt_set(key, max(lo, min(hi, int(o["edit"]))))
                except ValueError:
                    pass
                o["edit"] = None
            elif k == "esc":
                o["edit"] = None
            elif k == "backspace":
                o["edit"] = o["edit"][:-1]
            elif len(k) == 1 and k.isdigit() and len(o["edit"]) < 6:
                o["edit"] += k
            return
        if k in ("esc", "o", "O", "m", "M", "q", "Q"):
            self.close_options()
        elif k == "up":
            o["sel"] = (o["sel"] - 1) % len(items)
        elif k == "down":
            o["sel"] = (o["sel"] + 1) % len(items)
        elif k == "home":
            o["sel"] = 0
        elif k == "end":
            o["sel"] = len(items) - 1
        elif k in ("tab", "pgdn"):
            o["cat"] = (o["cat"] + 1) % len(OPTIONS)
            o["sel"] = o["off"] = 0
        elif k in ("shift-tab", "pgup"):
            o["cat"] = (o["cat"] - 1) % len(OPTIONS)
            o["sel"] = o["off"] = 0
        elif k == "left":
            self.opt_change(o["sel"], -1)
        elif k == "right":
            self.opt_change(o["sel"], 1)
        elif k == "enter" or k == " ":
            if kind[0] == "int":
                o["edit"] = ""
            else:
                self.opt_change(o["sel"], 1)

    def _overlay_mouse(self, kind, mx, my):
        if kind == "click":
            for x0, x1, y, act in self.hits:
                if y == my and x0 <= mx < x1:
                    act()
                    return
            if self.menu is not None:
                self.menu = None  # click outside the menu closes it
        elif self.opts is not None and kind in ("wheel_up", "wheel_down"):
            self._opts_key("up" if kind == "wheel_up" else "down")

    def _terminate(self, pid, name):
        try:
            psutil.Process(pid).terminate()
            self.flash(f"terminated {name} ({pid})")
        except psutil.NoSuchProcess:
            self.flash(f"{pid} no longer exists")
        except psutil.AccessDenied:
            self.flash("access denied - run as administrator")

    def handle_mouse(self, kind, mx, my):
        if self.menu is not None or self.opts is not None:
            self._overlay_mouse(kind, mx, my)
            return
        if self.show_help or self.confirm:
            if kind == "click":
                self.show_help = False
                self.confirm = None
            return
        g = self.list_geom
        inside = g is not None and g[0] <= mx < g[0] + g[2] and g[1] - 1 <= my < g[1] + g[3]
        if not inside:
            return
        if kind in ("wheel_up", "wheel_down"):
            step = -3 if kind == "wheel_up" else 3
            self.sel = max(0, min(max(0, len(self.visible) - 1), self.sel + step))
            return
        if kind != "click":
            return
        if my == g[1] - 1:  # header row: click a column to sort by it
            for x0, x1, _, ckey in self.header_cols:
                if x0 <= mx < x1:
                    keys = [s[0] for s in SORTS]
                    ckey = "mem" if ckey == "mem_pct" else ckey
                    if ckey in keys:
                        idx = keys.index(ckey)
                        if idx == self.sort_idx:
                            self.reverse = not self.reverse
                        else:
                            self.sort_idx = idx
                            self.reverse = False
                    return
            return
        idx = self.offset + (my - g[1])
        if 0 <= idx < len(self.visible):
            if idx == self.sel:
                self.handle_key("enter")  # clicking the selected row toggles details
            else:
                self.sel = idx

    def handle_key(self, k):
        if k is None:
            return
        if isinstance(k, tuple):
            self.handle_mouse(*k)
            return
        if k == "ctrl-c":
            self.quit = True
            return
        if self.opts is not None:
            self._opts_key(k)
            return
        if self.menu is not None:
            self._menu_key(k)
            return
        if self.confirm:
            pid, name = self.confirm
            self.confirm = None
            if k in ("y", "Y", "enter"):
                self._terminate(pid, name)
            return
        if self.show_help:
            if k in ("h", "?", "esc", "q", "enter", "f1"):
                self.show_help = False
            return
        if self.filter_mode:
            if k == "enter":
                self.filter_mode = False
            elif k == "esc":
                self.filter = ""
                self.filter_mode = False
            elif k == "backspace":
                self.filter = self.filter[:-1]
            elif len(k) == 1 and k.isprintable():
                self.filter += k
            self.sel = self.offset = 0
            return

        n = len(self.visible)
        if k == "q":
            self.quit = True
        elif k == "esc":
            if self.stats.detail_pid is not None:
                self.stats.detail_pid = None
                self.stats.detail = None
            elif self.filter:
                self.filter = ""
            else:
                self.open_menu()
        elif k in ("m", "M"):
            self.open_menu()
        elif k in ("o", "O"):
            self.menu_activate(0)
        elif k == "up":
            self.sel = max(0, self.sel - 1)
        elif k == "down":
            self.sel = min(max(0, n - 1), self.sel + 1)
        elif k == "pgup":
            self.sel = max(0, self.sel - self.page_rows)
        elif k == "pgdn":
            self.sel = min(max(0, n - 1), self.sel + self.page_rows)
        elif k == "home":
            self.sel = 0
        elif k == "end":
            self.sel = max(0, n - 1)
        elif k == "left":
            self.sort_idx = (self.sort_idx - 1) % len(SORTS)
        elif k == "right":
            self.sort_idx = (self.sort_idx + 1) % len(SORTS)
        elif k == "r":
            self.reverse = not self.reverse
        elif k == "t":
            self.tree = not self.tree
        elif k in ("f", "/"):
            self.filter_mode = True
        elif k == "enter":
            e = self.selected()
            if e is None or self.stats.detail_pid == e["pid"]:
                self.stats.detail_pid = None
                self.stats.detail = None
            else:
                self.stats.detail_pid = e["pid"]
                self.stats.detail = None
                self.stats._update_detail()
        elif k == "k" or k == "delete":
            e = self.selected()
            if e is not None:
                if self.cfg["confirm_kill"]:
                    self.confirm = (e["pid"], e["name"])
                else:
                    self._terminate(e["pid"], e["name"])
        elif k in ("n", "N"):
            self.stats.cycle_nic(1 if k == "n" else -1)
            self.cfg["net_iface"] = self.stats.nic
        elif k in ("+", "="):
            self.interval = max(100, self.interval - (100 if self.interval <= 1000 else 500))
        elif k in ("-", "_"):
            self.interval = min(10000, self.interval + (100 if self.interval < 1000 else 500))
        elif k in ("h", "?", "f1"):
            self.show_help = True
        elif k in ("1", "2", "3", "4", "5"):
            name = "box_" + ("cpu", "mem", "net", "proc", "gpu")[int(k) - 1]
            self.cfg[name] = not self.cfg[name]

    def selected(self):
        if 0 <= self.sel < len(self.visible):
            return self.visible[self.sel][0]
        return None

    # -- process list ----------------------------------------------------- #
    def build_list(self):
        key, _, desc = SORTS[self.sort_idx]
        rev = desc != self.reverse
        if key in ("name", "user"):
            def kf(e):
                return e[key].lower()
        else:
            def kf(e):
                return e[key]
        procs = self.stats.procs
        if self.tree:
            ordered = self._tree_order(procs, kf, rev)
        else:
            ordered = [(e, "") for e in sorted(procs, key=kf, reverse=rev)]
        f = self.filter.lower()
        if f:
            ordered = [(e, p) for e, p in ordered
                       if f in e["name"].lower() or f in str(e["pid"]) or f in e["user"].lower()]
        return ordered

    @staticmethod
    def _tree_order(procs, kf, rev):
        by_pid = {e["pid"]: e for e in procs}
        children = {}
        roots = []
        for e in procs:
            par = by_pid.get(e["ppid"])
            # Windows reuses pids: a "parent" newer than the child isn't the real parent.
            if par is not None and par is not e and par["ctime"] <= e["ctime"] + 1:
                children.setdefault(par["pid"], []).append(e)
            else:
                roots.append(e)
        out, seen = [], set()

        def walk(e, prefix, last, top):
            if e["pid"] in seen:
                return
            seen.add(e["pid"])
            out.append((e, "" if top else prefix + ("└─" if last else "├─")))
            kids = sorted(children.get(e["pid"], []), key=kf, reverse=rev)
            child_prefix = "" if top else prefix + ("  " if last else "│ ")
            for i, kid in enumerate(kids):
                walk(kid, child_prefix, i == len(kids) - 1, False)

        for r in sorted(roots, key=kf, reverse=rev):
            walk(r, "", True, True)
        for e in procs:
            walk(e, "", True, True)
        return out

    # -- drawing ---------------------------------------------------------- #
    def draw(self, buf):
        W, H = buf.w, buf.h
        if W < 80 or H < 24:
            msg = [f"Terminal size too small: {W}x{H}", "Need at least 80x24", "", "q to quit"]
            for i, m in enumerate(msg):
                buf.put(max(0, (W - len(m)) // 2), H // 2 - 2 + i, m,
                        S(T.hi_fg if i == 0 else T.main_fg, bold=i == 0))
            self.draw_overlays(buf)
            return

        bx = self.boxes
        self.list_geom = None
        self.header_cols = []
        left = bx["mem"] or bx["net"]
        lower = left or bx["proc"]
        sens = self.stats.sensors
        ngpu = len(sens.gpus) if sens is not None else 0
        has_gpu = bx["gpu"] and ngpu > 0
        all_igpu = ngpu > 0 and all(g["integrated"] for g in sens.gpus)
        self.gpu_box_on = has_gpu
        if not (bx["cpu"] or lower or has_gpu):
            msg = "all boxes hidden - press 1 2 3 4 5 to show them, or m for the menu"
            buf.put(max(0, (W - len(msg)) // 2), H // 2, msg, S(T.main_fg))
            self.draw_overlays(buf)
            return

        cpu_h = gpu_h = 0
        if lower:
            if has_gpu:
                gpu_h = 5 if all_igpu else max(5, min(9, round(H * 0.2)))
            if bx["cpu"]:
                ncpu = self.stats.ncpu
                base = round(H * 0.32)
                need = math.ceil(ncpu / 2) + 3
                if self.cfg["gpu"] and not has_gpu:
                    need += ngpu
                cpu_h = max(6, min(max(base, min(need, round(H * 0.42))), H - gpu_h - 14))
        elif bx["cpu"] and has_gpu:
            gpu_h = 5 if all_igpu else min(H // 2, 9 + 2 * (ngpu - 1))
            cpu_h = H - gpu_h
        elif bx["cpu"]:
            cpu_h = H
        else:
            gpu_h = H
        if cpu_h:
            self.draw_cpu(buf, 0, 0, W, cpu_h)
        if gpu_h:
            self.draw_gpu(buf, 0, cpu_h, W, gpu_h)

        top = cpu_h + gpu_h
        bh = H - top
        if lower:
            if left and bx["proc"]:
                lw = max(36, min(W - 44, round(W * 0.45)))
            else:
                lw = W if left else 0
            if bx["mem"] and bx["net"]:
                mem_h = max(8, round(bh * 0.55))
                if bh - mem_h < 6:
                    mem_h = bh - 6
                self.draw_mem(buf, 0, top, lw, mem_h)
                self.draw_net(buf, 0, top + mem_h, lw, bh - mem_h)
            elif bx["mem"]:
                self.draw_mem(buf, 0, top, lw, bh)
            elif bx["net"]:
                self.draw_net(buf, 0, top, lw, bh)
            if bx["proc"]:
                self.draw_proc(buf, lw, top, W - lw, bh)

        self.draw_overlays(buf)

    def draw_overlays(self, buf):
        self.hits = []
        if self.show_help:
            self.draw_help(buf)
        if self.confirm:
            self.draw_confirm(buf)
        if self.menu is not None:
            self.draw_menu(buf)
        if self.opts is not None:
            self.draw_options(buf)

    # CPU ------------------------------------------------------------------
    def draw_cpu(self, buf, x, y, w, h):
        st = self.stats
        draw_box(buf, x, y, w, h, T.cpu_box)
        title_end = draw_label(buf, x + 2, y, [("cpu", S(T.title, bold=True))], T.cpu_box)
        title_end = draw_label(buf, title_end + 1, y, [("m", S(T.hi_fg, bold=True)),
                                                       ("enu", S(T.dim))], T.cpu_box)
        cfg = self.cfg
        min_right_x = title_end + 2
        if cfg["show_clock"]:
            clock = time.strftime("%H:%M:%S")
            cx = x + (w - len(clock) - 2) // 2
            if cx > title_end + 1:
                min_right_x = draw_label(buf, cx, y, [(clock, S(T.title, bold=True))], T.cpu_box) + 1

        iv_pill = [("-", S(T.hi_fg, bold=True)), (f" {self.interval}ms ", S(T.main_fg)),
                   ("+", S(T.hi_fg, bold=True))]
        right = [iv_pill]
        bat = st.battery
        if bat is not None and cfg["battery"]:
            avail = (x + w - 2) - label_width(iv_pill) - 1 - min_right_x
            pill = self._bat_top_pill(bat, avail)
            if pill is not None:
                right.append(pill)
        draw_labels_right(buf, x + w - 2, y, right, T.cpu_box, min_right_x)

        bot_min_x = x + 2
        if cfg["uptime"]:
            bot_min_x = draw_label(buf, x + 2, y + h - 1,
                                   [("up ", S(T.dim)), (fmt_duration(time.time() - st.boot), S(T.main_fg))],
                                   T.cpu_box) + 1
        bot_right = []
        load_w = 0
        if st.has_load and cfg["load"]:
            l1, l5, l15 = st.load
            lp = [("load ", S(T.dim)), (f"{l1:.2f} {l5:.2f} {l15:.2f}", S(T.main_fg))]
            load_w = label_width(lp) + 1
            bot_right.append(lp)
        if bat is not None and cfg["battery"]:
            avail = (x + w - 2) - load_w - bot_min_x
            bp = self._bat_bottom_pill(bat, cfg["temps"], avail)
            if bp is not None:
                bot_right.append(bp)
        if bot_right:
            draw_labels_right(buf, x + w - 2, y + h - 1, bot_right, T.cpu_box, bot_min_x)

        # per-core panel layout
        rows = h - 2
        sens = st.sensors
        gpus = sens.gpus if (sens is not None and cfg["gpu"] and not self.gpu_box_on) else []
        if rows - 1 - len(gpus) < 2:
            gpus = gpus[: max(0, rows - 3)]
        ng = len(gpus)
        core_temps = sens.core_temps if (sens is not None and cfg["temps"]) else {}
        cpu_temp = sens.cpu_temp if (sens is not None and cfg["temps"]) else None
        tmp_w = 5 if core_temps else 0
        core_rows = max(1, rows - 1 - ng)
        cols = math.ceil(st.ncpu / core_rows)
        core_rows = math.ceil(st.ncpu / cols)
        lab = len(str(st.ncpu - 1)) + 1
        max_pw = int(w * 0.55)
        gw_bar = 0
        for barw in ((10, 8, 6, 5, 4, 3, 0) if cfg["core_graphs"] else (0,)):
            colw = lab + 1 + barw + (1 if barw else 0) + 4 + tmp_w
            pw = cols * colw + (cols - 1) * 2 + 2
            if pw <= max_pw:
                gw_bar = barw
                break
        colw = lab + 1 + gw_bar + (1 if gw_bar else 0) + 4 + tmp_w
        pw = max(cols * colw + (cols - 1) * 2 + 2, 34 if w >= 120 else 24)
        px = x + w - 1 - pw
        for i in range(rows):
            buf.put(px - 1, y + 1 + i, "│", S(T.div))

        # total line
        tx = px + 1
        tw = pw - 2
        freq = ""
        if st.freq and st.freq.current and cfg["cpu_freq"]:
            ghz = st.freq.current / 1000
            freq = f" {ghz:.2f}GHz"
        tstr = f" {self.fmt_temp(cpu_temp)}" if cpu_temp is not None else ""
        pct = f"{st.cpu_total:3.0f}%"
        extra = tstr
        if len(freq) + len(tstr) <= tw - 4 - len(pct) - 1 - 6:
            extra = freq + tstr
        bw = max(0, tw - 4 - len(pct) - 1 - len(extra))
        buf.put(tx, y + 1, "CPU ", S(T.title, bold=True))
        meter(buf, tx + 4, y + 1, bw, st.cpu_total, T.g_cpu)
        cx = tx + 4 + bw + 1
        buf.put(cx, y + 1, pct, S(gat(T.g_cpu, st.cpu_total / 100), bold=True))
        cx += len(pct)
        if extra.startswith(freq) and freq:
            buf.put(cx, y + 1, freq, S(T.dim))
            cx += len(freq)
        if tstr:
            buf.put(cx, y + 1, tstr, S(gat(T.g_cpu, cpu_temp / 100), bold=True))

        for i in range(st.ncpu):
            c, r = divmod(i, core_rows)
            cx = tx + c * (colw + 2)
            cy = y + 2 + r
            if cy >= y + h - 1 - ng:
                break
            v = st.cores[i] if i < len(st.cores) else 0.0
            buf.put(cx, cy, f"C{i}".ljust(lab), S(T.main_fg))
            if gw_bar:
                mini_graph(buf, cx + lab + 1, cy, gw_bar, st.core_hist[i], T.g_cpu)
            pcx = cx + lab + 1 + gw_bar + (1 if gw_bar else 0)
            buf.put(pcx, cy, f"{v:3.0f}%", S(gat(T.g_cpu, v / 100)))
            if tmp_w:
                core = st.core_map[i] if i < len(st.core_map) else (i * st.nphys // max(1, st.ncpu))
                t = core_temps.get(core)
                if t is not None:
                    buf.put(pcx + 5, cy, self.fmt_temp(t, False).rjust(4), S(gat(T.g_cpu, t / 100)))

        # gpus at the bottom of the panel, columns aligned across cards
        if ng:
            gl = min(13, max(len(g["short"]) for g in gpus) + 1)
            vrs = [f" {fmt_bytes(g['mem_used'], True)}/{fmt_bytes(g['mem_total'], True)}"
                   if g["mem_total"] else "" for g in gpus]
            gts = [f" {self.fmt_temp(g['temp'])}" if (g["temp"] is not None and cfg["temps"]) else ""
                   for g in gpus]
            vr_w = max(len(v) for v in vrs)
            gt_w = max(len(t) for t in gts)
            gbw = tw - gl - 4 - 1 - gt_w - vr_w
            if gbw < 6:
                vr_w = 0
                gbw = tw - gl - 4 - 1 - gt_w
            gbw = max(0, gbw)
            for j, g in enumerate(gpus):
                gy = y + h - 1 - ng + j
                buf.put(tx, gy, clip(g["short"], gl - 1).ljust(gl), S(T.title, bold=True))
                meter(buf, tx + gl, gy, gbw, g["util"], T.g_cpu)
                cx = tx + gl + gbw + 1
                buf.put(cx, gy, f"{g['util']:3.0f}%", S(gat(T.g_cpu, g["util"] / 100), bold=True))
                cx += 4
                if vr_w:
                    buf.put(cx, gy, vrs[j].rjust(vr_w), S(T.dim))
                    cx += vr_w
                if gts[j]:
                    buf.put(cx, gy, gts[j].rjust(gt_w), S(gat(T.g_cpu, g["temp"] / 100), bold=True))

        # total graph
        gx, gw = x + 1, px - 1 - (x + 1)
        graph(buf, gx, y + 1, gw, rows, st.cpu_hist, 100.0, T.g_cpu)
        name = clip(st.cpu_name, gw - 2)
        buf.put(gx + 1, y + 1, name, S(T.title, bold=True))
        info = f"{st.nphys} cores / {st.ncpu} threads"
        if rows >= 3 and gw > len(info) + 2:
            buf.put(gx + 1, y + 2, info, S(T.dim))

    def _bat_top_pill(self, bat, avail):
        charging = getattr(bat, "charging", False)
        icon = "⚡" if (bat.power_plugged or charging) else "▼"
        icon_col = gat(T.g_cpu, 0.0) if charging else T.main_fg
        pct_col = gat(T.g_cpu, 1 - bat.percent / 100)
        base = [("BAT ", S(T.title)), (f"{bat.percent:.0f}% ", S(pct_col)), (icon, S(icon_col))]
        rate_w = getattr(bat, "rate_w", None)
        watt = None
        if rate_w is not None:
            if rate_w > 0.05:
                watt = (f" +{rate_w:.1f}W", S(gat(T.g_cpu, 0.0)))
            elif rate_w < -0.05:
                watt = (f" {rate_w:.1f}W", S(gat(T.g_cpu, min(1.0, abs(rate_w) / 65.0))))
        tleft = getattr(bat, "time_left", None)
        eta = None
        if tleft:
            m = tleft // 60
            eta = (f" {m // 60}h{m % 60:02d}m" if m >= 60 else f" {m}m", S(T.dim))
        cands = []
        if watt and eta:
            cands.append(base + [watt, eta])
        if watt:
            cands.append(base + [watt])
        elif eta:
            cands.append(base + [eta])
        cands.append(base)
        for c in cands:
            if label_width(c) <= avail:
                return c
        return None

    def _bat_bottom_pill(self, bat, temps_on, avail):
        full_items, compact_items = [], []

        def add(lst, seg):
            if lst:
                lst.append((" · ", S(T.dim)))
            lst.append(seg)

        rem_wh, full_wh = getattr(bat, "rem_wh", None), getattr(bat, "full_wh", None)
        if rem_wh is not None and full_wh is not None:
            s = (f"{rem_wh:.1f}/{full_wh:.1f}Wh", S(T.main_fg))
            add(full_items, s)
            add(compact_items, s)
        volt = getattr(bat, "voltage_v", None)
        if volt is not None:
            s = (f"{volt:.1f}V", S(T.main_fg))
            add(full_items, s)
            add(compact_items, s)
        hp = getattr(bat, "health_pct", None)
        if hp is not None:
            col = gat(T.g_cpu, max(0.0, min(1.0, (100.0 - hp) / 50.0)))
            add(full_items, (f"{hp:.0f}% health", S(col)))
            add(compact_items, (f"{hp:.0f}%", S(col)))
        cyc = getattr(bat, "cycles", None)
        if cyc is not None:
            add(full_items, (f"{cyc} cyc", S(T.dim)))
        tc = getattr(bat, "temp_c", None)
        if temps_on and tc is not None:
            add(full_items, (self.fmt_temp(tc), S(gat(T.g_cpu, tc / 100.0))))
        for c in (full_items, compact_items):
            if c and label_width(c) <= avail:
                return c
        return None

    # GPU -----------------------------------------------------------------
    def draw_gpu(self, buf, x, y, w, h):
        gpus = self.stats.sensors.gpus
        draw_box(buf, x, y, w, h, T.gpu_box)
        draw_label(buf, x + 2, y, [("gpu", S(T.title, bold=True))], T.gpu_box)
        iw, ih = w - 2, h - 2
        n = len(gpus)
        # integrated gpus get a narrow numbers-only column; dedicated ones share the rest
        ni = sum(1 for g in gpus if g["integrated"])
        nd = n - ni
        even = (iw - (n - 1)) // n
        int_w = min(30, even) if nd else even
        ded_w = (iw - (n - 1) - ni * int_w) // nd if nd else 0
        cx = x + 1
        for j, g in enumerate(gpus):
            cw = x + 1 + iw - cx if j == n - 1 else (int_w if g["integrated"] else ded_w)
            if j:
                for r in range(ih):
                    buf.put(cx - 1, y + 1 + r, "│", S(T.div))
            self._gpu_col(buf, g, cx, y + 1, cw, ih)
            cx += cw + 1

    def _gpu_col(self, buf, g, x, y, w, rows):
        temps = self.cfg["temps"] and g["temp"] is not None
        tstr = self.fmt_temp(g["temp"]) if temps else ""
        vr = f"{fmt_bytes(g['mem_used'], True)}/{fmt_bytes(g['mem_total'], True)}" if g["mem_total"] else ""
        mem_pct = g["mem_used"] / g["mem_total"] * 100 if g["mem_total"] else 0.0
        show_graph = not g["integrated"]  # integrated gpus: numbers only
        side = show_graph and w >= 56  # wide: graph on the left, numbers on the right
        sw = min(34, w // 2) if side else w
        sx = x + w - sw if side else x
        if side:
            gw = w - sw - 1
            graph(buf, x, y, gw, rows, g["hist"], 100.0, T.g_cpu)
            for r in range(rows):
                buf.put(x + gw, y + r, "│", S(T.div))
            sx += 1
            sw -= 1
        elif not show_graph:
            sx += 1  # same gap after the divider as the numbers panel of a dedicated card
            sw -= 1
        lines = ["name", "util"] + (["vram"] if vr else [])
        for i, kind in enumerate(lines[:rows]):
            yy = y + i
            if kind == "name":
                buf.put(sx, yy, clip(g["short"], sw - len(tstr) - 1), S(T.title, bold=True))
                if tstr:
                    buf.put(sx + sw - len(tstr), yy, tstr, S(gat(T.g_cpu, g["temp"] / 100), bold=True))
            elif kind == "util":
                pct = f"{g['util']:3.0f}%"
                buf.put(sx, yy, "GPU", S(T.main_fg))
                meter(buf, sx + 5, yy, sw - 5 - len(pct) - 1, g["util"], T.g_cpu)
                buf.put(sx + sw - len(pct), yy, pct, S(gat(T.g_cpu, g["util"] / 100), bold=True))
            else:
                buf.put(sx, yy, "VRAM", S(T.main_fg))
                meter(buf, sx + 5, yy, sw - 5 - len(vr) - 1, mem_pct, T.g_used)
                buf.put(sx + sw - len(vr), yy, vr, S(T.main_fg))
        if show_graph and not side and rows > len(lines):
            graph(buf, x, y + len(lines), w, rows - len(lines), g["hist"], 100.0, T.g_cpu)

    def fmt_temp(self, c, unit=True):
        if self.cfg["temp_unit"] == "fahrenheit":
            return f"{c * 9 / 5 + 32:.0f}°" + ("F" if unit else "")
        return f"{c:.0f}°" + ("C" if unit else "")

    # Memory / disks -------------------------------------------------------
    def draw_mem(self, buf, x, y, w, h):
        st = self.stats
        draw_box(buf, x, y, w, h, T.mem_box)
        draw_label(buf, x + 2, y, [("mem", S(T.title, bold=True))], T.mem_box)
        iw, ih = w - 2, h - 2
        if not self.cfg["disks"]:
            self._mem_col(buf, x + 1, y + 1, iw, ih)
        elif iw >= 50:
            mw = iw // 2
            self._mem_col(buf, x + 1, y + 1, mw - 1, ih)
            for i in range(ih):
                buf.put(x + 1 + mw, y + 1 + i, "│", S(T.div))
            draw_label(buf, x + 1 + mw - 1, y, [("disks", S(T.title, bold=True))], T.mem_box)
            self._disk_col(buf, x + 2 + mw, y + 1, iw - mw - 1, ih)
        else:
            used = self._mem_col(buf, x + 1, y + 1, iw, ih, compact_ok=True)
            if ih - used >= 2:
                buf.put(x + 1, y + 1 + used, "─" * iw, S(T.div))
                self._disk_col(buf, x + 1, y + 2 + used, iw, ih - used - 1)

    def _mem_col(self, buf, x, y, w, rows, compact_ok=False):
        st = self.stats
        vm, sw = st.vm, st.swap
        total = vm.total or 1
        items = [
            ("Used", vm.used, vm.used / total * 100, T.g_used),
            ("Available", vm.available, vm.available / total * 100, T.g_avail),
        ]
        if sw.total and self.cfg["swap"]:
            items.append(("Swap", sw.used, sw.percent, T.g_swap))
        tv = fmt_bytes(vm.total)
        buf.put(x, y, "Total:", S(T.title, bold=True))
        buf.put(x + w - len(tv), y, tv, S(T.title, bold=True))
        two_line = rows >= 1 + 2 * len(items) and not (compact_ok and rows < 3 + 2 * len(items))
        line = 1
        for label, val, pct, grad in items:
            if line >= rows:
                break
            if two_line:
                vs = fmt_bytes(val)
                buf.put(x, y + line, label + ":", S(T.main_fg))
                buf.put(x + w - len(vs), y + line, vs, S(T.main_fg))
                if line + 1 < rows:
                    ps = f"{pct:3.0f}%"
                    meter(buf, x, y + line + 1, w - len(ps) - 1, pct, grad)
                    buf.put(x + w - len(ps), y + line + 1, ps, S(gat(grad, 1)))
                line += 2
            else:
                lab = label[:5].ljust(6)
                tail = f"{pct:3.0f}% {fmt_bytes(val, True):>6}"
                buf.put(x, y + line, lab, S(T.main_fg))
                meter(buf, x + 6, y + line, w - 6 - len(tail) - 1, pct, grad)
                buf.put(x + w - len(tail), y + line, tail, S(T.main_fg))
                line += 1
        return min(line, rows)

    def _disk_col(self, buf, x, y, w, rows):
        st = self.stats
        if rows <= 0:
            return
        line = 0
        if self.cfg["disk_io"]:
            io = [("r ", S(T.dim)), (fmt_rate(st.disk_r, True), S(T.main_fg)),
                  ("  w ", S(T.dim)), (fmt_rate(st.disk_w, True), S(T.main_fg))]
            buf.put(x, y, "IO", S(T.title, bold=True))
            cx = x + w - sum(len(t) for t, _ in io)
            for t, s in io:
                buf.put(cx, y, t, s)
                cx += len(t)
            line = 1
        disks = st.disks
        two_line = rows >= line + 2 * len(disks)
        for mount, u in disks:
            if line >= rows:
                break
            ps = f"{u.percent:3.0f}%"
            if two_line:
                sz = f"{fmt_bytes(u.used, True)} / {fmt_bytes(u.total, True)}"
                buf.put(x, y + line, mount, S(T.title, bold=True))
                buf.put(x + w - len(sz), y + line, sz, S(T.main_fg))
                if line + 1 < rows:
                    meter(buf, x, y + line + 1, w - len(ps) - 1, u.percent, T.g_disk)
                    buf.put(x + w - len(ps), y + line + 1, ps, S(gat(T.g_disk, 1)))
                line += 2
            else:
                tail = f"{ps} {fmt_bytes(u.total, True):>6}"
                buf.put(x, y + line, mount[:4].ljust(5), S(T.title, bold=True))
                meter(buf, x + 5, y + line, w - 5 - len(tail) - 1, u.percent, T.g_disk)
                buf.put(x + w - len(tail), y + line, tail, S(T.main_fg))
                line += 1

    # Network --------------------------------------------------------------
    def draw_net(self, buf, x, y, w, h):
        st = self.stats
        draw_box(buf, x, y, w, h, T.net_box)
        end = draw_label(buf, x + 2, y, [("net", S(T.title, bold=True))], T.net_box)
        nic = clip(st.nic, max(4, w - (end - x) - 14))
        draw_labels_right(buf, x + w - 2, y,
                          [[("‹ ", S(T.hi_fg, bold=True)), (nic, S(T.main_fg)),
                            (" n ›", S(T.hi_fg, bold=True))]], T.net_box, end + 1)
        iw, ih = w - 2, h - 2
        show_stats = self.cfg["net_stats"]
        tw = 15 if iw >= 40 and show_stats else 0
        gx, gw = x + 1 + tw, iw - tw
        dh = ih - ih // 2
        uh = ih // 2
        n = gw * 2
        dmax = max(_tail(st.net_down, n) + [10 * 1024])
        umax = max(_tail(st.net_up, n) + [10 * 1024])
        if self.cfg["net_sync"]:
            dmax = umax = max(dmax, umax)
        graph(buf, gx, y + 1, gw, dh, st.net_down, dmax, T.g_down)
        graph(buf, gx, y + 1 + dh, gw, uh, st.net_up, umax, T.g_up, invert=True)
        down, up = st.net_rate
        lines_d = [("▼ ", fmt_rate(down), T.g_down), ("  top ", fmt_rate(st.net_top[0], True), None),
                   ("  tot ", fmt_bytes(st.net_total[0], True), None)]
        lines_u = [("▲ ", fmt_rate(up), T.g_up), ("  top ", fmt_rate(st.net_top[1], True), None),
                   ("  tot ", fmt_bytes(st.net_total[1], True), None)]
        if tw:
            for i, (a, b, g) in enumerate(lines_d[:dh]):
                buf.put(x + 1, y + 1 + i, a, S(gat(g, 1) if g else T.dim, bold=bool(g)))
                buf.put(x + 1 + len(a), y + 1 + i, b, S(T.title if g else T.main_fg, bold=bool(g)))
            for i, (a, b, g) in enumerate(lines_u[:uh]):
                yy = y + 1 + dh + i
                buf.put(x + 1, yy, a, S(gat(g, 1) if g else T.dim, bold=bool(g)))
                buf.put(x + 1 + len(a), yy, b, S(T.title if g else T.main_fg, bold=bool(g)))
        elif show_stats:
            buf.put(x + 1, y + 1, f"▼ {fmt_rate(down, True)}", S(T.title, bold=True))
            buf.put(x + 1, y + 1 + dh, f"▲ {fmt_rate(up, True)}", S(T.title, bold=True))
        # scale markers
        sd = fmt_rate(dmax, True)
        buf.put(x + w - 1 - len(sd), y + 1, sd, S(T.dim))
        su = fmt_rate(umax, True)
        buf.put(x + w - 1 - len(su), y + h - 2, su, S(T.dim))

    # Processes ------------------------------------------------------------
    def draw_proc(self, buf, x, y, w, h):
        st = self.stats
        draw_box(buf, x, y, w, h, T.proc_box)
        ordered = self.build_list()
        self.visible = ordered
        end = draw_label(buf, x + 2, y, [("proc", S(T.title, bold=True)),
                                         (f" {len(ordered)}", S(T.dim))], T.proc_box)

        hi = S(T.hi_fg, bold=True)
        on = S(T.title, bold=True)
        off = S(T.dim)
        key, header, _ = SORTS[self.sort_idx]
        if self.filter_mode:
            flabel = [("f ", hi), (clip(self.filter, 16) + "█", S(T.title))]
        elif self.filter:
            flabel = [("f ", hi), (clip(self.filter, 16), S(T.title, bold=True))]
        else:
            flabel = [("f", hi), ("ilter", off)]
        labels = [
            [("‹ ", hi), (header.lower(), S(T.title, bold=True)), (" ›", hi)],
            [("r", hi), ("everse", on if self.reverse else off)],
            [("t", hi), ("ree", on if self.tree else off)],
            flabel,
        ]
        draw_labels_right(buf, x + w - 2, y, labels, T.proc_box, end + 1)

        # bottom border
        if self.message and time.monotonic() < self.message_until:
            draw_label(buf, x + 2, y + h - 1, [(self.message, S(T.title, bold=True))], T.proc_box)
        else:
            self.message = None
            hints = [[("↑↓", hi), (" select", off)], [("⏎", hi), (" info", off)],
                     [("k", hi), ("ill", off)], [("m", hi), ("enu", off)], [("h", hi), ("elp", off)]]
            cx = x + 2
            for segs in hints:
                if cx + label_width(segs) > x + w - 2:
                    break
                cx = draw_label(buf, cx, y + h - 1, segs, T.proc_box) + 1

        iw, ih = w - 2, h - 2
        ix, iy = x + 1, y + 1

        # details panel
        det_h = 0
        if st.detail_pid is not None and st.detail is not None and ih >= 14:
            det_h = self._draw_detail(buf, ix, iy, iw, x, w)
            iy += det_h
            ih -= det_h

        # columns
        show_user = iw >= 62
        show_mpct = iw >= 54
        pid_w, thr_w, user_w, mem_w, mp_w, cpu_w = 7, 7, 10, 6, 5, 5
        fixed = pid_w + 1 + 1 + thr_w + 1 + mem_w + 1 + cpu_w
        if show_user:
            fixed += user_w + 1
        if show_mpct:
            fixed += mp_w + 1
        name_w = max(8, iw - fixed)

        cols = [("pid", "Pid", pid_w, ">")] + [("name", "Program:", name_w, "<")] + \
               [("threads", "Threads", thr_w, ">")]
        if show_user:
            cols.append(("user", "User:", user_w, "<"))
        cols.append(("mem", "MemB", mem_w, ">"))
        if show_mpct:
            cols.append(("mem_pct", "Mem%", mp_w, ">"))
        cols.append(("cpu", "Cpu%", cpu_w, ">"))

        cx = ix
        for ckey, title, cw, al in cols:
            is_sort = ckey == key
            t = title
            if is_sort:
                arrow = "↑" if (SORTS[self.sort_idx][2] == self.reverse) else "↓"
                t = (title.rstrip(":") + arrow)
            t = t[:cw]
            t = t.rjust(cw) if al == ">" else t.ljust(cw)
            buf.put(cx, iy, t, S(T.hi_fg if is_sort else T.title, bold=True))
            self.header_cols.append((cx, cx + cw, iy, ckey))
            cx += cw + 1

        rows = ih - 1
        self.list_geom = (ix, iy + 1, iw, rows)
        self.page_rows = max(1, rows)
        n = len(ordered)
        self.sel = max(0, min(self.sel, n - 1)) if n else 0
        if self.sel < self.offset:
            self.offset = self.sel
        if self.sel >= self.offset + rows:
            self.offset = self.sel - rows + 1
        self.offset = max(0, min(self.offset, max(0, n - rows)))

        for r in range(rows):
            idx = self.offset + r
            if idx >= n:
                break
            e, prefix = ordered[idx]
            yy = iy + 1 + r
            selected = idx == self.sel
            bg = T.sel_bg if selected else None
            if selected:
                buf.put(ix, yy, " " * iw, S(bg=bg))
            cx = ix
            for ckey, _, cw, al in cols:
                if ckey == "pid":
                    txt, col = str(e["pid"]).rjust(cw), T.dim
                elif ckey == "name":
                    txt, col = clip(prefix + e["name"], cw).ljust(cw), T.main_fg
                elif ckey == "threads":
                    txt, col = str(e["threads"]).rjust(cw), T.dim
                elif ckey == "user":
                    txt, col = clip(e["user"], cw).ljust(cw), T.dim
                elif ckey == "mem":
                    txt, col = fmt_bytes(e["mem"], True).rjust(cw), T.main_fg
                elif ckey == "mem_pct":
                    txt, col = f"{e['mem_pct']:.1f}".rjust(cw), T.dim
                else:
                    v = e["cpu"]
                    txt = (f"{v:.1f}" if v < 100 else f"{v:.0f}").rjust(cw)
                    col = gat(T.g_proc, min(1.0, v / 25))
                if selected:
                    buf.put(cx, yy, txt, S(T.sel_fg, bg, bold=True))
                elif ckey == "name" and prefix:
                    buf.put(cx, yy, txt[: len(prefix)], S(T.inactive))
                    buf.put(cx + len(prefix), yy, txt[len(prefix):], S(col))
                else:
                    buf.put(cx, yy, txt, S(col, bold=ckey == "cpu" and e["cpu"] >= 1))
                cx += cw + 1

        # scrollbar
        if n > rows > 2:
            bar_h = max(1, rows * rows // n)
            pos = (rows - bar_h) * self.offset // max(1, n - rows)
            for r in range(rows):
                ch = "┃" if pos <= r < pos + bar_h else "│"
                buf.put(x + w - 1, iy + 1 + r, ch, S(T.hi_fg if ch == "┃" else T.proc_box))

    def _draw_detail(self, buf, ix, iy, iw, bx, bw):
        d = self.stats.detail
        det_h = 7
        boxst = S(T.proc_box)
        buf.put(bx, iy + det_h - 1, "├" + "─" * (bw - 2) + "┤", boxst)
        title = f"{d.get('name', '?')} ({d['pid']})"
        buf.put(ix + 1, iy, clip(title, iw - 2), S(T.title, bold=True))
        if d.get("dead"):
            buf.put(ix + 1, iy + 1, "process has ended", S(T.hi_fg, bold=True))
            buf.put(ix + 1, iy + 2, "press Esc or Enter to close", S(T.dim))
            return det_h
        status = d["status"]
        right = f"{status}  ·  {d['user'] or 'n/a'}"
        buf.put(ix + iw - 1 - len(right), iy, right, S(T.main_fg))

        gw = min(30, iw // 3)
        mid_x = ix + 1 + gw + 2
        info_w = iw - gw - 4
        graph(buf, ix + 1, iy + 1, gw, det_h - 2, d["hist"],
              max(5.0, max(d["hist"]) if d["hist"] else 5.0), T.g_cpu)
        el = time.time() - d["ctime"] if d["ctime"] else 0
        started = datetime.datetime.fromtimestamp(d["ctime"]).strftime("%Y-%m-%d %H:%M:%S") if d["ctime"] else "?"
        lines = [
            [("CPU ", T.dim), (f"{d['cpu']:.1f}%", T.title), ("   Mem ", T.dim),
             (f"{fmt_bytes(d['mem'])} ({d['mem_pct']:.1f}%)", T.title),
             ("   Threads ", T.dim), (str(d["threads"]), T.title)],
            [("Started ", T.dim), (started, T.main_fg), ("  (", T.dim), (fmt_duration(el), T.main_fg), (")", T.dim)],
            [("Parent ", T.dim), (d["parent"], T.main_fg),
             ("   Priority ", T.dim), (str(d["prio"]) if d["prio"] is not None else "?", T.main_fg)],
            [("Path ", T.dim), (d["exe"] or "n/a", T.main_fg)],
            [("Cmd  ", T.dim), (d["cmd"] or "n/a", T.main_fg)],
        ]
        for i, segs in enumerate(lines[: det_h - 2]):
            cx = mid_x
            rem = info_w
            for t, col in segs:
                if rem <= 0:
                    break
                t2 = clip(t, rem)
                buf.put(cx, iy + 1 + i, t2, S(col, bold=col == T.title))
                cx += len(t2)
                rem -= len(t2)
        return det_h

    # Overlays -------------------------------------------------------------
    def _overlay(self, buf, w, h, color, title):
        x = max(0, (buf.w - w) // 2)
        y = max(0, (buf.h - h) // 2)
        buf.fill(x, y, w, h)
        draw_box(buf, x, y, w, h, color)
        draw_label(buf, x + 2, y, [(title, S(T.title, bold=True))], color)
        return x, y

    def draw_help(self, buf):
        w, h = 52, len(HELP) + 6
        x, y = self._overlay(buf, w, h, T.hi_fg, "help")
        buf.put(x + 3, y + 1, f"wtop v{VERSION}", S(T.title, bold=True))
        for i, (k, desc) in enumerate(HELP):
            buf.put(x + 3, y + 3 + i, k.ljust(16), S(T.hi_fg, bold=True))
            buf.put(x + 19, y + 3 + i, desc, S(T.main_fg))
        buf.put(x + 3, y + h - 2, "press h or Esc to close", S(T.dim))

    def draw_confirm(self, buf):
        pid, name = self.confirm
        msg = f"Terminate {clip(name, 30)} ({pid})?"
        w = max(40, len(msg) + 6)
        x, y = self._overlay(buf, w, 6, T.hi_fg, "kill")
        buf.put(x + (w - len(msg)) // 2, y + 2, msg, S(T.title, bold=True))
        hint = "y / Enter = yes    any other key = no"
        buf.put(x + (w - len(hint)) // 2, y + 3, hint, S(T.dim))

    LOGO = [  # one entry per letter: (rows, box color attribute)
        (("█   █", "█ █ █", " ▀ ▀ "), "cpu_box"),
        (("▀█▀", " █ ", " ▀ "), "mem_box"),
        (("▄▀▀▄", "█  █", " ▀▀ "), "net_box"),
        (("█▀▀▄", "█▀▀ ", "▀   "), "proc_box"),
    ]

    def draw_menu(self, buf):
        w, h = 34, 7 + 2 * len(self.MENU_ITEMS)
        x, y = self._overlay(buf, w, h, T.hi_fg, "menu")
        logo_w = sum(len(rows[0]) for rows, _ in self.LOGO) + len(self.LOGO) - 1
        lx = x + (w - logo_w) // 2
        for rows, attr in self.LOGO:
            for r, line in enumerate(rows):
                buf.put(lx, y + 1 + r, line, S(getattr(T, attr), bold=True))
            lx += len(rows[0]) + 1
        sub = f"for windows  v{VERSION}"
        buf.put(x + (w - len(sub)) // 2, y + 4, sub, S(T.dim))
        for i, item in enumerate(self.MENU_ITEMS):
            yy = y + 6 + 2 * i
            bw = 16
            bx = x + (w - bw) // 2
            if i == self.menu:
                buf.put(bx, yy, f"▶ {item}".center(bw), S(T.sel_fg, T.sel_bg, bold=True))
            else:
                buf.put(bx, yy, item.center(bw), S(T.main_fg))
            ki = bx + (bw - len(item)) // 2 + (1 if i == self.menu else 0)
            buf.put(ki, yy, item[0], S(T.hi_fg, T.sel_bg if i == self.menu else None, bold=True))
            self.hits.append((bx, bx + bw, yy, lambda i=i: self.menu_activate(i)))

    def draw_options(self, buf):
        import textwrap
        o = self.opts
        w = min(buf.w - 2, 76)
        h = min(buf.h - 2, 24)
        x, y = self._overlay(buf, w, h, T.hi_fg, "options")
        iw = w - 4
        ix = x + 2

        # category tabs
        cx = ix
        for ci, (cat, _) in enumerate(OPTIONS):
            label = f" {cat} "
            sel = ci == o["cat"]
            buf.put(cx, y + 1, label, S(T.sel_fg, T.sel_bg, bold=True) if sel else S(T.dim))
            self.hits.append((cx, cx + len(label), y + 1, lambda ci=ci: self._opt_tab(ci)))
            cx += len(label) + 1
        buf.put(x + 1, y + 2, "─" * (w - 2), S(T.div))

        items = self._opt_items()
        desc_h = 3
        list_h = max(1, h - 4 - desc_h - 3)
        if o["sel"] < o["off"]:
            o["off"] = o["sel"]
        if o["sel"] >= o["off"] + list_h:
            o["off"] = o["sel"] - list_h + 1
        val_w = min(26, iw // 2)
        vx = ix + iw - val_w
        for r in range(list_h):
            idx = o["off"] + r
            if idx >= len(items):
                break
            key, label, kind, _ = items[idx]
            yy = y + 3 + r
            sel = idx == o["sel"]
            if sel:
                buf.put(ix - 1, yy, " " * (iw + 2), S(bg=T.sel_bg))
            fg_lab = S(T.sel_fg, T.sel_bg if sel else None, bold=sel)
            buf.put(ix, yy, clip(label, vx - ix - 1), fg_lab)
            val = self.opt_get(key)
            if sel and o["edit"] is not None:
                vs = o["edit"] + "█"
            elif kind[0] == "bool":
                vs = "on" if val else "off"
            else:
                vs = str(val)
            vs = clip(vs, val_w - 4).center(val_w - 4)
            bg = T.sel_bg if sel else None
            vcol = T.title if kind[0] != "bool" else (T.title if val else T.dim)
            buf.put(vx, yy, "‹ ", S(T.hi_fg, bg, bold=True))
            buf.put(vx + 2, yy, vs, S(vcol, bg, bold=True))
            buf.put(vx + val_w - 2, yy, " ›", S(T.hi_fg, bg, bold=True))
            self.hits.append((vx, vx + 2, yy, lambda idx=idx: self._opt_click(idx, -1)))
            self.hits.append((vx + val_w - 2, vx + val_w, yy, lambda idx=idx: self._opt_click(idx, 1)))
            self.hits.append((ix - 1, vx, yy, lambda idx=idx: self._opt_click(idx, 0)))
            self.hits.append((vx + 2, vx + val_w - 2, yy, lambda idx=idx: self._opt_click(idx, 1)))
        if len(items) > list_h:
            more = f"{o['off'] + 1}-{min(len(items), o['off'] + list_h)} of {len(items)}"
            buf.put(ix + iw - len(more), y + 3 + list_h, more, S(T.dim))

        # description of the highlighted option
        dy = y + h - 2 - desc_h - 1
        buf.put(x + 1, dy, "─" * (w - 2), S(T.div))
        desc = items[o["sel"]][3]
        for i, line in enumerate(textwrap.wrap(desc, iw)[:desc_h]):
            buf.put(ix, dy + 1 + i, line, S(T.main_fg))
        if o["edit"] is not None:
            hint = "type a number   Enter save   Esc cancel"
        else:
            hint = "↑↓ select  ←→ change  Enter edit  Tab category  Esc close"
        buf.put(ix, y + h - 2, clip(hint, iw), S(T.dim))

    def _opt_tab(self, ci):
        self.opts.update(cat=ci, sel=0, off=0, edit=None)

    def _opt_click(self, idx, delta):
        o = self.opts
        o["edit"] = None
        o["sel"] = idx
        if delta:
            self.opt_change(idx, delta)


# --------------------------------------------------------------------------- #
#  Terminal handling & main loop
# --------------------------------------------------------------------------- #

KEYMAP_EXT = {"H": "up", "P": "down", "K": "left", "M": "right", "I": "pgup",
              "Q": "pgdn", "G": "home", "O": "end", "S": "delete", ";": "f1", "\x0f": "shift-tab"}
KEYMAP = {"\r": "enter", "\n": "enter", "\x1b": "esc", "\x08": "backspace",
          "\t": "tab", "\x03": "ctrl-c"}


def read_key():
    c = msvcrt.getwch()
    if c in ("\x00", "\xe0"):
        return KEYMAP_EXT.get(msvcrt.getwch())
    return KEYMAP.get(c, c)


VK_MAP = {0x26: "up", 0x28: "down", 0x25: "left", 0x27: "right", 0x21: "pgup",
          0x22: "pgdn", 0x24: "home", 0x23: "end", 0x2E: "delete", 0x70: "f1",
          0x0D: "enter", 0x1B: "esc", 0x08: "backspace", 0x09: "tab"}


class ConsoleInput:
    """Reads keyboard and mouse events straight from the console input buffer."""

    def __init__(self):
        self.k32 = ctypes.windll.kernel32
        self.h = self.k32.GetStdHandle(-10)
        self.old = ctypes.c_uint32()
        self.ok = bool(self.k32.GetConsoleMode(self.h, ctypes.byref(self.old)))
        if self.ok:
            # PROCESSED_INPUT | WINDOW_INPUT | MOUSE_INPUT | EXTENDED_FLAGS (quick-edit off)
            self.ok = bool(self.k32.SetConsoleMode(self.h, 0x0001 | 0x0008 | 0x0010 | 0x0080))
        self.buf = ctypes.create_string_buffer(20 * 64)
        self.count = ctypes.c_uint32()
        self.mouse_down = False

    def restore(self):
        if self.ok:
            self.k32.SetConsoleMode(self.h, self.old.value)

    def poll(self):
        """Return a list of pending events: key names / characters, or (kind, x, y) for mouse."""
        if not self.ok:
            out = []
            while msvcrt.kbhit():
                out.append(read_key())
            return out
        n = ctypes.c_uint32()
        if not self.k32.GetNumberOfConsoleInputEvents(self.h, ctypes.byref(n)) or not n.value:
            return []
        if not self.k32.ReadConsoleInputW(self.h, self.buf, 64, ctypes.byref(self.count)):
            return []
        raw = self.buf.raw
        out = []
        for i in range(self.count.value):
            rec = raw[i * 20:(i + 1) * 20]
            etype = struct.unpack_from("<H", rec, 0)[0]
            if etype == 1:  # KEY_EVENT
                down, rep_n, vk, _scan, ch, _ctrl = struct.unpack_from("<iHHHHI", rec, 4)
                if not down:
                    continue
                if vk == 0x09 and _ctrl & 0x10:
                    key = "shift-tab"
                elif vk in VK_MAP:
                    key = VK_MAP[vk]
                elif ch:
                    c = chr(ch)
                    key = "ctrl-c" if c == "\x03" else c
                else:
                    continue
                out.extend([key] * max(1, min(rep_n, 10)))
            elif etype == 2:  # MOUSE_EVENT
                mx, my, buttons, _ctrl, flags = struct.unpack_from("<hhIII", rec, 4)
                if flags & 0x4:  # MOUSE_WHEELED
                    delta = ctypes.c_int16((buttons >> 16) & 0xFFFF).value
                    out.append(("wheel_up" if delta > 0 else "wheel_down", mx, my))
                elif flags in (0, 0x2):  # press / release or double click
                    pressed = bool(buttons & 1)
                    if pressed and not self.mouse_down:
                        out.append(("click", mx, my))
                    self.mouse_down = pressed
        return out


def term_setup():
    k32 = ctypes.windll.kernel32
    h = k32.GetStdHandle(-11)
    mode = ctypes.c_uint32()
    if not k32.GetConsoleMode(h, ctypes.byref(mode)):
        return False
    # ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN
    k32.SetConsoleMode(h, mode.value | 0x0001 | 0x0004 | 0x0008)
    k32.SetConsoleOutputCP(65001)
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    old = mode.value
    title = ctypes.create_unicode_buffer(1024)
    has_title = k32.GetConsoleTitleW(title, 1024) > 0
    k32.SetConsoleTitleW("wtop")

    def restore():
        sys.stdout.write("\x1b[0m\x1b[?25h\x1b[?1049l")
        sys.stdout.flush()
        k32.SetConsoleMode(h, old)
        if has_title:
            k32.SetConsoleTitleW(title.value)

    atexit.register(restore)
    sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")
    sys.stdout.flush()
    return True


def term_size():
    s = shutil.get_terminal_size((80, 24))
    return s.columns, s.lines


class Collector(threading.Thread):
    """Runs Stats.update() on its own schedule so the UI never waits for data collection."""

    def __init__(self, stats, ui, wake_handle):
        super().__init__(daemon=True)
        self.stats, self.ui = stats, ui
        self.wake_ui = wake_handle          # Win32 event the UI thread waits on
        self.kick = threading.Event()       # set by the UI when the interval changes
        self.stop = False

    def run(self):
        k32 = ctypes.windll.kernel32
        next_t = time.monotonic() + self.ui.interval / 1000
        while not self.stop:
            delay = next_t - time.monotonic()
            if delay > 0 and self.kick.wait(delay):
                self.kick.clear()
                next_t = time.monotonic() + self.ui.interval / 1000
                continue
            if self.stop:
                break
            try:
                self.stats.update()
            except Exception:
                pass  # a failed sample must not kill the collector; try again next tick
            if self.wake_ui:
                k32.SetEvent(self.wake_ui)
            next_t = max(next_t + self.ui.interval / 1000, time.monotonic() + 0.05)


def run(interval, interval_given=False):
    if not term_setup():
        print("wtop needs an interactive console (Windows Terminal recommended).")
        return 1
    k32 = ctypes.windll.kernel32
    k32.WaitForMultipleObjects.argtypes = [ctypes.c_uint32, ctypes.c_void_p, ctypes.c_int, ctypes.c_uint32]
    k32.CreateEventW.restype = ctypes.c_void_p
    sys.setswitchinterval(0.002)  # let the UI thread grab the GIL quickly while the collector works
    stats = Stats()
    ui = UI(stats, interval)
    if interval_given:
        ui.interval = interval
    inp = ConsoleInput()
    atexit.register(inp.restore)
    atexit.register(save_config, ui)
    time.sleep(0.1)
    stats.update()

    data_evt = k32.CreateEventW(None, False, False, None)  # auto-reset
    done_evt = k32.CreateEventW(None, True, False, None)   # manual-reset
    handles = (ctypes.c_void_p * 2)(inp.h if inp.ok else None, data_evt)

    # Closing the window, logging off or shutting down kills the process once this handler
    # returns, without running atexit. So ask the main loop to quit and wait for it to save.
    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_uint32)
    def ctrl_handler(kind):
        if kind not in (2, 5, 6):  # CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT
            return 0
        ui.quit = True
        if data_evt:
            k32.SetEvent(ctypes.c_void_p(data_evt))
        if done_evt:
            k32.WaitForSingleObject(ctypes.c_void_p(done_evt), 3000)
        return 1

    global _ctrl_handler_ref
    _ctrl_handler_ref = ctrl_handler  # keep the callback alive
    k32.SetConsoleCtrlHandler(ctrl_handler, True)
    collector = Collector(stats, ui, data_evt)
    collector.start()

    prev = None
    size = None
    dirty = True
    out = sys.stdout
    last_sec = int(time.time())
    while not ui.quit:
        try:
            # Sleep until there is input, new data, the next clock second, or a resize check.
            timeout = 100
            if ui.cfg["show_clock"]:
                timeout = min(timeout, int((1 - (time.time() % 1)) * 1000) + 5)
            if inp.ok and data_evt:
                r = k32.WaitForMultipleObjects(2, handles, False, max(1, timeout))
                if r == 1:
                    dirty = True
            else:
                time.sleep(0.015)
                dirty = True

            old_interval = ui.interval
            for ev in inp.poll():
                with stats.lock:
                    ui.handle_key(ev)
                dirty = True
            if ui.interval != old_interval:
                collector.kick.set()

            ns = term_size()
            if ns != size:
                size = ns
                prev = None
                out.write("\x1b[0m\x1b[2J")
                dirty = True
            if ui.message and time.monotonic() >= ui.message_until:
                dirty = True
            sec = int(time.time())
            if ui.cfg["show_clock"] and sec != last_sec:
                last_sec = sec
                dirty = True
            if dirty and not ui.quit:
                buf = Buffer(*size)
                with stats.lock:
                    ui.draw(buf)
                data = render_diff(buf, prev)
                if data:
                    out.write("\x1b[?2026h" + data + "\x1b[?2026l")
                    out.flush()
                prev = buf
                dirty = False
        except KeyboardInterrupt:
            ui.quit = True
    collector.stop = True
    collector.kick.set()
    with stats.lock:
        save_config(ui)
    atexit.unregister(save_config)
    if done_evt:
        k32.SetEvent(ctypes.c_void_p(done_evt))
    return 0


def snapshot(w, h, frames=3):
    """Render frames off-screen and print the last one as plain text (for testing)."""
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    stats = Stats()
    ui = UI(stats, 1000)
    t_upd = []
    t_draw = []
    for i in range(frames):
        time.sleep(0.4)
        t0 = time.perf_counter()
        stats.update()
        t1 = time.perf_counter()
        buf = Buffer(w, h)
        ui.draw(buf)
        render_diff(buf, None)
        t2 = time.perf_counter()
        t_upd.append(t1 - t0)
        t_draw.append(t2 - t1)
    print(buf.plain())
    print(f"\nupdate: {sum(t_upd) / len(t_upd) * 1000:.0f} ms   draw+render: "
          f"{sum(t_draw) / len(t_draw) * 1000:.0f} ms   procs: {len(stats.procs)}")
    return 0


def main():
    ap = argparse.ArgumentParser(description="btop-style resource monitor for Windows")
    ap.add_argument("-i", "--interval", type=int, default=None,
                    help="update interval in milliseconds (default 1000)")
    ap.add_argument("--snapshot", metavar="WxH",
                    help="render one frame as plain text and exit (for testing)")
    ap.add_argument("-v", "--version", action="version", version=f"wtop {VERSION}")
    args = ap.parse_args()
    if args.snapshot:
        w, h = (int(v) for v in args.snapshot.lower().split("x"))
        return snapshot(w, h)
    given = args.interval is not None
    return run(max(100, min(10000, args.interval or 1000)), given)


if __name__ == "__main__":
    sys.exit(main())
