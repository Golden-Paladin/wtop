//! Settings: defaults, option definitions, and the JSON file shared with the Python version.

use crate::json::{self, Json};
use crate::theme::THEME_NAMES;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Debug)]
pub enum Val {
    B(bool),
    I(i64),
    S(String),
}

impl Val {
    pub fn show(&self) -> String {
        match self {
            Val::B(b) => if *b { "on" } else { "off" }.into(),
            Val::I(i) => i.to_string(),
            Val::S(s) => s.clone(),
        }
    }
}

pub const SORT_KEYS: &[&str] = &["pid", "name", "threads", "user", "mem", "cpu"];
pub const TEMP_UNITS: &[&str] = &["celsius", "fahrenheit"];

fn defaults() -> Vec<(&'static str, Val)> {
    use Val::*;
    vec![
        ("theme", S("Default".into())), ("update_ms", I(1000)), ("rounded", B(true)), ("show_clock", B(true)),
        ("box_cpu", B(true)), ("box_mem", B(true)), ("box_net", B(true)), ("box_proc", B(true)),
        ("box_gpu", B(true)), ("gpu", B(true)), ("temps", B(true)), ("temp_unit", S("celsius".into())),
        ("core_graphs", B(true)), ("cpu_freq", B(true)), ("battery", B(true)), ("uptime", B(true)),
        ("load", B(true)), ("swap", B(true)), ("disks", B(true)), ("disk_io", B(true)),
        ("net_iface", S("all".into())), ("net_sync", B(false)), ("net_stats", B(true)),
        ("proc_sort", S("cpu".into())), ("proc_reversed", B(false)), ("proc_tree", B(false)),
        ("per_core", B(false)), ("confirm_kill", B(true)),
    ]
}

pub struct Cfg {
    vals: Vec<(&'static str, Val)>,
}

impl Cfg {
    pub fn new() -> Cfg {
        Cfg { vals: defaults() }
    }

    pub fn get(&self, key: &str) -> &Val {
        &self.vals.iter().find(|(k, _)| *k == key).unwrap_or_else(|| panic!("unknown setting {key}")).1
    }

    pub fn set(&mut self, key: &str, v: Val) {
        if let Some(e) = self.vals.iter_mut().find(|(k, _)| *k == key) {
            e.1 = v;
        }
    }

    pub fn b(&self, key: &str) -> bool {
        matches!(self.get(key), Val::B(true))
    }

    pub fn i(&self, key: &str) -> i64 {
        match self.get(key) {
            Val::I(i) => *i,
            _ => 0,
        }
    }

    pub fn s(&self, key: &str) -> &str {
        match self.get(key) {
            Val::S(s) => s,
            _ => "",
        }
    }

    pub fn toggle(&mut self, key: &str) {
        let v = !self.b(key);
        self.set(key, Val::B(v));
    }

    /// Coerce a loaded value to the type of its default, or return the default.
    fn valid(key: &str, default: &Val, raw: &Json) -> Val {
        match default {
            Val::B(_) => Val::B(raw.truthy()),
            Val::I(_) => {
                let n = match raw {
                    Json::Num(n) => Some(*n as i64),
                    Json::Bool(b) => Some(*b as i64),
                    Json::Str(s) => s.trim().parse::<i64>().ok(),
                    _ => None,
                };
                match n {
                    Some(n) if key == "update_ms" => Val::I(n.clamp(100, 10000)),
                    Some(n) => Val::I(n),
                    None => default.clone(),
                }
            }
            Val::S(_) => {
                let s = match raw {
                    Json::Str(s) => s.clone(),
                    Json::Num(n) => n.to_string(),
                    _ => return default.clone(),
                };
                let allowed: Option<&[&str]> = match key {
                    "theme" => Some(THEME_NAMES),
                    "proc_sort" => Some(SORT_KEYS),
                    "temp_unit" => Some(TEMP_UNITS),
                    _ => None,
                };
                if allowed.is_some_and(|a| !a.contains(&s.as_str())) {
                    default.clone()
                } else {
                    Val::S(s)
                }
            }
        }
    }

    pub fn load(&mut self) {
        let path = if config_path().exists() { config_path() } else { old_config_path() };
        let Some(Json::Obj(mut raw)) = std::fs::read_to_string(path).ok().and_then(|s| json::parse(&s)) else {
            return;
        };
        // older versions stored a few keys under different names
        let has = |raw: &Vec<(String, Json)>, k: &str| raw.iter().any(|(kk, _)| kk == k);
        let getv = |raw: &Vec<(String, Json)>, k: &str| raw.iter().find(|(kk, _)| kk == k).map(|(_, v)| v.clone());
        if let Some(v) = getv(&raw, "interval") {
            if !has(&raw, "update_ms") {
                raw.push(("update_ms".into(), v));
            }
        }
        if let Some(Json::Num(n)) = getv(&raw, "sort") {
            if !has(&raw, "proc_sort") {
                let i = (n as i64).rem_euclid(SORT_KEYS.len() as i64) as usize;
                raw.push(("proc_sort".into(), Json::Str(SORT_KEYS[i].into())));
            }
        }
        if !has(&raw, "proc_reversed") {
            raw.push(("proc_reversed".into(), getv(&raw, "reverse").unwrap_or(Json::Bool(false))));
        }
        if !has(&raw, "proc_tree") {
            raw.push(("proc_tree".into(), getv(&raw, "tree").unwrap_or(Json::Bool(false))));
        }
        if let Some(Json::Obj(boxes)) = getv(&raw, "boxes") {
            for (k, v) in boxes {
                let key = format!("box_{k}");
                if !has(&raw, &key) {
                    raw.push((key, v));
                }
            }
        }
        for (k, def) in self.vals.iter_mut() {
            if let Some(v) = raw.iter().find(|(kk, _)| kk == k).map(|(_, v)| v) {
                *def = Cfg::valid(k, def, v);
            }
        }
    }

