// Puts the icon and version details into the exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/snazzyshell.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // Resource number 1, which the windows load with `theme::app_icon`.
        res.set_icon_with_id("assets/snazzyshell.ico", "1");
        res.set("ProductName", "SnazzyShell");
        res.set("FileDescription", "SnazzyShell retro desktop shell");
        res.set("CompanyName", "SnazzySoft");
        res.compile().expect("exe resources");
    }
}
