//! Puts the app's icon and version in the program (Explorer, the taskbar,
//! and Task Manager read them there).

fn main() {
    println!("cargo:rerun-if-changed=assets/app/espalier.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    // GPUI gives its windows the icon with the ID 1.
    resource.set_icon_with_id("assets/app/espalier.ico", "1");
    resource.set("ProductName", "Espalier");
    resource.set("FileDescription", "Espalier");
    resource.set("OriginalFilename", "espalier.exe");
    if let Err(error) = resource.compile() {
        panic!("couldn't compile the app's resources: {error}");
    }
}
