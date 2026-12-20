//! UI state, input handling and drawing.

use crate::config::{Cfg, Kind, Val, OPTIONS, SORT_KEYS};
use crate::draw::*;
use crate::input::{Key, Mouse};
use crate::stats::{terminate, update_detail, KillResult, Proc, Shared};
use crate::theme::{gat, Rgb, Theme};
use crate::win::{local_time, unix_now, unix_to_local};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// (key, header, descending-by-default)
const SORTS: [(&str, &str, bool); 6] = [
    ("pid", "Pid", false),
    ("name", "Program", false),
    ("threads", "Threads", true),
    ("user", "User", false),
    ("mem", "MemB", true),
    ("cpu", "Cpu%", true),
];

const HELP: [(&str, &str); 18] = [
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
    ("Ctrl + - 0", "zoom font size"),
    ("Esc", "close details / clear filter"),
    ("1 2 3 4 5", "show / hide cpu, mem, net, proc, gpu"),
    ("m  Esc", "main menu (options, help, quit)"),
    ("o", "options"),
    ("mouse", "wheel scrolls, click selects / sorts"),
    ("h  ?", "toggle this help"),
    ("q", "quit"),
];

const MENU_ITEMS: [&str; 3] = ["Options", "Help", "Quit"];

/// One entry per letter: rows, and which box color it uses (0 cpu, 1 mem, 2 net, 3 proc).
const LOGO: [([&str; 3], usize); 4] = [
    (["█   █", "█ █ █", " ▀ ▀ "], 0),
    (["▀█▀", " █ ", " ▀ "], 1),
    (["▄▀▀▄", "█  █", " ▀▀ "], 2),
    (["█▀▀▄", "█▀▀ ", "▀   "], 3),
];

#[derive(Clone, Copy)]
enum Action {
    Menu(usize),
    OptTab(usize),
    OptClick(usize, i64),
}

struct OptState {
    cat: usize,
    sel: usize,
    off: usize,
    edit: Option<String>,
}

pub struct Ui {
    pub cfg: Cfg,
    pub th: Theme,
    menu: Option<usize>,
    opts: Option<OptState>,
    hits: Vec<(i32, i32, i32, Action)>,
    filter: String,
    filter_mode: bool,
    sel: usize,
    offset: usize,
    page_rows: usize,
    show_help: bool,
    confirm: Option<(u32, String)>,
    message: Option<String>,
    message_until: Instant,
    pub quit: bool,
    visible: Vec<(u32, String)>,
    list_geom: Option<(i32, i32, i32, i32)>,
    header_cols: Vec<(i32, i32, &'static str)>,
    gpu_box_on: bool,
}

fn sb(c: Rgb) -> Style {
    Style::bold(c)
}
fn sf(c: Rgb) -> Style {
    Style::fg(c)
}

impl Ui {
    pub fn new(sh: &mut Shared, interval_ms: i64) -> Ui {
        let mut cfg = Cfg::new();
        cfg.set("update_ms", Val::I(interval_ms));
        cfg.load();
        let mut ui = Ui {
            th: Theme::named(cfg.s("theme")),
            cfg,
            menu: None,
            opts: None,
            hits: Vec::new(),
            filter: String::new(),
            filter_mode: false,
            sel: 0,
            offset: 0,
            page_rows: 10,
            show_help: false,
            confirm: None,
            message: None,
            message_until: Instant::now(),
            quit: false,
            visible: Vec::new(),
            list_geom: None,
            header_cols: Vec::new(),
            gpu_box_on: false,
        };
        ui.apply_config(sh);
        ui
    }

    pub fn interval(&self) -> i64 {
        self.cfg.i("update_ms")
    }

    pub fn set_interval(&mut self, v: i64) {
        self.cfg.set("update_ms", Val::I(v.clamp(100, 10000)));
    }

    fn sort_idx(&self) -> usize {
        SORT_KEYS.iter().position(|k| *k == self.cfg.s("proc_sort")).unwrap_or(5)
    }

    fn set_sort_idx(&mut self, i: i64) {
        let n = SORT_KEYS.len() as i64;
        self.cfg.set("proc_sort", Val::S(SORT_KEYS[i.rem_euclid(n) as usize].into()));
    }

    /// Push settings that live outside the UI (theme, collector flags).
    pub fn apply_config(&mut self, sh: &mut Shared) {
        self.th = Theme::named(self.cfg.s("theme"));
        sh.per_core = self.cfg.b("per_core");
        sh.want_temps = self.cfg.b("temps");
        let want = self.cfg.s("net_iface").to_string();
        if sh.nic() != want {
            sh.nic_want = Some(want);
        }
    }

    pub fn save_config(&mut self, sh: &Shared) {
        if sh.nic_names.len() > 1 {
            self.cfg.set("net_iface", Val::S(sh.nic()));
        }
        self.cfg.save();
    }

    fn flash(&mut self, msg: String) {
        self.message = Some(msg);
        self.message_until = Instant::now() + Duration::from_secs(3);
    }

    pub fn message_expired(&self) -> bool {
        self.message.is_some() && Instant::now() >= self.message_until
    }

    // -- main menu & options --------------------------------------------- //
    fn open_menu(&mut self) {
        self.menu = Some(0);
        self.show_help = false;
    }

    fn menu_activate(&mut self, i: usize) {
        self.menu = None;
        match i {
            0 => self.opts = Some(OptState { cat: 0, sel: 0, off: 0, edit: None }),
            1 => self.show_help = true,
            _ => self.quit = true,
        }
    }

    fn menu_key(&mut self, k: Key) {
        let n = MENU_ITEMS.len();
        let m = self.menu.unwrap_or(0);
        match k {
            Key::Esc => self.menu = None,
            k if k.is("mM") => self.menu = None,
            Key::Up | Key::ShiftTab => self.menu = Some((m + n - 1) % n),
            Key::Down | Key::Tab => self.menu = Some((m + 1) % n),
            Key::Enter => self.menu_activate(m),
            k if k.is("oO") => self.menu_activate(0),
            Key::F1 => self.menu_activate(1),
            k if k.is("hH?") => self.menu_activate(1),
            k if k.is("qQ") => self.menu_activate(2),
            _ => {}
        }
    }

    fn opt_items(&self) -> &'static [crate::config::Opt] {
        OPTIONS[self.opts.as_ref().map_or(0, |o| o.cat)].1
    }

    fn opt_get(&self, key: &str, sh: &Shared) -> Val {
        if key == "net_iface" {
            Val::S(sh.nic())
        } else {
            self.cfg.get(key).clone()
        }
    }

    fn opt_set(&mut self, key: &str, val: Val, sh: &mut Shared) {
        if key == "net_iface" {
            if let Val::S(s) = &val {
                if let Some(i) = sh.nic_names.iter().position(|n| n == s) {
                    sh.nic_idx = i;
                    sh.cycle_nic(0);
                }
            }
        }
        self.cfg.set(key, val);
        self.apply_config(sh);
    }

    fn opt_change(&mut self, idx: usize, delta: i64, sh: &mut Shared) {
        let opt = &self.opt_items()[idx];
        let cur = self.opt_get(opt.key, sh);
        let new = match &opt.kind {
            Kind::Bool => Val::B(!matches!(cur, Val::B(true))),
            Kind::Int(lo, hi, step) => {
                let c = if let Val::I(c) = cur { c } else { *lo };
                Val::I((c + delta * step).clamp(*lo, *hi))
            }
            Kind::Choice(_) | Kind::Nic => {
                let vals: Vec<String> = match &opt.kind {
                    Kind::Choice(v) => v.iter().map(|s| s.to_string()).collect(),
                    _ => sh.nic_names.clone(),
                };
                let cs = if let Val::S(s) = &cur { s.clone() } else { String::new() };
                let i = vals.iter().position(|v| *v == cs).unwrap_or(0) as i64;
                Val::S(vals[(i + delta).rem_euclid(vals.len() as i64) as usize].clone())
            }
        };
        self.opt_set(opt.key, new, sh);
    }

    fn close_options(&mut self, sh: &Shared) {
        self.opts = None;
        self.save_config(sh);
    }

    fn opts_key(&mut self, k: Key, sh: &mut Shared) {
        let items = self.opt_items();
        let Some(o) = self.opts.as_mut() else { return };
        let opt = &items[o.sel];
        if let Some(edit) = o.edit.as_mut() {
            match k {
                Key::Enter => {
                    let parsed = edit.parse::<i64>().ok();
                    o.edit = None;
                    if let (Some(v), Kind::Int(lo, hi, _)) = (parsed, &opt.kind) {
                        self.opt_set(opt.key, Val::I(v.clamp(*lo, *hi)), sh);
                    }
                }
                Key::Esc => o.edit = None,
                Key::Backspace => {
                    edit.pop();
                }
                Key::Char(c) if c.is_ascii_digit() && edit.len() < 6 => edit.push(c),
                _ => {}
            }
            return;
        }
        let n = items.len();
        match k {
            Key::Esc => self.close_options(sh),
            k if k.is("oOmMqQ") => self.close_options(sh),
            Key::Up => o.sel = (o.sel + n - 1) % n,
            Key::Down => o.sel = (o.sel + 1) % n,
            Key::Home => o.sel = 0,
            Key::End => o.sel = n - 1,
            Key::Tab | Key::PgDn => {
                o.cat = (o.cat + 1) % OPTIONS.len();
                o.sel = 0;
                o.off = 0;
            }
            Key::ShiftTab | Key::PgUp => {
                o.cat = (o.cat + OPTIONS.len() - 1) % OPTIONS.len();
                o.sel = 0;
                o.off = 0;
            }
            Key::Left => {
                let s = o.sel;
                self.opt_change(s, -1, sh)
            }
            Key::Right => {
                let s = o.sel;
                self.opt_change(s, 1, sh)
            }
            Key::Enter | Key::Char(' ') => {
                if matches!(opt.kind, Kind::Int(..)) {
                    o.edit = Some(String::new());
                } else {
                    let s = o.sel;
                    self.opt_change(s, 1, sh);
                }
            }
            _ => {}
        }
    }

