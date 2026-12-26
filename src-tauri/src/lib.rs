#![forbid(unsafe_code)]

use tauri::Manager;

pub mod backup;
pub mod conflicts;
pub mod contacts;
pub mod customers;
pub mod dashboard;
pub mod db;
pub mod error;
pub mod handover;
pub mod inventories;
pub mod ledger;
pub mod products;
pub mod providers;
pub mod purchases;
pub mod reporting;
pub mod sales;
pub mod shell;
pub mod smoke;
pub mod startup;
pub mod sync;
pub mod time;
pub mod updater;
pub mod users;
pub mod win;

/// Builds the typed IPC exporter and command handler.
pub fn specta_builder() -> tauri_specta::Builder<tauri::Wry> {
    tauri_specta::Builder::<tauri::Wry>::new()
        .events(tauri_specta::collect_events![
            updater::UpdateAvailable,
            updater::UpdateDownloaded,
            updater::UpdateError,
            sync::receive::DataChanged,
        ])
        .commands(tauri_specta::collect_commands![
            users::commands::sign_in,
            users::commands::unlock_session,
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
            inventories::commands::adopt_device_currency,
            customers::commands::get_customers_paginated,
            customers::commands::get_customers,
            customers::commands::get_customer_by_id,
            customers::commands::create_customer,
            customers::commands::update_customer,
            customers::commands::delete_customer,
            providers::commands::get_providers_paginated,
            providers::commands::get_providers,
            providers::commands::get_provider_by_id,
            providers::commands::create_provider,
            providers::commands::update_provider,
            providers::commands::delete_provider,
            products::commands::get_product_batches_paginated,
            products::commands::get_product_batches,
            products::commands::get_products,
            products::commands::create_product_batch,
            products::commands::update_product_batch,
            products::commands::delete_product_batch,
            purchases::commands::get_purchases_paginated,
            purchases::commands::create_purchase,
            purchases::commands::update_purchase_with_items,
            purchases::commands::update_purchase,
            purchases::commands::delete_purchase,
            purchases::commands::get_purchase_items,
            purchases::commands::get_provider_purchases,
            sales::commands::get_sales_paginated,
            sales::commands::create_sale,
            sales::commands::update_sale_with_items,
            sales::commands::update_sale,
            sales::commands::delete_sale,
            sales::commands::get_sale_items,
            sales::commands::get_customer_sales,
            ledger::commands::get_batch_history,
            ledger::commands::get_sale_payments,
            ledger::commands::get_purchase_payments,
            ledger::commands::list_data_issues,
            ledger::commands::acknowledge_data_issue,
            dashboard::commands::get_total_sales_amount,
            dashboard::commands::get_total_purchases_amount,
            dashboard::commands::get_total_profit,
            dashboard::commands::get_due_from_customers,
            dashboard::commands::get_due_to_providers,
            dashboard::commands::get_all_overdue_payments,
            dashboard::commands::get_expiring_products,
            dashboard::commands::get_expired_products,
            dashboard::commands::get_low_stock_products,
            dashboard::commands::get_top_upcoming_paying_customers,
            dashboard::commands::get_top_upcoming_paying_providers,
            dashboard::commands::get_monthly_chart_data,
            shell::platform,
            shell::is_maximized,
            shell::restore_window,
            shell::leave_app,
            shell::print_webview,
            startup::startup_status,
            handover::preferences::take_preferences_import,
            handover::preferences::confirm_preferences_import,
            handover::old_app::get_old_app_status,
            handover::old_app::answer_old_app_removal,
            updater::get_update_status,
            updater::download_update,
            updater::install_update,
            backup::commands::export_backup,
            backup::commands::restore_backup,
            backup::commands::get_safety_copy,
            backup::commands::restore_safety_copy,
            backup::commands::delete_safety_copy,
            conflicts::commands::get_conflict_summary,
            conflicts::commands::get_conflict_marks,
            conflicts::commands::list_conflicts,
            conflicts::commands::list_conflict_history,
            conflicts::commands::get_conflict_history,
            conflicts::commands::get_record_history,
            conflicts::commands::get_conflict,
            conflicts::commands::get_uncovered_units,
            conflicts::commands::preview_resolution,
            conflicts::commands::resolve_conflict,
        ])
}

/// Starts the application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Spec 007: reporting starts first, so startup failures are reported too. Off in debug builds and
    // when no address was compiled in.
    let _reporting = reporting::init();
    #[cfg(feature = "fault-injection")]
    reporting::fire_test_reports();

    let specta_builder = specta_builder();
    // The bindings are written into the source tree, which exists only on the desktop host.
    #[cfg(all(debug_assertions, desktop))]
    if let Err(error) = specta_builder.export(
        specta_typescript::Typescript::default(),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../src/lib/bindings.ts"),
    ) {
        eprintln!("failed to export TypeScript bindings: {error}");
    }

    let app_builder = tauri::Builder::default();
    // Spec 009 research R1: phones have no second instance and no desktop updater.
    #[cfg(desktop)]
    let app_builder = app_builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(main) = app.get_webview_window("main") {
                if matches!(main.is_minimized(), Ok(true)) {
                    let _ = main.unminimize();
                }
                let _ = main.show();
                let _ = main.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build());
    let app_builder = app_builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_native_shell::init())
        .manage(shell::MaximizedState::default())
        .manage(startup::StartupState::default())
        .invoke_handler(specta_builder.invoke_handler())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Resized(_)) {
                shell::handle_resize(window);
            }
        })
        .setup(move |app| {
            specta_builder.mount_events(app);
            app.manage(updater::UpdateManager::from_app(app.handle().clone()));
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("inventory-startup".to_owned())
                .spawn(move || startup::launch_startup(handle))?;
            Ok(())
        });

    match app_builder.build(tauri::generate_context!()) {
        // The event loop never returns, so queued reports are sent when the app exits.
        Ok(app) => app.run(|_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                reporting::flush();
            }
        }),
        Err(error) => {
            eprintln!("failed to start the application: {error}");
            std::process::exit(1);
        }
    }
}
