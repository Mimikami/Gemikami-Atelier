use std::env;
use std::path::PathBuf;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let lib_dir = if arch == "x86" {
        manifest_dir.join("../../native/build-x86")
    } else {
        manifest_dir.join("../../native/build-x64")
    };

    if lib_dir.join("minhook.lib").is_file() {
        println!("cargo:rustc-link-search=native={}", lib_dir.display());
        println!("cargo:rustc-link-lib=static=minhook");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
