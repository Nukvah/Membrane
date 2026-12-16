//! The main window with placeholder data in a Tauri web view, to compare memory and smoothness
//! with the Slint and iced builds. MEMBRANE_PROTO_SCROLL=1 scrolls the list up and down at a
//! fixed 750 px/s (the same as the Slint build); MEMBRANE_PROTO_SECONDS=N quits after N seconds.

use tauri::{WebviewUrl, WebviewWindowBuilder};

fn main() {
    let scroll = std::env::var_os("MEMBRANE_PROTO_SCROLL").is_some();
    let seconds: Option<u64> = std::env::var("MEMBRANE_PROTO_SECONDS").ok().and_then(|s| s.parse().ok());
    tauri::Builder::default()
        .setup(move |app| {
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Membrane (Tauri prototype)")
                .inner_size(1280.0, 800.0)
                .initialization_script(format!("window.PROTO_SCROLL = {scroll};"))
                .build()?;
            if let Some(s) = seconds {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(s));
                    handle.exit(0);
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("tauri app");
}
