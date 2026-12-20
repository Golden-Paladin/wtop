//! Native Win32 GUI window and GDI cell-grid renderer for wtop.

use crate::draw::Buffer;
use crate::input::{Key, Mouse};
use crate::stats::Collector;
use crate::theme::Rgb;
use crate::ui::Ui;
use crate::win::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAD_X: i32 = 8;
const PAD_Y: i32 = 6;
const DEFAULT_COLS: i32 = 140;
const DEFAULT_ROWS: i32 = 42;
const DEFAULT_FONT_PT: i32 = 11;

const WM_APP_DATA: u32 = 0x8001;
const TIMER_CLOCK: usize = 1;

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const SW_SHOW: i32 = 5;
const GWLP_USERDATA: i32 = -21;
const SPI_GETWORKAREA: u32 = 0x0030;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const IMAGE_ICON: u32 = 1;
const LR_DEFAULTCOLOR: u32 = 0;
const SM_CXICON: i32 = 11;
const SM_CYICON: i32 = 12;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;
const IDC_ARROW: usize = 32512;
const SRCCOPY: u32 = 0x00CC_0020;
const TRANSPARENT: i32 = 1;
const DC_BRUSH: i32 = 18;
const DC_PEN: i32 = 19;
const CLEARTYPE_QUALITY: u32 = 5;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_TIMER: u32 = 0x0113;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_DPICHANGED: u32 = 0x02E0;

fn colorref((r, g, b): Rgb) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn enable_dpi_awareness() {
    unsafe {
        let u32_dll = LoadLibraryW(wide("user32.dll").as_ptr());
        if !u32_dll.is_null() {
            let p = GetProcAddress(u32_dll, c"SetProcessDpiAwarenessContext".as_ptr() as *const u8);
            if !p.is_null() {
                let f: unsafe extern "system" fn(isize) -> BOOL = std::mem::transmute(p);
                // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
                if f(-4) != 0 || f(-3) != 0 {
                    return;
                }
            }
        }
        SetProcessDPIAware();
    }
}

fn window_dpi(hwnd: HANDLE) -> u32 {
    unsafe {
        let u32_dll = LoadLibraryW(wide("user32.dll").as_ptr());
        if !u32_dll.is_null() && !hwnd.is_null() {
            let p = GetProcAddress(u32_dll, c"GetDpiForWindow".as_ptr() as *const u8);
            if !p.is_null() {
                let f: unsafe extern "system" fn(HANDLE) -> u32 = std::mem::transmute(p);
                let dpi = f(hwnd);
                if dpi >= 72 {
                    return dpi;
                }
            }
        }
    }
    96
}

fn apply_dwm_theme(hwnd: HANDLE, bg: Rgb) {
    unsafe {
        let dwm = LoadLibraryW(wide("dwmapi.dll").as_ptr());
        if dwm.is_null() {
            return;
        }
        let p = GetProcAddress(dwm, c"DwmSetWindowAttribute".as_ptr() as *const u8);
        if p.is_null() {
            return;
        }
        let set_attr: unsafe extern "system" fn(HANDLE, u32, *const c_void, u32) -> i32 = std::mem::transmute(p);
        let dark: BOOL = 1;
        // 20 = DWMWA_USE_IMMUTABLE_DARK_MODE (Win10 20H1+/Win11), 19 = older Win10
        if set_attr(hwnd, 20, &dark as *const BOOL as *const c_void, 4) != 0 {
            let _ = set_attr(hwnd, 19, &dark as *const BOOL as *const c_void, 4);
        }
        let cap = colorref(bg);
        // 35 = DWMWA_CAPTION_COLOR (Win11+)
        let _ = set_attr(hwnd, 35, &cap as *const u32 as *const c_void, 4);
    }
}

struct FontSet {
    normal: HANDLE,
    bold: HANDLE,
    cell_w: i32,
    cell_h: i32,
}

