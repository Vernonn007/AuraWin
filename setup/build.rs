// The icon, the file details, and where the built app is (it goes inside the installer).
fn main() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
    println!("cargo:rerun-if-env-changed=AURAWIN_EXE");
    let exe = std::env::var("AURAWIN_EXE").map(Into::into).unwrap_or_else(|_| root.join("target/release/aurawin.exe"));
    if !exe.exists() {
        panic!("build the app first: cargo build --release -p aurawin ({} is missing)", exe.display());
    }
    println!("cargo:rerun-if-changed={}", exe.display());
    println!("cargo:rustc-env=AURAWIN_EXE={}", exe.canonicalize().unwrap().display().to_string().trim_start_matches(r"\\?\"));
    let mut r = winresource::WindowsResource::new();
    r.set_icon(root.join("assets/AuraWin.ico").to_str().unwrap());
    r.set("FileDescription", "AuraWin Setup").set("ProductName", "AuraWin");
    // says that no administrator rights are needed; without it Windows guesses from the name "Setup" and asks
    r.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo></assembly>"#);
    if std::env::var("HOST").is_ok_and(|h| !h.contains("windows")) {
        r.set_windres_path("x86_64-w64-mingw32-windres").set_ar_path("x86_64-w64-mingw32-ar");
    }
    if let Err(e) = r.compile() {
        println!("cargo:warning=no icon: {e}");
    }
}
