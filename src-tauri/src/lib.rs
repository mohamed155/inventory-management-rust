#![forbid(unsafe_code)]

pub mod db;
pub mod error;
pub mod inventories;
pub mod shell;
pub mod startup;
pub mod time;
pub mod users;

/// Builds the typed IPC exporter and command handler.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new().commands(tauri_specta::collect_commands![
        users::commands::sign_in,
        users::commands::get_users_count,
        users::commands::get_user_by_id,
        users::commands::get_user_by_username,
        users::commands::create_user,
        users::commands::get_users,
        users::commands::update_user,
        users::commands::delete_user,
        inventories::commands::get_all_inventories,
        inventories::commands::create_inventory,
        inventories::commands::get_inventory_by_id,
        inventories::commands::get_inventories_count,
        inventories::commands::update_inventory,
        inventories::commands::delete_inventory,
        shell::platform,
        shell::is_maximized,
        shell::restore_window,
    ])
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
        .manage(shell::MaximizedState::default())
        .invoke_handler(builder.invoke_handler())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Resized(_)) {
                shell::handle_resize(window);
            }
        })
        .run(tauri::generate_context!())
    {
        eprintln!("failed to start the application: {error}");
        std::process::exit(1);
    }
}
