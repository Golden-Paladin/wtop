//! Cell buffer with diff rendering, drawing primitives and text formatting helpers.

use crate::theme::{gat, Rgb, Theme};
use std::collections::VecDeque;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: bool,
}

impl Style {
    pub const NONE: Style = Style { fg: None, bg: None, bold: false };

    pub fn fg(c: Rgb) -> Style {
        Style { fg: Some(c), bg: None, bold: false }
    }
    pub fn bold(c: Rgb) -> Style {
        Style { fg: Some(c), bg: None, bold: true }
    }
    pub fn new(fg: Rgb, bg: Option<Rgb>, bold: bool) -> Style {
        Style { fg: Some(fg), bg, bold }
    }
    pub fn bg(c: Rgb) -> Style {
        Style { fg: None, bg: Some(c), bold: false }
    }

    /// Absolute SGR sequence (always starts with a reset).
    fn sgr(&self, out: &mut String) {
        out.push_str("\x1b[0");
        if self.bold {
            out.push_str(";1");
        }
        if let Some((r, g, b)) = self.fg {
            let _ = write!(out, ";38;2;{r};{g};{b}");
        }
        if let Some((r, g, b)) = self.bg {
            let _ = write!(out, ";48;2;{r};{g};{b}");
        }
        out.push('m');
    }
}

#[derive(Clone)]
pub struct Buffer {
    pub w: i32,
    pub h: i32,
    pub rounded: bool,
    cells: Vec<(char, Style)>,
}

impl Buffer {
    pub fn new(w: i32, h: i32, rounded: bool) -> Buffer {
        let (w, h) = (w.max(1), h.max(1));
        Buffer { w, h, rounded, cells: vec![(' ', Style::NONE); (w * h) as usize] }
    }

    pub fn put(&mut self, x: i32, y: i32, text: &str, style: Style) {
        if y < 0 || y >= self.h || x >= self.w {
            return;
        }
        let row = (y * self.w) as usize;
        for (i, c) in text.chars().enumerate() {
            let xx = x + i as i32;
            if xx >= self.w {
                break;
            }
            if xx >= 0 {
                self.cells[row + xx as usize] = (c, style);
            }
        }
    }

    pub fn put_char(&mut self, x: i32, y: i32, c: char, style: Style) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.cells[(y * self.w + x) as usize] = (c, style);
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, style: Style) {
        let blank = " ".repeat(w.max(0) as usize);
        for yy in y..y + h {
            self.put(x, yy, &blank, style);
        }
    }

    pub fn row(&self, y: i32) -> &[(char, Style)] {
        let w = self.w as usize;
        let y = y.clamp(0, self.h - 1) as usize;
        &self.cells[y * w..(y + 1) * w]
    }

    pub fn plain(&self) -> String {
        let mut s = String::new();
        for y in 0..self.h {
            if y > 0 {
                s.push('\n');
            }
            for x in 0..self.w {
                s.push(self.cells[(y * self.w + x) as usize].0);
            }
        }
        s
    }
}

/// Escape sequences that turn `prev` into `cur` (everything when `prev` is None).
pub fn render_diff(cur: &Buffer, prev: Option<&Buffer>) -> String {
    let prev = prev.filter(|p| p.w == cur.w && p.h == cur.h);
    let mut out = String::new();
    let w = cur.w as usize;
    for y in 0..cur.h as usize {
        let rc = &cur.cells[y * w..(y + 1) * w];
        let pc = prev.map(|p| &p.cells[y * w..(y + 1) * w]);
        if let Some(pc) = pc {
            if pc == rc {
                continue;
            }
        }
        let differs = |x: usize| pc.is_none_or(|pc| pc[x] != rc[x]);
        let mut x = 0;
        while x < w {
            if !differs(x) {
                x += 1;
                continue;
            }
            let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
            let mut last: Option<Style> = None;
            while x < w && differs(x) {
                let (c, s) = rc[x];
                if last != Some(s) {
                    s.sgr(&mut out);
                    last = Some(s);
                }
                out.push(c);
                x += 1;
            }
        }
    }
    if !out.is_empty() {
        out.push_str("\x1b[0m");
    }
    out
}

// ------------------------------------------------------------------------- //
//  Text helpers (widths count characters, like the Python version)
// ------------------------------------------------------------------------- //

