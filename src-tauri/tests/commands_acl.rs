#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::products::{
    DayRange, ProductBatchFilter, ProductBatchInput, ProductBatchListParams, ProductBatchSort,
};
use inventory_management::purchases::{
    self, PurchaseFilter, PurchaseInput, PurchaseLineInput, PurchaseListParams,
    PurchasePaymentInput, PurchaseSort, PurchaseStatus,
};
use rusqlite::Connection;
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
fn purchase_error_codes_serialize_and_preserve_public_details() {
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
    ] {
        let domain = if command.contains("purchase") {
            "purchases"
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
fn purchase_repo_stubs_return_not_implemented() {
    let connection = Connection::open_in_memory().unwrap();
    let params = PurchaseListParams {
        page: 1,
        sort: None,
        direction: None,
        filter: PurchaseFilter::default(),
    };
    let input = PurchaseInput {
        user_id: "user".to_owned(),
        paid_amount: 0.0,
        discount: None,
        date: "2026-12-09T00:00:00.000Z".to_owned(),
        pay_due_date: "2026-12-09T00:00:00.000Z".to_owned(),
        provider_id: None,
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products: Vec::new(),
    };
    let payment = PurchasePaymentInput {
        amount: 1.0,
        pay_due_date: "2026-12-09T00:00:00.000Z".to_owned(),
    };
    let errors = [
        purchases::list::list_paginated(&connection, "inventory", &params).unwrap_err(),
        purchases::list::get_purchase_items(&connection, "purchase").unwrap_err(),
        purchases::list::get_provider_purchases(&connection, "inventory", "provider").unwrap_err(),
        purchases::write::create(&connection, "inventory", &input).unwrap_err(),
        purchases::write::update_with_items(&connection, "inventory", "purchase", &input)
            .unwrap_err(),
        purchases::write::update_payment(&connection, "purchase", &payment).unwrap_err(),
        purchases::write::delete(&connection, "purchase").unwrap_err(),
    ];
    assert!(errors
        .iter()
        .all(|error| error.code == ErrorCode::NotImplemented));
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