impl FontSet {
    fn new(hdc: HANDLE, pt: i32, dpi: u32) -> FontSet {
        let px = -unsafe { MulDiv(pt, dpi as i32, 72) };
        let mut chosen = "Consolas";
        for face in ["Cascadia Mono", "Consolas", "Lucida Console"] {
            let f = Self::create_font(px, 400, face);
            if !f.is_null() {
                let old = unsafe { SelectObject(hdc, f) };
                let mut buf = [0u16; 64];
                let n = unsafe { GetTextFaceW(hdc, buf.len() as i32, buf.as_mut_ptr()) } as usize;
                unsafe { SelectObject(hdc, old) };
                let got = String::from_utf16_lossy(&buf[..n.saturating_sub(1).min(buf.len())]);
                unsafe { DeleteObject(f) };
                if got.eq_ignore_ascii_case(face) {
                    chosen = face;
                    break;
                }
            }
        }
        let normal = Self::create_font(px, 400, chosen);
        let bold = Self::create_font(px, 700, chosen);
        let old = unsafe { SelectObject(hdc, normal) };
        let mut tm = TEXTMETRICW::default();
        unsafe {
            GetTextMetricsW(hdc, &mut tm);
            SelectObject(hdc, old);
        }
        FontSet {
            normal,
            bold,
            cell_w: tm.ave_char_width.max(6),
            cell_h: tm.height.max(12),
        }
    }

    fn create_font(px: i32, weight: i32, face: &str) -> HANDLE {
        unsafe {
            CreateFontW(px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY, 0x31, wide(face).as_ptr())
        }
    }
}

impl Drop for FontSet {
    fn drop(&mut self) {
        unsafe {
            if !self.normal.is_null() {
                DeleteObject(self.normal);
            }
            if !self.bold.is_null() {
                DeleteObject(self.bold);
            }
        }
    }
}

struct BackBuffer {
    dc: HANDLE,
    bmp: HANDLE,
    w: i32,
    h: i32,
}

impl BackBuffer {
    fn ensure(&mut self, screen_dc: HANDLE, w: i32, h: i32) {
        let (w, h) = (w.max(1), h.max(1));
        if self.w == w && self.h == h && !self.dc.is_null() && !self.bmp.is_null() {
            return;
        }
        self.clear();
        unsafe {
            let dc = CreateCompatibleDC(screen_dc);
            let bmp = CreateCompatibleBitmap(screen_dc, w, h);
            SelectObject(dc, bmp);
            self.dc = dc;
            self.bmp = bmp;
            self.w = w;
            self.h = h;
        }
    }

    fn clear(&mut self) {
        unsafe {
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
                self.bmp = null_mut();
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
                self.dc = null_mut();
            }
        }
        self.w = 0;
        self.h = 0;
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        self.clear();
    }
}

fn fill_rect(hdc: HANDLE, brush: HANDLE, x0: i32, y0: i32, x1: i32, y1: i32) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let rc = RECT { left: x0, top: y0, right: x1, bottom: y1 };
    unsafe { FillRect(hdc, &rc, brush) };
}

fn fill_poly(hdc: HANDLE, color: u32, pts: &[POINT]) {
    unsafe {
        let dc_pen = GetStockObject(DC_PEN);
        let dc_brush = GetStockObject(DC_BRUSH);
        let old_p = SelectObject(hdc, dc_pen);
        let old_b = SelectObject(hdc, dc_brush);
        SetDCPenColor(hdc, color);
        SetDCBrushColor(hdc, color);
        Polygon(hdc, pts.as_ptr(), pts.len() as u32);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
    }
}

fn is_custom_glyph(c: char) -> bool {
    matches!(c,
        '\u{2800}'..='\u{28FF}'
        | '─' | '│' | '┃' | '┌' | '┐' | '└' | '┘' | '╭' | '╮' | '╰' | '╯' | '├' | '┤'
        | '█' | '▀' | '▄' | '■' | '▼' | '▲' | '▶' | '⚡' | '⏎'
    )
}

