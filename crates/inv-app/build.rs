//! Embeds the app icon (the same one as the original Invoicing App) and version info into the
//! exe, so Explorer, shortcuts and the taskbar show it.
fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo.ico")
            .set("ProductName", "DN Invoicing")
            .set("FileDescription", "DN Invoicing")
            .set("CompanyName", "Swannie")
            .set("LegalCopyright", "Swannie");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Could not embed the app icon: {e}");
        }
    }
}
