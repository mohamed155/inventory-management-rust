#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 011 task T016 (SC-003, FR-014): every command that writes business data logs exactly one
//! change, a write that fails or is interrupted leaves the data and the log unchanged, and a logged
//! change cannot be edited or deleted.
//!
//! [`CASES`] has one row per write command. Each row calls the repository function that the command
//! wraps. The expected operations are written out here from contracts/change-format.md; `"*"` stands
//! for a value that differs between runs.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::db::Db;
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::inventories::repo as inventories;
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::{
    write as purchase_write, PurchaseInput, PurchaseLineInput, PurchasePaymentInput,
};
use inventory_management::sales::{
    write as sale_write, SaleInput, SaleLineInput, SalePaymentInput,
};
use inventory_management::startup::{self, migrate};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::clock::TimeSource;
use inventory_management::sync::format::compress;
use inventory_management::sync::format::{Change, Operation};
use inventory_management::sync::receive::{self, Summary};
use inventory_management::sync::replay;
use inventory_management::sync::transaction::LoggedTransaction;
use inventory_management::users::repo::{self as users, NewUser, UserUpdate};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

const INVENTORY: &str = "inv-1";
const SPARE_INVENTORY: &str = "inv-2";
const PRODUCT: &str = "prod-1";
/// A product with no batch, so a purchase or a new batch of it creates one.
const BARE_PRODUCT: &str = "prod-2";
const BATCH: &str = "ba7c0000-0000-4000-8000-000000000001";
const CUSTOMER: &str = "cust-1";
const PROVIDER: &str = "prov-1";
const OWNER: &str = "owner";
const CLERK: &str = "clerk";
const TEMP_USER: &str = "5eed0000-0000-4000-8000-000000000001";
const NOW: &str = "2026-01-02T03:04:05.000+00:00";
const DATE: &str = "2026-06-10T20:30:00.000Z";
const DUE_DATE: &str = "2026-12-31T00:00:00.000Z";
const NEW_DUE_DATE: &str = "2027-01-31T00:00:00.000Z";
/// The three dates above as they are stored.
const STORED_DATE: &str = "2026-06-10T20:30:00.000+00:00";
const STORED_DUE_DATE: &str = "2026-12-31T00:00:00.000+00:00";
const STORED_NEW_DUE_DATE: &str = "2027-01-31T00:00:00.000+00:00";
const PLAIN_PASSWORD: &str = "plain-secret";
const FORCED: &str = "forced log failure";

/// Commands of `collect_commands!` that write no business data.
const NOT_BUSINESS_WRITES: &[&str] = &[
    // Reads.
    "sign_in",
    "unlock_session",
    "get_conflict_summary",
    "get_conflict_marks",
    "list_conflicts",
    "list_conflict_history",
    "get_conflict_history",
    "get_record_history",
    "get_conflict",
    "get_uncovered_units",
    "preview_resolution",
    "get_users_count",
    "get_user_by_id",
    "get_user_by_username",
    "get_users",
    "get_all_inventories",
    "get_inventory_by_id",
    "get_inventories_count",
    "get_customers_paginated",
    "get_customers",
    "get_customer_by_id",
    "get_providers_paginated",
    "get_providers",
    "get_provider_by_id",
    "get_product_batches_paginated",
    "get_product_batches",
    "get_products",
    "get_purchases_paginated",
    "get_purchase_items",
    "get_provider_purchases",
    "get_sales_paginated",
    "get_sale_items",
    "get_customer_sales",
    "get_batch_history",
    "get_sale_payments",
    "get_purchase_payments",
    "list_data_issues",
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
    // Acknowledging an issue.
    "acknowledge_data_issue",
    // Window, app shell, startup, handover and updater commands.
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
    // Backup and restore.
    "export_backup",
    "restore_backup",
    "get_safety_copy",
    "restore_safety_copy",
    "delete_safety_copy",
];

/// Commands that log a change without an acting user, so they cannot be a row of `CASES`. The
/// handover's change is tested in `inventories.rs` (spec 011, research R12).
const LOGGED_WITHOUT_USER: &[&str] = &["adopt_device_currency"];

/// Logs a resolution, which needs a conflict between two devices, so it cannot be a row of `CASES`.
/// Its change is tested in `resolution_preview.rs` and `resolution_run.rs` (spec 012).
const RESOLUTIONS: &[&str] = &["resolve_conflict"];

/// One write command.
struct Case {
    command: &'static str,
    /// The acting user's id and username.
    user: (&'static str, &'static str),
    /// Prepares the state the command starts from and returns the id it acts on.
    setup: fn(&Connection) -> String,
    /// Runs the command's repository function as `user` on `target`, and returns the id of the record.
    run: fn(&Connection, &str, &str) -> Result<String, AppError>,
    /// The type of the record the command is about, which the change touches with `write`.
    record: &'static str,
    /// The operations of the change, given the record id and the acting user id.
    expected: fn(&str, &str) -> Vec<Value>,
}

const OLGA: (&str, &str) = (OWNER, "olga");
const CARL: (&str, &str) = (CLERK, "carl");

