#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::products::{
    DayRange, ProductBatchFilter, ProductBatchInput, ProductBatchListParams, ProductBatchSort,
};
use inventory_management::purchases::{
    PurchaseInput, PurchaseLineInput, PurchaseListParams, PurchaseSort, PurchaseStatus,
};
use inventory_management::sales::{
    SaleFilter, SaleLineInput, SaleListParams, SalePaymentInput, SaleSort, SaleStatus,
};
use serde_json::Value;

#[test]
fn product_error_codes_serialize_to_stable_ipc_names() {
    assert_eq!(
        serde_json::to_string(&ErrorCode::ProductNotInInventory).unwrap(),
        "\"PRODUCT_NOT_IN_INVENTORY\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::BatchInUse).unwrap(),
        "\"BATCH_IN_USE\""
    );
}

#[test]
fn domain_error_codes_serialize_and_preserve_public_details() {
    let codes = [
        (
            ErrorCode::ProviderNotInInventory,
            "PROVIDER_NOT_IN_INVENTORY",
        ),
        (
            ErrorCode::PurchaseNotInInventory,
            "PURCHASE_NOT_IN_INVENTORY",
        ),
        (ErrorCode::PurchaseStockSold, "PURCHASE_STOCK_SOLD"),
        (ErrorCode::InsufficientStock, "INSUFFICIENT_STOCK"),
        (
            ErrorCode::CustomerNotInInventory,
            "CUSTOMER_NOT_IN_INVENTORY",
        ),
        (ErrorCode::SaleNotInInventory, "SALE_NOT_IN_INVENTORY"),
    ];
    for (code, serialized) in codes {
        assert_eq!(
            serde_json::to_string(&code).unwrap(),
            format!("\"{serialized}\"")
        );
        let error = inventory_management::error::AppError::with_detail(code, "product-1:7");
        assert_eq!(error.detail.as_deref(), Some("product-1:7"));
    }
}

#[test]
fn product_commands_are_registered_in_all_three_surfaces() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read lib.rs");
    let build_rs = fs::read_to_string(root.join("build.rs")).expect("read build.rs");
    let capability: Value = serde_json::from_slice(
        &fs::read(root.join("capabilities/main.json")).expect("read main capability"),
    )
    .expect("parse capability");
    let permissions = capability["permissions"]
        .as_array()
        .expect("permission array");

    for command in [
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
    ] {
        let domain = if command.contains("purchase") {
            "purchases"
        } else if command.contains("sale") {
            "sales"
        } else {
            "products"
        };
        assert!(
            lib_rs.contains(&format!("{domain}::commands::{command}")),
            "{command} missing from collect_commands!"
        );
        assert!(
            quoted_names(&build_rs, ".commands(&[", "])").contains(&command.to_owned()),
            "{command} missing from AppManifest"
        );
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(
            permissions.iter().any(|value| value
                .as_str()
                .is_some_and(|value| value.ends_with(&permission))),
            "{permission} missing from capabilities/main.json"
        );
    }
}

