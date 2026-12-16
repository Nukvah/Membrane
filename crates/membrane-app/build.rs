fn main() {
    // Embeds ui/dist (built by `npm run build` in ui/) and, on Windows, the icon Explorer,
    // the taskbar and shortcuts show for membrane.exe, with the version.
    if !std::path::Path::new("ui/dist/index.html").exists() {
        panic!("the window isn't built: run `npm ci && npm run build` in crates/membrane-app/ui");
    }
    println!("cargo:rerun-if-changed=ui/dist");
    tauri_build::build();
}