fn draw_custom_glyph(hdc: HANDLE, c: char, x0: i32, y0: i32, cw: i32, ch: i32, fg: Rgb) {
    let col = colorref(fg);
    let dc_brush = unsafe { GetStockObject(DC_BRUSH) };
    unsafe { SetDCBrushColor(hdc, col) };
    let (x1, y1) = (x0 + cw, y0 + ch);
    let (mx, my) = (x0 + cw / 2, y0 + ch / 2);
    let stroke = (ch / 13).max(1);
    let s0 = stroke / 2;
    let s1 = stroke - s0;

    if ('\u{2800}'..='\u{28FF}').contains(&c) {
        let bits = c as u32 - 0x2800;
        if bits == 0 {
            return;
        }
        const DOTS: [(i32, i32, u32); 8] = [
            (0, 0, 0x01), (0, 1, 0x02), (0, 2, 0x04), (0, 3, 0x40),
            (1, 0, 0x08), (1, 1, 0x10), (1, 2, 0x20), (1, 3, 0x80),
        ];
        for &(dc, dr, mask) in &DOTS {
            if bits & mask == 0 {
                continue;
            }
            let cx0 = x0 + dc * cw / 2;
            let cx1 = x0 + (dc + 1) * cw / 2;
            let ry0 = y0 + dr * ch / 4;
            let ry1 = y0 + (dr + 1) * ch / 4;
            let dx0 = if dc == 0 && cx1 - cx0 >= 4 { cx0 + 1 } else { cx0 };
            let dx1 = if cx1 - dx0 >= 3 { cx1 - 1 } else { cx1 };
            let dy1 = if ry1 - ry0 >= 3 { ry1 - 1 } else { ry1 };
            fill_rect(hdc, dc_brush, dx0, ry0, dx1.max(dx0 + 1), dy1.max(ry0 + 1));
        }
        return;
    }

    match c {
        '█' => fill_rect(hdc, dc_brush, x0, y0, x1, y1),
        '▀' => fill_rect(hdc, dc_brush, x0, y0, x1, my),
        '▄' => fill_rect(hdc, dc_brush, x0, my, x1, y1),
        '■' => {
            let ix = if cw >= 5 { (cw / 6).max(1) } else { 0 };
            let iy = (ch / 4).max(2).min((ch - 2) / 2).max(0);
            fill_rect(hdc, dc_brush, x0 + ix, y0 + iy, (x1 - ix).max(x0 + ix + 1), (y1 - iy).max(y0 + iy + 1));
        }
        '┃' => {
            let w = (stroke * 2).max(2);
            fill_rect(hdc, dc_brush, mx - w / 2, y0, mx + (w + 1) / 2, y1);
        }
        '─' => fill_rect(hdc, dc_brush, x0, my - s0, x1, my + s1),
        '│' => fill_rect(hdc, dc_brush, mx - s0, y0, mx + s1, y1),
        '┌' => {
            fill_rect(hdc, dc_brush, mx - s0, my - s0, x1, my + s1);
            fill_rect(hdc, dc_brush, mx - s0, my - s0, mx + s1, y1);
        }
        '┐' => {
            fill_rect(hdc, dc_brush, x0, my - s0, mx + s1, my + s1);
            fill_rect(hdc, dc_brush, mx - s0, my - s0, mx + s1, y1);
        }
        '└' => {
            fill_rect(hdc, dc_brush, mx - s0, my - s0, x1, my + s1);
            fill_rect(hdc, dc_brush, mx - s0, y0, mx + s1, my + s1);
        }
        '┘' => {
            fill_rect(hdc, dc_brush, x0, my - s0, mx + s1, my + s1);
            fill_rect(hdc, dc_brush, mx - s0, y0, mx + s1, my + s1);
        }
        '├' => {
            fill_rect(hdc, dc_brush, mx - s0, y0, mx + s1, y1);
            fill_rect(hdc, dc_brush, mx - s0, my - s0, x1, my + s1);
        }
        '┤' => {
            fill_rect(hdc, dc_brush, mx - s0, y0, mx + s1, y1);
            fill_rect(hdc, dc_brush, x0, my - s0, mx + s1, my + s1);
        }
        '╭' | '╮' | '╰' | '╯' => {
            let pts = match c {
                '╭' => [POINT { x: mx, y: y1 }, POINT { x: mx, y: my }, POINT { x: mx, y: my }, POINT { x: x1, y: my }],
                '╮' => [POINT { x: x0, y: my }, POINT { x: mx, y: my }, POINT { x: mx, y: my }, POINT { x: mx, y: y1 }],
                '╰' => [POINT { x: mx, y: y0 }, POINT { x: mx, y: my }, POINT { x: mx, y: my }, POINT { x: x1, y: my }],
                _ => [POINT { x: x0, y: my }, POINT { x: mx, y: my }, POINT { x: mx, y: my }, POINT { x: mx, y: y0 }],
            };
            unsafe {
                let pen = CreatePen(0, stroke, col);
                let old = SelectObject(hdc, pen);
                PolyBezier(hdc, pts.as_ptr(), 4);
                SelectObject(hdc, old);
                DeleteObject(pen);
            }
        }
        '▼' => {
            let px0 = x0 + (cw / 6).max(1);
            let px1 = x1 - (cw / 6).max(1);
            let py0 = y0 + (ch / 4).max(2);
            let py1 = y1 - (ch / 4).max(2);
            fill_poly(hdc, col, &[POINT { x: px0, y: py0 }, POINT { x: px1, y: py0 }, POINT { x: mx, y: py1 }]);
        }
        '▲' => {
            let px0 = x0 + (cw / 6).max(1);
            let px1 = x1 - (cw / 6).max(1);
            let py0 = y0 + (ch / 4).max(2);
            let py1 = y1 - (ch / 4).max(2);
            fill_poly(hdc, col, &[POINT { x: mx, y: py0 }, POINT { x: px1, y: py1 }, POINT { x: px0, y: py1 }]);
        }
        '▶' => {
            let px0 = x0 + (cw / 5).max(1);
            let px1 = x1 - (cw / 5).max(1);
            let py0 = y0 + (ch / 4).max(2);
            let py1 = y1 - (ch / 4).max(2);
            fill_poly(hdc, col, &[POINT { x: px0, y: py0 }, POINT { x: px1, y: my }, POINT { x: px0, y: py1 }]);
        }
        '⚡' => {
            let py0 = y0 + (ch / 7).max(1);
            let py1 = y1 - (ch / 7).max(1);
            let pts = [
                POINT { x: mx + cw / 6, y: py0 },
                POINT { x: x0 + (cw / 5).max(1), y: my + ch / 12 },
                POINT { x: mx, y: my + ch / 12 },
                POINT { x: mx - cw / 6, y: py1 },
                POINT { x: x1 - (cw / 5).max(1), y: my - ch / 12 },
                POINT { x: mx, y: my - ch / 12 },
            ];
            fill_poly(hdc, col, &pts);
        }
        '⏎' => {
            let rx = x1 - (cw / 5).max(1);
            let lx = x0 + (cw / 5).max(1);
            let ty = y0 + (ch / 4).max(2);
            let by = my + (ch / 8).max(1);
            fill_rect(hdc, dc_brush, rx - stroke, ty, rx, by);
            fill_rect(hdc, dc_brush, lx + stroke, by - stroke, rx, by);
            fill_poly(hdc, col, &[
                POINT { x: lx, y: by - s0 },
                POINT { x: lx + (cw / 3).max(2), y: by - (ch / 6).max(2) },
                POINT { x: lx + (cw / 3).max(2), y: by + (ch / 6).max(2) },
            ]);
        }
        _ => {}
    }
}

