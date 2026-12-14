//! Embeds the FreeBV icon in `freebv.exe`, so Explorer, the taskbar and
//! shortcuts show it. Only does anything when building for Windows.

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/windows/freebv.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../packaging/windows/freebv.ico");
    res.set("ProductName", "FreeBV");
    res.set("FileDescription", "FreeBV boardview viewer");
    if let Err(e) = res.compile() {
        // A missing resource compiler should not stop the build: the exe
        // just keeps the default icon.
        println!("cargo:warning=could not embed the Windows icon: {e}");
    }
}
