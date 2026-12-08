use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(entries) = fs::read_dir(kits_bin) {
        let mut candidates: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        candidates.sort();
        if let Some(best) = candidates.pop() {
            return Some(best);
        }
    }
    Some(PathBuf::from("rc.exe"))
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/kori.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico_raw = manifest_dir.join("..").join("..").join("assets").join("kori.ico");
    if !ico_raw.is_file() {
        panic!("Missing icon file: {}", ico_raw.display());
    }
    let ico_canon = fs::canonicalize(&ico_raw).unwrap_or(ico_raw);
    let ico_str = ico_canon.to_string_lossy();
    let ico_clean = ico_str.strip_prefix(r"\\?\").unwrap_or(&ico_str).replace('\\', "/");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("kori.rc");
    let res_path = out_dir.join("kori.res");

    let rc_content = format!("1 ICON \"{ico_clean}\"\n");
    fs::write(&rc_path, rc_content).expect("write kori.rc");

    let rc_exe = find_rc_exe().expect("locate rc.exe");
    let status = Command::new(&rc_exe)
        .args([
            "/nologo",
            "/fo",
            &res_path.to_string_lossy(),
            &rc_path.to_string_lossy(),
        ])
        .status()
        .unwrap_or_else(|e| panic!("Failed to launch {}: {e}", rc_exe.display()));

    if !status.success() {
        panic!("rc.exe failed with status {status}");
    }

    println!("cargo:rustc-link-arg-bin=kori={}", res_path.display());
}
