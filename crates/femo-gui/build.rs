//! Embeds the icon and file details into FEMO.exe (Windows builds only).

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/femo.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon/femo.ico")
            .set("ProductName", "FEMO")
            .set("FileDescription", "FEMO - Frontend Media Optimizer")
            .set("LegalCopyright", "MIT License, FEMO contributors");
        if let Err(e) = res.compile() {
            panic!("could not embed the FEMO icon: {e}");
        }
    }
}
