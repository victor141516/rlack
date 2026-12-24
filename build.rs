fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app/rlack.ico");
    // Where macOS has Swift's libraries, which capturing the screen uses.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
    // Embeds the icon Explorer and the taskbar show for rlack.exe. The
    // resource compiler is only there on a Windows host, building for Windows.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/app/rlack.ico")
            .compile()
            .expect("embedding the Windows icon");
    }
}
