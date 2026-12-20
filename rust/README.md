# wtop (Rust)

A btop-style standalone desktop resource monitor for Windows: CPU, memory, disks, network, GPUs and processes, drawn with braille graphs and truecolor in its own native Win32 window (no command-line terminal). This is a port of the Python version in [../python](../python), with the same look, keys and options, built as one small exe with no dependencies.

## Python vs Rust

Measured on the same machine (Ryzen 9 6900HX, about 300 processes):

| | Python (`python\dist\wtop.exe`) | Rust (`rust\dist\wtop.exe`) |
| --- | --- | --- |
| File size | 7.7 MB | 0.5 MB |
| Memory (private) | about 44 MB | about 9 MB |
| CPU at the default 1000 ms interval | about 2% of one core | about 0.6% |
| CPU at 100 ms | about 15% | about 6.5% |
| Startup | about 1.5 s (unpacks Python to a temp folder) | instant |

## Install

Run `dist\wtop-setup-1.0.0.exe`. It installs wtop for your user only (no admin prompt) into `%LOCALAPPDATA%\Programs\wtop` and:

- adds a **wtop** entry to the Start menu (and optionally the desktop),
- adds wtop to your `PATH`, so typing `wtop` launches the standalone window from anywhere,
- appears in **Settings → Apps**, where you can uninstall it. Uninstalling keeps your settings in `%APPDATA%\wtop`.

Windows may show a SmartScreen warning the first time ("Windows protected your PC"), because the installer isn't code-signed. Click **More info → Run anyway**.

## Build

You need [Rust](https://rustup.rs) and the Visual Studio 2022 Build Tools with the **Desktop development with C++** workload.

```
build.cmd
```

This builds `dist\wtop.exe`, with the icon and version info embedded. It links the C runtime statically, so the exe runs on any 64-bit Windows 10/11 PC without installing anything; you can also just copy it somewhere on your `PATH`.

To build the installer as well, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`) and run:

```
installer.cmd
```

This builds `dist\wtop.exe` and then `dist\wtop-setup-<version>.exe`, taking the version from `Cargo.toml`. The installer script is `installer\wtop.iss`.

The icon is drawn by `..\assets\make_icon.py` (standard library only), which writes `wtop.ico` and a 256 px `wtop.png`. Re-run it after changing the design.

Options: `-i 500` sets the update interval in ms. `--snapshot 120x40` prints one frame as plain text plus timings (attaching to a parent console when run from a terminal), which is handy for testing. Use `Ctrl`+`+` / `-` / `0` (or `Ctrl`+wheel) to zoom the window font size.

## Keys and options

The same as the Python version: see [../python/README.md](../python/README.md), or press **h** inside the app. Settings are stored in `%APPDATA%\wtop\wtop.json`, the same file the Python version uses.

## Differences from the Python version

- **Standalone GUI window**: opens in its own native Win32/GDI window with zero console or terminal prompt, rendering box borders, meters and braille graphs geometrically.
- **GPU temperature** comes from the Windows graphics kernel (the same source Task Manager uses), so it works for AMD and Intel cards as well as NVIDIA. `nvml.dll` is loaded only if the driver doesn't report a temperature, because loading it costs about 20 MB and a second of CPU.
- **LibreHardwareMonitor temperatures** are read straight from WMI on a background thread instead of through a PowerShell process that stays running.
- **Load average** is computed from the number of threads that are running or ready to run, which is what a Unix load average measures. psutil estimates it from the processor queue length instead.
- **CPU frequency** is the live clock speed (base speed × "% Processor Performance", as in Task Manager), not the fixed value psutil reports.
- **Process priority** in the details panel is shown as a name (normal, high, ...).
- **GPU usage counters** are refreshed at most once a second, even at faster update intervals, because they have one instance per process and engine and are expensive to read.

## Code layout

| File | Contents |
| --- | --- |
| `src/main.rs` | arguments, console attach for CLI flags, `--snapshot` |
| `src/gui.rs` | native Win32 GUI window, DPI/font zoom, GDI cell & vector renderer |
| `src/stats.rs` | data collection (CPU, memory, disks, network, processes, GPU usage) |
| `src/sensors.rs` | GPU adapters (DXGI), GPU temperature (D3DKMT, NVML), CPU temperatures (HWiNFO, Core Temp, LibreHardwareMonitor) |
| `src/ui.rs` | UI state, keys and mouse, drawing every box and overlay |
| `src/draw.rs` | cell buffer, diff rendering, graphs, meters, text helpers |
| `src/config.rs` | settings, option definitions, `wtop.json` |
| `src/win.rs` | hand-written Windows API bindings |
| `src/theme.rs`, `src/json.rs`, `src/input.rs` | themes, a tiny JSON reader/writer, key & mouse event types |
| `build.rs` | embeds the icon and version info with `rc.exe` |
| `installer/wtop.iss` | Inno Setup installer script |

CPU temperature setup: run LibreHardwareMonitor as administrator and keep it running with its WMI provider enabled. wtop automatically reconnects to its sensor provider. On AMD Ryzen, Core (Tctl/Tdie) is displayed as the CPU package temperature; it is not copied to individual cores. Zero or unavailable readings are ignored. If no valid temperature appears in LibreHardwareMonitor itself, its hardware access must be working before wtop can display a value.