#[test]
fn product_request_types_are_closed_and_encode_the_contract_sort_names() {
    let params: ProductBatchListParams = serde_json::from_str(
        r#"{"page":1,"sort":"productionDate","direction":"asc","filter":{"productionDate":{"from":"2026-12-09T00:00:00.000Z","to":"2026-12-09T23:59:59.999Z"}}}"#,
    )
    .expect("deserialize closed list params");
    assert_eq!(params.sort, Some(ProductBatchSort::ProductionDate));
    assert_eq!(params.direction, Some(SortDirection::Asc));
    assert!(serde_json::from_str::<ProductBatchListParams>(
        r#"{"page":1,"filter":{},"sortText":"anything"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<ProductBatchFilter>(r#"{"quantity":0,"other":1}"#).is_err());
    assert!(serde_json::from_str::<DayRange>(r#"{"from":"a","to":"b","other":1}"#).is_err());
    assert!(serde_json::from_str::<ProductBatchInput>(r#"{"quantity":1,"other":1}"#).is_err());
}

#[test]
fn purchase_request_types_are_closed_and_encode_the_contract_names() {
    let params: PurchaseListParams = serde_json::from_str(
        r#"{"page":1,"sort":"providerName","direction":"desc","filter":{"date":{"from":"2026-12-09T00:00:00.000Z","to":"2026-12-09T23:59:59.999Z"},"status":"paid"}}"#,
    )
    .unwrap();
    assert_eq!(params.sort, Some(PurchaseSort::ProviderName));
    assert_eq!(params.filter.status, Some(PurchaseStatus::Paid));
    assert!(serde_json::from_str::<PurchaseListParams>(
        r#"{"page":1,"filter":{},"surprise":true}"#
    )
    .is_err());
    assert!(serde_json::from_str::<PurchaseInput>(
        r#"{"userId":"u","paidAmount":0,"date":"d","payDueDate":"p","products":[],"other":1}"#
    )
    .is_err());
    assert!(serde_json::from_str::<PurchaseLineInput>(
        r#"{"quantity":1,"unitPrice":1,"unexpected":true}"#
    )
    .is_err());
}

#[test]
fn sales_commands_are_registered_in_all_three_surfaces() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read lib.rs");
    let build_rs = fs::read_to_string(root.join("build.rs")).expect("read build.rs");
    let capability: Value = serde_json::from_slice(
        &fs::read(root.join("capabilities/main.json")).expect("read main capability"),
    )
    .expect("parse capability");
    let permissions = capability["permissions"]
        .as_array()
        .expect("permission array");

    for command in [
        "get_sales_paginated",
        "create_sale",
        "update_sale_with_items",
        "update_sale",
        "delete_sale",
        "get_sale_items",
        "get_customer_sales",
    ] {
        assert!(
            lib_rs.contains(&format!("sales::commands::{command}")),
            "{command} missing from collect_commands!"
        );
        assert!(
            quoted_names(&build_rs, ".commands(&[", "])").contains(&command.to_owned()),
            "{command} missing from AppManifest"
        );
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(
            permissions.iter().any(|value| value
                .as_str()
                .is_some_and(|value| value.ends_with(&permission))),
            "{permission} missing from capabilities/main.json"
        );
    }
}

#[test]
fn unlock_session_is_registered_in_every_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (file, entry) in [
        ("src/lib.rs", "users::commands::unlock_session"),
        ("build.rs", "\"unlock_session\""),
        ("capabilities/main.json", "\"allow-unlock-session\""),
        ("capabilities/mobile.json", "\"allow-unlock-session\""),
    ] {
        let source = fs::read_to_string(root.join(file)).expect("read the surface");
        assert!(source.contains(entry), "{entry} missing from {file}");
    }
}

#[test]
fn sales_request_types_are_closed_and_encode_the_contract_names() {
    let params: SaleListParams = serde_json::from_str(
        r#"{"page":1,"sort":"customerName","direction":"desc","filter":{"date":{"from":"2026-12-09T00:00:00.000Z","to":"2026-12-09T23:59:59.999Z"},"paidAmount":0,"status":"partial"}}"#,
    )
    .expect("deserialize closed sale params");
    assert_eq!(params.sort, Some(SaleSort::CustomerName));
    assert_eq!(params.direction, Some(SortDirection::Desc));
    assert_eq!(params.filter.status, Some(SaleStatus::Partial));
    assert_eq!(params.filter.paid_amount, Some(0.0));
    assert!(
        serde_json::from_str::<SaleListParams>(r#"{"page":1,"filter":{},"unknown":true}"#).is_err()
    );
    assert!(serde_json::from_str::<SaleFilter>(r#"{"status":"unpaid"}"#).is_err());
    assert!(serde_json::from_str::<DayRange>(r#"{"from":"a","to":"b","other":1}"#).is_err());
    assert!(serde_json::from_str::<SaleLineInput>(
        r#"{"id":"p","quantity":1,"unitPrice":1,"batchId":"b"}"#
    )
    .is_err());
    assert!(serde_json::from_str::<SalePaymentInput>(
        r#"{"amount":10,"payDueDate":"2027-01-01","extra":1}"#
    )
    .is_err());
}

fn quoted_names(source: &str, marker: &str, terminator: &str) -> Vec<String> {
    let start = source
        .find(marker)
        .unwrap_or_else(|| panic!("missing marker {marker}"));
    let content = source[start + marker.len()..]
        .split_once(terminator)
        .map(|(content, _)| content)
        .unwrap_or_else(|| panic!("missing terminator {terminator} after {marker}"));
    content
        .split('"')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, value)| value.to_owned())
        .collect()
}

#[test]
fn every_collected_command_has_a_generated_and_granted_allow_permission() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read lib.rs");
    let build_rs = fs::read_to_string(root.join("build.rs")).expect("read build.rs");
    let capability: Value = serde_json::from_slice(
        &fs::read(root.join("capabilities/main.json")).expect("read main capability"),
    )
    .expect("parse capability");

    let collect_start = lib_rs
        .find("collect_commands![")
        .expect("collect_commands list")
        + "collect_commands![".len();
    let collect_body = lib_rs[collect_start..]
        .split_once("])")
        .map(|(body, _)| body)
        .expect("close collect_commands list");
    let commands = collect_body
        .split(',')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(|path| path.rsplit("::").next().unwrap_or(path).to_owned())
        .collect::<Vec<_>>();
    assert!(!commands.is_empty(), "at least one command is registered");

    let generated = quoted_names(&build_rs, ".commands(&[", "])");
    let permissions = capability["permissions"]
        .as_array()
        .expect("capability permissions array")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();

    for command in commands {
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(
            generated.contains(&command),
            "{command} is registered but has no generated AppManifest permission"
        );
        assert!(
            permissions.iter().any(|value| value.ends_with(&permission)),
            "{command} is registered but {permission} is not granted in main.json"
        );
    }
}

/// Spec 009 research R2: the same command list is allowed on every platform. `main.json` keeps the window
/// permissions for desktop; `mobile.json` grants the same commands on phones, without window permissions.
#[test]
fn every_command_is_allowed_on_desktop_and_on_mobile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib_rs = fs::read_to_string(root.join("src/lib.rs")).expect("read lib.rs");
    let start = lib_rs
        .find("collect_commands![")
        .expect("collect_commands! in lib.rs");
    let end = start
        + lib_rs[start..]
            .find("])")
            .expect("end of collect_commands!");
    let commands: Vec<String> = lib_rs[start + "collect_commands![".len()..end]
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.rsplit("::").next().unwrap().to_owned())
        .collect();
    assert!(commands.len() > 60, "parsed {} commands", commands.len());

    let read = |name: &str| -> Value {
        serde_json::from_slice(&fs::read(root.join("capabilities").join(name)).expect(name))
            .expect("parse capability")
    };
    let desktop = read("main.json");
    let mobile = read("mobile.json");
    let platforms = |capability: &Value| -> Vec<String> {
        capability["platforms"]
            .as_array()
            .expect("platforms array")
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(platforms(&desktop), ["windows", "macOS", "linux"]);
    assert_eq!(platforms(&mobile), ["android", "iOS"]);

    let permissions = |capability: &Value| -> Vec<String> {
        capability["permissions"]
            .as_array()
            .expect("permission array")
            .iter()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    };
    let desktop_permissions = permissions(&desktop);
    let mobile_permissions = permissions(&mobile);
    for permission in [
        "core:app:allow-register-listener",
        "core:app:allow-remove-listener",
    ] {
        assert!(
            mobile_permissions.contains(&permission.to_owned()),
            "Android back handler requires {permission}"
        );
    }
    for command in &commands {
        let permission = format!("allow-{}", command.replace('_', "-"));
        assert!(
            desktop_permissions.contains(&permission),
            "main.json lacks {permission}"
        );
        assert!(
            mobile_permissions.contains(&permission),
            "mobile.json lacks {permission}"
        );
    }
    assert!(
        mobile_permissions
            .iter()
            .all(|permission| !permission.starts_with("core:window:")),
        "mobile.json must not grant window permissions"
    );
}

#[test]
fn the_conflict_read_commands_are_registered_in_every_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for command in [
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
    ] {
        let permission = format!("\"allow-{}\"", command.replace('_', "-"));
        for (file, entry) in [
            ("src/lib.rs", format!("conflicts::commands::{command}")),
            ("build.rs", format!("\"{command}\"")),
            ("capabilities/main.json", permission.clone()),
            ("capabilities/mobile.json", permission.clone()),
        ] {
            let source = fs::read_to_string(root.join(file)).expect("read the surface");
            assert!(source.contains(&entry), "{entry} missing from {file}");
        }
    }
}
