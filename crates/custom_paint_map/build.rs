#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

//! Precompiles `src/map.hlsl` for the Direct3D 11 painter, as gpui_d3d11 does
//! its own shaders: with the Windows SDK's `fxc.exe`, into `OUT_DIR`, where
//! `include_bytes!` embeds the bytecode. Hosts without `fxc.exe` (cross
//! `cargo check`) get empty placeholders, which cannot create shaders.

use std::{env, path::PathBuf};

/// (entry point, profile, output file)
const STAGES: [(&str, &str, &str); 2] = [
    ("map_vertex", "vs_4_1", "map_vs.cso"),
    ("map_fragment", "ps_4_1", "map_ps.cso"),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/map.hlsl");
    println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");

    if env::var("CARGO_CFG_TARGET_OS").map_or(true, |os| os != "windows") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    #[cfg(windows)]
    fxc::compile(&out_dir);

    #[cfg(not(windows))]
    for (_, _, file) in STAGES {
        std::fs::write(out_dir.join(file), []).unwrap();
    }
}

#[cfg(windows)]
mod fxc {
    use std::{
        path::{Path, PathBuf},
        process::Command,
    };

    pub fn compile(out_dir: &Path) {
        let source =
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/map.hlsl");
        let optimization: &[&str] = if std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some() {
            &["/Od", "/Zi"]
        } else {
            &["/O3"]
        };
        let fxc = find_fxc();
        for (entry_point, profile, file) in super::STAGES {
            let output = Command::new(&fxc)
                .args(["/nologo", "/T", profile, "/E", entry_point, "/Fo"])
                .arg(out_dir.join(file))
                .args(optimization)
                .arg(&source)
                .output()
                .unwrap_or_else(|e| panic!("running {}: {e}", fxc.display()));
            if !output.status.success() {
                panic!(
                    "fxc failed for {entry_point}:\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }
    }

    /// `GPUI_FXC_PATH`, as for gpui_d3d11, or the Windows SDK's `fxc.exe`.
    fn find_fxc() -> PathBuf {
        if let Ok(path) = std::env::var("GPUI_FXC_PATH")
            && Path::new(&path).exists()
        {
            return PathBuf::from(path);
        }
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let sdk = find_msvc_tools::find_windows_sdk(&arch).expect("Failed to find the Windows SDK");
        sdk.path()
            .map(|directory| directory.join("fxc.exe"))
            .find(|path| path.is_file())
            .expect("Failed to find fxc.exe in the Windows SDK. Set GPUI_FXC_PATH.")
    }
}