const CASES: &[Case] = &[
    Case {
        command: "create_user",
        user: OLGA,
        setup: no_setup,
        run: |connection, _, user| {
            users::create(
                connection,
                NewUser {
                    firstname: "Nora".to_owned(),
                    lastname: "New".to_owned(),
                    username: "nora".to_owned(),
                    password: PLAIN_PASSWORD.to_owned(),
                    role: Some("assistant".to_owned()),
                },
                Some(user),
            )
            .map(|created| created.id)
        },
        record: "User",
        expected: |id, _| {
            vec![create(
                "User",
                id,
                json!({"firstname": "Nora", "lastname": "New", "username": "nora", "password": "*",
                       "role": "assistant", "createdAt": "*", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "update_user",
        user: OLGA,
        setup: |_| CLERK.to_owned(),
        run: |connection, target, user| {
            users::update(
                connection,
                target,
                UserUpdate {
                    firstname: Some("Karl".to_owned()),
                    lastname: None,
                    username: None,
                    role: None,
                    password: None,
                },
                user,
            )
            .map(|updated| updated.id)
        },
        record: "User",
        expected: |id, _| {
            vec![set(
                "User",
                id,
                json!({"firstname": "Karl", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "delete_user",
        user: OLGA,
        setup: |connection| {
            insert_user(connection, TEMP_USER, "tina", "assistant");
            TEMP_USER.to_owned()
        },
        run: |connection, target, user| {
            users::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "User",
        expected: |id, _| vec![delete("User", id, json!([]))],
    },
    Case {
        command: "create_inventory",
        user: OLGA,
        setup: no_setup,
        run: |connection, _, user| {
            inventories::create(connection, "Branch", None, user).map(|created| created.id)
        },
        record: "Inventory",
        expected: |id, _| {
            vec![create(
                "Inventory",
                id,
                json!({"name": "Branch", "currency": "EGP", "createdAt": "*", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "update_inventory",
        user: OLGA,
        setup: |_| INVENTORY.to_owned(),
        run: |connection, target, user| {
            inventories::update(connection, target, Some("Central"), None, user)
                .map(|updated| updated.id)
        },
        record: "Inventory",
        expected: |id, _| {
            vec![set(
                "Inventory",
                id,
                json!({"name": "Central", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "delete_inventory",
        user: OLGA,
        // The spare inventory has a product, a batch, a customer and a sale of it.
        setup: |connection| {
            common::seed_dashboard_product(
                connection,
                "5eed0000-0000-4000-8000-00000000000a",
                "Salt",
                SPARE_INVENTORY,
                1.0,
            )
            .expect("spare product");
            common::seed_dashboard_customer(
                connection,
                "5eed0000-0000-4000-8000-00000000000b",
                SPARE_INVENTORY,
                "Omar",
                "Ali",
                None,
            )
            .expect("spare customer");
            products::create(
                connection,
                SPARE_INVENTORY,
                &batch_input(
                    "5eed0000-0000-4000-8000-00000000000a",
                    Some("ba7c0000-0000-4000-8000-000000000008"),
                    3,
                    OWNER,
                ),
            )
            .expect("spare batch");
            let mut sale = sale_input(
                OWNER,
                "5eed0000-0000-4000-8000-00000000000a",
                1,
                0.0,
                DUE_DATE,
            );
            sale.customer_id = Some("5eed0000-0000-4000-8000-00000000000b".to_owned());
            sale_write::create(connection, SPARE_INVENTORY, &sale).expect("spare sale");
            SPARE_INVENTORY.to_owned()
        },
        run: |connection, target, user| {
            inventories::delete(connection, target, user).map(|()| target.to_owned())
        },
        record: "Inventory",
        expected: |id, _| vec![delete("Inventory", id, json!([]))],
    },
    Case {
        command: "create_customer",
        user: CARL,
        setup: no_setup,
        run: |connection, _, user| {
            customers::create(
                connection,
                INVENTORY,
                &customer_input("Mona", "Samir", Some("0100")),
                user,
            )
            .map(|created| created.id)
        },
        record: "Customer",
        expected: |id, _| {
            vec![create(
                "Customer",
                id,
                json!({"firstname": "Mona", "lastname": "Samir", "phone": "0100", "address": null,
                       "inventoryId": INVENTORY, "createdAt": "*", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "update_customer",
        user: CARL,
        setup: |_| CUSTOMER.to_owned(),
        run: |connection, target, user| {
            customers::update(
                connection,
                target,
                &customer_input("Sarah", "Hassan", None),
                user,
            )
            .map(|updated| updated.id)
        },
        record: "Customer",
        expected: |id, _| {
            vec![set(
                "Customer",
                id,
                json!({"firstname": "Sarah", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "delete_customer",
        user: CARL,
        setup: |_| CUSTOMER.to_owned(),
        run: |connection, target, user| {
            customers::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "Customer",
        expected: |id, _| vec![delete("Customer", id, json!([]))],
    },
    Case {
        command: "create_provider",
        user: CARL,
        setup: no_setup,
        run: |connection, _, user| {
            providers::create(
                connection,
                INVENTORY,
                &provider_input("Delta", Some("0111")),
                user,
            )
            .map(|created| created.id)
        },
        record: "Provider",
        expected: |id, _| {
            vec![create(
                "Provider",
                id,
                json!({"name": "Delta", "phone": "0111", "address": null, "inventoryId": INVENTORY,
                       "createdAt": "*", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "update_provider",
        user: CARL,
        setup: |_| PROVIDER.to_owned(),
        run: |connection, target, user| {
            providers::update(connection, target, &provider_input("Nile Co", None), user)
                .map(|updated| updated.id)
        },
        record: "Provider",
        expected: |id, _| {
            vec![set(
                "Provider",
                id,
                json!({"name": "Nile Co", "updatedAt": "*"}),
            )]
        },
    },
    Case {
        command: "delete_provider",
        user: CARL,
        setup: |_| PROVIDER.to_owned(),
        run: |connection, target, user| {
            providers::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "Provider",
        expected: |id, _| vec![delete("Provider", id, json!([]))],
    },
    Case {
        command: "create_product_batch",
        user: CARL,
        setup: no_setup,
        run: |connection, _, user| {
            products::create(
                connection,
                INVENTORY,
                &batch_input(BARE_PRODUCT, None, 7, user),
            )
            .map(|created| created.id)
        },
        record: "ProductBatch",
        expected: |id, user| {
            vec![
                create(
                    "ProductBatch",
                    id,
                    json!({"productId": BARE_PRODUCT, "productionDate": null,
                           "expirationDate": null, "createdAt": "*"}),
                ),
                movement("starting_quantity", 7, id, user, false),
            ]
        },
    },
    Case {
        command: "update_product_batch",
        user: CARL,
        setup: |connection| {
            set_old_updated_at(connection, "Product", PRODUCT);
            BATCH.to_owned()
        },
        run: |connection, target, user| {
            let mut input = batch_input(PRODUCT, Some(target), 12, user);
            input.unit_price = Some(3.0);
            products::update(connection, target, &input).map(|updated| updated.id)
        },
        record: "ProductBatch",
        expected: |id, user| {
            vec![
                set(
                    "Product",
                    PRODUCT,
                    json!({"unitPrice": 3.0, "updatedAt": "*"}),
                ),
                movement("stock_correction", 2, id, user, true),
            ]
        },
    },
    Case {
        command: "delete_product_batch",
        user: CARL,
        setup: |_| BATCH.to_owned(),
        run: |connection, target, user| {
            products::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "ProductBatch",
        expected: |id, _| vec![delete("ProductBatch", id, json!([]))],
    },
    Case {
        command: "create_sale",
        user: CARL,
        setup: no_setup,
        run: |connection, _, user| {
            sale_write::create(
                connection,
                INVENTORY,
                &sale_input(user, PRODUCT, 4, 5.0, DUE_DATE),
            )
            .map(|created| created.id)
        },
        record: "Sale",
        expected: |id, user| {
            vec![
                create(
                    "Sale",
                    id,
                    json!({"userId": user, "customerId": CUSTOMER, "inventoryId": INVENTORY,
                           "discount": 0.0, "date": STORED_DATE, "payDueDate": STORED_DUE_DATE, "createdAt": "*",
                           "updatedAt": "*"}),
                ),
                items(
                    "Sale",
                    id,
                    json!([line(PRODUCT, BATCH, 4, 2.0)]),
                    json!([moved("sale", -4, BATCH, user)]),
                    Value::Null,
                    true,
                ),
                payment("payment", 500, id, user, false),
            ]
        },
    },
    Case {
        command: "update_sale_with_items",
        user: OLGA,
        setup: sale_setup,
        run: |connection, target, user| {
            sale_write::update_with_items(
                connection,
                INVENTORY,
                target,
                &sale_input(user, PRODUCT, 1, 1.0, NEW_DUE_DATE),
            )
            .map(|updated| updated.id)
        },
        record: "Sale",
        expected: |id, user| {
            vec![
                set(
                    "Sale",
                    id,
                    json!({"payDueDate": STORED_NEW_DUE_DATE, "updatedAt": "*"}),
                ),
                items(
                    "Sale",
                    id,
                    json!([line(PRODUCT, BATCH, 1, 2.0)]),
                    json!([moved("sale_edited", 3, BATCH, user)]),
                    json!({"kind": "correction", "cents": -100, "userId": user, "replaces": true}),
                    false,
                ),
            ]
        },
    },
    Case {
        command: "update_sale",
        user: OLGA,
        setup: sale_setup,
        run: |connection, target, user| {
            sale_write::update_payment(
                connection,
                target,
                &SalePaymentInput {
                    user_id: user.to_owned(),
                    amount: 3.0,
                    pay_due_date: NEW_DUE_DATE.to_owned(),
                },
            )
            .map(|updated| updated.id)
        },
        record: "Sale",
        expected: |id, user| {
            vec![
                set(
                    "Sale",
                    id,
                    json!({"payDueDate": STORED_NEW_DUE_DATE, "updatedAt": "*"}),
                ),
                payment("payment", 300, id, user, false),
            ]
        },
    },
    Case {
        command: "delete_sale",
        user: OLGA,
        setup: sale_setup,
        run: |connection, target, user| {
            sale_write::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "Sale",
        expected: |id, user| {
            vec![delete(
                "Sale",
                id,
                json!([moved("sale_deleted", 4, BATCH, user)]),
            )]
        },
    },
    Case {
        command: "create_purchase",
        user: OLGA,
        setup: no_setup,
        run: |connection, _, user| {
            purchase_write::create(
                connection,
                INVENTORY,
                &purchase_input(user, 5, 1.0, 2.0, DUE_DATE),
            )
            .map(|created| created.id)
        },
        record: "Purchase",
        expected: |id, user| {
            vec![
                set(
                    "Product",
                    BARE_PRODUCT,
                    json!({"unitPrice": 1.0, "updatedAt": "*"}),
                ),
                create(
                    "Purchase",
                    id,
                    json!({"userId": user, "providerId": PROVIDER, "inventoryId": INVENTORY,
                           "discount": 0.0, "date": STORED_DATE, "payDueDate": STORED_DUE_DATE, "createdAt": "*",
                           "updatedAt": "*"}),
                ),
                create(
                    "ProductBatch",
                    "*",
                    json!({"productId": BARE_PRODUCT, "productionDate": null,
                           "expirationDate": null, "createdAt": "*"}),
                ),
                items(
                    "Purchase",
                    id,
                    json!([line(BARE_PRODUCT, "*", 5, 1.0)]),
                    json!([moved("purchase_received", 5, "*", user)]),
                    Value::Null,
                    true,
                ),
                payment("payment", 200, id, user, false),
            ]
        },
    },
    Case {
        command: "update_purchase_with_items",
        user: CARL,
        setup: purchase_setup,
        run: |connection, target, user| {
            purchase_write::update_with_items(
                connection,
                INVENTORY,
                target,
                &purchase_input(user, 8, 1.5, 4.0, NEW_DUE_DATE),
            )
            .map(|updated| updated.id)
        },
        record: "Purchase",
        expected: |id, user| {
            vec![
                set(
                    "Purchase",
                    id,
                    json!({"payDueDate": STORED_NEW_DUE_DATE, "updatedAt": "*"}),
                ),
                set(
                    "Product",
                    BARE_PRODUCT,
                    json!({"unitPrice": 1.5, "updatedAt": "*"}),
                ),
                items(
                    "Purchase",
                    id,
                    json!([line(BARE_PRODUCT, "*", 8, 1.5)]),
                    json!([moved("purchase_edited", 3, "*", user)]),
                    json!({"kind": "correction", "cents": 200, "userId": user, "replaces": true}),
                    false,
                ),
            ]
        },
    },
    Case {
        command: "update_purchase",
        user: CARL,
        setup: purchase_setup,
        run: |connection, target, user| {
            purchase_write::update_payment(
                connection,
                target,
                &PurchasePaymentInput {
                    user_id: user.to_owned(),
                    amount: 3.0,
                    pay_due_date: NEW_DUE_DATE.to_owned(),
                },
            )
            .map(|updated| updated.id)
        },
        record: "Purchase",
        expected: |id, user| {
            vec![
                set(
                    "Purchase",
                    id,
                    json!({"payDueDate": STORED_NEW_DUE_DATE, "updatedAt": "*"}),
                ),
                payment("payment", 300, id, user, false),
            ]
        },
    },
    Case {
        command: "delete_purchase",
        user: CARL,
        setup: purchase_setup,
        run: |connection, target, user| {
            purchase_write::delete(connection, target, user).map(|deleted| deleted.id)
        },
        record: "Purchase",
        expected: |id, user| {
            vec![delete(
                "Purchase",
                id,
                json!([moved("purchase_deleted", -5, "*", user)]),
            )]
        },
    },
];

// ---- Expected operations ----

fn create(record: &str, id: &str, fields: Value) -> Value {
    json!({"op": "create", "type": record, "id": id, "fields": fields})
}

fn set(record: &str, id: &str, fields: Value) -> Value {
    json!({"op": "set", "type": record, "id": id, "fields": fields})
}

fn delete(record: &str, id: &str, movements: Value) -> Value {
    json!({"op": "delete", "type": record, "id": id, "movements": movements})
}

fn line(product: &str, batch: &str, quantity: i64, unit_price: f64) -> Value {
    json!({"productId": product, "batchId": batch, "quantity": quantity, "unitPrice": unit_price})
}

/// A movement inside `items` or `delete`.
fn moved(kind: &str, change: i64, batch: &str, user: &str) -> Value {
    json!({"kind": kind, "change": change, "batchId": batch, "userId": user})
}

fn items(
    record: &str,
    id: &str,
    lines: Value,
    movements: Value,
    payment: Value,
    new: bool,
) -> Value {
    json!({"op": "items", "type": record, "id": id, "lines": lines, "movements": movements,
           "payment": payment, "new": new})
}

fn movement(kind: &str, change: i64, batch: &str, user: &str, correction: bool) -> Value {
    json!({"op": "movement", "kind": kind, "change": change, "batchId": batch, "userId": user,
           "replaces": correction})
}

fn payment(kind: &str, cents: i64, record: &str, user: &str, correction: bool) -> Value {
    json!({"op": "payment", "kind": kind, "cents": cents, "record": record, "userId": user,
           "replaces": correction})
}

fn pick(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .map(|key| ((*key).to_owned(), value[*key].clone()))
            .collect(),
    )
}

fn picked(values: &Value, keys: &[&str]) -> Value {
    values
        .as_array()
        .map(|values| values.iter().map(|value| pick(value, keys)).collect())
        .unwrap_or_default()
}

/// Reduces a logged operation to the parts the expectations name. A `set` field without the write it
/// replaces becomes a marker, so it never matches an expected value.
fn summary(operation: &Operation) -> Value {
    let op = serde_json::to_value(operation).expect("an operation is JSON");
    let has = |value: &Value| !value.is_null() && *value != json!([]);
    match op["op"].as_str().expect("op") {
        "create" => pick(&op, &["op", "type", "id", "fields"]),
        "set" => {
            let fields: Map<String, Value> = op["fields"]
                .as_object()
                .expect("fields")
                .iter()
                .map(|(name, field)| {
                    let value = if has(&field["replaces"]) {
                        field["value"].clone()
                    } else {
                        json!("missing replaces")
                    };
                    (name.clone(), value)
                })
                .collect();
            json!({"op": "set", "type": op["type"], "id": op["id"], "fields": fields})
        }
        "items" => {
            let paid = &op["payment"];
            let paid = if paid.is_null() {
                Value::Null
            } else {
                json!({"kind": paid["kind"], "cents": paid["cents"], "userId": paid["userId"],
                       "replaces": has(&paid["replaces"])})
            };
            items(
                op["type"].as_str().expect("type"),
                op["id"].as_str().expect("id"),
                picked(
                    &op["lines"],
                    &["productId", "batchId", "quantity", "unitPrice"],
                ),
                picked(&op["movements"], &["kind", "change", "batchId", "userId"]),
                paid,
                op["replaces"] == json!([]),
            )
        }
        "delete" => json!({"op": "delete", "type": op["type"], "id": op["id"],
                           "movements": picked(&op["movements"], &["kind", "change", "batchId", "userId"])}),
        "movement" => json!({"op": "movement", "kind": op["kind"], "change": op["change"],
                             "batchId": op["batchId"], "userId": op["userId"],
                             "replaces": has(&op["replaces"])}),
        "payment" => {
            let record = if op["saleId"].is_null() {
                &op["purchaseId"]
            } else {
                &op["saleId"]
            };
            json!({"op": "payment", "kind": op["kind"], "cents": op["cents"], "record": record,
                   "userId": op["userId"], "replaces": has(&op["replaces"])})
        }
        _ => op.clone(),
    }
}

/// Equality in which an expected `"*"` matches any value that is present.
fn matches(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::String(any), _) if any == "*" => !actual.is_null(),
        (Value::Object(expected), Value::Object(actual)) => {
            expected.len() == actual.len()
                && expected
                    .iter()
                    .all(|(key, value)| actual.get(key).is_some_and(|other| matches(value, other)))
        }
        (Value::Array(expected), Value::Array(actual)) => {
            expected.len() == actual.len()
                && expected.iter().zip(actual).all(|(a, b)| matches(a, b))
        }
        _ => expected == actual,
    }
}

/// The same operations, in any order.
fn same_operations(expected: &[Value], actual: &[Value]) -> bool {
    let mut left: Vec<&Value> = actual.iter().collect();
    expected.len() == actual.len()
        && expected.iter().all(|operation| {
            left.iter()
                .position(|other| matches(operation, other))
                .map(|index| left.remove(index))
                .is_some()
        })
}

// ---- State ----

/// Removes the temporary folder when the test ends.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn migrated_database() -> (TempDirGuard, PathBuf, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let path = directory.join("change_log.db");
    let connection = Connection::open(&path).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    (TempDirGuard(directory), path, connection)
}

fn insert_user(connection: &Connection, id: &str, username: &str, role: &str) {
    common::seed(connection, |connection| {
        connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'First', 'Last', ?2, 'fixture-only', ?3, ?4, ?4)",
            params![id, username, role, NOW],
        )
    })
    .expect("user");
}

/// Two inventories, an admin, a clerk, a customer, a provider, a product with a batch of 10 and a
/// product without one. Rows that a command updates have the old `updatedAt`, so it always changes.
fn fresh_database() -> (TempDirGuard, PathBuf, Connection) {
    let (guard, path, connection) = migrated_database();
    common::seed_dashboard_inventory(&connection, INVENTORY, "Main").expect("inventory");
    common::seed_dashboard_inventory(&connection, SPARE_INVENTORY, "Spare").expect("inventory");
    insert_user(&connection, OWNER, "olga", "admin");
    insert_user(&connection, CLERK, "carl", "user");
    common::seed_dashboard_product(&connection, PRODUCT, "Rice", INVENTORY, 2.0).expect("product");
    common::seed_dashboard_product(&connection, BARE_PRODUCT, "Tea", INVENTORY, 2.0)
        .expect("product");
    common::seed_dashboard_customer(&connection, CUSTOMER, INVENTORY, "Sara", "Hassan", None)
        .expect("customer");
    common::seed_dashboard_provider(&connection, PROVIDER, INVENTORY, "Nile Supplies", None)
        .expect("provider");
    products::create(
        &connection,
        INVENTORY,
        &batch_input(PRODUCT, Some(BATCH), 10, OWNER),
    )
    .expect("batch");
    (guard, path, connection)
}

fn set_old_updated_at(connection: &Connection, table: &str, id: &str) {
    common::seed(connection, |connection| {
        connection.execute(
            &format!("UPDATE \"{table}\" SET updatedAt = ?1 WHERE id = ?2"),
            params![NOW, id],
        )
    })
    .expect("old update time");
}

fn no_setup(_connection: &Connection) -> String {
    String::new()
}

/// A sale by the clerk of 4 units (total 8) with 2 paid.
fn sale_setup(connection: &Connection) -> String {
    let id = sale_write::create(
        connection,
        INVENTORY,
        &sale_input(CLERK, PRODUCT, 4, 2.0, DUE_DATE),
    )
    .expect("sale to edit or delete")
    .id;
    set_old_updated_at(connection, "Sale", &id);
    id
}

/// A purchase by the owner of 5 units (total 5) with 2 paid.
fn purchase_setup(connection: &Connection) -> String {
    let id = purchase_write::create(
        connection,
        INVENTORY,
        &purchase_input(OWNER, 5, 1.0, 2.0, DUE_DATE),
    )
    .expect("purchase to edit or delete")
    .id;
    set_old_updated_at(connection, "Purchase", &id);
    set_old_updated_at(connection, "Product", BARE_PRODUCT);
    id
}

fn batch_input(product: &str, id: Option<&str>, quantity: i32, user: &str) -> ProductBatchInput {
    ProductBatchInput {
        id: id.map(str::to_owned),
        product_id: Some(product.to_owned()),
        name: None,
        description: None,
        unit_price: None,
        is_expirable: None,
        quantity,
        production_date: None,
        expiration_date: None,
        user_id: user.to_owned(),
        note: None,
    }
}

fn customer_input(firstname: &str, lastname: &str, phone: Option<&str>) -> CustomerInput {
    CustomerInput {
        firstname: firstname.to_owned(),
        lastname: lastname.to_owned(),
        phone: phone.map(str::to_owned),
        address: None,
    }
}

fn provider_input(name: &str, phone: Option<&str>) -> ProviderInput {
    ProviderInput {
        name: name.to_owned(),
        phone: phone.map(str::to_owned),
        address: None,
    }
}

fn sale_input(user: &str, product: &str, quantity: i32, paid: f64, due: &str) -> SaleInput {
    SaleInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: due.to_owned(),
        customer_id: Some(CUSTOMER.to_owned()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: product.to_owned(),
            quantity,
            unit_price: 2.0,
        }],
    }
}

fn purchase_input(
    user: &str,
    quantity: i32,
    unit_price: f64,
    paid: f64,
    due: &str,
) -> PurchaseInput {
    PurchaseInput {
        user_id: user.to_owned(),
        paid_amount: paid,
        discount: None,
        date: DATE.to_owned(),
        pay_due_date: due.to_owned(),
        provider_id: Some(PROVIDER.to_owned()),
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products: vec![PurchaseLineInput {
            id: Some(BARE_PRODUCT.to_owned()),
            name: None,
            is_expirable: None,
            quantity,
            unit_price,
            production_date: None,
            expiration_date: None,
        }],
    }
}

fn count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
            row.get(0)
        })
        .expect("row count")
}

/// This device's id and last used `seq`.
fn device_self(connection: &Connection) -> (String, i64) {
    connection
        .query_row(
            "SELECT d.deviceId, s.lastSeq FROM DeviceSelf s JOIN Device d ON d.localId = s.device",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("this device")
}

fn assert_idle(connection: &Connection) {
    let mode: String = connection
        .query_row("SELECT mode FROM SyncState", [], |row| row.get(0))
        .expect("capture mode");
    assert_eq!(mode, "none");
    assert_eq!(count(connection, "PendingOp"), 0);
}

// ---- Success ----

/// Runs one row and returns what is wrong with the change it logged.
fn check_success(case: &Case) -> Result<(), String> {
    let (_guard, path, connection) = fresh_database();
    let target = (case.setup)(&connection);
    let changes = count(&connection, "Change");
    let (device, last_seq) = device_self(&connection);

    let id = (case.run)(&connection, &target, case.user.0)
        .map_err(|error| format!("the command failed: {error:?}"))?;
    assert_idle(&connection);

    let added = count(&connection, "Change") - changes;
    if added != 1 {
        return Err(format!("logged {added} changes instead of 1"));
    }
    let (row_device, seq, user_id, user_name, status, payload): (
        String,
        i64,
        Option<String>,
        Option<String>,
        String,
        Vec<u8>,
    ) = connection
        .query_row(
            "SELECT d.deviceId, c.seq, c.userId, c.userName, c.status, c.payload FROM \"Change\" c JOIN Device d ON d.localId = c.device ORDER BY c.id DESC LIMIT 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )
        .expect("the new change");
    let change = Change::from_stored(&payload).map_err(|error| error.to_string())?;
    let envelope = &change.envelope;

    let mut problems = Vec::new();
    if row_device != device || envelope.device != device {
        problems.push(format!(
            "device {row_device}/{} not {device}",
            envelope.device
        ));
    }
    if seq != last_seq + 1
        || u64::try_from(seq).ok() != Some(envelope.seq)
        || device_self(&connection).1 != seq
    {
        problems.push(format!("seq {seq} does not follow {last_seq}"));
    }
    let (expected_id, expected_name) = case.user;
    if user_id.as_deref() != Some(expected_id) || user_name.as_deref() != Some(expected_name) {
        problems.push(format!("row user {user_id:?} {user_name:?}"));
    }
    if envelope
        .user
        .as_ref()
        .is_none_or(|user| user.id != expected_id || user.name != expected_name)
    {
        problems.push(format!("envelope user {:?}", envelope.user));
    }
    if envelope.start || status != "ready" {
        problems.push(format!("start {} status {status}", envelope.start));
    }
    if String::from_utf8_lossy(change.bytes()).contains(PLAIN_PASSWORD) {
        problems.push("the payload holds the plain password".to_owned());
    }
    if !envelope
        .touches
        .iter()
        .any(|touch| touch.0 == case.record && touch.1 == id && touch.2 == "write")
    {
        problems.push(format!(
            "no write touch of {} {id}: {:?}",
            case.record, envelope.touches
        ));
    }
    let actual: Vec<Value> = change
        .operations()
        .map_err(|error| error.to_string())?
        .iter()
        .map(summary)
        .collect();
    let expected = (case.expected)(&id, expected_id);
    if !same_operations(&expected, &actual) {
        problems.push(format!(
            "operations differ\n  expected {}\n  actual   {}",
            Value::from(expected),
            Value::from(actual)
        ));
    }
    // The data already follows from the log, so replaying it writes nothing (spec 011 T034).
    let before = dump(&path);
    match replay::rebuild_all(&connection) {
        Ok(()) if dump(&path) == before => {}
        Ok(()) => problems.push("rebuild_all changed the database".to_owned()),
        Err(error) => problems.push(format!("rebuild_all failed: {error:?}")),
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Runs `check` for every row and fails with every row that is wrong, not only the first.
fn check_every_case(check: fn(&Case) -> Result<(), String>) {
    let failed: Vec<String> = CASES
        .iter()
        .filter_map(|case| {
            check(case)
                .err()
                .map(|problem| format!("{}: {problem}", case.command))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} commands are wrong:\n{}",
        failed.len(),
        CASES.len(),
        failed.join("\n")
    );
}

#[test]
fn every_write_command_logs_exactly_one_change() {
    check_every_case(check_success);
}

#[test]
fn the_first_user_is_logged_as_its_own_author() {
    let (_guard, _path, connection) = migrated_database();
    let created = users::create(
        &connection,
        NewUser {
            firstname: "Olga".to_owned(),
            lastname: "Owner".to_owned(),
            username: "olga".to_owned(),
            password: PLAIN_PASSWORD.to_owned(),
            role: None,
        },
        None,
    )
    .expect("the first user");

    assert_eq!(count(&connection, "Change"), 1);
    let user: (Option<String>, Option<String>) = connection
        .query_row("SELECT userId, userName FROM \"Change\"", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .expect("the change");
    assert_eq!(user, (Some(created.id), Some("olga".to_owned())));
    assert_eq!(device_self(&connection).1, 1);
}

// ---- Failure ----

/// The dump of the whole database file, data and log.
fn dump(path: &Path) -> String {
    common::dump(path).expect("dump")
}

/// Runs the row's command and requires it to fail with `code` and to change nothing.
fn refused(
    case: &Case,
    connection: &Connection,
    path: &Path,
    target: &str,
    user: &str,
    code: ErrorCode,
) -> Result<(), String> {
    let before = dump(path);
    let error = match (case.run)(connection, target, user) {
        Ok(_) => return Err("it succeeded".to_owned()),
        Err(error) => error,
    };
    if error.code != code {
        return Err(format!("failed with {error:?}, not {code:?}"));
    }
    if dump(path) != before {
        return Err("the database changed".to_owned());
    }
    Ok(())
}

fn check_unknown_user(case: &Case) -> Result<(), String> {
    let (_guard, path, connection) = fresh_database();
    let target = (case.setup)(&connection);
    refused(
        case,
        &connection,
        &path,
        &target,
        "nobody",
        ErrorCode::NotFound,
    )?;
    assert_idle(&connection);
    Ok(())
}

/// Lets the command write its data and then refuses one insert into the log: the change itself, or
/// one of its touches. Data and log must both be as before.
fn check_log_failure(case: &Case) -> Result<(), String> {
    let (_guard, _path, connection) = fresh_database();
    let target = (case.setup)(&connection);
    let changes = count(&connection, "Change");
    let touches = count(&connection, "ChangeTouch");
    (case.run)(&connection, &target, case.user.0)
        .map_err(|error| format!("the command failed: {error:?}"))?;
    let touches = count(&connection, "ChangeTouch") - touches;
    if count(&connection, "Change") == changes {
        return Err("it logs no change, so the log cannot refuse it".to_owned());
    }

    let points = std::iter::once(("Change", 0)).chain((0..touches).map(|n| ("ChangeTouch", n)));
    for (table, earlier) in points {
        let (_guard, path, connection) = fresh_database();
        let target = (case.setup)(&connection);
        let rows = count(&connection, table) + earlier;
        connection
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_log BEFORE INSERT ON \"{table}\" \
                 WHEN (SELECT COUNT(*) FROM \"{table}\") = {rows} \
                 BEGIN SELECT RAISE(ABORT, '{FORCED}'); END;"
            ))
            .expect("install the failing trigger");
        refused(
            case,
            &connection,
            &path,
            &target,
            case.user.0,
            ErrorCode::Database,
        )
        .map_err(|problem| format!("{table} insert {}: {problem}", earlier + 1))?;
        connection
            .execute_batch("DROP TRIGGER fail_log")
            .expect("remove the failing trigger");
        assert_idle(&connection);
    }
    Ok(())
}

#[test]
fn a_command_of_an_unknown_user_leaves_data_and_log_unchanged() {
    check_every_case(check_unknown_user);
}

#[test]
fn a_command_whose_change_cannot_be_logged_leaves_data_and_log_unchanged() {
    check_every_case(check_log_failure);
}

#[test]
fn a_refusal_after_some_writes_leaves_data_and_log_unchanged() {
    let (_guard, path, connection) = fresh_database();
    let purchase = purchase_setup(&connection);
    let before = dump(&path);

    // The first line has stock, the second product has none.
    let mut sale = sale_input(CLERK, PRODUCT, 4, 5.0, DUE_DATE);
    sale.products.push(SaleLineInput {
        id: BARE_PRODUCT.to_owned(),
        quantity: 100,
        unit_price: 1.0,
    });
    let error = sale_write::create(&connection, INVENTORY, &sale).expect_err("no stock");
    assert_eq!(error.code, ErrorCode::InsufficientStock);
    assert_eq!(dump(&path), before);

    // The paid amount of an edit is checked after the stock was written.
    let error = purchase_write::update_with_items(
        &connection,
        INVENTORY,
        &purchase,
        &purchase_input(CLERK, 8, 1.0, 100.0, DUE_DATE),
    )
    .expect_err("paid above the total");
    assert_eq!(error.code, ErrorCode::PaidExceedsTotal);
    assert_eq!(dump(&path), before);
    assert_idle(&connection);
}

// ---- Killed process (the pattern of interruption.rs) ----

const CHILD_DATABASE: &str = "IM_CHANGE_LOG_CHILD_DATABASE";
const CHILD_READY: &str = "IM_CHANGE_LOG_CHILD_READY";
/// The child blocks at most this long; the parent kills it long before.
const CHILD_LIMIT: Duration = Duration::from_secs(120);

/// A clock that stops the commit while it writes the change: the data is written and the `seq` is
/// taken, but nothing is committed.
struct BlockingClock(PathBuf);

impl TimeSource for BlockingClock {
    fn now_ms(&self) -> i64 {
        fs::write(&self.0, b"ready").expect("report readiness");
        thread::sleep(CHILD_LIMIT);
        panic!("the parent did not kill this child");
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs only in the child process started below.
#[test]
fn change_log_killed_child() {
    let (Some(path), Some(ready)) = (
        std::env::var_os(CHILD_DATABASE),
        std::env::var_os(CHILD_READY),
    ) else {
        return;
    };
    let connection = Connection::open(path).expect("the child opens the database");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("foreign keys on");
    let actor = acting_user(&connection, CLERK).expect("actor");
    let clock = BlockingClock(PathBuf::from(ready));
    let transaction =
        LoggedTransaction::begin_with_time(&connection, &actor, &clock).expect("begin");
    transaction
        .execute(
            "UPDATE Customer SET firstname = 'Killed' WHERE id = ?1",
            [CUSTOMER],
        )
        .expect("the child writes");
    let _ = transaction.commit();
    panic!("the commit did not block");
}

#[test]
fn a_process_killed_while_saving_a_change_leaves_data_and_log_unchanged() {
    let (guard, path, connection) = fresh_database();
    drop(connection);
    let before = dump(&path);
    let ready = guard.0.join("ready");
    let mut child = ChildGuard(
        Command::new(std::env::current_exe().expect("the test binary's path"))
            .args(["change_log_killed_child", "--exact", "--test-threads=1"])
            .env(CHILD_DATABASE, &path)
            .env(CHILD_READY, &ready)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the child process"),
    );
    let started = Instant::now();
    while !ready.exists() {
        if let Some(status) = child.0.try_wait().expect("poll the child") {
            panic!("the child exited before it was ready: {status}");
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the child never reported that it was ready"
        );
        thread::sleep(Duration::from_millis(20));
    }
    drop(child); // kill and reap the child, as a crash would

    // Opening the file for writing rolls back the killed transaction.
    let connection = Connection::open(&path).expect("reopen after the kill");
    let integrity: String = connection
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity check");
    assert_eq!(integrity, "ok");
    assert_idle(&connection);
    assert_eq!(dump(&path), before, "the killed save changed the database");

    // The next save works and takes the next `seq`, without a gap.
    let (_, last_seq) = device_self(&connection);
    customers::update(
        &connection,
        CUSTOMER,
        &customer_input("Sarah", "Hassan", None),
        CLERK,
    )
    .expect("the retry succeeds");
    assert_eq!(device_self(&connection).1, last_seq + 1);
}

// ---- The log cannot be edited (FR-014) ----

#[test]
fn a_change_can_only_have_its_status_edited() {
    let (_guard, path, connection) = fresh_database();
    let columns: Vec<String> = connection
        .prepare("SELECT name FROM pragma_table_info('Change')")
        .expect("columns")
        .query_map([], |row| row.get(0))
        .expect("columns")
        .collect::<rusqlite::Result<_>>()
        .expect("columns");
    assert!(columns.iter().any(|column| column == "status"));
    assert!(count(&connection, "Change") > 0);

    for mode in ["none", "local", "apply"] {
        connection
            .execute("UPDATE SyncState SET mode = ?1", [mode])
            .expect("set the mode");
        let before = dump(&path);
        let mut statements: Vec<String> = columns
            .iter()
            .filter(|column| *column != "status")
            .map(|column| format!("UPDATE \"Change\" SET \"{column}\" = \"{column}\""))
            .collect();
        statements.push("DELETE FROM \"Change\"".to_owned());
        statements.push("UPDATE \"Change\" SET status = 'rejected', userName = 'x'".to_owned());
        for statement in statements {
            let error = connection
                .execute(&statement, [])
                .expect_err(&format!("mode {mode}: {statement}"));
            assert!(
                error.to_string().contains("IMMUTABLE"),
                "mode {mode}: {statement}: {error}"
            );
        }
        assert_eq!(dump(&path), before, "mode {mode}");

        for status in ["needs_update", "ready"] {
            let updated = connection
                .execute("UPDATE \"Change\" SET status = ?1", [status])
                .unwrap_or_else(|error| panic!("mode {mode}: status {status}: {error}"));
            assert!(updated > 0);
        }
    }
}

// ---- Coverage (SC-003) ----

#[test]
fn every_command_is_a_logged_write_or_listed_as_not_writing_business_data() {
    let source = include_str!("../src/lib.rs");
    let (_, rest) = source
        .split_once("collect_commands![")
        .expect("collect_commands! in lib.rs");
    let (list, _) = rest.split_once("])").expect("end of collect_commands!");
    let commands: Vec<&str> = list
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| path.rsplit("::").next().unwrap_or(path))
        .collect();
    assert!(commands.contains(&"sign_in") && commands.contains(&"delete_safety_copy"));

    let mut listed: Vec<&str> = CASES
        .iter()
        .map(|case| case.command)
        .chain(NOT_BUSINESS_WRITES.iter().copied())
        .chain(LOGGED_WITHOUT_USER.iter().copied())
        .chain(RESOLUTIONS.iter().copied())
        .collect();
    let unlisted: Vec<&&str> = commands
        .iter()
        .filter(|command| !listed.contains(command))
        .collect();
    assert!(
        unlisted.is_empty(),
        "add a row to CASES, or list it in NOT_BUSINESS_WRITES: {unlisted:?}"
    );
    let stale: Vec<&&str> = listed
        .iter()
        .filter(|command| !commands.contains(command))
        .collect();
    assert!(stale.is_empty(), "not a registered command: {stale:?}");
    let total = listed.len();
    listed.sort_unstable();
    listed.dedup();
    assert_eq!(listed.len(), total, "a command is listed twice");
}

// ---- What another device is missing (FR-015) ----

const DEVICE_A: &str = "00000000-0000-4000-8000-00000000000a";
const DEVICE_B: &str = "00000000-0000-4000-8000-00000000000b";

/// Stores a change of another device, as receiving it would.
fn store(
    connection: &Connection,
    device: &str,
    seq: u64,
    clock_ms: i64,
    status: &str,
    payload: &[u8],
) {
    connection
        .execute(
            "INSERT OR IGNORE INTO Device (deviceId) VALUES (?1)",
            [device],
        )
        .expect("device");
    connection
        .execute(
            "INSERT INTO \"Change\" (device, seq, clockMs, counter, formatVersion, appVersion, recordedAt, resolves, payload, status)
             SELECT localId, ?2, ?3, 0, 1, '3.0.0', ?4, 0, ?5, ?6 FROM Device WHERE deviceId = ?1",
            params![device, i64::try_from(seq).expect("seq"), clock_ms, NOW, compress(payload).expect("compress"), status],
        )
        .expect("stored change");
}

/// A stand-in payload that names its change. The odd spacing shows whether bytes are rewritten.
fn payload(device: &str, seq: u64) -> Vec<u8> {
    format!(r#"{{ "device":"{device}",  "seq":{seq} }}"#).into_bytes()
}

fn store_all(connection: &Connection, device: &str, seqs: &[u64]) {
    for &seq in seqs {
        let clock_ms = i64::try_from(seq).expect("seq") * 10;
        store(
            connection,
            device,
            seq,
            clock_ms,
            "ready",
            &payload(device, seq),
        );
    }
}

fn summary_of(have: &[(&str, u64)], extra: &[(&str, &[u64])]) -> Summary {
    Summary {
        dataset_id: None,
        have: have
            .iter()
            .map(|(device, seq)| ((*device).to_owned(), *seq))
            .collect(),
        extra: extra
            .iter()
            .map(|(device, seqs)| ((*device).to_owned(), seqs.to_vec()))
            .collect(),
    }
}

/// The header and the change lines of one set.
fn lines(set: &[u8]) -> (Value, Vec<Vec<u8>>) {
    let text = set.strip_suffix(b"\n").expect("a set ends its last line");
    let mut lines = text.split(|byte| *byte == b'\n');
    let header = serde_json::from_slice(lines.next().expect("header")).expect("header is JSON");
    (header, lines.map(<[u8]>::to_vec).collect())
}

fn offered(connection: &Connection, has: &Summary) -> Vec<Vec<u8>> {
    receive::missing_for(connection, has)
        .expect("missing changes")
        .iter()
        .flat_map(|set| lines(set).1)
        .collect()
}

#[test]
fn a_summary_names_the_run_without_a_gap_and_what_is_held_beyond_it() {
    let (_guard, _path, connection) = migrated_database();
    assert_eq!(
        receive::summary(&connection).expect("summary"),
        summary_of(&[], &[])
    );

    store_all(&connection, DEVICE_A, &[1, 2, 5, 6]);
    store(&connection, DEVICE_A, 3, 30, "needs_update", b"{}");
    store(&connection, DEVICE_B, 2, 20, "waiting", b"{}");
    store(&connection, DEVICE_B, 4, 40, "rejected", b"{}");

    let summary = receive::summary(&connection).expect("summary");

    assert_eq!(
        summary,
        summary_of(
            &[(DEVICE_A, 3)],
            &[(DEVICE_A, &[5, 6]), (DEVICE_B, &[2, 4])]
        )
    );
    assert_eq!(
        serde_json::to_value(&summary).expect("JSON"),
        json!({"datasetId": null, "have": {DEVICE_A: 3},
               "extra": {DEVICE_A: [5, 6], DEVICE_B: [2, 4]}})
    );
}

#[test]
fn exactly_the_changes_in_the_gaps_and_after_them_are_offered() {
    let (_guard, _path, connection) = migrated_database();
    store_all(&connection, DEVICE_A, &[1, 2, 3, 4, 5, 6]);
    store_all(&connection, DEVICE_B, &[1, 2]);

    let has = summary_of(&[(DEVICE_A, 2)], &[(DEVICE_A, &[5]), (DEVICE_B, &[2])]);

    assert_eq!(
        offered(&connection, &has),
        vec![
            payload(DEVICE_B, 1),
            payload(DEVICE_A, 3),
            payload(DEVICE_A, 4),
            payload(DEVICE_A, 6),
        ]
    );
}

#[test]
fn relayed_changes_are_passed_on_unchanged_in_agreed_order_whatever_their_status() {
    let (_guard, _path, connection) = migrated_database();
    let dataset = "123e4567-e89b-42d3-a456-426614174000";
    connection
        .execute(
            "INSERT INTO SyncDataset (id, datasetId) VALUES (1, ?1)",
            [dataset],
        )
        .expect("dataset id");
    // B gets the smaller local number, so a tie on the clock shows that the device id decides.
    store(&connection, DEVICE_B, 1, 10, "ready", &payload(DEVICE_B, 1));
    store(
        &connection,
        DEVICE_A,
        1,
        10,
        "needs_update",
        &payload(DEVICE_A, 1),
    );
    store(
        &connection,
        DEVICE_B,
        2,
        30,
        "waiting",
        &payload(DEVICE_B, 2),
    );
    store(
        &connection,
        DEVICE_A,
        2,
        20,
        "rejected",
        &payload(DEVICE_A, 2),
    );

    let sets = receive::missing_for(&connection, &summary_of(&[], &[])).expect("sets");

    assert_eq!(sets.len(), 1);
    let (header, changes) = lines(&sets[0]);
    assert_eq!(
        header,
        json!({"format": "im-changes", "version": 1, "datasetId": dataset, "count": 4})
    );
    assert_eq!(
        receive::summary(&connection)
            .expect("summary")
            .dataset_id
            .as_deref(),
        Some(dataset)
    );
    assert_eq!(
        changes,
        vec![
            payload(DEVICE_A, 1),
            payload(DEVICE_B, 1),
            payload(DEVICE_A, 2),
            payload(DEVICE_B, 2),
        ]
    );
}

/// A rejected change can have a clock before its device's previous change.
#[test]
fn a_devices_changes_stay_in_seq_order_when_a_clock_is_wrong() {
    let (_guard, _path, connection) = migrated_database();
    store(&connection, DEVICE_A, 1, 50, "ready", &payload(DEVICE_A, 1));
    store(
        &connection,
        DEVICE_A,
        2,
        5,
        "rejected",
        &payload(DEVICE_A, 2),
    );
    store(&connection, DEVICE_B, 1, 20, "ready", &payload(DEVICE_B, 1));

    // The agreed order's places are A, B, A; each device fills its places by `seq`.
    assert_eq!(
        offered(&connection, &summary_of(&[], &[])),
        vec![
            payload(DEVICE_A, 1),
            payload(DEVICE_B, 1),
            payload(DEVICE_A, 2),
        ]
    );
}

#[test]
fn a_device_that_is_up_to_date_is_offered_only_what_is_saved_afterwards() {
    let (_guard, path, connection) = fresh_database();
    store_all(&connection, DEVICE_A, &[1, 2]);
    let has = receive::summary(&connection).expect("summary");

    assert_eq!(
        receive::missing_for(&connection, &has).expect("sets"),
        Vec::<Vec<u8>>::new()
    );

    customers::update(
        &connection,
        CUSTOMER,
        &customer_input("Sarah", "Hassan", None),
        CLERK,
    )
    .expect("update");
    let changes = offered(&connection, &has);
    assert_eq!(changes.len(), 1);
    let change = Change::parse(&changes[0]).expect("the logged change");
    let (device, last_seq) = device_self(&connection);
    assert_eq!(change.envelope.device, device);
    assert_eq!(change.envelope.seq, u64::try_from(last_seq).expect("seq"));

    // What is offered is first recorded outside the database (R11).
    let outside: Value =
        serde_json::from_slice(&fs::read(path.with_file_name("device.json")).expect("device.json"))
            .expect("device.json is JSON");
    assert_eq!(outside, json!({"deviceId": device, "lastSeq": last_seq}));
}

#[test]
fn a_set_holds_at_most_500_changes() {
    let (_guard, _path, connection) = migrated_database();
    let seqs: Vec<u64> = (1..=501).collect();
    // One transaction, so that 501 inserts are not 501 disk syncs.
    let transaction = connection.unchecked_transaction().expect("transaction");
    store_all(&transaction, DEVICE_A, &seqs);
    transaction.commit().expect("changes");

    let sets = receive::missing_for(&connection, &summary_of(&[], &[])).expect("sets");

    let counts: Vec<(u64, usize)> = sets
        .iter()
        .map(|set| {
            let (header, changes) = lines(set);
            (header["count"].as_u64().expect("count"), changes.len())
        })
        .collect();
    assert_eq!(counts, vec![(500, 500), (1, 1)]);
}

#[test]
fn a_set_holds_at_most_16_mib_with_its_header() {
    let (_guard, _path, connection) = migrated_database();
    // Four of these are 16 MiB without the header and the line ends.
    let large = vec![b'x'; 4 * 1024 * 1024];
    for seq in 1..=5 {
        store(&connection, DEVICE_A, seq, 10, "ready", &large);
    }

    let sets = receive::missing_for(&connection, &summary_of(&[], &[])).expect("sets");

    let counts: Vec<usize> = sets.iter().map(|set| lines(set).1.len()).collect();
    assert_eq!(counts, vec![3, 2]);
    assert!(sets.iter().all(|set| set.len() <= 16 * 1024 * 1024));
}

// ---- The guard (task T032, research R1 and R13) ----

const BUSINESS_TABLES: [&str; 12] = [
    "User",
    "Inventory",
    "Customer",
    "Provider",
    "Product",
    "ProductBatch",
    "Purchase",
    "PurchaseItem",
    "Sale",
    "SaleItem",
    "StockMovement",
    "Payment",
];

/// A database with at least one row in each of the 12 business tables.
fn every_table_database() -> (TempDirGuard, PathBuf, Connection) {
    let (guard, path, connection) = fresh_database();
    sale_setup(&connection);
    purchase_setup(&connection);
    for table in BUSINESS_TABLES {
        assert!(count(&connection, table) > 0, "no row in {table}");
    }
    (guard, path, connection)
}

fn texts(connection: &Connection, sql: &str) -> Vec<String> {
    connection
        .prepare(sql)
        .expect("prepare")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("rows")
}

fn assert_unlogged(connection: &Connection, label: &str, sql: &str) {
    match connection.execute_batch(sql) {
        Ok(()) => panic!("{label}: an unlogged write was accepted"),
        Err(error) => assert!(
            error.to_string().contains("UNLOGGED_WRITE"),
            "{label}: refused for another reason: {error}"
        ),
    }
}

/// Leaves only the capture triggers, so nothing else can refuse a write before the guard does.
fn keep_only_capture_triggers(connection: &Connection) {
    connection
        .pragma_update(None, "foreign_keys", "OFF")
        .expect("foreign keys off");
    for name in texts(
        connection,
        "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name NOT LIKE 'capture\\_%' ESCAPE '\\'",
    ) {
        connection
            .execute_batch(&format!("DROP TRIGGER \"{name}\""))
            .expect("drop trigger");
    }
}

#[test]
fn every_unlogged_insert_update_and_delete_is_refused() {
    let (_guard, path, connection) = every_table_database();
    keep_only_capture_triggers(&connection);
    let before = dump(&path);

    for table in BUSINESS_TABLES {
        let extra = if table == "User" {
            ", username = 'someone-else'"
        } else if table == "Customer" || table == "Provider" {
            ", phone = NULL"
        } else {
            ""
        };
        connection
            .execute_batch(&format!(
                "CREATE TEMP TABLE probe AS SELECT * FROM \"{table}\" LIMIT 1;
                 UPDATE probe SET id = 'unlogged'{extra};"
            ))
            .expect("a row to insert");
        assert_unlogged(
            &connection,
            &format!("insert into {table}"),
            &format!("INSERT INTO \"{table}\" SELECT * FROM probe"),
        );
        connection.execute_batch("DROP TABLE probe").expect("drop");

        let change = match table {
            "PurchaseItem" | "SaleItem" => "quantity = quantity + 1",
            "StockMovement" => "note = 'unlogged'",
            "Payment" => "amountCents = amountCents + 1",
            _ => "createdAt = 'unlogged'",
        };
        assert_unlogged(
            &connection,
            &format!("update of {table}"),
            &format!("UPDATE \"{table}\" SET {change}"),
        );
        assert_unlogged(
            &connection,
            &format!("delete from {table}"),
            &format!("DELETE FROM \"{table}\""),
        );
    }

    // Updates that a logged transaction records nothing for are writes too.
    for sql in [
        "UPDATE ProductBatch SET quantity = quantity + 1",
        "UPDATE Sale SET paidAmount = paidAmount + 1",
        "UPDATE Purchase SET paidAmount = paidAmount + 1",
        "UPDATE Customer SET firstname = firstname",
    ] {
        assert_unlogged(&connection, sql, sql);
    }
    assert_eq!(dump(&path), before);
}

#[test]
fn an_unlogged_cascading_delete_is_refused_and_keeps_every_row() {
    let (_guard, path, connection) = every_table_database();
    let before = dump(&path);

    assert_unlogged(&connection, "delete of a sale", "DELETE FROM Sale");

    assert_eq!(dump(&path), before);
}

#[test]
fn a_write_is_refused_when_the_capture_mode_is_missing() {
    let (_guard, _path, connection) = fresh_database();
    connection
        .execute_batch("DELETE FROM SyncState")
        .expect("remove the mode");

    assert_unlogged(
        &connection,
        "update without a mode",
        "UPDATE Customer SET firstname = 'X'",
    );
}

#[test]
fn a_commit_without_its_change_fails() {
    let (_guard, path, connection) = fresh_database();
    let before = dump(&path);

    connection
        .execute_batch(
            "BEGIN;
             UPDATE SyncState SET mode = 'local', currentChange = 1000000;
             UPDATE Customer SET firstname = 'No change';",
        )
        .expect("writes under a reserved change id");
    let error = connection
        .execute_batch("COMMIT")
        .expect_err("no change row");
    assert!(
        error.to_string().contains("FOREIGN KEY constraint failed"),
        "{error}"
    );
    connection.execute_batch("ROLLBACK").expect("roll back");

    assert_eq!(dump(&path), before);
}

#[test]
fn migrating_leaves_all_36_capture_triggers_with_the_guard() {
    let (_guard, _path, connection) = migrated_database();

    let mut expected = Vec::new();
    for table in BUSINESS_TABLES {
        for event in ["delete", "insert", "update"] {
            expected.push(format!("capture_{table}_{event}"));
        }
    }
    expected.sort();
    assert_eq!(expected.len(), 36);
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'capture\\_%' ESCAPE '\\' ORDER BY name"
        ),
        expected
    );
    assert_eq!(
        texts(
            &connection,
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'capture\\_%' ESCAPE '\\' AND instr(sql, 'UNLOGGED_WRITE') > 0 ORDER BY name"
        ),
        expected
    );
}

#[test]
fn insert_or_replace_cannot_overwrite_a_logged_change() {
    let (_guard, _path, connection) = fresh_database();
    let stored = |connection: &Connection| {
        texts(
            connection,
            "SELECT id || ' ' || device || ' ' || seq || ' ' || hex(payload) FROM \"Change\" ORDER BY id",
        )
    };
    let before = stored(&connection);
    let columns =
        "device, seq, clockMs, counter, formatVersion, appVersion, recordedAt, resolves, payload, status";
    let values = "clockMs, counter, formatVersion, appVersion, recordedAt, resolves, x'00', status";

    for (label, sql) in [
        (
            "the same id",
            format!(
                "INSERT OR REPLACE INTO \"Change\" (id, {columns}) SELECT id, device, seq + 1000, {values} FROM \"Change\" LIMIT 1"
            ),
        ),
        (
            "the same device and seq",
            format!(
                "INSERT OR REPLACE INTO \"Change\" (id, {columns}) SELECT id + 1000, device, seq, {values} FROM \"Change\" LIMIT 1"
            ),
        ),
        (
            "the same device and seq, without an id",
            format!(
                "REPLACE INTO \"Change\" ({columns}) SELECT device, seq, {values} FROM \"Change\" LIMIT 1"
            ),
        ),
    ] {
        let error = connection.execute_batch(&sql).expect_err(label);
        assert!(error.to_string().contains("IMMUTABLE"), "{label}: {error}");
        assert_eq!(stored(&connection), before, "{label}");
    }

    // A change that overwrites nothing is still accepted, with or without an id.
    connection
        .execute_batch(&format!(
            "INSERT INTO \"Change\" ({columns}) SELECT device, seq + 1000, {values} FROM \"Change\" LIMIT 1"
        ))
        .expect("a new change");
}

/// `seen()` in `sync/transaction.rs` runs this on every logged change.
const NEEDS_UPDATE_SEARCH: &str =
    "SELECT d.localId, d.deviceId, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
             WHERE c.status = 'needs_update' ORDER BY d.deviceId, c.seq";

#[test]
fn the_search_for_changes_needing_an_update_uses_the_partial_index() {
    // A Windows checkout has CRLF line endings.
    let source = include_str!("../src/sync/transaction.rs").replace("\r\n", "\n");
    assert!(
        source.contains(&NEEDS_UPDATE_SEARCH.replace('"', "\\\"")),
        "this test must explain the query that commit runs"
    );
    let (_guard, _path, connection) = fresh_database();

    let plan = connection
        .prepare(&format!("EXPLAIN QUERY PLAN {NEEDS_UPDATE_SEARCH}"))
        .expect("prepare")
        .query_map([], |row| row.get::<_, String>(3))
        .expect("plan")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("plan rows");

    assert!(
        plan.iter()
            .any(|step| step.contains("Change_needs_update_idx")),
        "{plan:?}"
    );
}

#[test]
fn the_log_tables_are_laid_out_as_measured() {
    let (_guard, _path, connection) = migrated_database();

    let columns = texts(
        &connection,
        "SELECT name FROM pragma_table_info('Change') ORDER BY cid",
    );
    let position = |name: &str| columns.iter().position(|column| column == name);
    assert!(position("status") < position("payload"), "{columns:?}");
    assert!(position("resolves") < position("payload"), "{columns:?}");

    assert_eq!(
        texts(
            &connection,
            "SELECT CAST(wr AS TEXT) FROM pragma_table_list('ChangeTouch')"
        ),
        ["1"]
    );
}

#[test]
fn a_database_connection_keeps_temporary_data_in_memory() {
    let (_guard, path, connection) = migrated_database();
    drop(connection);

    let db = Db::open_existing(&path).expect("open");
    let connection = db.0.lock().expect("lock");
    let temp_store: i64 = connection
        .query_row("PRAGMA temp_store", [], |row| row.get(0))
        .expect("temp_store");

    assert_eq!(temp_store, 2);
}

/// Startup on every kind of database must pass with the guard on, and leave it on.
#[test]
fn startup_succeeds_with_the_guard_on() {
    fn start(path: &Path, label: &str) {
        let db =
            startup::run_with_paths(path, None).unwrap_or_else(|error| panic!("{label}: {error}"));
        let connection = db.0.lock().expect("lock");
        assert_idle(&connection);
        assert_unlogged(
            &connection,
            label,
            "UPDATE Inventory SET name = name || 'x'",
        );
    }
    /// A database holding business data, stopped just before `migration`.
    fn old_database(path: &Path, migration: &str) {
        let connection = Connection::open(path).expect("new database");
        migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
        for (name, sql) in migrate::MIGRATIONS {
            if *name == migration {
                break;
            }
            migrate::apply_migration(&connection, name, sql).expect("migration");
        }
        connection
            .execute_batch(&format!(
                "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('old', 'Old', '{NOW}', '{NOW}');
                 INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES ('u', 'A', 'B', 'ab', 'x', 'admin', '{NOW}', '{NOW}');"
            ))
            .expect("old data");
    }
    let directory = common::temp_dir().expect("temporary directory");
    let _guard = TempDirGuard(directory.clone());

    for (folder, migration) in [
        ("before-ledger", "20261221000000_stock_payment_history"),
        ("before-change-log", "20261222000000_change_log"),
    ] {
        let path = directory.join(folder).join("app.db");
        fs::create_dir_all(directory.join(folder)).expect("folder");
        old_database(&path, migration);
        start(&path, folder);
        start(&path, &format!("{folder}, reopened"));
    }

    let path = directory.join("new-install").join("app.db");
    start(&path, "new install");
    for mode in ["local", "apply"] {
        Connection::open(&path)
            .expect("open")
            .execute("UPDATE SyncState SET mode = ?1", [mode])
            .expect("leave the mode behind");
        start(&path, &format!("reopened in mode {mode}"));
    }
}
