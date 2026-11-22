//! Puts Pado's icon and version into the Windows executable. The icon takes resource id 1, the one
//! gpui loads for the window and the taskbar; the version is the workspace's, as the installer's is.
fn main() {
    println!("cargo:rerun-if-changed=assets/pado.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/pado.ico")
        .set("ProductName", "Pado")
        .set("FileDescription", "Pado")
        .set("OriginalFilename", "pado.exe")
        .set("LegalCopyright", "Copyright (c) 2026 김세진 (WRL-SPR). MIT License");
    if let Err(error) = res.compile() {
        panic!("could not embed the icon and version: {error}");
    }
}
