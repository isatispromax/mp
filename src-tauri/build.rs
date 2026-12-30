use std::hash::{Hash, Hasher};

fn main() {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    for path in [
        "Cargo.toml",
        "src/helper.rs",
        "src/winhelper.rs",
        "src/winproxy.rs",
        "src/platform.rs",
        "src/sysproxy.rs",
        "src/model.rs",
        "src/config.rs",
        "src/storage.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
        if let Ok(bytes) = std::fs::read(path) {
            bytes.hash(&mut hasher);
        }
    }
    println!(
        "cargo:rustc-env=MP_HELPER_BUILD={:016x}",
        hasher.finish()
    );
    tauri_build::build()
}
