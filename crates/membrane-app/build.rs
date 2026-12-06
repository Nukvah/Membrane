fn main() {
    // Fluent explicitly: Tokens reads its palette to tell a dark system apart.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("compiling ui/app.slint");

    // Windows: the icon Explorer, the taskbar and shortcuts show for membrane.exe.
    println!("cargo:rerun-if-changed=data/icon/membrane.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("data/icon/membrane.ico");
        res.set("ProductName", "Membrane");
        res.set("FileDescription", "Membrane");
        res.compile().expect("embedding the Windows icon");
    }
}
