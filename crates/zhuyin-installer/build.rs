use std::path::PathBuf;

fn main() {
    // Embed Windows UAC requireAdministrator manifest directly into the single-file setup EXE
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'");

    let payload = std::env::var("ZHUYIN_PAYLOAD_ZIP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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
