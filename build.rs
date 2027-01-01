//! Embeds the app icon and version info in the Windows program.

fn main() {
    // Windows: embed the app icon as icon resource 1, which GPUI loads for the
    // window and taskbar, and which Explorer shows for the .exe.
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "TidyDeps");
        res.set("FileDescription", "TidyDeps");
        res.set("CompanyName", "TidyDeps");
        res.set("LegalCopyright", "© 2026 TidyDeps");
        res.set("OriginalFilename", "TidyDeps.exe");
        res.set("InternalName", "TidyDeps");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the Windows icon: {e}");
        }
    }
}