    fn run_action(&mut self, a: Action, sh: &mut Shared) {
        match a {
            Action::Menu(i) => self.menu_activate(i),
            Action::OptTab(ci) => {
                if let Some(o) = self.opts.as_mut() {
                    *o = OptState { cat: ci, sel: 0, off: 0, edit: None };
                }
            }
            Action::OptClick(idx, delta) => {
                if let Some(o) = self.opts.as_mut() {
                    o.edit = None;
                    o.sel = idx;
                }
                if delta != 0 {
                    self.opt_change(idx, delta, sh);
                }
            }
        }
    }

    fn overlay_mouse(&mut self, kind: Mouse, mx: i32, my: i32, sh: &mut Shared) {
        match kind {
            Mouse::Click => {
                let hit = self.hits.iter().find(|(x0, x1, y, _)| *y == my && *x0 <= mx && mx < *x1).map(|h| h.3);
                if let Some(a) = hit {
                    self.run_action(a, sh);
                } else if self.menu.is_some() {
                    self.menu = None; // click outside the menu closes it
                }
            }
            Mouse::WheelUp if self.opts.is_some() => self.opts_key(Key::Up, sh),
            Mouse::WheelDown if self.opts.is_some() => self.opts_key(Key::Down, sh),
            _ => {}
        }
    }

    fn do_terminate(&mut self, pid: u32, name: &str) {
        let msg = match terminate(pid) {
            KillResult::Ok => format!("terminated {name} ({pid})"),
            KillResult::Gone => format!("{pid} no longer exists"),
            KillResult::Denied => "access denied - run as administrator".to_string(),
        };
        self.flash(msg);
    }

    fn handle_mouse(&mut self, kind: Mouse, mx: i32, my: i32, sh: &mut Shared) {
        if self.menu.is_some() || self.opts.is_some() {
            self.overlay_mouse(kind, mx, my, sh);
            return;
        }
        if self.show_help || self.confirm.is_some() {
            if kind == Mouse::Click {
                self.show_help = false;
                self.confirm = None;
            }
            return;
        }
        let Some((gx, gy, gw, gh)) = self.list_geom else { return };
        if !(gx <= mx && mx < gx + gw && gy - 1 <= my && my < gy + gh) {
            return;
        }
        match kind {
            Mouse::WheelUp | Mouse::WheelDown => {
                let step: i64 = if kind == Mouse::WheelUp { -3 } else { 3 };
                let maxi = self.visible.len().saturating_sub(1) as i64;
                self.sel = (self.sel as i64 + step).clamp(0, maxi) as usize;
            }
            Mouse::Click => {
                if my == gy - 1 {
                    // header row: click a column to sort by it
                    if let Some(&(_, _, ckey)) = self.header_cols.iter().find(|(x0, x1, _)| *x0 <= mx && mx < *x1) {
                        let ckey = if ckey == "mem_pct" { "mem" } else { ckey };
                        if let Some(idx) = SORTS.iter().position(|s| s.0 == ckey) {
                            if idx == self.sort_idx() {
                                self.cfg.toggle("proc_reversed");
                            } else {
                                self.set_sort_idx(idx as i64);
                                self.cfg.set("proc_reversed", Val::B(false));
                            }
                        }
                    }
                    return;
                }
                let idx = self.offset as i64 + (my - gy) as i64;
                if idx >= 0 && (idx as usize) < self.visible.len() {
                    if idx as usize == self.sel {
                        self.handle_key(Key::Enter, sh); // clicking the selected row toggles details
                    } else {
                        self.sel = idx as usize;
                    }
                }
            }
        }
    }

    pub fn handle_key(&mut self, k: Key, sh: &mut Shared) {
        if let Key::Mouse(kind, x, y) = k {
            self.handle_mouse(kind, x, y, sh);
            return;
        }
        if k == Key::CtrlC {
            self.quit = true;
            return;
        }
        if self.opts.is_some() {
            self.opts_key(k, sh);
            return;
        }
        if self.menu.is_some() {
            self.menu_key(k);
            return;
        }
        if let Some((pid, name)) = self.confirm.take() {
            if k.is("yY") || k == Key::Enter {
                self.do_terminate(pid, &name);
            }
            return;
        }
        if self.show_help {
            if k.is("h?q") || matches!(k, Key::Esc | Key::Enter | Key::F1) {
                self.show_help = false;
            }
            return;
        }
        if self.filter_mode {
            match k {
                Key::Enter => self.filter_mode = false,
                Key::Esc => {
                    self.filter.clear();
                    self.filter_mode = false;
                }
                Key::Backspace => {
                    self.filter.pop();
                }
                Key::Char(c) if !c.is_control() => self.filter.push(c),
                _ => {}
            }
            self.sel = 0;
            self.offset = 0;
            return;
        }

        let n = self.visible.len();
        let last = n.saturating_sub(1);
        match k {
            Key::Char('q') => self.quit = true,
            Key::Esc => {
                if sh.detail_pid.is_some() {
                    sh.detail_pid = None;
                    sh.detail = None;
                } else if !self.filter.is_empty() {
                    self.filter.clear();
                } else {
                    self.open_menu();
                }
            }
            k if k.is("mM") => self.open_menu(),
            k if k.is("oO") => self.menu_activate(0),
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(last),
            Key::PgUp => self.sel = self.sel.saturating_sub(self.page_rows),
            Key::PgDn => self.sel = (self.sel + self.page_rows).min(last),
            Key::Home => self.sel = 0,
            Key::End => self.sel = last,
            Key::Left => self.set_sort_idx(self.sort_idx() as i64 - 1),
            Key::Right => self.set_sort_idx(self.sort_idx() as i64 + 1),
            Key::Char('r') => self.cfg.toggle("proc_reversed"),
            Key::Char('t') => self.cfg.toggle("proc_tree"),
            k if k.is("f/") => self.filter_mode = true,
            Key::Enter => match self.selected() {
                Some((pid, _)) if sh.detail_pid != Some(pid) => {
                    sh.detail_pid = Some(pid);
                    sh.detail = None;
                    update_detail(sh);
                }
                _ => {
                    sh.detail_pid = None;
                    sh.detail = None;
                }
            },
            Key::Char('k') | Key::Delete => {
                if let Some((pid, name)) = self.selected() {
                    if self.cfg.b("confirm_kill") {
                        self.confirm = Some((pid, name));
                    } else {
                        self.do_terminate(pid, &name);
                    }
                }
            }
            k if k.is("nN") => {
                sh.cycle_nic(if k == Key::Char('n') { 1 } else { -1 });
                self.cfg.set("net_iface", Val::S(sh.nic()));
            }
            k if k.is("+=") => {
                let i = self.interval();
                self.set_interval(i - if i <= 1000 { 100 } else { 500 });
            }
            k if k.is("-_") => {
                let i = self.interval();
                self.set_interval(i + if i < 1000 { 100 } else { 500 });
            }
            Key::F1 => self.show_help = true,
            k if k.is("h?") => self.show_help = true,
            Key::Char(c @ '1'..='5') => {
                let name = ["box_cpu", "box_mem", "box_net", "box_proc", "box_gpu"][c as usize - '1' as usize];
                self.cfg.toggle(name);
            }
            _ => {}
        }
    }

    fn selected(&self) -> Option<(u32, String)> {
        self.visible.get(self.sel).cloned()
    }

