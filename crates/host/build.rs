use std::{env, path::PathBuf, process::Command};
fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "crates/logic",
        "crates/protocol",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let ok = Command::new(env::var_os("CARGO").unwrap())
        .current_dir(&root)
        .args([
            "build",
            "--release",
            "--locked",
            "--offline",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            "logic",
            "--target-dir",
        ])
        .arg(&out)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .status()
        .expect("run cargo for guest");
    assert!(
        ok.success(),
        "building embedded logic failed. Install the wasm32-unknown-unknown target and run cargo fetch --locked"
    );
}
