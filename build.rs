fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app/rlack.ico");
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
