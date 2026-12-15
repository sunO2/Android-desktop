fn main() {
    // Expose the Rust target triple to `lib.rs` so runtime sidecar discovery can
    // look for `binaries/player-<triple>` without pulling in another dependency.
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=ANDROID_DESKTOP_TARGET_TRIPLE={target}");

    tauri_build::build()
}
