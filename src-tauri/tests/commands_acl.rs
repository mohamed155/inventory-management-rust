#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use inventory_management::contacts::SortDirection;
use inventory_management::error::ErrorCode;
use inventory_management::products::{
    repo, DayRange, ProductBatchFilter, ProductBatchInput, ProductBatchListParams, ProductBatchSort,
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
    ] {
        assert!(
            lib_rs.contains(&format!("products::commands::{command}")),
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
fn product_repository_signatures_are_registered_stubs() {
    let connection = rusqlite::Connection::open_in_memory().expect("in-memory connection");
    let params = ProductBatchListParams {
        page: 1,
        sort: None,
        direction: None,
        filter: ProductBatchFilter::default(),
    };
    let input = ProductBatchInput {
        id: None,
        product_id: None,
        name: None,
        description: None,
        unit_price: None,
        is_expirable: None,
        quantity: 1,
        production_date: None,
        expiration_date: None,
    };
    let results = [
        repo::list_paginated(&connection, "inventory", &params).map(|_| ()),
        repo::list_batches(&connection, "inventory").map(|_| ()),
        repo::list_products(&connection, "inventory").map(|_| ()),
        repo::create(&connection, "inventory", &input).map(|_| ()),
        repo::update(&connection, "batch", &input).map(|_| ()),
        repo::delete(&connection, "batch").map(|_| ()),
    ];
    for result in results {
        assert_eq!(
            result.expect_err("repository stub").code,
            ErrorCode::NotImplemented
        );
    }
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