    // -- process list ----------------------------------------------------- //
    fn build_list<'a>(&self, procs: &'a [Proc]) -> Vec<(&'a Proc, String)> {
        let (key, _, desc) = SORTS[self.sort_idx()];
        let rev = desc != self.cfg.b("proc_reversed");
        let lower: HashMap<u32, (String, String)> = if key == "name" || key == "user" {
            procs.iter().map(|e| (e.pid, (e.name.to_lowercase(), e.user.to_lowercase()))).collect()
        } else {
            HashMap::new()
        };
        let cmp = |a: &&Proc, b: &&Proc| -> Ordering {
            let o = match key {
                "pid" => a.pid.cmp(&b.pid),
                "name" => lower[&a.pid].0.cmp(&lower[&b.pid].0),
                "user" => lower[&a.pid].1.cmp(&lower[&b.pid].1),
                "threads" => a.threads.cmp(&b.threads),
                "mem" => a.mem.cmp(&b.mem),
                _ => a.cpu.partial_cmp(&b.cpu).unwrap_or(Ordering::Equal),
            };
            if rev { o.reverse() } else { o }
        };
        let mut ordered: Vec<(&Proc, String)> = if self.cfg.b("proc_tree") {
            tree_order(procs, &cmp)
        } else {
            let mut v: Vec<&Proc> = procs.iter().collect();
            v.sort_by(cmp);
            v.into_iter().map(|e| (e, String::new())).collect()
        };
        let f = self.filter.to_lowercase();
        if !f.is_empty() {
            ordered.retain(|(e, _)| {
                e.name.to_lowercase().contains(&f) || e.pid.to_string().contains(&f) || e.user.to_lowercase().contains(&f)
            });
        }
        ordered
    }

    // -- drawing ---------------------------------------------------------- //
    pub fn draw(&mut self, buf: &mut Buffer, sh: &Shared) {
        let (w, h) = (buf.w, buf.h);
        let th = &self.th;
        if w < 80 || h < 24 {
            let msg = [format!("Window size too small: {w}x{h}"), "Need at least 80x24".into(), String::new(),
                       "q to quit".into()];
            for (i, m) in msg.iter().enumerate() {
                let st = if i == 0 { sb(th.hi_fg) } else { sf(th.main_fg) };
                buf.put(((w - clen(m)) / 2).max(0), h / 2 - 2 + i as i32, m, st);
            }
            self.draw_overlays(buf, sh);
            return;
        }

        let c = &self.cfg;
        let (b_cpu, b_mem, b_net, b_proc, b_gpu) =
            (c.b("box_cpu"), c.b("box_mem"), c.b("box_net"), c.b("box_proc"), c.b("box_gpu"));
        self.list_geom = None;
        self.header_cols.clear();
        let left = b_mem || b_net;
        let lower = left || b_proc;
        let ngpu = sh.gpus.len() as i32;
        let has_gpu = b_gpu && ngpu > 0;
        let all_igpu = sh.gpus.iter().all(|g| g.integrated);
        self.gpu_box_on = has_gpu;
        if !(b_cpu || lower || has_gpu) {
            let msg = "all boxes hidden - press 1 2 3 4 5 to show them, or m for the menu";
            buf.put(((w - clen(msg)) / 2).max(0), h / 2, msg, sf(th.main_fg));
            self.draw_overlays(buf, sh);
            return;
        }

        let (mut cpu_h, mut gpu_h) = (0, 0);
        if lower {
            if has_gpu {
                gpu_h = if all_igpu { 5 } else { pyround(h as f64 * 0.2).clamp(5, 9) };
            }
            if b_cpu {
                let ncpu = sh.ncpu as i32;
                let base = pyround(h as f64 * 0.32);
                let mut need = (ncpu + 1) / 2 + 3;
                if c.b("gpu") && !has_gpu {
                    need += ngpu;
                }
                cpu_h = base.max(need.min(pyround(h as f64 * 0.42))).min(h - gpu_h - 14).max(6);
            }
        } else if b_cpu && has_gpu {
            gpu_h = if all_igpu { 5 } else { (h / 2).min(9 + 2 * (ngpu - 1)) };
            cpu_h = h - gpu_h;
        } else if b_cpu {
            cpu_h = h;
        } else {
            gpu_h = h;
        }
        if cpu_h > 0 {
            self.draw_cpu(buf, sh, 0, 0, w, cpu_h);
        }
        if gpu_h > 0 {
            self.draw_gpu(buf, sh, 0, cpu_h, w, gpu_h);
        }

        let top = cpu_h + gpu_h;
        let bh = h - top;
        if lower {
            let lw = if left && b_proc {
                pyround(w as f64 * 0.45).min(w - 44).max(36)
            } else if left {
                w
            } else {
                0
            };
            if b_mem && b_net {
                let mut mem_h = pyround(bh as f64 * 0.55).max(8);
                if bh - mem_h < 6 {
                    mem_h = bh - 6;
                }
                self.draw_mem(buf, sh, 0, top, lw, mem_h);
                self.draw_net(buf, sh, 0, top + mem_h, lw, bh - mem_h);
            } else if b_mem {
                self.draw_mem(buf, sh, 0, top, lw, bh);
            } else if b_net {
                self.draw_net(buf, sh, 0, top, lw, bh);
            }
            if b_proc {
                self.draw_proc(buf, sh, lw, top, w - lw, bh);
            }
        }
        self.draw_overlays(buf, sh);
    }

    fn draw_overlays(&mut self, buf: &mut Buffer, sh: &Shared) {
        self.hits.clear();
        if self.show_help {
            self.draw_help(buf);
        }
        if self.confirm.is_some() {
            self.draw_confirm(buf);
        }
        if self.menu.is_some() {
            self.draw_menu(buf);
        }
        if self.opts.is_some() {
            self.draw_options(buf, sh);
        }
    }

    pub fn fmt_temp(&self, c: f64, unit: bool) -> String {
        if self.cfg.s("temp_unit") == "fahrenheit" {
            format!("{:.0}°{}", c * 9.0 / 5.0 + 32.0, if unit { "F" } else { "" })
        } else {
            format!("{:.0}°{}", c, if unit { "C" } else { "" })
        }
    }

    // CPU ------------------------------------------------------------------
    fn draw_cpu(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, h: i32) {
        let th = &self.th;
        let cfg = &self.cfg;
        draw_box(buf, x, y, w, h, th.cpu_box);
        let mut title_end = draw_label(buf, x + 2, y, &[seg("cpu", sb(th.title))], th.cpu_box);
        title_end = draw_label(buf, title_end + 1, y, &[seg("m", sb(th.hi_fg)), seg("enu", sf(th.dim))], th.cpu_box);
        let mut min_right_x = title_end + 2;
        if cfg.b("show_clock") {
            let t = local_time();
            let clock = format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second);
            let cx = x + (w - clen(&clock) - 2) / 2;
            if cx > title_end + 1 {
                min_right_x = draw_label(buf, cx, y, &[seg(clock, sb(th.title))], th.cpu_box) + 1;
            }
        }

        let iv_pill = vec![seg("-", sb(th.hi_fg)), seg(format!(" {}ms ", self.interval()), sf(th.main_fg)),
                           seg("+", sb(th.hi_fg))];
        let iv_w = label_width(&iv_pill);
        let mut right = vec![iv_pill];
        if let (Some(bat), true) = (&st.battery, cfg.b("battery")) {
            let avail = (x + w - 2) - iv_w - 1 - min_right_x;
            if let Some(pill) = self.bat_top_pill(bat, avail) {
                right.push(pill);
            }
        }
        draw_labels_right(buf, x + w - 2, y, &right, th.cpu_box, min_right_x);

        let mut bot_min_x = x + 2;
        if cfg.b("uptime") {
            bot_min_x = draw_label(buf, x + 2, y + h - 1,
                                   &[seg("up ", sf(th.dim)), seg(fmt_duration(unix_now() - st.boot), sf(th.main_fg))],
                                   th.cpu_box) + 1;
        }
        let mut bot_right: Vec<Vec<Seg>> = Vec::new();
        let mut load_w = 0;
        if st.has_load && cfg.b("load") {
            let (l1, l5, l15) = st.load;
            let lp = vec![seg("load ", sf(th.dim)), seg(format!("{l1:.2} {l5:.2} {l15:.2}"), sf(th.main_fg))];
            load_w = label_width(&lp) + 1;
            bot_right.push(lp);
        }
        if let (Some(bat), true) = (&st.battery, cfg.b("battery")) {
            let avail = (x + w - 2) - load_w - bot_min_x;
            if let Some(bp) = self.bat_bottom_pill(bat, cfg.b("temps"), avail) {
                bot_right.push(bp);
            }
        }
        if !bot_right.is_empty() {
            draw_labels_right(buf, x + w - 2, y + h - 1, &bot_right, th.cpu_box, bot_min_x);
        }

        // per-core panel layout
        let rows = h - 2;
        let mut gpus: Vec<&crate::stats::Gpu> =
            if cfg.b("gpu") && !self.gpu_box_on { st.gpus.iter().collect() } else { Vec::new() };
        if rows - 1 - (gpus.len() as i32) < 2 {
            gpus.truncate((rows - 3).max(0) as usize);
        }
        let ng = gpus.len() as i32;
        let temps_on = cfg.b("temps");
        let empty = HashMap::new();
        let core_temps = if temps_on { &st.core_temps } else { &empty };
        let cpu_temp = if temps_on { st.cpu_temp } else { None };
        let tmp_w = if core_temps.is_empty() { 0 } else { 5 };
        let ncpu = st.ncpu as i32;
        let core_rows = (rows - 1 - ng).max(1);
        let cols = (ncpu + core_rows - 1) / core_rows;
        let core_rows = (ncpu + cols - 1) / cols;
        let lab = clen(&(ncpu - 1).to_string()) + 1;
        let max_pw = (w as f64 * 0.55) as i32;
        let mut gw_bar = 0;
        let bars: &[i32] = if cfg.b("core_graphs") { &[10, 8, 6, 5, 4, 3, 0] } else { &[0] };
        for &barw in bars {
            let colw = lab + 1 + barw + (barw > 0) as i32 + 4 + tmp_w;
            let pw = cols * colw + (cols - 1) * 2 + 2;
            if pw <= max_pw {
                gw_bar = barw;
                break;
            }
        }
        let colw = lab + 1 + gw_bar + (gw_bar > 0) as i32 + 4 + tmp_w;
        let pw = (cols * colw + (cols - 1) * 2 + 2).max(if w >= 120 { 34 } else { 24 });
        let px = x + w - 1 - pw;
        for i in 0..rows {
            buf.put(px - 1, y + 1 + i, "│", sf(th.div));
        }

        // total line
        let tx = px + 1;
        let tw = pw - 2;
        let freq = match st.freq_mhz {
            Some(f) if f > 0.0 && cfg.b("cpu_freq") => format!(" {:.2}GHz", f / 1000.0),
            _ => String::new(),
        };
        let tstr = cpu_temp.map(|t| format!(" {}", self.fmt_temp(t, true))).unwrap_or_default();
        let pct = format!("{:3.0}%", st.cpu_total);
        let show_freq = !freq.is_empty() && clen(&freq) + clen(&tstr) <= tw - 4 - clen(&pct) - 1 - 6;
        let extra_w = clen(&tstr) + if show_freq { clen(&freq) } else { 0 };
        let bw = (tw - 4 - clen(&pct) - 1 - extra_w).max(0);
        buf.put(tx, y + 1, "CPU ", sb(th.title));
        meter(buf, th, tx + 4, y + 1, bw, st.cpu_total, &th.g_cpu);
        let mut cx = tx + 4 + bw + 1;
        buf.put(cx, y + 1, &pct, sb(gat(&th.g_cpu, st.cpu_total / 100.0)));
        cx += clen(&pct);
        if show_freq {
            buf.put(cx, y + 1, &freq, sf(th.dim));
            cx += clen(&freq);
        }
        if let Some(t) = cpu_temp {
            buf.put(cx, y + 1, &tstr, sb(gat(&th.g_cpu, t / 100.0)));
        }

        for i in 0..ncpu {
            let (c, r) = (i / core_rows, i % core_rows);
            let cx = tx + c * (colw + 2);
            let cy = y + 2 + r;
            if cy >= y + h - 1 - ng {
                break;
            }
            let v = st.cores.get(i as usize).copied().unwrap_or(0.0);
            buf.put(cx, cy, &ljust(&format!("C{i}"), lab), sf(th.main_fg));
            if gw_bar > 0 {
                mini_graph(buf, cx + lab + 1, cy, gw_bar, &st.core_hist[i as usize], &th.g_cpu);
            }
            let pcx = cx + lab + 1 + gw_bar + (gw_bar > 0) as i32;
            buf.put(pcx, cy, &format!("{v:3.0}%"), sf(gat(&th.g_cpu, v / 100.0)));
            if tmp_w > 0 {
                let core = st.core_map.get(i as usize).copied().unwrap_or((i as usize * st.nphys) / st.ncpu.max(1));
                if let Some(&t) = core_temps.get(&core) {
                    buf.put(pcx + 5, cy, &rjust(&self.fmt_temp(t, false), 4), sf(gat(&th.g_cpu, t / 100.0)));
                }
            }
        }

        // gpus at the bottom of the panel, columns aligned across cards
        if ng > 0 {
            let gl = (gpus.iter().map(|g| clen(&g.short)).max().unwrap_or(0) + 1).min(13);
            let vrs: Vec<String> = gpus.iter().map(|g| if g.mem_total > 0 {
                format!(" {}/{}", fmt_bytes(g.mem_used as f64, true), fmt_bytes(g.mem_total as f64, true))
            } else {
                String::new()
            }).collect();
            let gts: Vec<String> = gpus.iter().map(|g| match g.temp {
                Some(t) if temps_on => format!(" {}", self.fmt_temp(t, true)),
                _ => String::new(),
            }).collect();
            let mut vr_w = vrs.iter().map(|v| clen(v)).max().unwrap_or(0);
            let gt_w = gts.iter().map(|v| clen(v)).max().unwrap_or(0);
            let mut gbw = tw - gl - 4 - 1 - gt_w - vr_w;
            if gbw < 6 {
                vr_w = 0;
                gbw = tw - gl - 4 - 1 - gt_w;
            }
            let gbw = gbw.max(0);
            for (j, g) in gpus.iter().enumerate() {
                let gy = y + h - 1 - ng + j as i32;
                buf.put(tx, gy, &ljust(&clip(&g.short, gl - 1), gl), sb(th.title));
                meter(buf, th, tx + gl, gy, gbw, g.util, &th.g_cpu);
                let mut cx = tx + gl + gbw + 1;
                buf.put(cx, gy, &format!("{:3.0}%", g.util), sb(gat(&th.g_cpu, g.util / 100.0)));
                cx += 4;
                if vr_w > 0 {
                    buf.put(cx, gy, &rjust(&vrs[j], vr_w), sf(th.dim));
                    cx += vr_w;
                }
                if !gts[j].is_empty() {
                    let t = g.temp.unwrap_or(0.0);
                    buf.put(cx, gy, &rjust(&gts[j], gt_w), sb(gat(&th.g_cpu, t / 100.0)));
                }
            }
        }

        // total graph
        let (gx, gw) = (x + 1, px - 1 - (x + 1));
        graph(buf, gx, y + 1, gw, rows, &st.cpu_hist, 100.0, &th.g_cpu, false);
        buf.put(gx + 1, y + 1, &clip(&st.cpu_name, gw - 2), sb(th.title));
        let info = format!("{} cores / {} threads", st.nphys, st.ncpu);
        if rows >= 3 && gw > clen(&info) + 2 {
            buf.put(gx + 1, y + 2, &info, sf(th.dim));
        }
    }

    fn bat_top_pill(&self, bat: &crate::stats::Battery, avail: i32) -> Option<Vec<Seg>> {
        let th = &self.th;
        let icon = if bat.plugged || bat.charging { "⚡" } else { "▼" };
        let icon_col = if bat.charging { gat(&th.g_cpu, 0.0) } else { th.main_fg };
        let pct_col = gat(&th.g_cpu, 1.0 - bat.percent / 100.0);
        let base = vec![
            seg("BAT ", sf(th.title)),
            seg(format!("{:.0}% ", bat.percent), sf(pct_col)),
            seg(icon, sf(icon_col)),
        ];
        let watt = bat.rate_w.and_then(|w| {
            if w > 0.05 {
                Some(seg(format!(" +{w:.1}W"), sf(gat(&th.g_cpu, 0.0))))
            } else if w < -0.05 {
                Some(seg(format!(" {w:.1}W"), sf(gat(&th.g_cpu, (w.abs() / 65.0).min(1.0)))))
            } else {
                None
            }
        });
        let eta = bat.time_left.filter(|&s| s > 0).map(|s| {
            let m = s / 60;
            let txt = if m >= 60 { format!(" {}h{:02}m", m / 60, m % 60) } else { format!(" {m}m") };
            seg(txt, sf(th.dim))
        });

        let mut candidates: Vec<Vec<Seg>> = Vec::new();
        if let (Some(w), Some(e)) = (&watt, &eta) {
            let mut v = base.clone();
            v.push(w.clone());
            v.push(e.clone());
            candidates.push(v);
        }
        if let Some(w) = &watt {
            let mut v = base.clone();
            v.push(w.clone());
            candidates.push(v);
        } else if let Some(e) = &eta {
            let mut v = base.clone();
            v.push(e.clone());
            candidates.push(v);
        }
        candidates.push(base);
        candidates.into_iter().find(|c| label_width(c) <= avail)
    }

    fn bat_bottom_pill(&self, bat: &crate::stats::Battery, temps_on: bool, avail: i32) -> Option<Vec<Seg>> {
        let th = &self.th;
        let mut full_items: Vec<Seg> = Vec::new();
        let mut compact_items: Vec<Seg> = Vec::new();
        let push_item = |list: &mut Vec<Seg>, s: Seg| {
            if !list.is_empty() {
                list.push(seg(" · ", sf(th.dim)));
            }
            list.push(s);
        };
        if let (Some(r), Some(f)) = (bat.rem_wh, bat.full_wh) {
            let s = seg(format!("{r:.1}/{f:.1}Wh"), sf(th.main_fg));
            push_item(&mut full_items, s.clone());
            push_item(&mut compact_items, s);
        }
        if let Some(v) = bat.voltage_v {
            let s = seg(format!("{v:.1}V"), sf(th.main_fg));
            push_item(&mut full_items, s.clone());
            push_item(&mut compact_items, s);
        }
        if let Some(hp) = bat.health_pct {
            let col = gat(&th.g_cpu, ((100.0 - hp) / 50.0).clamp(0.0, 1.0));
            push_item(&mut full_items, seg(format!("{hp:.0}% health"), sf(col)));
            push_item(&mut compact_items, seg(format!("{hp:.0}%"), sf(col)));
        }
        if let Some(cyc) = bat.cycles {
            push_item(&mut full_items, seg(format!("{cyc} cyc"), sf(th.dim)));
        }
        if temps_on {
            if let Some(tc) = bat.temp_c {
                push_item(&mut full_items, seg(self.fmt_temp(tc, true), sf(gat(&th.g_cpu, tc / 100.0))));
            }
        }
        [full_items, compact_items].into_iter()
            .filter(|c| !c.is_empty())
            .find(|c| label_width(c) <= avail)
    }

    // GPU -----------------------------------------------------------------
    fn draw_gpu(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, h: i32) {
        let th = &self.th;
        draw_box(buf, x, y, w, h, th.gpu_box);
        draw_label(buf, x + 2, y, &[seg("gpu", sb(th.title))], th.gpu_box);
        let (iw, ih) = (w - 2, h - 2);
        let n = st.gpus.len() as i32;
        if n == 0 {
            return;
        }
        // integrated gpus get a narrow numbers-only column; dedicated ones share the rest
        let ni = st.gpus.iter().filter(|g| g.integrated).count() as i32;
        let nd = n - ni;
        let even = (iw - (n - 1)) / n;
        let int_w = if nd > 0 { 30.min(even) } else { even };
        let ded_w = if nd > 0 { (iw - (n - 1) - ni * int_w) / nd } else { 0 };
        let mut cx = x + 1;
        for (j, g) in st.gpus.iter().enumerate() {
            let j = j as i32;
            let cw = if j == n - 1 { x + 1 + iw - cx } else if g.integrated { int_w } else { ded_w };
            if j > 0 {
                for r in 0..ih {
                    buf.put(cx - 1, y + 1 + r, "│", sf(th.div));
                }
            }
            self.gpu_col(buf, g, cx, y + 1, cw, ih);
            cx += cw + 1;
        }
    }

    fn gpu_col(&self, buf: &mut Buffer, g: &crate::stats::Gpu, x: i32, y: i32, w: i32, rows: i32) {
        let th = &self.th;
        let temp = g.temp.filter(|_| self.cfg.b("temps"));
        let tstr = temp.map(|t| self.fmt_temp(t, true)).unwrap_or_default();
        let vr = if g.mem_total > 0 {
            format!("{}/{}", fmt_bytes(g.mem_used as f64, true), fmt_bytes(g.mem_total as f64, true))
        } else {
            String::new()
        };
        let mem_pct = if g.mem_total > 0 { g.mem_used as f64 / g.mem_total as f64 * 100.0 } else { 0.0 };
        let show_graph = !g.integrated; // integrated gpus: numbers only
        let side = show_graph && w >= 56; // wide: graph on the left, numbers on the right
        let mut sw = if side { 34.min(w / 2) } else { w };
        let mut sx = if side { x + w - sw } else { x };
        if side {
            let gw = w - sw - 1;
            graph(buf, x, y, gw, rows, &g.hist, 100.0, &th.g_cpu, false);
            for r in 0..rows {
                buf.put(x + gw, y + r, "│", sf(th.div));
            }
            sx += 1;
            sw -= 1;
        } else if !show_graph {
            sx += 1; // same gap after the divider as the numbers panel of a dedicated card
            sw -= 1;
        }
        let nlines = if vr.is_empty() { 2 } else { 3 };
        for i in 0..nlines.min(rows) {
            let yy = y + i;
            match i {
                0 => {
                    buf.put(sx, yy, &clip(&g.short, sw - clen(&tstr) - 1), sb(th.title));
                    if let Some(t) = temp {
                        buf.put(sx + sw - clen(&tstr), yy, &tstr, sb(gat(&th.g_cpu, t / 100.0)));
                    }
                }
                1 => {
                    let pct = format!("{:3.0}%", g.util);
                    buf.put(sx, yy, "GPU", sf(th.main_fg));
                    meter(buf, th, sx + 5, yy, sw - 5 - clen(&pct) - 1, g.util, &th.g_cpu);
                    buf.put(sx + sw - clen(&pct), yy, &pct, sb(gat(&th.g_cpu, g.util / 100.0)));
                }
                _ => {
                    buf.put(sx, yy, "VRAM", sf(th.main_fg));
                    meter(buf, th, sx + 5, yy, sw - 5 - clen(&vr) - 1, mem_pct, &th.g_used);
                    buf.put(sx + sw - clen(&vr), yy, &vr, sf(th.main_fg));
                }
            }
        }
        if show_graph && !side && rows > nlines {
            graph(buf, x, y + nlines, w, rows - nlines, &g.hist, 100.0, &th.g_cpu, false);
        }
    }

    // Memory / disks -------------------------------------------------------
    fn draw_mem(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, h: i32) {
        let th = &self.th;
        draw_box(buf, x, y, w, h, th.mem_box);
        draw_label(buf, x + 2, y, &[seg("mem", sb(th.title))], th.mem_box);
        let (iw, ih) = (w - 2, h - 2);
        if !self.cfg.b("disks") {
            self.mem_col(buf, st, x + 1, y + 1, iw, ih, false);
        } else if iw >= 50 {
            let mw = iw / 2;
            self.mem_col(buf, st, x + 1, y + 1, mw - 1, ih, false);
            for i in 0..ih {
                buf.put(x + 1 + mw, y + 1 + i, "│", sf(th.div));
            }
            draw_label(buf, x + mw, y, &[seg("disks", sb(th.title))], th.mem_box);
            self.disk_col(buf, st, x + 2 + mw, y + 1, iw - mw - 1, ih);
        } else {
            let used = self.mem_col(buf, st, x + 1, y + 1, iw, ih, true);
            if ih - used >= 2 {
                buf.put(x + 1, y + 1 + used, &"─".repeat(iw.max(0) as usize), sf(th.div));
                self.disk_col(buf, st, x + 1, y + 2 + used, iw, ih - used - 1);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mem_col(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, rows: i32, compact_ok: bool) -> i32 {
        let th = &self.th;
        let total = st.mem_total.max(1) as f64;
        let mut items: Vec<(&str, u64, f64, &[Rgb])> = vec![
            ("Used", st.mem_used, st.mem_used as f64 / total * 100.0, &th.g_used),
            ("Available", st.mem_avail, st.mem_avail as f64 / total * 100.0, &th.g_avail),
        ];
        if st.swap_total > 0 && self.cfg.b("swap") {
            items.push(("Swap", st.swap_used, st.swap_pct, &th.g_swap));
        }
        let tv = fmt_bytes(st.mem_total as f64, false);
        buf.put(x, y, "Total:", sb(th.title));
        buf.put(x + w - clen(&tv), y, &tv, sb(th.title));
        let ni = items.len() as i32;
        let two_line = rows >= 1 + 2 * ni && !(compact_ok && rows < 3 + 2 * ni);
        let mut line = 1;
        for (label, val, pct, grad) in items {
            if line >= rows {
                break;
            }
            if two_line {
                let vs = fmt_bytes(val as f64, false);
                buf.put(x, y + line, &format!("{label}:"), sf(th.main_fg));
                buf.put(x + w - clen(&vs), y + line, &vs, sf(th.main_fg));
                if line + 1 < rows {
                    let ps = format!("{pct:3.0}%");
                    meter(buf, th, x, y + line + 1, w - clen(&ps) - 1, pct, grad);
                    buf.put(x + w - clen(&ps), y + line + 1, &ps, sf(gat(grad, 1.0)));
                }
                line += 2;
            } else {
                let lab = ljust(&take(label, 5), 6);
                let tail = format!("{pct:3.0}% {}", rjust(&fmt_bytes(val as f64, true), 6));
                buf.put(x, y + line, &lab, sf(th.main_fg));
                meter(buf, th, x + 6, y + line, w - 6 - clen(&tail) - 1, pct, grad);
                buf.put(x + w - clen(&tail), y + line, &tail, sf(th.main_fg));
                line += 1;
            }
        }
        line.min(rows)
    }

    fn disk_col(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, rows: i32) {
        let th = &self.th;
        if rows <= 0 {
            return;
        }
        let mut line = 0;
        if self.cfg.b("disk_io") {
            let io = [seg("r ", sf(th.dim)), seg(fmt_rate(st.disk_r, true), sf(th.main_fg)),
                      seg("  w ", sf(th.dim)), seg(fmt_rate(st.disk_w, true), sf(th.main_fg))];
            buf.put(x, y, "IO", sb(th.title));
            let mut cx = x + w - io.iter().map(|(t, _)| clen(t)).sum::<i32>();
            for (t, s) in &io {
                buf.put(cx, y, t, *s);
                cx += clen(t);
            }
            line = 1;
        }
        let two_line = rows >= line + 2 * st.disks.len() as i32;
        for d in &st.disks {
            if line >= rows {
                break;
            }
            let ps = format!("{:3.0}%", d.percent);
            if two_line {
                let sz = format!("{} / {}", fmt_bytes(d.used as f64, true), fmt_bytes(d.total as f64, true));
                buf.put(x, y + line, &d.mount, sb(th.title));
                buf.put(x + w - clen(&sz), y + line, &sz, sf(th.main_fg));
                if line + 1 < rows {
                    meter(buf, th, x, y + line + 1, w - clen(&ps) - 1, d.percent, &th.g_disk);
                    buf.put(x + w - clen(&ps), y + line + 1, &ps, sf(gat(&th.g_disk, 1.0)));
                }
                line += 2;
            } else {
                let tail = format!("{ps} {}", rjust(&fmt_bytes(d.total as f64, true), 6));
                buf.put(x, y + line, &ljust(&take(&d.mount, 4), 5), sb(th.title));
                meter(buf, th, x + 5, y + line, w - 5 - clen(&tail) - 1, d.percent, &th.g_disk);
                buf.put(x + w - clen(&tail), y + line, &tail, sf(th.main_fg));
                line += 1;
            }
        }
    }

    // Network --------------------------------------------------------------
    fn draw_net(&self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, h: i32) {
        let th = &self.th;
        draw_box(buf, x, y, w, h, th.net_box);
        let end = draw_label(buf, x + 2, y, &[seg("net", sb(th.title))], th.net_box);
        let nic = clip(&st.nic(), (w - (end - x) - 14).max(4));
        draw_labels_right(buf, x + w - 2, y,
                          &[vec![seg("‹ ", sb(th.hi_fg)), seg(nic, sf(th.main_fg)), seg(" n ›", sb(th.hi_fg))]],
                          th.net_box, end + 1);
        let (iw, ih) = (w - 2, h - 2);
        let show_stats = self.cfg.b("net_stats");
        let tw = if iw >= 40 && show_stats { 15 } else { 0 };
        let (gx, gw) = (x + 1 + tw, iw - tw);
        let dh = ih - ih / 2;
        let uh = ih / 2;
        let n = (gw * 2).max(0) as usize;
        let mut dmax = tail_max(&st.net_down, n).max(10.0 * 1024.0);
        let mut umax = tail_max(&st.net_up, n).max(10.0 * 1024.0);
        if self.cfg.b("net_sync") {
            dmax = dmax.max(umax);
            umax = dmax;
        }
        graph(buf, gx, y + 1, gw, dh, &st.net_down, dmax, &th.g_down, false);
        graph(buf, gx, y + 1 + dh, gw, uh, &st.net_up, umax, &th.g_up, true);
        let (down, up) = st.net_rate;
        if tw > 0 {
            let groups: [(i32, i32, [(&str, String); 3], &[Rgb]); 2] = [
                (y + 1, dh, [("▼ ", fmt_rate(down, false)), ("  top ", fmt_rate(st.net_top.0, true)),
                             ("  tot ", fmt_bytes(st.net_total.0 as f64, true))], &th.g_down),
                (y + 1 + dh, uh, [("▲ ", fmt_rate(up, false)), ("  top ", fmt_rate(st.net_top.1, true)),
                                  ("  tot ", fmt_bytes(st.net_total.1 as f64, true))], &th.g_up),
            ];
            for (yy, lines, items, grad) in groups.iter() {
                for (i, (a, b)) in items.iter().enumerate().take((*lines).max(0) as usize) {
                    let first = i == 0;
                    let (sa, sbb) = if first {
                        (sb(gat(grad, 1.0)), sb(th.title))
                    } else {
                        (sf(th.dim), sf(th.main_fg))
                    };
                    buf.put(x + 1, yy + i as i32, a, sa);
                    buf.put(x + 1 + clen(a), yy + i as i32, b, sbb);
                }
            }
        } else if show_stats {
            buf.put(x + 1, y + 1, &format!("▼ {}", fmt_rate(down, true)), sb(th.title));
            buf.put(x + 1, y + 1 + dh, &format!("▲ {}", fmt_rate(up, true)), sb(th.title));
        }
        // scale markers
        let sd = fmt_rate(dmax, true);
        buf.put(x + w - 1 - clen(&sd), y + 1, &sd, sf(th.dim));
        let su = fmt_rate(umax, true);
        buf.put(x + w - 1 - clen(&su), y + h - 2, &su, sf(th.dim));
    }

    // Processes ------------------------------------------------------------
    fn draw_proc(&mut self, buf: &mut Buffer, st: &Shared, x: i32, y: i32, w: i32, h: i32) {
        let ordered = self.build_list(&st.procs);
        self.visible = ordered.iter().map(|(e, _)| (e.pid, e.name.clone())).collect();
        let th = &self.th;
        draw_box(buf, x, y, w, h, th.proc_box);
        let end = draw_label(buf, x + 2, y, &[seg("proc", sb(th.title)), seg(format!(" {}", ordered.len()), sf(th.dim))],
                             th.proc_box);

        let hi = sb(th.hi_fg);
        let on = sb(th.title);
        let off = sf(th.dim);
        let sort_idx = self.sort_idx();
        let (key, header, desc) = SORTS[sort_idx];
        let reverse = self.cfg.b("proc_reversed");
        let flabel = if self.filter_mode {
            vec![seg("f ", hi), seg(clip(&self.filter, 16) + "█", sf(th.title))]
        } else if !self.filter.is_empty() {
            vec![seg("f ", hi), seg(clip(&self.filter, 16), sb(th.title))]
        } else {
            vec![seg("f", hi), seg("ilter", off)]
        };
        let labels = vec![
            vec![seg("‹ ", hi), seg(header.to_lowercase(), sb(th.title)), seg(" ›", hi)],
            vec![seg("r", hi), seg("everse", if reverse { on } else { off })],
            vec![seg("t", hi), seg("ree", if self.cfg.b("proc_tree") { on } else { off })],
            flabel,
        ];
        draw_labels_right(buf, x + w - 2, y, &labels, th.proc_box, end + 1);

        // bottom border
        match &self.message {
            Some(m) if Instant::now() < self.message_until => {
                draw_label(buf, x + 2, y + h - 1, &[seg(m.clone(), sb(th.title))], th.proc_box);
            }
            _ => {
                let hints = [
                    vec![seg("↑↓", hi), seg(" select", off)], vec![seg("⏎", hi), seg(" info", off)],
                    vec![seg("k", hi), seg("ill", off)], vec![seg("m", hi), seg("enu", off)],
                    vec![seg("h", hi), seg("elp", off)],
                ];
                let mut cx = x + 2;
                for segs in &hints {
                    if cx + label_width(segs) > x + w - 2 {
                        break;
                    }
                    cx = draw_label(buf, cx, y + h - 1, segs, th.proc_box) + 1;
                }
            }
        }

        let (iw, mut ih) = (w - 2, h - 2);
        let (ix, mut iy) = (x + 1, y + 1);

        // details panel
        if let (Some(_), Some(d)) = (st.detail_pid, &st.detail) {
            if ih >= 14 {
                let det_h = self.draw_detail(buf, d, ix, iy, iw, x, w);
                iy += det_h;
                ih -= det_h;
            }
        }

        // columns
        let show_user = iw >= 62;
        let show_mpct = iw >= 54;
        let (pid_w, thr_w, user_w, mem_w, mp_w, cpu_w) = (7, 7, 10, 6, 5, 5);
        let mut fixed = pid_w + 1 + 1 + thr_w + 1 + mem_w + 1 + cpu_w;
        if show_user {
            fixed += user_w + 1;
        }
        if show_mpct {
            fixed += mp_w + 1;
        }
        let name_w = (iw - fixed).max(8);
        let mut cols: Vec<(&'static str, &str, i32, bool)> =
            vec![("pid", "Pid", pid_w, true), ("name", "Program:", name_w, false), ("threads", "Threads", thr_w, true)];
        if show_user {
            cols.push(("user", "User:", user_w, false));
        }
        cols.push(("mem", "MemB", mem_w, true));
        if show_mpct {
            cols.push(("mem_pct", "Mem%", mp_w, true));
        }
        cols.push(("cpu", "Cpu%", cpu_w, true));

        let mut cx = ix;
        for &(ckey, title, cw, right) in &cols {
            let is_sort = ckey == key;
            let mut t = title.to_string();
            if is_sort {
                let arrow = if desc == reverse { "↑" } else { "↓" };
                t = format!("{}{}", title.trim_end_matches(':'), arrow);
            }
            let t = take(&t, cw);
            let t = if right { rjust(&t, cw) } else { ljust(&t, cw) };
            buf.put(cx, iy, &t, sb(if is_sort { th.hi_fg } else { th.title }));
            self.header_cols.push((cx, cx + cw, ckey));
            cx += cw + 1;
        }

        let rows = (ih - 1).max(0);
        self.list_geom = Some((ix, iy + 1, iw, rows));
        self.page_rows = rows.max(1) as usize;
        let n = ordered.len();
        self.sel = if n > 0 { self.sel.min(n - 1) } else { 0 };
        if self.sel < self.offset {
            self.offset = self.sel;
        }
        if self.sel >= self.offset + rows as usize {
            self.offset = self.sel + 1 - rows as usize;
        }
        self.offset = self.offset.min(n.saturating_sub(rows as usize));

        let th = &self.th;
        for r in 0..rows {
            let idx = self.offset + r as usize;
            if idx >= n {
                break;
            }
            let (e, prefix) = &ordered[idx];
            let yy = iy + 1 + r;
            let selected = idx == self.sel;
            let bg = if selected { Some(th.sel_bg) } else { None };
            if selected {
                buf.put(ix, yy, &" ".repeat(iw as usize), Style::bg(th.sel_bg));
            }
            let mut cx = ix;
            for &(ckey, _, cw, _) in &cols {
                let (txt, col) = match ckey {
                    "pid" => (rjust(&e.pid.to_string(), cw), th.dim),
                    "name" => (ljust(&clip(&format!("{prefix}{}", e.name), cw), cw), th.main_fg),
                    "threads" => (rjust(&e.threads.to_string(), cw), th.dim),
                    "user" => (ljust(&clip(&e.user, cw), cw), th.dim),
                    "mem" => (rjust(&fmt_bytes(e.mem as f64, true), cw), th.main_fg),
                    "mem_pct" => (rjust(&format!("{:.1}", e.mem_pct), cw), th.dim),
                    _ => {
                        let v = e.cpu;
                        let s = if v < 100.0 { format!("{v:.1}") } else { format!("{v:.0}") };
                        (rjust(&s, cw), gat(&th.g_proc, (v / 25.0).min(1.0)))
                    }
                };
                if selected {
                    buf.put(cx, yy, &txt, Style::new(th.sel_fg, bg, true));
                } else if ckey == "name" && !prefix.is_empty() {
                    let pl = clen(prefix);
                    buf.put(cx, yy, &take(&txt, pl), sf(th.inactive));
                    buf.put(cx + pl, yy, &txt.chars().skip(pl as usize).collect::<String>(), sf(col));
                } else {
                    buf.put(cx, yy, &txt, Style { fg: Some(col), bg: None, bold: ckey == "cpu" && e.cpu >= 1.0 });
                }
                cx += cw + 1;
            }
        }

        // scrollbar
        let rows_u = rows as usize;
        if n > rows_u && rows > 2 {
            let bar_h = (rows_u * rows_u / n).max(1);
            let pos = (rows_u - bar_h) * self.offset / (n - rows_u).max(1);
            for r in 0..rows_u {
                let thumb = pos <= r && r < pos + bar_h;
                buf.put(x + w - 1, iy + 1 + r as i32, if thumb { "┃" } else { "│" },
                        sf(if thumb { th.hi_fg } else { th.proc_box }));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_detail(&self, buf: &mut Buffer, d: &crate::stats::Detail, ix: i32, iy: i32, iw: i32, bx: i32, bw: i32) -> i32 {
        let th = &self.th;
        let det_h = 7;
        buf.put(bx, iy + det_h - 1, &format!("├{}┤", "─".repeat((bw - 2).max(0) as usize)), sf(th.proc_box));
        let title = format!("{} ({})", d.name, d.pid);
        buf.put(ix + 1, iy, &clip(&title, iw - 2), sb(th.title));
        if d.dead {
            buf.put(ix + 1, iy + 1, "process has ended", sb(th.hi_fg));
            buf.put(ix + 1, iy + 2, "press Esc or Enter to close", sf(th.dim));
            return det_h;
        }
        let right = format!("{}  ·  {}", d.status, if d.user.is_empty() { "n/a" } else { &d.user });
        buf.put(ix + iw - 1 - clen(&right), iy, &right, sf(th.main_fg));

        let gw = 30.min(iw / 3);
        let mid_x = ix + 1 + gw + 2;
        let info_w = iw - gw - 4;
        let hmax = d.hist.iter().cloned().fold(5.0, f64::max);
        graph(buf, ix + 1, iy + 1, gw, det_h - 2, &d.hist, hmax, &th.g_cpu, false);
        let el = if d.ctime > 0.0 { unix_now() - d.ctime } else { 0.0 };
        let started = if d.ctime > 0.0 {
            unix_to_local(d.ctime).map(|t| format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day,
                                                   t.hour, t.minute, t.second)).unwrap_or_else(|| "?".into())
        } else {
            "?".into()
        };
        let lines: [Vec<(String, Rgb)>; 5] = [
            vec![("CPU ".into(), th.dim), (format!("{:.1}%", d.cpu), th.title), ("   Mem ".into(), th.dim),
                 (format!("{} ({:.1}%)", fmt_bytes(d.mem as f64, false), d.mem_pct), th.title),
                 ("   Threads ".into(), th.dim), (d.threads.to_string(), th.title)],
            vec![("Started ".into(), th.dim), (started, th.main_fg), ("  (".into(), th.dim),
                 (fmt_duration(el), th.main_fg), (")".into(), th.dim)],
            vec![("Parent ".into(), th.dim), (d.parent.clone(), th.main_fg), ("   Priority ".into(), th.dim),
                 (d.prio.clone().unwrap_or_else(|| "?".into()), th.main_fg)],
            vec![("Path ".into(), th.dim), (if d.exe.is_empty() { "n/a".into() } else { d.exe.clone() }, th.main_fg)],
            vec![("Cmd  ".into(), th.dim), (if d.cmd.is_empty() { "n/a".into() } else { d.cmd.clone() }, th.main_fg)],
        ];
        for (i, segs) in lines.iter().enumerate().take((det_h - 2) as usize) {
            let mut cx = mid_x;
            let mut rem = info_w;
            for (t, col) in segs {
                if rem <= 0 {
                    break;
                }
                let t2 = clip(t, rem);
                let l = clen(&t2);
                buf.put(cx, iy + 1 + i as i32, &t2, Style { fg: Some(*col), bg: None, bold: *col == th.title });
                cx += l;
                rem -= l;
            }
        }
        det_h
    }

    // Overlays -------------------------------------------------------------
    fn overlay(&self, buf: &mut Buffer, w: i32, h: i32, color: Rgb, title: &str) -> (i32, i32) {
        let x = ((buf.w - w) / 2).max(0);
        let y = ((buf.h - h) / 2).max(0);
        buf.fill(x, y, w, h, Style::NONE);
        draw_box(buf, x, y, w, h, color);
        draw_label(buf, x + 2, y, &[seg(title, sb(self.th.title))], color);
        (x, y)
    }

    fn draw_help(&self, buf: &mut Buffer) {
        let th = &self.th;
        let (w, h) = (52, HELP.len() as i32 + 6);
        let (x, y) = self.overlay(buf, w, h, th.hi_fg, "help");
        buf.put(x + 3, y + 1, &format!("wtop v{VERSION}"), sb(th.title));
        for (i, (k, desc)) in HELP.iter().enumerate() {
            buf.put(x + 3, y + 3 + i as i32, &ljust(k, 16), sb(th.hi_fg));
            buf.put(x + 19, y + 3 + i as i32, desc, sf(th.main_fg));
        }
        buf.put(x + 3, y + h - 2, "press h or Esc to close", sf(th.dim));
    }

    fn draw_confirm(&self, buf: &mut Buffer) {
        let th = &self.th;
        let Some((pid, name)) = &self.confirm else { return };
        let msg = format!("Terminate {} ({pid})?", clip(name, 30));
        let w = (clen(&msg) + 6).max(40);
        let (x, y) = self.overlay(buf, w, 6, th.hi_fg, "kill");
        buf.put(x + (w - clen(&msg)) / 2, y + 2, &msg, sb(th.title));
        let hint = "y / Enter = yes    any other key = no";
        buf.put(x + (w - clen(hint)) / 2, y + 3, hint, sf(th.dim));
    }

    fn draw_menu(&mut self, buf: &mut Buffer) {
        let (w, h) = (34, 7 + 2 * MENU_ITEMS.len() as i32);
        let (x, y) = self.overlay(buf, w, h, self.th.hi_fg, "menu");
        let th = &self.th;
        let logo_w: i32 = LOGO.iter().map(|(rows, _)| clen(rows[0])).sum::<i32>() + LOGO.len() as i32 - 1;
        let mut lx = x + (w - logo_w) / 2;
        for (rows, ci) in LOGO.iter() {
            let col = [th.cpu_box, th.mem_box, th.net_box, th.proc_box][*ci];
            for (r, line) in rows.iter().enumerate() {
                buf.put(lx, y + 1 + r as i32, line, sb(col));
            }
            lx += clen(rows[0]) + 1;
        }
        let sub = format!("for windows  v{VERSION}");
        buf.put(x + (w - clen(&sub)) / 2, y + 4, &sub, sf(th.dim));
        for (i, item) in MENU_ITEMS.iter().enumerate() {
            let yy = y + 6 + 2 * i as i32;
            let bw = 16;
            let bx = x + (w - bw) / 2;
            let is_sel = self.menu == Some(i);
            if is_sel {
                buf.put(bx, yy, &center(&format!("▶ {item}"), bw), Style::new(th.sel_fg, Some(th.sel_bg), true));
            } else {
                buf.put(bx, yy, &center(item, bw), sf(th.main_fg));
            }
            let ki = bx + (bw - clen(item)) / 2 + is_sel as i32;
            buf.put(ki, yy, &item[..1], Style::new(th.hi_fg, if is_sel { Some(th.sel_bg) } else { None }, true));
            self.hits.push((bx, bx + bw, yy, Action::Menu(i)));
        }
    }

    fn draw_options(&mut self, buf: &mut Buffer, sh: &Shared) {
        let w = (buf.w - 2).min(76);
        let h = (buf.h - 2).min(24);
        let (x, y) = self.overlay(buf, w, h, self.th.hi_fg, "options");
        let iw = w - 4;
        let ix = x + 2;
        let items = self.opt_items();
        let Some(o) = self.opts.as_mut() else { return };
        let th = &self.th;

        // category tabs
        let mut cx = ix;
        for (ci, (cat, _)) in OPTIONS.iter().enumerate() {
            let label = format!(" {cat} ");
            let st = if ci == o.cat { Style::new(th.sel_fg, Some(th.sel_bg), true) } else { sf(th.dim) };
            buf.put(cx, y + 1, &label, st);
            self.hits.push((cx, cx + clen(&label), y + 1, Action::OptTab(ci)));
            cx += clen(&label) + 1;
        }
        buf.put(x + 1, y + 2, &"─".repeat((w - 2).max(0) as usize), sf(th.div));

        let desc_h = 3;
        let list_h = (h - 4 - desc_h - 3).max(1) as usize;
        if o.sel < o.off {
            o.off = o.sel;
        }
        if o.sel >= o.off + list_h {
            o.off = o.sel + 1 - list_h;
        }
        let val_w = 26.min(iw / 2);
        let vx = ix + iw - val_w;
        for r in 0..list_h {
            let idx = o.off + r;
            if idx >= items.len() {
                break;
            }
            let opt = &items[idx];
            let yy = y + 3 + r as i32;
            let sel = idx == o.sel;
            let bg = if sel { Some(th.sel_bg) } else { None };
            if sel {
                buf.put(ix - 1, yy, &" ".repeat((iw + 2) as usize), Style::bg(th.sel_bg));
            }
            buf.put(ix, yy, &clip(opt.label, vx - ix - 1), Style::new(th.sel_fg, bg, sel));
            let val = if opt.key == "net_iface" { Val::S(sh.nic()) } else { self.cfg.get(opt.key).clone() };
            let vs = match (&o.edit, sel) {
                (Some(e), true) => format!("{e}█"),
                _ => val.show(),
            };
            let vs = center(&clip(&vs, val_w - 4), val_w - 4);
            let vcol = match (&opt.kind, &val) {
                (Kind::Bool, Val::B(false)) => th.dim,
                _ => th.title,
            };
            buf.put(vx, yy, "‹ ", Style::new(th.hi_fg, bg, true));
            buf.put(vx + 2, yy, &vs, Style::new(vcol, bg, true));
            buf.put(vx + val_w - 2, yy, " ›", Style::new(th.hi_fg, bg, true));
            self.hits.push((vx, vx + 2, yy, Action::OptClick(idx, -1)));
            self.hits.push((vx + val_w - 2, vx + val_w, yy, Action::OptClick(idx, 1)));
            self.hits.push((ix - 1, vx, yy, Action::OptClick(idx, 0)));
            self.hits.push((vx + 2, vx + val_w - 2, yy, Action::OptClick(idx, 1)));
        }
        if items.len() > list_h {
            let more = format!("{}-{} of {}", o.off + 1, items.len().min(o.off + list_h), items.len());
            buf.put(ix + iw - clen(&more), y + 3 + list_h as i32, &more, sf(th.dim));
        }

        // description of the highlighted option
        let dy = y + h - 2 - desc_h - 1;
        buf.put(x + 1, dy, &"─".repeat((w - 2).max(0) as usize), sf(th.div));
        for (i, line) in wrap(items[o.sel].desc, iw).iter().take(desc_h as usize).enumerate() {
            buf.put(ix, dy + 1 + i as i32, line, sf(th.main_fg));
        }
        let hint = if o.edit.is_some() {
            "type a number   Enter save   Esc cancel"
        } else {
            "↑↓ select  ←→ change  Enter edit  Tab category  Esc close"
        };
        buf.put(ix, y + h - 2, &clip(hint, iw), sf(th.dim));
    }
}

/// Processes as a tree under their parents, siblings sorted with `cmp`.
fn tree_order<'a>(procs: &'a [Proc], cmp: &dyn Fn(&&Proc, &&Proc) -> Ordering) -> Vec<(&'a Proc, String)> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|e| (e.pid, e)).collect();
    let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
    let mut roots = Vec::new();
    for e in procs {
        match by_pid.get(&e.ppid) {
            // Windows reuses pids: a "parent" newer than the child isn't the real parent.
            Some(par) if par.pid != e.pid && par.ctime <= e.ctime + 1.0 => {
                children.entry(par.pid).or_default().push(e)
            }
            _ => roots.push(e),
        }
    }
    for kids in children.values_mut() {
        kids.sort_by(cmp);
    }
    roots.sort_by(cmp);
    let mut out = Vec::with_capacity(procs.len());
    let mut seen = HashSet::new();

    // iterative walk: (proc, prefix, is_last, is_top)
    let mut walk = |root: &'a Proc, out: &mut Vec<(&'a Proc, String)>| {
        let mut stack: Vec<(&Proc, String, bool, bool)> = vec![(root, String::new(), true, true)];
        while let Some((e, prefix, last, top)) = stack.pop() {
            if !seen.insert(e.pid) {
                continue;
            }
            let line = if top { String::new() } else { format!("{prefix}{}", if last { "└─" } else { "├─" }) };
            out.push((e, line));
            let child_prefix = if top { String::new() } else { format!("{prefix}{}", if last { "  " } else { "│ " }) };
            if let Some(kids) = children.get(&e.pid) {
                for (i, kid) in kids.iter().enumerate().rev() {
                    stack.push((kid, child_prefix.clone(), i == kids.len() - 1, false));
                }
            }
        }
    };
    for r in roots {
        walk(r, &mut out);
    }
    for e in procs {
        walk(e, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn cpu_box_renders_per_core_temps_via_hybrid_core_map() {
        let mut sh = Shared {
            ncpu: 6,
            nphys: 4,
            core_map: vec![0, 0, 1, 1, 2, 3],
            cpu_name: "Intel Core Test".into(),
            boot: 0.0,
            cpu_hist: VecDeque::from([25.0]),
            core_hist: vec![VecDeque::from([10.0]); 6],
            cores: vec![12.0, 15.0, 20.0, 22.0, 30.0, 40.0],
            cpu_total: 23.0,
            freq_mhz: Some(4200.0),
            load: (0.1, 0.1, 0.1),
            has_load: true,
            battery: None,
            mem_total: 1024,
            mem_avail: 512,
            mem_used: 512,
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
            gpus: Vec::new(),
            cpu_temp: Some(61.0),
            core_temps: HashMap::from([(0, 51.0), (1, 61.0), (2, 41.0), (3, 44.0)]),
            per_core: false,
            want_temps: true,
        };
        let mut ui = Ui::new(&mut sh, 1000);
        ui.cfg.set("temps", Val::B(true));
        ui.cfg.set("temp_unit", Val::S("celsius".into()));
        let mut buf = Buffer::new(120, 40, true);
        ui.draw(&mut buf, &sh);
        let plain = buf.plain();
        assert!(plain.contains("61°C"), "expected package temp in:\n{plain}");
        assert!(plain.contains("51°"), "expected P-core 0 temp in:\n{plain}");
        assert!(plain.contains("61°"), "expected P-core 1 temp in:\n{plain}");
        assert!(plain.contains("41°"), "expected E-core 0 temp in:\n{plain}");
        assert!(plain.contains("44°"), "expected E-core 1 temp in:\n{plain}");
    }

    #[test]
    fn cpu_box_renders_battery_wattage_and_details() {
        let mut sh = Shared {
            ncpu: 4,
            nphys: 4,
            core_map: vec![0, 1, 2, 3],
            cpu_name: "Test CPU".into(),
            boot: 0.0,
            cpu_hist: VecDeque::from([10.0]),
            core_hist: vec![VecDeque::from([10.0]); 4],
            cores: vec![10.0; 4],
            cpu_total: 10.0,
            freq_mhz: None,
            load: (0.1, 0.1, 0.1),
            has_load: true,
            battery: Some(crate::stats::Battery {
                percent: 76.0,
                plugged: true,
                charging: true,
                discharging: false,
                rate_w: Some(22.9),
                rem_wh: Some(52.7),
                full_wh: Some(69.3),
                design_wh: Some(80.0),
                health_pct: Some(87.0),
                voltage_v: Some(16.6),
                cycles: Some(256),
                time_left: None,
                temp_c: Some(32.0),
            }),
            mem_total: 1024,
            mem_avail: 512,
            mem_used: 512,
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
            gpus: Vec::new(),
            cpu_temp: None,
            core_temps: HashMap::new(),
            per_core: false,
            want_temps: true,
        };
        let mut ui = Ui::new(&mut sh, 1000);
        ui.cfg.set("battery", Val::B(true));
        ui.cfg.set("temps", Val::B(true));
        ui.cfg.set("temp_unit", Val::S("celsius".into()));
        let mut buf = Buffer::new(140, 40, true);
        ui.draw(&mut buf, &sh);
        let plain = buf.plain();
        assert!(plain.contains("BAT 76% ⚡ +22.9W"), "expected charging wattage in:\n{plain}");
        assert!(plain.contains("52.7/69.3Wh · 16.6V · 87% health · 256 cyc · 32°C"),
                "expected battery details in:\n{plain}");
    }
}
