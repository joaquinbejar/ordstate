//! Emits versioned SONAME / install_name linker flags for `libordstate`.

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Matches `ORDSTATE_ABI_VERSION_MAJOR` in `src/lib.rs` and `docs/abi.md`.
    let major = 1u32;

    if target_os == "linux" {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname,libordstate.so.{major}");
    } else if target_os == "macos" {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libordstate.{major}.dylib");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
