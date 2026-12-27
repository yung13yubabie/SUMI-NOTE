fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // Cross-compiling from Linux: use the MinGW resource compiler.
        if cfg!(not(windows)) {
            res.set_toolkit_path("/usr/bin");
            res.set_windres_path("x86_64-w64-mingw32-windres");
            res.set_ar_path("x86_64-w64-mingw32-ar");
        }
        res.set_icon("assets/icon.ico");
        res.set("FileDescription", "SumiNotes 墨記");
        res.set("ProductName", "SumiNotes 墨記");
        res.set("CompanyName", "");
        res.set_language(0x0404); // zh-TW
        res.set_manifest_file("assets/app.manifest");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed Windows resources: {e}");
        }
    }
}
