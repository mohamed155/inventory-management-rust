#![forbid(unsafe_code)]

use tauri::Manager;

pub mod contacts;
pub mod customers;
pub mod dashboard;
pub mod db;
pub mod error;
pub mod handover;
pub mod inventories;
pub mod products;
pub mod providers;
pub mod purchases;
pub mod sales;
pub mod shell;
pub mod startup;
pub mod time;
pub mod users;
pub mod win;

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
        .manage(shell::MaximizedState::default())
        .invoke_handler(builder.invoke_handler())
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Resized(_)) {
                shell::handle_resize(window);
            }
        })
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
