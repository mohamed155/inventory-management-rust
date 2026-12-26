use std::fs;
use std::io;
use std::path::Path;

fn main() -> io::Result<()> {
    // NDK r27 otherwise aligns the shared library to 4 KiB, forcing compatibility
    // mode on Android devices with 16 KiB pages.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }

    let manifest_path = std::env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?;
    let manifest_dir = Path::new(&manifest_path);
    let migrations_dir = manifest_dir.join("migrations");
    println!("cargo:rerun-if-changed={}", migrations_dir.display());

    let mut migrations = fs::read_dir(migrations_dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    migrations.sort_by(|left, right| left.file_name().cmp(&right.file_name()));

    let mut generated = String::from("pub const MIGRATIONS: &[(&str, &str)] = &[\n");
    for migration in migrations {
        let Some(name) = migration.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let sql_path = migration.join("migration.sql");
        if !sql_path.is_file() {
            continue;
        }
        println!("cargo:rerun-if-changed={}", sql_path.display());
        generated.push_str(&format!(
            "    ({name:?}, include_str!({sql_path:?})),\n",
            name = name,
            sql_path = sql_path.to_string_lossy().to_string()
        ));
    }
    generated.push_str("];\n");
    fs::write(
        Path::new(&std::env::var("OUT_DIR").map_err(io::Error::other)?).join("migrations.rs"),
        generated,
    )?;

    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "sign_in",
            "unlock_session",
            "get_users_count",
            "get_user_by_id",
            "get_user_by_username",
            "create_user",
            "get_users",
            "update_user",
            "delete_user",
            "get_all_inventories",
            "create_inventory",
            "get_inventory_by_id",
            "get_inventories_count",
            "update_inventory",
            "delete_inventory",
            "adopt_device_currency",
            "get_customers_paginated",
            "get_customers",
            "get_customer_by_id",
            "create_customer",
            "update_customer",
            "delete_customer",
            "get_providers_paginated",
            "get_providers",
            "get_provider_by_id",
            "create_provider",
            "update_provider",
            "delete_provider",
            "get_product_batches_paginated",
            "get_product_batches",
            "get_products",
            "create_product_batch",
            "update_product_batch",
            "delete_product_batch",
            "get_purchases_paginated",
            "create_purchase",
            "update_purchase_with_items",
            "update_purchase",
            "delete_purchase",
            "get_purchase_items",
            "get_provider_purchases",
            "get_sales_paginated",
            "create_sale",
            "update_sale_with_items",
            "update_sale",
            "delete_sale",
            "get_sale_items",
            "get_customer_sales",
            "get_total_sales_amount",
            "get_total_purchases_amount",
            "get_total_profit",
            "get_due_from_customers",
            "get_due_to_providers",
            "get_all_overdue_payments",
            "get_expiring_products",
            "get_expired_products",
            "get_low_stock_products",
            "get_top_upcoming_paying_customers",
            "get_top_upcoming_paying_providers",
            "get_monthly_chart_data",
            "get_batch_history",
            "get_sale_payments",
            "get_purchase_payments",
            "list_data_issues",
            "acknowledge_data_issue",
            "platform",
            "is_maximized",
            "restore_window",
            "leave_app",
            "print_webview",
            "startup_status",
            "take_preferences_import",
            "confirm_preferences_import",
            "get_old_app_status",
            "answer_old_app_removal",
            "get_update_status",
            "download_update",
            "install_update",
            "export_backup",
            "restore_backup",
            "get_safety_copy",
            "restore_safety_copy",
            "delete_safety_copy",
            "get_conflict_summary",
            "get_conflict_marks",
            "list_conflicts",
            "list_conflict_history",
            "get_conflict_history",
            "get_record_history",
            "get_conflict",
            "get_uncovered_units",
            "preview_resolution",
            "resolve_conflict",
        ]),
    ))
    .map_err(io::Error::other)?;
    Ok(())
}