pub fn clen(s: &str) -> i32 {
    s.chars().count() as i32
}

pub fn take(s: &str, n: i32) -> String {
    s.chars().take(n.max(0) as usize).collect()
}

pub fn clip(text: &str, width: i32) -> String {
    if width <= 0 {
        return String::new();
    }
    if clen(text) <= width {
        return text.to_string();
    }
    if width > 1 {
        take(text, width - 1) + "…"
    } else {
        take(text, width)
    }
}

pub fn ljust(s: &str, w: i32) -> String {
    let n = clen(s);
    if n >= w {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat((w - n) as usize))
    }
}

pub fn rjust(s: &str, w: i32) -> String {
    let n = clen(s);
    if n >= w {
        s.to_string()
    } else {
        format!("{}{}", " ".repeat((w - n) as usize), s)
    }
}

/// Same padding split as Python's str.center.
pub fn center(s: &str, w: i32) -> String {
    let n = clen(s);
    if n >= w {
        return s.to_string();
    }
    let marg = w - n;
    let left = marg / 2 + (marg & w & 1);
    format!("{}{}{}", " ".repeat(left as usize), s, " ".repeat((marg - left) as usize))
}

/// Word wrap like textwrap.wrap.
pub fn wrap(text: &str, width: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let need = if cur.is_empty() { clen(word) } else { clen(&cur) + 1 + clen(word) };
        if need > width && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

pub fn pyround(x: f64) -> i32 {
    x.round_ties_even() as i32
}

const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];

pub fn fmt_bytes(n: f64, short: bool) -> String {
    let mut f = n.max(0.0);
    let mut i = 0;
    while f >= 1024.0 && i < UNITS.len() - 1 {
        f /= 1024.0;
        i += 1;
    }
    if short {
        if i == 0 {
            return format!("{}B", f as u64);
        }
        let u = &UNITS[i][..1];
        return if f >= 100.0 { format!("{f:.0}{u}") } else { format!("{f:.1}{u}") };
    }
    if i == 0 {
        return format!("{} B", f as u64);
    }
    let num = if f >= 100.0 {
        format!("{f:.0}")
    } else if f >= 10.0 {
        format!("{f:.1}")
    } else {
        format!("{f:.2}")
    };
    format!("{num} {}", UNITS[i])
}

pub fn fmt_rate(n: f64, short: bool) -> String {
    fmt_bytes(n, short) + "/s"
}

pub fn fmt_duration(secs: f64) -> String {
    let secs = secs.max(0.0) as u64;
    let (d, rem) = (secs / 86400, secs % 86400);
    let (h, rem) = (rem / 3600, rem % 3600);
    let (m, s) = (rem / 60, rem % 60);
    let days = if d > 0 { format!("{d}d ") } else { String::new() };
    format!("{days}{h:02}:{m:02}:{s:02}")
}

// ------------------------------------------------------------------------- //
//  Drawing primitives
// ------------------------------------------------------------------------- //

const LB: [u32; 5] = [0, 0x40, 0x44, 0x46, 0x47]; // left column, filled from bottom
const RB: [u32; 5] = [0, 0x80, 0xA0, 0xB0, 0xB8];
const LT: [u32; 5] = [0, 0x01, 0x03, 0x07, 0x47]; // left column, filled from top
const RT: [u32; 5] = [0, 0x08, 0x18, 0x38, 0xB8];

pub type Seg = (String, Style);

pub fn seg(t: impl Into<String>, s: Style) -> Seg {
    (t.into(), s)
}

pub fn draw_box(buf: &mut Buffer, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
    let st = Style::fg(color);
    let (tl, tr, bl, br) = if buf.rounded { ('╭', '╮', '╰', '╯') } else { ('┌', '┐', '└', '┘') };
    let line = "─".repeat((w - 2).max(0) as usize);
    buf.put(x, y, &format!("{tl}{line}{tr}"), st);
    for i in 1..h - 1 {
        buf.put(x, y + i, "│", st);
        buf.put(x + w - 1, y + i, "│", st);
    }
    buf.put(x, y + h - 1, &format!("{bl}{line}{br}"), st);
}

pub fn label_width(segs: &[Seg]) -> i32 {
    segs.iter().map(|(t, _)| clen(t)).sum::<i32>() + 2
}

