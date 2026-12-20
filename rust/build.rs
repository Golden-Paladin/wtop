//! Embeds the icon and version info (shown in Explorer, the taskbar and Task Manager) into wtop.exe.
//! Uses rc.exe from the Windows SDK, which comes with the Visual Studio C++ Build Tools.
//! If rc.exe can't be found, the exe still builds, just without an icon.

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = std::env::var_os("RC") {
        return Some(PathBuf::from(rc));
    }
    let host = match std::env::var("HOST").unwrap_or_default() {
        h if h.starts_with("aarch64") => "arm64",
        h if h.starts_with("i686") => "x86",
        _ => "x64",
    };
    let roots = [std::env::var("ProgramFiles(x86)").ok(), std::env::var("ProgramFiles").ok()];
    let mut found: Vec<PathBuf> = Vec::new();
    for root in roots.into_iter().flatten() {
        let bin = Path::new(&root).join("Windows Kits").join("10").join("bin");
        if let Ok(dirs) = std::fs::read_dir(&bin) {
            for d in dirs.flatten() {
                let rc = d.path().join(host).join("rc.exe");
                if rc.is_file() {
                    found.push(rc);
                }
            }
        }
    }
    found.sort(); // version folders sort lexically, close enough: newest last
    found.pop()
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("..").join("assets").join("wtop.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found: building without an icon");
        return;
    };
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<u32> = version.split(|c: char| !c.is_ascii_digit()).filter_map(|s| s.parse().ok()).collect();
    nums.resize(4, 0);
    let commas = format!("{},{},{},{}", nums[0], nums[1], nums[2], nums[3]);
    let icon_path = icon.display().to_string().replace('\\', "/");
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon_path}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "wtop"
      VALUE "FileDescription", "wtop resource monitor"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "wtop"
      VALUE "OriginalFilename", "wtop.exe"
      VALUE "ProductName", "wtop"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_file = out.join("wtop.rc");
    let res_file = out.join("wtop.res");
    std::fs::write(&rc_file, script).unwrap();
    let status = Command::new(&rc).arg("/nologo").arg("/fo").arg(&res_file).arg(&rc_file).status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res_file.display()),
        _ => println!("cargo:warning=rc.exe failed: building without an icon"),
    }
}
