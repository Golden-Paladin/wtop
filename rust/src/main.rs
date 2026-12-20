#![cfg_attr(not(test), windows_subsystem = "windows")]
//! wtop: a btop-style standalone resource monitor for Windows.

mod config;
mod draw;
mod gui;
mod input;
mod json;
mod sensors;
mod stats;
mod theme;
mod ui;
mod win;

use draw::{render_diff, Buffer};
use stats::Collector;
use std::io::Write;
use std::time::{Duration, Instant};
use ui::{Ui, VERSION};
use win::*;

fn attach_parent_console() {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    unsafe {
        let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
        let redirected = !h_out.is_null() && GetFileType(h_out) != 0;
        if !redirected && AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            SetConsoleOutputCP(65001);
            let cur = GetStdHandle(STD_OUTPUT_HANDLE);
            if cur.is_null() || GetFileType(cur) == 0 {
                let con = CreateFileW(wide("CONOUT$").as_ptr(), GENERIC_WRITE, FILE_SHARE_WRITE,
                                      std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
                if !con.is_null() && con != (-1isize as HANDLE) {
                    SetStdHandle(STD_OUTPUT_HANDLE, con);
                    SetStdHandle(STD_ERROR_HANDLE, con);
                }
            }
        }
    }
}

/// Render frames off-screen and print the last one as plain text (for testing).
fn snapshot(w: i32, h: i32, frames: usize) -> i32 {
    let mut collector = Collector::new();
    let shared = collector.shared.clone();
    let mut ui = {
        let mut sh = shared.lock().unwrap();
        Ui::new(&mut sh, 1000)
    };
    let (mut t_upd, mut t_draw) = (0.0, 0.0);
    let mut buf = Buffer::new(w, h, true);
    let mut nprocs = 0;
    for _ in 0..frames {
        std::thread::sleep(Duration::from_millis(400));
        let t0 = Instant::now();
        collector.update();
        let t1 = Instant::now();
        buf = Buffer::new(w, h, ui.cfg.b("rounded"));
        {
            let sh = shared.lock().unwrap();
            ui.draw(&mut buf, &sh);
            nprocs = sh.procs.len();
        }
        render_diff(&buf, None);
        let t2 = Instant::now();
        t_upd += (t1 - t0).as_secs_f64();
        t_draw += (t2 - t1).as_secs_f64();
    }
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{}", buf.plain());
    let _ = writeln!(out, "\nupdate: {:.1} ms   draw+render: {:.1} ms   procs: {}",
                     t_upd / frames as f64 * 1000.0, t_draw / frames as f64 * 1000.0, nprocs);
    0
}

fn usage() -> ! {
    attach_parent_console();
    println!("usage: wtop [-i MS] [--snapshot WxH] [-v]\n\n\
              btop-style resource monitor for Windows\n\n\
              options:\n  \
              -i, --interval MS  update interval in milliseconds (default 1000)\n  \
              --snapshot WxH     render one frame as plain text and exit (for testing)\n  \
              -v, --version      show the version and exit\n  \
              -h, --help         show this help and exit");
    std::process::exit(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut interval: Option<i64> = None;
    let mut snap: Option<(i32, i32)> = None;
    let mut i = 0;
    let bad = |msg: &str| -> ! {
        attach_parent_console();
        eprintln!("wtop: {msg}");
        std::process::exit(2)
    };
    while i < args.len() {
        let a = args[i].as_str();
        let mut value = |name: &str| -> String {
            if let Some((_, v)) = a.split_once('=') {
                return v.to_string();
            }
            i += 1;
            args.get(i).cloned().unwrap_or_else(|| bad(&format!("{name} needs a value")))
        };
        match a.split('=').next().unwrap_or("") {
            "-i" | "--interval" => {
                interval = Some(value("--interval").parse().unwrap_or_else(|_| bad("interval must be a number")))
            }
            "--snapshot" => {
                let v = value("--snapshot").to_lowercase();
                let p: Vec<i32> = v.split('x').filter_map(|s| s.parse().ok()).collect();
                if p.len() != 2 {
                    bad("snapshot size must look like 120x40");
                }
                snap = Some((p[0], p[1]));
            }
            "-v" | "--version" => {
                attach_parent_console();
                println!("wtop {VERSION}");
                return;
            }
            "-h" | "--help" | "/?" => usage(),
            _ => bad(&format!("unknown argument {a}")),
        }
        i += 1;
    }
    let code = if let Some((w, h)) = snap {
        attach_parent_console();
        snapshot(w, h, 3)
    } else {
        gui::run_gui(interval.unwrap_or(1000).clamp(100, 10000), interval.is_some())
    };
    std::process::exit(code);
}