/// Render a `Buffer` onto a Win32 DC (with background fill + cell-aligned runs + custom glyphs).
fn paint_buffer(hdc: HANDLE, buf: &Buffer, fonts: &FontSet, bg_rgb: Rgb, fg_def: Rgb,
                client_w: i32, client_h: i32) {
    let dc_brush = unsafe { GetStockObject(DC_BRUSH) };
    unsafe {
        SetDCBrushColor(hdc, colorref(bg_rgb));
        SetBkMode(hdc, TRANSPARENT);
    }
    fill_rect(hdc, dc_brush, 0, 0, client_w, client_h);

    let (cw, ch) = (fonts.cell_w, fonts.cell_h);
    let mut cur_bold: Option<bool> = None;
    let mut utf16: Vec<u16> = Vec::with_capacity(256);
    let mut dx: Vec<i32> = Vec::with_capacity(256);

    for row in 0..buf.h {
        let cells = buf.row(row);
        let y0 = PAD_Y + row * ch;
        let y1 = y0 + ch;

        // Pass 1: cell background rectangles
        let mut x = 0usize;
        while x < cells.len() {
            let bg = cells[x].1.bg;
            let start = x;
            while x < cells.len() && cells[x].1.bg == bg {
                x += 1;
            }
            if let Some(bgc) = bg {
                unsafe { SetDCBrushColor(hdc, colorref(bgc)) };
                fill_rect(hdc, dc_brush, PAD_X + start as i32 * cw, y0, PAD_X + x as i32 * cw, y1);
            }
        }

        // Pass 2: contiguous text runs + geometric custom glyphs
        x = 0;
        while x < cells.len() {
            let (c, st) = cells[x];
            let fg = st.fg.unwrap_or(fg_def);
            if c == ' ' {
                x += 1;
                continue;
            }
            if is_custom_glyph(c) {
                draw_custom_glyph(hdc, c, PAD_X + x as i32 * cw, y0, cw, ch, fg);
                x += 1;
                continue;
            }
            let start = x;
            utf16.clear();
            dx.clear();
            while x < cells.len() {
                let (nc, nst) = cells[x];
                if nc == ' ' || is_custom_glyph(nc) || nst.fg != st.fg || nst.bold != st.bold {
                    break;
                }
                let mut tmp = [0u16; 2];
                let enc = nc.encode_utf16(&mut tmp);
                utf16.extend_from_slice(enc);
                dx.push(cw);
                if enc.len() > 1 {
                    dx.push(0);
                }
                x += 1;
            }
            if cur_bold != Some(st.bold) {
                unsafe { SelectObject(hdc, if st.bold { fonts.bold } else { fonts.normal }) };
                cur_bold = Some(st.bold);
            }
            unsafe {
                SetTextColor(hdc, colorref(fg));
                ExtTextOutW(hdc, PAD_X + start as i32 * cw, y0, 0, null(),
                            utf16.as_ptr(), utf16.len() as u32, dx.as_ptr());
            }
        }
    }
}