    pub fn save(&self) {
        let mut out = String::from("{\n");
        for (i, (k, v)) in self.vals.iter().enumerate() {
            let vs = match v {
                Val::B(b) => b.to_string(),
                Val::I(n) => n.to_string(),
                Val::S(s) => json::quote(s),
            };
            out.push_str(&format!("  {}: {}{}\n", json::quote(k), vs, if i + 1 < self.vals.len() { "," } else { "" }));
        }
        out.push('}');
        let path = config_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, out);
    }
}

fn appdata() -> PathBuf {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    appdata().join("wtop").join("wtop.json")
}

fn old_config_path() -> PathBuf {
    appdata().join("btop-win").join("btop.json") // before the rename
}

// ------------------------------------------------------------------------- //
//  Option definitions for the options screen
// ------------------------------------------------------------------------- //

pub enum Kind {
    Bool,
    Int(i64, i64, i64),
    Choice(&'static [&'static str]),
    Nic,
}

pub struct Opt {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub desc: &'static str,
}

const fn o(key: &'static str, label: &'static str, kind: Kind, desc: &'static str) -> Opt {
    Opt { key, label, kind, desc }
}

pub static OPTIONS: &[(&str, &[Opt])] = &[
    ("general", &[
        o("theme", "Color theme", Kind::Choice(THEME_NAMES), "Color theme used for boxes, text and graphs."),
        o("update_ms", "Update ms", Kind::Int(100, 10000, 100),
          "Time between data updates, in milliseconds. Also changed with + and - in the main view. \
           Press Enter to type a value."),
        o("rounded", "Rounded corners", Kind::Bool, "Draw boxes with rounded corners."),
        o("show_clock", "Show clock", Kind::Bool, "Show the current time in the top border of the cpu box."),
        o("box_cpu", "Show cpu box", Kind::Bool, "Show the cpu box. Also toggled with 1."),
        o("box_mem", "Show mem box", Kind::Bool, "Show the memory and disks box. Also toggled with 2."),
        o("box_net", "Show net box", Kind::Bool, "Show the network box. Also toggled with 3."),
        o("box_proc", "Show proc box", Kind::Bool, "Show the process list. Also toggled with 4."),
        o("box_gpu", "Show gpu box", Kind::Bool,
          "Show a box with a usage graph, VRAM and temperature for each graphics card. Also toggled with 5."),
    ]),
    ("cpu", &[
        o("gpu", "Show GPU", Kind::Bool,
          "Show usage, VRAM and temperature for each graphics card at the bottom of the cpu box \
           (only while the gpu box is hidden). Usage comes from the same counters Task Manager uses."),
        o("temps", "Show temperature", Kind::Bool,
          "Show cpu and gpu temperatures. Per-core cpu temperatures are read from HWiNFO (shared memory), \
           Core Temp, or LibreHardwareMonitor / OpenHardwareMonitor (WMI) when running; otherwise the ACPI \
           thermal zone is used for package temperature."),
        o("temp_unit", "Temperature unit", Kind::Choice(TEMP_UNITS), "Unit for temperatures."),
        o("core_graphs", "Core graphs", Kind::Bool, "Show a small usage graph next to each core."),
        o("cpu_freq", "Show frequency", Kind::Bool, "Show the current cpu clock speed next to the total meter."),
        o("battery", "Show battery", Kind::Bool,
          "Show battery percentage, charge/discharge wattage, remaining time, capacity (Wh), voltage, health \
           and cycle count in the cpu box border, if there is a battery."),
        o("uptime", "Show uptime", Kind::Bool, "Show system uptime in the bottom border of the cpu box."),
        o("load", "Show load average", Kind::Bool,
          "Show load average in the bottom border. Windows has no real load average; wtop estimates it \
           from the processor queue length and cpu usage."),
    ]),
    ("mem", &[
        o("swap", "Show swap", Kind::Bool, "Show page file (swap) usage."),
        o("disks", "Show disks", Kind::Bool, "Show the disks section in the memory box."),
        o("disk_io", "Show disk IO", Kind::Bool, "Show total disk read and write speed above the disk list."),
    ]),
    ("net", &[
        o("net_iface", "Interface", Kind::Nic,
          "Network interface to show, or 'all' for every interface added together. Also changed with n / N."),
        o("net_sync", "Sync scale", Kind::Bool, "Use the same scale for the download and upload graphs."),
        o("net_stats", "Show stats", Kind::Bool, "Show the current, top and total numbers beside the graphs."),
    ]),
    ("proc", &[
        o("proc_sort", "Sort by", Kind::Choice(SORT_KEYS), "Column to sort processes by. Also changed with ← →."),
        o("proc_reversed", "Reverse sort", Kind::Bool, "Reverse the sort order. Also toggled with r."),
        o("proc_tree", "Tree view", Kind::Bool, "Show processes as a tree under their parents. Also toggled with t."),
        o("per_core", "CPU% per core", Kind::Bool,
          "Show process cpu usage relative to one core (can go above 100%) instead of the whole cpu."),
        o("confirm_kill", "Confirm kill", Kind::Bool, "Ask before terminating a process with k."),
    ]),
];
