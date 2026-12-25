// The icon and the details Windows shows for the file. Without the tools for it the app is built without them.
fn main() {
    println!("cargo:rerun-if-changed=assets/AuraWin.ico");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/AuraWin.ico");
    r.set("FileDescription", "AuraWin").set("ProductName", "AuraWin");
    if std::env::var("HOST").is_ok_and(|h| !h.contains("windows")) {
        r.set_windres_path("x86_64-w64-mingw32-windres").set_ar_path("x86_64-w64-mingw32-ar");
    }
    if let Err(e) = r.compile() {
        println!("cargo:warning=no icon: {e}");
    }
}