struct GuiState {
    ui: Ui,
    shared: Arc<Mutex<crate::stats::Shared>>,
    interval_ms: Arc<AtomicI64>,
    kick_evt: HANDLE,
    fonts: Option<FontSet>,
    font_pt: i32,
    dpi: u32,
    back: BackBuffer,
    last_theme: String,
    last_sec: u16,
}

impl GuiState {
    fn ensure_fonts(&mut self, hdc: HANDLE, hwnd: HANDLE) -> &FontSet {
        let dpi = window_dpi(hwnd);
        if self.fonts.is_none() || self.dpi != dpi {
            self.dpi = dpi;
            self.fonts = Some(FontSet::new(hdc, self.font_pt, dpi));
        }
        self.fonts.as_ref().unwrap()
    }

    fn set_zoom(&mut self, hwnd: HANDLE, pt: i32) {
        let clamped = pt.clamp(8, 24);
        if clamped != self.font_pt {
            self.font_pt = clamped;
            self.fonts = None;
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
    }

    fn handle_key(&mut self, hwnd: HANDLE, k: Key) {
        let old_iv = self.ui.interval();
        {
            let mut sh = self.shared.lock().unwrap();
            self.ui.handle_key(k, &mut sh);
        }
        if self.ui.interval() != old_iv {
            self.interval_ms.store(self.ui.interval(), Ordering::SeqCst);
            unsafe { SetEvent(self.kick_evt) };
        }
        if self.ui.quit {
            unsafe { DestroyWindow(hwnd) };
        } else {
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
    }

    fn cell_coords(&self, px: i32, py: i32) -> (i32, i32) {
        let (cw, ch) = self.fonts.as_ref().map_or((8, 16), |f| (f.cell_w, f.cell_h));
        ((px - PAD_X).div_euclid(cw), (py - PAD_Y).div_euclid(ch))
    }

    fn paint(&mut self, hwnd: HANDLE) {
        let mut ps = PAINTSTRUCT {
            hdc: null_mut(),
            erase: 0,
            paint: RECT::default(),
            restore: 0,
            inc_update: 0,
            reserved: [0; 32],
        };
        let screen_dc = unsafe { BeginPaint(hwnd, &mut ps) };
        if screen_dc.is_null() {
            return;
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rc) };
        let (pw, ph) = ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));

