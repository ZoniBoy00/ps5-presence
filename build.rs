fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "PS5 Presence")
        .set("FileDescription", "PS5 Presence")
        .compile()
        .expect("embedding the icon failed");
}
