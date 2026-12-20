# wtop

A btop-style terminal resource monitor for Windows, in two versions with the same look, keys and options:

| Folder | Version | Best for |
| --- | --- | --- |
| [rust/](rust/) | Rust, no dependencies | everyday use: standalone native Windows app (no terminal window), small single exe, low memory, instant start |
| [python/](python/) | Python + psutil | hacking on it quickly; the original version |

Both read and write the same settings file, `%APPDATA%\wtop\wtop.json`, so you can switch between them freely. See the README in each folder for build and run instructions.

**To install wtop as an app** (Start menu, `PATH`, Windows Terminal profile, uninstaller), run `rust\dist\wtop-setup-1.0.0.exe`, or build it with `rust\installer.cmd`.

The icon lives in [assets/](assets/), drawn by `make_icon.py`; both versions embed it.
