fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint build failed");

    // Icon and details of the executable, shown by the Explorer and the Task Manager.
    println!("cargo:rerun-if-changed=assets/glose.ico");
    winresource::WindowsResource::new()
        .set_icon_with_id("assets/glose.ico", "1") // also used by `src/tray.rs`
        .set("ProductName", "Glose")
        .set("FileDescription", "Glose")
        .set("OriginalFilename", "Glose.exe")
        .set("LegalCopyright", "MIT license")
        .compile()
        .expect("Windows resources failed");
}
