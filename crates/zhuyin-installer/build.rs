use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    // Embed Windows UAC requireAdministrator manifest directly into the single-file setup EXE
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("icon")
        .join("swiftbopo.ico");

    println!("cargo:rerun-if-changed={}", ico_path.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && ico_path.exists() {
        embed_icon(&ico_path);
    }

    let payload = std::env::var("ZHUYIN_PAYLOAD_ZIP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            manifest_dir
                .join("..")
                .join("..")
                .join("target")
                .join("installer_payload.zip")
        });

    println!("cargo:rerun-if-changed={}", payload.display());
    println!("cargo:rerun-if-env-changed=ZHUYIN_PAYLOAD_ZIP");
    println!(
        "cargo:rustc-env=ZHUYIN_PAYLOAD_ZIP_RESOLVED={}",
        payload.display()
    );
}

fn embed_icon(ico_path: &Path) {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR not set"));
    let rc_path = out_dir.join("app_icon.rc");
    let res_path = out_dir.join("app_icon.res");

    let ico_canon = ico_path.canonicalize().unwrap_or_else(|_| ico_path.to_path_buf());
    let ico_str = ico_canon
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");

    std::fs::write(&rc_path, format!("1 ICON \"{ico_str}\"\n"))
        .expect("failed to write app_icon.rc");

    let rc_exe = find_rc_exe().expect("Windows SDK rc.exe not found");
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("failed to execute rc.exe");

    assert!(status.success(), "rc.exe failed to compile app_icon.rc");
    println!("cargo:rustc-link-arg={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(kits_root)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path().join("x64").join("rc.exe")))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    candidates.pop()
}
