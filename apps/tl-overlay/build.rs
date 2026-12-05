//! Embed the program icon and version info (Windows only).

fn main() {
    println!("cargo:rerun-if-changed=../../installer/app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../installer/app.ico")
            .set("FileDescription", "Telemetry overlay")
            .set("ProductName", "Telemetry Logger");
        if let Err(e) = res.compile() {
            // A missing resource compiler only costs the icon, not the build.
            println!("cargo:warning=no icon embedded: {e}");
        }
    }
}
