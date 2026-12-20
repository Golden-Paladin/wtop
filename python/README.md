# wtop

A btop-style terminal resource monitor for Windows: CPU, memory, disks, network and processes, drawn with braille graphs and truecolor.

## Run

```
wtop.cmd
```

The first run creates `.venv` and installs `psutil`. After that it starts right away. Add this folder to `PATH` to run `wtop` from anywhere.

Options: `-i 500` sets the update interval in ms. `--snapshot 120x40` prints one frame as plain text, which is handy for testing.

Use **Windows Terminal** with a font that has braille glyphs, such as Cascadia Mono. The old conhost window with Consolas shows the graphs as boxes.

## Standalone exe

`build.cmd` builds `dist\wtop.exe`, a single 7 MB file that runs on any 64-bit Windows 10/11 PC without Python. Copy it to a folder on your `PATH` to run `wtop` from any terminal. Settings stay in `%APPDATA%\wtop\wtop.json`, shared with the script version.

## Keys

| Key | Action |
| --- | --- |
| ↑ ↓ PgUp PgDn Home End | select process |
| ← → | change sort column |
| r | reverse sort |
| t | tree view |
| f or / | filter by name, pid or user |
| Enter | process details panel |
| k | terminate selected process (asks first) |
| n / N | cycle network interface |
| + / - | faster / slower updates |
| 1 2 3 4 5 | show / hide the cpu, mem, net, proc, gpu boxes |
| mouse | wheel scrolls the process list, click selects a row (click again for details), click a column header to sort |
| h or ? | help |
| m or Esc | main menu: Options, Help, Quit |
| o | options |
| q | quit |

## GPU and temperatures

The gpu box (toggle with 5) shows each graphics card with a usage graph, a usage meter, VRAM used / total, and temperature. Built-in (integrated) graphics, recognised by having less than 1 GiB of dedicated VRAM, get a narrow column with just the numbers and no graph. When the gpu box is hidden, a compact line per card appears at the bottom of the cpu box instead. Usage comes from the same `GPU Engine` performance counters Task Manager uses, so it works for NVIDIA, AMD and Intel without extra software. GPU temperature is shown for NVIDIA cards (through `nvml.dll`, installed with the driver).

CPU temperature comes from the best source available (preferring any running monitor that reports per-core sensors):

1. **HWiNFO** (shared memory enabled in HWiNFO settings): package temperature, plus per-core temperatures (including hybrid P-core / E-core layouts) when reported by the CPU.
2. **LibreHardwareMonitor** (or **OpenHardwareMonitor**) over WMI: package temperature, plus per-core temperatures on CPUs that report them. Run it as administrator so it can read the sensors. (In the Rust version, wtop also reconnects automatically if started before LibreHardwareMonitor.)
3. **Core Temp** (shared memory): per-core temperatures (and package max) when running.
4. Otherwise the **ACPI thermal zone**, which needs no admin rights. It is a single temperature and on most laptops follows the CPU, but what it measures is up to the manufacturer.

Note: On CPUs that only expose a package/die sensor (such as many AMD Ryzen models reporting `Tctl/Tdie`), only the package temperature is shown because hardware per-core diodes are not exposed. If HWiNFO or Core Temp is running as administrator and denies shared-memory access to unelevated processes, run wtop as administrator as well.

## Performance

Data is collected on a background thread, so keys, scrolling and menus respond immediately (about 2 ms from key press to screen) no matter what the update interval is. Each update costs about 15 ms of CPU, so the default 1000 ms interval uses around 2% of one core; 100 ms uses around 15%.

## Options

Press **m** (or **Esc**) for the main menu and pick **Options**, or press **o** directly. Settings are grouped in tabs:

| Tab | Settings |
| --- | --- |
| general | color theme (Default, Nord, Gruvbox, Dracula, Monochrome), update interval, rounded corners, clock, which boxes are shown (cpu, mem, net, proc, gpu) |
| cpu | GPU usage, temperatures, °C / °F, per-core graphs, frequency, battery, uptime, load average |
| mem | swap, disks, disk IO |
| net | interface, shared scale for up/down, stats beside the graphs |
| proc | sort column, reverse, tree view, cpu% per core, confirm before kill |

In the options screen: ↑ ↓ select, ← → change the value, Enter toggles or (for numbers) lets you type one, Tab / Shift+Tab or PgUp / PgDn switch tabs, Esc closes. The mouse works too: click a tab, click ‹ › to change a value.

Changes apply immediately and are saved to `%APPDATA%\wtop\wtop.json` (settings from the old `btop-win` folder are picked up automatically). An `-i` given on the command line overrides the saved interval.

To terminate system processes, or to see the user of processes run by other accounts, run the terminal as administrator.