        self.ensure_fonts(screen_dc, hwnd);
        let (cw, ch) = {
            let f = self.fonts.as_ref().unwrap();
            (f.cell_w, f.cell_h)
        };
        let cols = ((pw - PAD_X * 2) / cw).max(1);
        let rows = ((ph - PAD_Y * 2) / ch).max(1);

        let mut buf = Buffer::new(cols, rows, self.ui.cfg.b("rounded"));
        {
            let sh = self.shared.lock().unwrap();
            self.ui.draw(&mut buf, &sh);
        }
        let theme_name = self.ui.cfg.s("theme").to_string();
        if theme_name != self.last_theme {
            apply_dwm_theme(hwnd, self.ui.th.bg);
            self.last_theme = theme_name;
        }
        self.back.ensure(screen_dc, pw, ph);
        let fonts = self.fonts.as_ref().unwrap();
        paint_buffer(self.back.dc, &buf, fonts, self.ui.th.bg, self.ui.th.main_fg, pw, ph);
        unsafe {
            BitBlt(screen_dc, 0, 0, pw, ph, self.back.dc, 0, 0, SRCCOPY);
            EndPaint(hwnd, &ps);
        }
    }
}

fn translate_keydown(wp: usize) -> Option<Key> {
    let shift = unsafe { GetKeyState(0x10) } < 0;
    let ctrl = unsafe { GetKeyState(0x11) } < 0;
    if ctrl && wp == 0x43 {
        return Some(Key::CtrlC);
    }
    Some(match wp as u32 {
        0x09 if shift => Key::ShiftTab,
        0x09 => Key::Tab,
        0x0D => Key::Enter,
        0x1B => Key::Esc,
        0x08 => Key::Backspace,
        0x21 => Key::PgUp,
        0x22 => Key::PgDn,
        0x23 => Key::End,
        0x24 => Key::Home,
        0x25 => Key::Left,
        0x26 => Key::Up,
        0x27 => Key::Right,
        0x28 => Key::Down,
        0x2E => Key::Delete,
        0x70 => Key::F1,
        _ => return None,
    })
}

