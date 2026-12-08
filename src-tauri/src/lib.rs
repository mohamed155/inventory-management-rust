#![forbid(unsafe_code)]

use tauri::Manager;

pub mod db;
pub mod error;
pub mod startup;
pub mod time;

/// Builds the typed IPC exporter and command handler.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new().commands(tauri_specta::collect_commands![])
}

/// Starts the application.
pub fn run() {
    let builder = specta_builder();
    #[cfg(debug_assertions)]
    if let Err(error) = builder.export(
        specta_typescript::Typescript::default(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../src/lib/bindings.ts"),
    ) {
        eprintln!("failed to export TypeScript bindings: {error}");
    }

    let app_builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(main) = app.get_webview_window("main") {
                if matches!(main.is_minimized(), Ok(true)) {
                    let _ = main.unminimize();
                }
                let _ = main.show();
                let _ = main.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(builder.invoke_handler())
        .setup(|app| {
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("inventory-startup".to_owned())
                .spawn(move || startup::launch_startup(handle))?;
            Ok(())
        });

    if let Err(error) = app_builder.run(tauri::generate_context!()) {
        eprintln!("failed to start the application: {error}");
        std::process::exit(1);
    }
}