/// Draw ┐segments┌ on a border line, returns x after the label.
pub fn draw_label(buf: &mut Buffer, x: i32, y: i32, segs: &[Seg], color: Rgb) -> i32 {
    let st = Style::fg(color);
    buf.put(x, y, "┐", st);
    let mut cx = x + 1;
    for (t, s) in segs {
        buf.put(cx, y, t, *s);
        cx += clen(t);
    }
    buf.put(cx, y, "┌", st);
    cx + 1
}

/// Draw labels right-aligned ending at right_x, skipping ones that don't fit.
pub fn draw_labels_right(buf: &mut Buffer, right_x: i32, y: i32, labels: &[Vec<Seg>], color: Rgb, min_x: i32) {
    let mut cx = right_x;
    for segs in labels {
        let lw = label_width(segs);
        if cx - lw < min_x {
            break;
        }
        cx -= lw;
        draw_label(buf, cx, y, segs, color);
        cx -= 1;
    }
}

pub fn meter(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, pct: f64, grad: &[Rgb]) {
    if w <= 0 {
        return;
    }
    let filled = pyround(pct.clamp(0.0, 100.0) / 100.0 * w as f64);
    for i in 0..w {
        let col = if i < filled { gat(grad, i as f64 / (w - 1).max(1) as f64) } else { th.meter_bg };
        buf.put_char(x + i, y, '■', Style::fg(col));
    }
}

/// The last n values, left-padded with zeros to exactly n.
fn tail_padded(values: &VecDeque<f64>, n: usize) -> Vec<f64> {
    let skip = values.len().saturating_sub(n);
    let mut out = vec![0.0; n - (values.len() - skip)];
    out.extend(values.iter().skip(skip));
    out
}

pub fn tail_max(values: &VecDeque<f64>, n: usize) -> f64 {
    values.iter().skip(values.len().saturating_sub(n)).fold(f64::MIN, |a, &b| a.max(b))
}

fn braille(code: u32) -> char {
    if code == 0 {
        ' '
    } else {
        char::from_u32(0x2800 | code).unwrap_or(' ')
    }
}

/// Braille graph: 2 samples per cell horizontally, 4 dots per cell vertically.
#[allow(clippy::too_many_arguments)]
pub fn graph(buf: &mut Buffer, x: i32, y: i32, w: i32, h: i32, values: &VecDeque<f64>, maxval: f64,
             grad: &[Rgb], invert: bool) {
    if w <= 0 || h <= 0 {
        return;
    }
    let n = (w * 2) as usize;
    let skip = values.len().saturating_sub(n);
    let real = values.len() - skip;
    let dots = h * 4;
    let mut lv = vec![0i32; n - real];
    for &v in values.iter().skip(skip) {
        if maxval <= 0.0 || v <= 0.0 {
            lv.push(0);
        } else {
            lv.push(pyround(v / maxval * dots as f64).clamp(1, dots));
        }
    }
    let mut line = String::with_capacity(w as usize * 3);
    for r in 0..h {
        let (base, l, rr, t) = if invert {
            (r * 4, &LT, &RT, (r as f64 + 0.5) / h as f64)
        } else {
            ((h - 1 - r) * 4, &LB, &RB, ((h - 1 - r) as f64 + 0.5) / h as f64)
        };
        line.clear();
        for c in 0..w as usize {
            let a = (lv[2 * c] - base).clamp(0, 4) as usize;
            let b = (lv[2 * c + 1] - base).clamp(0, 4) as usize;
            line.push(braille(l[a] | rr[b]));
        }
        buf.put(x, y + r, &line, Style::fg(gat(grad, t)));
    }
}

/// Single-row braille graph, each cell colored by its own value.
pub fn mini_graph(buf: &mut Buffer, x: i32, y: i32, w: i32, values: &VecDeque<f64>, grad: &[Rgb]) {
    if w <= 0 {
        return;
    }
    let maxval = 100.0;
    let vals = tail_padded(values, (w * 2) as usize);
    let lvl = |v: f64| if v <= 0.0 { 0 } else { pyround(v / maxval * 4.0).clamp(1, 4) as usize };
    for c in 0..w as usize {
        let (a, b) = (vals[2 * c], vals[2 * c + 1]);
        buf.put_char(x + c as i32, y, braille(LB[lvl(a)] | RB[lvl(b)]), Style::fg(gat(grad, a.max(b) / maxval)));
    }
}