unsafe extern "system" fn wnd_proc(hwnd: HANDLE, msg: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState;
    if msg == WM_ERASEBKGND {
        return 1;
    }
    if msg == WM_GETMINMAXINFO && !ptr.is_null() {
        let mmi = &mut *(lp as *mut MINMAXINFO);
        let scale = ((*ptr).dpi.max(96) as i32 * 400) / 96;
        mmi.min_track_size.x = scale;
        mmi.min_track_size.y = (scale * 260) / 400;
        return 0;
    }
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let st = &mut *ptr;
    match msg {
        WM_PAINT => {
            st.paint(hwnd);
            0
        }
        WM_SIZE => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_DPICHANGED => {
            st.fonts = None;
            let rc = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top,
                         SWP_NOZORDER | SWP_NOACTIVATE);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_APP_DATA => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_TIMER => {
            let sec = local_time().second;
            let clock_tick = st.ui.cfg.b("show_clock") && sec != st.last_sec;
            if clock_tick {
                st.last_sec = sec;
            }
            if clock_tick || st.ui.message_expired() {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(0x11) < 0;
            let alt = GetKeyState(0x12) < 0;
            if ctrl && !alt {
                match wp as u32 {
                    0xBB | 0x6B => {
                        st.set_zoom(hwnd, st.font_pt + 1);
                        return 0;
                    }
                    0xBD | 0x6D => {
                        st.set_zoom(hwnd, st.font_pt - 1);
                        return 0;
                    }
                    0x30 | 0x60 => {
                        st.set_zoom(hwnd, DEFAULT_FONT_PT);
                        return 0;
                    }
                    _ => {}
                }
            }
            if let Some(k) = translate_keydown(wp) {
                st.handle_key(hwnd, k);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_CHAR => {
            let ctrl = GetKeyState(0x11) < 0;
            let alt = GetKeyState(0x12) < 0;
            if ctrl && !alt {
                return 0;
            }
            if let Some(c) = char::from_u32(wp as u32) {
                if !c.is_control() {
                    st.handle_key(hwnd, Key::Char(c));
                    return 0;
                }
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let px = (lp as i32) & 0xFFFF;
            let px = if px >= 0x8000 { px - 0x10000 } else { px };
            let py = ((lp as i32) >> 16) & 0xFFFF;
            let py = if py >= 0x8000 { py - 0x10000 } else { py };
            let (gx, gy) = st.cell_coords(px, py);
            st.handle_key(hwnd, Key::Mouse(Mouse::Click, gx, gy));
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as u16) as i16;
            let ctrl = GetKeyState(0x11) < 0;
            if ctrl {
                st.set_zoom(hwnd, st.font_pt + if delta > 0 { 1 } else { -1 });
                return 0;
            }
            let mut pt = POINT {
                x: (lp as i32) & 0xFFFF,
                y: ((lp as i32) >> 16) & 0xFFFF,
            };
            if pt.x >= 0x8000 { pt.x -= 0x10000; }
            if pt.y >= 0x8000 { pt.y -= 0x10000; }
            ScreenToClient(hwnd, &mut pt);
            let (gx, gy) = st.cell_coords(pt.x, pt.y);
            let kind = if delta > 0 { Mouse::WheelUp } else { Mouse::WheelDown };
            st.handle_key(hwnd, Key::Mouse(kind, gx, gy));
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_CLOCK);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let boxed = Box::from_raw(ptr);
            {
                let sh = boxed.shared.lock().unwrap();
                let mut ui = boxed.ui;
                ui.save_config(&sh);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn run_gui(interval: i64, interval_given: bool) -> i32 {
    enable_dpi_awareness();
    let mut collector = Collector::new();
    let shared = collector.shared.clone();
    let ui = {
        let mut sh = shared.lock().unwrap();
        let mut ui = Ui::new(&mut sh, interval);
        if interval_given {
            ui.set_interval(interval);
        }
        ui
    };

    std::thread::sleep(Duration::from_millis(100));
    collector.update();

    let hinst = unsafe { GetModuleHandleW(null()) };
    let cls_name = wide("wtop_gui_window");
    let icon_big = unsafe {
        let i = LoadImageW(hinst, std::ptr::without_provenance(1), IMAGE_ICON,
                           GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON), LR_DEFAULTCOLOR);
        if i.is_null() { LoadIconW(null_mut(), std::ptr::without_provenance(32512)) } else { i }
    };
    let icon_sm = unsafe {
        let i = LoadImageW(hinst, std::ptr::without_provenance(1), IMAGE_ICON,
                           GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR);
        if i.is_null() { icon_big } else { i }
    };
    let wc = WNDCLASSEXW {
        cb_size: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0x0001 | 0x0002, // CS_VREDRAW | CS_HREDRAW
        wnd_proc,
        cls_extra: 0,
        wnd_extra: 0,
        instance: hinst,
        icon: icon_big,
        cursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW as *const u16) },
        background: null_mut(),
        menu_name: null(),
        class_name: cls_name.as_ptr(),
        icon_sm,
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return 1;
    }

    // Compute initial outer window dimensions sized for DEFAULT_COLS x DEFAULT_ROWS inside work area
    let mut wa = RECT::default();
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut c_void, 0) };
    let work_w = (wa.right - wa.left).max(800);
    let work_h = (wa.bottom - wa.top).max(600);

    let hwnd = unsafe {
        CreateWindowExW(
            0, cls_name.as_ptr(), wide("wtop").as_ptr(), WS_OVERLAPPEDWINDOW,
            0, 0, 1280, 820, null_mut(), null_mut(), hinst, null(),
        )
    };
    if hwnd.is_null() {
        return 1;
    }

    let dpi = window_dpi(hwnd);
    let screen_dc = unsafe { GetDC(hwnd) };
    let fonts = FontSet::new(screen_dc, DEFAULT_FONT_PT, dpi);
    unsafe { ReleaseDC(hwnd, screen_dc) };

    let mut wr = RECT::default();
    let mut cr = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut wr);
        GetClientRect(hwnd, &mut cr);
    }
    let frame_w = ((wr.right - wr.left) - (cr.right - cr.left)).max(16);
    let frame_h = ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(39);
    let want_w = (DEFAULT_COLS * fonts.cell_w + PAD_X * 2 + frame_w).min((work_w * 92) / 100);
    let want_h = (DEFAULT_ROWS * fonts.cell_h + PAD_Y * 2 + frame_h).min((work_h * 92) / 100);
    let wx = wa.left + (work_w - want_w) / 2;
    let wy = wa.top + (work_h - want_h) / 2;

    apply_dwm_theme(hwnd, ui.th.bg);

    let kick_evt = unsafe { CreateEventW(null(), 0, 0, null()) };
    let interval_ms = Arc::new(AtomicI64::new(ui.interval()));
    let stop = Arc::new(AtomicBool::new(false));
    let theme_name = ui.cfg.s("theme").to_string();

    let state = Box::new(GuiState {
        ui,
        shared: shared.clone(),
        interval_ms: interval_ms.clone(),
        kick_evt,
        fonts: Some(fonts),
        font_pt: DEFAULT_FONT_PT,
        dpi,
        back: BackBuffer { dc: null_mut(), bmp: null_mut(), w: 0, h: 0 },
        last_theme: theme_name,
        last_sec: local_time().second,
    });
    let state_ptr = Box::into_raw(state);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        SetWindowPos(hwnd, null_mut(), wx, wy, want_w, want_h, SWP_NOZORDER | SWP_NOACTIVATE);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetTimer(hwnd, TIMER_CLOCK, 250, null());
    }

    let collector_thread = {
        let stop = stop.clone();
        let interval_ms = interval_ms.clone();
        let kick_evt = kick_evt as usize;
        let hwnd_raw = hwnd as usize;
        std::thread::spawn(move || {
            let iv = || Duration::from_millis(interval_ms.load(Ordering::SeqCst).clamp(100, 10000) as u64);
            let mut next_t = Instant::now() + iv();
            while !stop.load(Ordering::SeqCst) {
                let now = Instant::now();
                if next_t > now {
                    let ms = (next_t - now).as_millis().min(u32::MAX as u128 - 1) as u32;
                    if unsafe { WaitForSingleObject(kick_evt as HANDLE, ms) } == WAIT_OBJECT_0 {
                        next_t = Instant::now() + iv();
                        continue;
                    }
                }
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                collector.update();
                if !stop.load(Ordering::SeqCst) {
                    unsafe { PostMessageW(hwnd_raw as HANDLE, WM_APP_DATA, 0, 0) };
                }
                next_t = (next_t + iv()).max(Instant::now() + Duration::from_millis(50));
            }
        })
    };

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    stop.store(true, Ordering::SeqCst);
    unsafe { SetEvent(kick_evt) };
    let _ = collector_thread.join();
    unsafe { CloseHandle(kick_evt) };
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Style;
    use crate::theme::Theme;

    #[test]
    fn gdi_renderer_draws_text_boxes_meters_and_braille() {
        let th = Theme::named("Default");
        let mut buf = Buffer::new(20, 6, true);
        crate::draw::draw_box(&mut buf, 0, 0, 20, 6, th.cpu_box);
        buf.put(2, 1, "CPU 48°C", Style::bold(th.title));
        crate::draw::meter(&mut buf, &th, 2, 2, 10, 50.0, &th.g_cpu);
        buf.put_char(2, 3, '⣿', Style::fg(th.cpu_box));
        buf.put_char(4, 3, '⚡', Style::fg(th.hi_fg));

        unsafe {
            let screen_dc = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen_dc);
            assert!(!dc.is_null());
            let (pw, ph) = (320, 160);
            let bmp = CreateCompatibleBitmap(screen_dc, pw, ph);
            assert!(!bmp.is_null());
            let old = SelectObject(dc, bmp);
            let fonts = FontSet::new(dc, 11, 96);
            paint_buffer(dc, &buf, &fonts, th.bg, th.main_fg, pw, ph);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
            ReleaseDC(null_mut(), screen_dc);
        }
    }
}
