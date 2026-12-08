#![forbid(unsafe_code)]

/// Starts the application.
pub fn run() {
    if let Err(error) = tauri::Builder::default().run(tauri::generate_context!()) {
        eprintln!("failed to start the application: {error}");
        std::process::exit(1);
    }
}
