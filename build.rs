// Gives the Windows .exe its icon. Does nothing on other systems.
fn main() {
    println!("cargo:rerun-if-changed=assets/brand/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/brand/icon.ico");
        resource.compile().expect("embedding the Windows icon");
    }
}
