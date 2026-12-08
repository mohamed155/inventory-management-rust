#![forbid(unsafe_code)]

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

    if let Err(error) = tauri::Builder::default()
        .invoke_handler(builder.invoke_handler())
        .run(tauri::generate_context!())
    {
        eprintln!("failed to start the application: {error}");
        std::process::exit(1);
    }
}
