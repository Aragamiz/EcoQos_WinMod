//! Build script: embeds application icon and version information.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/ecoqos_winmod.rc");
    println!("cargo:rerun-if-changed=assets/ecoqos_winmod.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    let manifest = Path::new("assets/ecoqos_winmod.rc");
    if !manifest.exists() {
        return;
    }

    let Some(windres) = find_windres() else {
        println!("cargo:warning=windres not found; the executable keeps the default icon");
        return;
    };

    let Some(out_dir) = std::env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let object = out_dir.join("ecoqos_winmod.res");
    let version_rc = out_dir.join("ecoqos_winmod_version.rc");
    if let Err(error) = std::fs::write(&version_rc, version_block()) {
        println!("cargo:warning=could not write the version block ({error})");
        return;
    }

    let result = Command::new(&windres)
        .arg("--input-format=rc")
        .arg("--output-format=coff")
        .arg(format!("--include-dir={}", assets_dir().display()))
        .arg(format!("--include-dir={}", out_dir.display()))
        .arg("-i")
        .arg(manifest)
        .arg("-o")
        .arg(&object)
        .output();

    match result {
        Ok(output) if output.status.success() => {
            println!("cargo:rustc-link-arg={}", object.display());
        }
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr);
            println!(
                "cargo:warning=windres failed ({})",
                message.trim().lines().next().unwrap_or("no output")
            );
        }
        Err(error) => {
            println!("cargo:warning=could not run windres ({error})");
        }
    }
}

fn assets_dir() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("assets")
}

fn version_defines() -> (String, String) {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let mut parts: Vec<String> = version
        .split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    while parts.len() < 4 {
        parts.push("0".to_string());
    }
    parts.truncate(4);
    (parts.join(","), format!("\"{}\\0\"", parts.join(".")))
}

fn version_block() -> String {
    let (comma, dotted) = version_defines();
    const TEMPLATE: &str = r#"VS_VERSION_INFO VERSIONINFO
FILEVERSION     @COMMA@
PRODUCTVERSION  @COMMA@
FILEFLAGSMASK   VS_FFI_FILEFLAGSMASK
FILEFLAGS       0x0L
FILEOS          VOS_NT_WINDOWS32
FILETYPE        VFT_APP
FILESUBTYPE     VFT2_UNKNOWN
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "FileDescription", "EcoQoS WinMod\0"
            VALUE "FileVersion",     @DOTTED@
            VALUE "InternalName",    "ecoqos_winmod\0"
            VALUE "OriginalFilename","ecoqos_winmod.exe\0"
            VALUE "ProductName",     "EcoQoS WinMod\0"
            VALUE "ProductVersion",  @DOTTED@
            VALUE "Comments",        "Universal Windows hybrid-core scheduler and display switcher\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#;
    TEMPLATE
        .replace("@COMMA@", &comma)
        .replace("@DOTTED@", &dotted)
}

fn find_windres() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    let root = std::env::current_dir().ok()?;
    candidates.push(root.join("build/toolchain/mingw64/bin/windres.exe"));
    candidates.push(root.join("build/toolchain/mingw64/x86_64-w64-mingw32/bin/windres.exe"));
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            candidates.push(directory.join("windres.exe"));
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}
