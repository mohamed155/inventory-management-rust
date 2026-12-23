#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

/*
 * Electron providers.test.ts traceability:
 * - getAllProvidersPaginated / “returns page 1 of 10 with total of 15” ->
 *   paginated_provider_list_returns_ten_rows_and_total_across_two_pages
 * - getAllProvidersPaginated / “sorts by name ascending” -> provider_name_sort_is_ascending
 * - getAllProviders / “returns only id and name fields” -> picker_lists_match_golden_order_and_fields
 * - phone uniqueness / “stores a blank phone as null and allows multiple phone-less providers” ->
 *   create_normalizes_blank_phones_and_allows_multiple_null_phones
 * - phone uniqueness / “rejects creating a provider with an already-used phone” ->
 *   create_rejects_duplicate_and_padded_phone
 * - phone uniqueness / “rejects updating a provider to a phone used by another provider” ->
 *   update_rejects_duplicate_phone_but_allows_its_own
 * - CRUD round-trip / “creates, updates, and deletes a provider” ->
 *   provider_create_and_update_preserve_exact_values_and_format_dates plus
 *   delete_returns_provider_and_inventory_delete_cascades_providers
 */

mod common;

/// The admin in the contacts fixture.
const USER: &str = "contacts-fixture-user";

use std::path::PathBuf;

use inventory_management::contacts::{Page, SortDirection};
use inventory_management::db::Db;
use inventory_management::error::ErrorCode;
use inventory_management::providers::repo;
use inventory_management::providers::{
    Provider, ProviderFilter, ProviderInput, ProviderListParams, ProviderPick, ProviderSort,
};
use rusqlite::{params, Connection};

fn contacts_db() -> (PathBuf, Db) {
    common::contacts_fixture().expect("copy and open contacts fixture")
}

fn list_params(
    page: u32,
    sort: Option<ProviderSort>,
    direction: Option<SortDirection>,
) -> ProviderListParams {
    ProviderListParams {
        page,
        sort,
        direction,
        filter: ProviderFilter::default(),
    }
}

fn input(name: &str, phone: Option<&str>, address: Option<&str>) -> ProviderInput {
    ProviderInput {
        name: name.to_owned(),
        phone: phone.map(str::to_owned),
        address: address.map(str::to_owned),
    }
}

fn insert_provider(
    connection: &Connection,
    id: &str,
    inventory_id: &str,
    name: &str,
    phone: Option<&str>,
    address: Option<&str>,
) {
    common::seed(connection, |connection| connection.execute(
            "INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, ?4, ?5, '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            params![id, name, phone, address, inventory_id],
        ))
        .expect("insert test provider");
}

fn params_from_golden(case: &common::ContactsGoldenCase) -> ProviderListParams {
    let sort = match case.params.sort.as_deref() {
        None => None,
        Some("name") => Some(ProviderSort::Name),
        Some("phone") => Some(ProviderSort::Phone),
        Some("address") => Some(ProviderSort::Address),
        Some(other) => panic!("unknown provider sort in golden fixture: {other}"),
    };
    let direction = match case.params.direction.as_deref() {
        None => None,
        Some("asc") => Some(SortDirection::Asc),
        Some("desc") => Some(SortDirection::Desc),
        Some(other) => panic!("unknown sort direction in golden fixture: {other}"),
    };
    ProviderListParams {
        page: case.params.page,
        sort,
        direction,
        filter: ProviderFilter {
            name: case.params.filter.get("name").cloned().flatten(),
            phone: case.params.filter.get("phone").cloned().flatten(),
            address: case.params.filter.get("address").cloned().flatten(),
        },
    }
}

fn ids(rows: &[Provider]) -> Vec<String> {
    rows.iter().map(|provider| provider.id.clone()).collect()
}

#[test]
fn paginated_provider_list_returns_ten_rows_and_total_across_two_pages() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    common::seed(&connection, |connection| {
        connection.execute(
            "DELETE FROM Provider WHERE inventoryId = ?1",
            ["contacts-inventory-b"],
        )
    })
    .expect("clear inventory B providers");
    for index in 0..15 {
        insert_provider(
            &connection,
            &format!("page-provider-{index:02}"),
            "contacts-inventory-b",
            &format!("Provider {index:02}"),
            Some(&format!("800{index:08}")),
            None,
        );
    }

    let first = repo::list_paginated(
        &connection,
        "contacts-inventory-b",
        &list_params(1, None, None),
    )
    .expect("page one");
    assert_eq!(first.data.len(), 10);
    assert_eq!(first.total, 15);
    let second = repo::list_paginated(
        &connection,
        "contacts-inventory-b",
        &list_params(2, None, None),
    )
    .expect("page two");
    assert_eq!(second.data.len(), 5);
    assert_eq!(second.total, 15);
}

#[test]
fn provider_name_sort_is_ascending() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    common::seed(&connection, |connection| {
        connection.execute(
            "DELETE FROM Provider WHERE inventoryId = ?1",
            ["contacts-inventory-b"],
        )
    })
    .expect("clear inventory B providers");
    for (id, name, phone) in [
        ("sort-zeta", "Zeta Corp", "70000000001"),
        ("sort-alpha", "Alpha Co", "70000000002"),
        ("sort-beta", "Beta Ltd", "70000000003"),
    ] {
        insert_provider(
            &connection,
            id,
            "contacts-inventory-b",
            name,
            Some(phone),
            None,
        );
    }

    let result = repo::list_paginated(
        &connection,
        "contacts-inventory-b",
        &list_params(1, Some(ProviderSort::Name), Some(SortDirection::Asc)),
    )
    .expect("sorted page");
    assert_eq!(result.data[0].name, "Alpha Co");
}

#[test]
fn golden_list_matrix_matches_current_provider_actions() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let golden = common::contacts_golden().expect("load contacts golden");
    for case in golden.providers.cases {
        let result: Page<Provider> =
            repo::list_paginated(&connection, &case.inventory_id, &params_from_golden(&case))
                .unwrap_or_else(|error| {
                    panic!("list case {:?} failed: {error:?}", case.params.page)
                });
        assert_eq!(
            ids(&result.data),
            case.expected_ids,
            "case: {:?}",
            case.params.page
        );
        assert_eq!(
            result.total,
            i32::try_from(case.total).expect("golden total fits IPC")
        );
    }
}

#[test]
fn provider_list_is_inventory_scoped_even_with_a_filter() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let mut params = list_params(1, None, None);
    params.filter.phone = Some("020".to_owned());
    let result = repo::list_paginated(&connection, "contacts-inventory-b", &params)
        .expect("inventory B filtered list");
    assert!(result
        .data
        .iter()
        .all(|provider| provider.inventory_id == "contacts-inventory-b"));
    assert!(result.total <= 5);
}

#[test]
fn provider_list_params_reject_unknown_fields() {
    let parsed = serde_json::from_value::<ProviderListParams>(serde_json::json!({
        "page": 1,
        "sort": null,
        "direction": null,
        "filter": {"name": null, "phone": null, "address": null},
        "unsafe": "anything"
    }));
    assert!(parsed.is_err());
}

#[test]
fn create_normalizes_blank_phones_and_allows_multiple_null_phones() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let first = repo::create(
        &connection,
        "contacts-inventory-b",
        &input("No phone one", Some(""), Some("")),
        USER,
    )
    .expect("create with blank phone");
    let second = repo::create(
        &connection,
        "contacts-inventory-b",
        &input("No phone two", Some("   "), None),
        USER,
    )
    .expect("create with whitespace phone");
    assert_eq!(first.phone, None);
    assert_eq!(second.phone, None);
    assert_ne!(first.id, second.id);
}

#[test]
fn create_rejects_duplicate_and_padded_phone() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let existing: String = connection
        .query_row(
            "SELECT phone FROM Provider WHERE id = 'contacts-provider-a-014'",
            [],
            |row| row.get(0),
        )
        .expect("existing fixture phone");
    for phone in [&existing, &format!("  {existing}  ")] {
        let error = repo::create(
            &connection,
            "default",
            &input("Duplicate phone", Some(phone), None),
            USER,
        )
        .expect_err("duplicate phone should fail");
        assert_eq!(error.code, ErrorCode::PhoneConflict);
    }
}

#[test]
fn create_maps_missing_inventory_and_allows_phone_used_by_customer() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let error = repo::create(
        &connection,
        "missing-inventory",
        &input("Missing inventory", None, None),
        USER,
    )
    .expect_err("missing inventory should fail");
    assert_eq!(error.code, ErrorCode::NotFound);

    let customer_phone = "customer-only-provider-shared";
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Customer (id, firstname, lastname, phone, address, inventoryId, createdAt, updatedAt) \
             VALUES ('customer-only-phone', 'Phone', 'Owner', ?1, NULL, 'default', \
                     '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00')",
            [customer_phone],
        ))
        .expect("insert customer with cross-domain phone");
    let created = repo::create(
        &connection,
        "default",
        &input("Cross-domain phone", Some(customer_phone), None),
        USER,
    )
    .expect("same phone across customer and provider is allowed");
    assert_eq!(created.phone.as_deref(), Some(customer_phone));
    let provider_phone = "020186";
    let created_in_other_inventory = repo::create(
        &connection,
        "contacts-inventory-b",
        &input("Other inventory phone", Some(provider_phone), None),
        USER,
    )
    .expect("same provider phone in another inventory is allowed");
    assert_eq!(
        created_in_other_inventory.phone.as_deref(),
        Some(provider_phone)
    );
}

#[test]
fn update_rejects_duplicate_phone_but_allows_its_own() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let first = repo::get_by_id(&connection, "contacts-provider-a-014")
        .expect("lookup first")
        .expect("first provider");
    let second = repo::create(
        &connection,
        "default",
        &input("Second owner", Some("own-phone-test"), None),
        USER,
    )
    .expect("create second owner");
    let own_phone = second.phone.clone();
    let own_update = repo::update(
        &connection,
        &second.id,
        &input(
            "Second owner renamed",
            own_phone.as_deref(),
            Some("own address"),
        ),
        USER,
    )
    .expect("updating with its own phone is allowed");
    assert_eq!(own_update.phone, own_phone);

    let error = repo::update(
        &connection,
        &second.id,
        &input("Second owner", first.phone.as_deref(), None),
        USER,
    )
    .expect_err("phone owned by another provider should fail");
    assert_eq!(error.code, ErrorCode::PhoneConflict);
    assert_eq!(
        repo::get_by_id(&connection, &second.id)
            .expect("lookup after failed update")
            .expect("provider remains")
            .phone,
        own_phone
    );
}

#[test]
fn provider_create_and_update_preserve_exact_values_and_format_dates() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let created = repo::create(
        &connection,
        "default",
        &input(" A ", Some(" 0100 "), Some("  ")),
        USER,
    )
    .expect("create exact values");
    assert_eq!(created.name, " A ");
    assert_eq!(created.phone.as_deref(), Some("0100"));
    assert_eq!(created.address.as_deref(), Some("  "));
    assert!(created.created_at.ends_with('Z'));
    assert!(created.updated_at.ends_with('Z'));

    std::thread::sleep(std::time::Duration::from_millis(5));
    let updated = repo::update(
        &connection,
        &created.id,
        &input(" Updated ", Some("0100"), Some(" address ")),
        USER,
    )
    .expect("update exact values");
    assert_eq!(updated.name, " Updated ");
    assert_eq!(updated.address.as_deref(), Some(" address "));
    assert_eq!(updated.created_at, created.created_at);
    assert_ne!(updated.updated_at, created.updated_at);
}

#[test]
fn provider_name_and_address_have_no_length_limit() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let long_value = "x".repeat(10_000);
    let created = repo::create(
        &connection,
        "default",
        &input(&long_value, None, Some(&long_value)),
        USER,
    )
    .expect("create long provider");
    assert_eq!(created.name, long_value);
    assert_eq!(created.address.as_deref(), Some(long_value.as_str()));
}

#[test]
fn provider_create_unique_index_guard_rolls_back_trigger_insert() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER provider_create_conflict
             BEFORE INSERT ON Provider WHEN NEW.name = 'trigger create'
             BEGIN
               INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt)
               VALUES ('trigger-create-peer', 'trigger peer', NEW.phone, NULL, NEW.inventoryId,
                       '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             END;",
        )
        .expect("create insert trigger");
    let error = repo::create(
        &connection,
        "default",
        &input("trigger create", Some("trigger-create-phone"), None),
        USER,
    )
    .expect_err("unique index remains the final guard");
    assert_eq!(error.code, ErrorCode::PhoneConflict);
    let count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Provider WHERE phone = 'trigger-create-phone'",
            [],
            |row| row.get(0),
        )
        .expect("count trigger rows after rollback");
    assert_eq!(count, 0);
}

#[test]
fn provider_update_unique_index_guard_rolls_back_trigger_insert() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    insert_provider(
        &connection,
        "trigger-update-target",
        "default",
        "Update target",
        Some("old-update-phone"),
        None,
    );
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER provider_update_conflict
             BEFORE UPDATE ON Provider WHEN NEW.id = 'trigger-update-target'
             BEGIN
               INSERT INTO Provider (id, name, phone, address, inventoryId, createdAt, updatedAt)
               VALUES ('trigger-update-peer', 'trigger peer', NEW.phone, NULL, NEW.inventoryId,
                       '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             END;",
        )
        .expect("create update trigger");
    let error = repo::update(
        &connection,
        "trigger-update-target",
        &input("Update target", Some("new-update-phone"), None),
        USER,
    )
    .expect_err("unique index remains the final guard");
    assert_eq!(error.code, ErrorCode::PhoneConflict);
    let provider = repo::get_by_id(&connection, "trigger-update-target")
        .expect("lookup after rollback")
        .expect("target remains");
    assert_eq!(provider.phone.as_deref(), Some("old-update-phone"));
    let peer_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Provider WHERE id = 'trigger-update-peer'",
            [],
            |row| row.get(0),
        )
        .expect("count trigger row after rollback");
    assert_eq!(peer_count, 0);
}

#[test]
fn updating_missing_provider_returns_not_found() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let error = repo::update(
        &connection,
        "missing-provider-id",
        &input("Missing", None, None),
        USER,
    )
    .expect_err("missing provider should fail");
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn picker_lists_match_golden_order_and_fields() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let golden = common::contacts_golden().expect("load contacts golden");
    for picker_case in golden.providers.pickers {
        let providers: Vec<ProviderPick> =
            repo::list_all(&connection, &picker_case.inventory_id).expect("provider picker");
        let provider_ids: Vec<String> = providers
            .iter()
            .map(|provider| provider.id.clone())
            .collect();
        assert_eq!(provider_ids, picker_case.expected_ids);
        assert!(providers
            .iter()
            .all(|provider| !provider.id.is_empty() && !provider.name.is_empty()));
    }
}

#[test]
fn picker_query_uses_current_apps_selected_inventory_index() {
    let (path, _db) = contacts_db();
    let connection = Connection::open(path).expect("open fixture for query plan");
    let mut statement = connection
        .prepare("EXPLAIN QUERY PLAN SELECT id, name FROM Provider WHERE inventoryId = ?1 LIMIT -1 OFFSET 0")
        .expect("prepare picker query plan");
    let details = statement
        .query_map(["default"], |row| row.get::<_, String>(3))
        .expect("query picker plan")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("read picker plan");
    assert!(
        details
            .iter()
            .any(|detail| detail.contains("Provider_inventoryId_phone_key")),
        "unexpected picker query plan: {details:?}"
    );
}

#[test]
fn provider_lookup_returns_full_record_and_missing_is_none() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let golden = common::contacts_golden().expect("load contacts golden");
    let existing_case = golden
        .providers
        .lookups
        .iter()
        .find(|case| case.expected_id.is_some())
        .expect("existing lookup case");
    let provider = repo::get_by_id(&connection, &existing_case.id)
        .expect("lookup existing provider")
        .expect("provider exists");
    assert_eq!(
        provider.id,
        existing_case.expected_id.clone().expect("expected id")
    );
    assert_eq!(provider.id, "contacts-provider-a-001");
    assert_eq!(provider.name, "Repeated provider");
    assert_eq!(provider.phone, None);
    assert_eq!(provider.address, None);
    assert_eq!(provider.inventory_id, "default");
    assert!(provider.created_at.ends_with('Z'));
    assert!(provider.updated_at.ends_with('Z'));

    let missing_case = golden
        .providers
        .lookups
        .iter()
        .find(|case| case.expected_id.is_none())
        .expect("missing lookup case");
    assert_eq!(
        repo::get_by_id(&connection, &missing_case.id).expect("lookup missing provider"),
        None
    );
}

#[test]
fn deleting_provider_with_purchase_is_rejected_without_changes() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let provider_id = "contacts-provider-a-001";
    let provider_count_before: i64 = connection
        .query_row(
            "SELECT count(*) FROM Provider WHERE id = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .expect("provider count before delete");
    let purchase_count_before: i64 = connection
        .query_row(
            "SELECT count(*) FROM Purchase WHERE providerId = ?1",
            [provider_id],
            |row| row.get(0),
        )
        .expect("purchase count before delete");
    assert!(purchase_count_before > 0);

    let error = repo::delete(&connection, provider_id, USER)
        .expect_err("linked provider delete should fail");
    assert_eq!(error.code, ErrorCode::ProviderHasPurchases);
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM Provider WHERE id = ?1",
                [provider_id],
                |row| row.get::<_, i64>(0)
            )
            .expect("provider count after delete"),
        provider_count_before
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM Purchase WHERE providerId = ?1",
                [provider_id],
                |row| row.get::<_, i64>(0)
            )
            .expect("purchase count after delete"),
        purchase_count_before
    );
}

#[test]
fn provider_delete_foreign_key_guard_rolls_back_trigger_purchase() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let provider_id = "contacts-provider-a-002";
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER provider_delete_race
             BEFORE DELETE ON Provider WHEN OLD.id = 'contacts-provider-a-002'
             BEGIN
               INSERT INTO Purchase (id, userId, providerId, inventoryId, paidAmount, discount, date, payDueDate, createdAt, updatedAt)
               VALUES ('trigger-provider-purchase', 'contacts-fixture-user', OLD.id, OLD.inventoryId, 0, 0,
                       '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00',
                       '2026-01-01T00:00:00.000+00:00', '2026-01-01T00:00:00.000+00:00');
             END;",
        )
        .expect("create before-delete trigger");

    let error =
        repo::delete(&connection, provider_id, USER).expect_err("foreign key remains final guard");
    assert_eq!(error.code, ErrorCode::ProviderHasPurchases);
    assert!(repo::get_by_id(&connection, provider_id)
        .expect("lookup provider")
        .is_some());
    let triggered_purchase_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Purchase WHERE id = 'trigger-provider-purchase'",
            [],
            |row| row.get(0),
        )
        .expect("count trigger purchase after rollback");
    assert_eq!(triggered_purchase_count, 0);
}

#[test]
fn deleting_missing_provider_returns_not_found() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let error = repo::delete(&connection, "missing-provider-id", USER)
        .expect_err("missing provider delete should fail");
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[test]
fn delete_returns_provider_and_inventory_delete_cascades_providers() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let deleted =
        repo::delete(&connection, "contacts-provider-b-1", USER).expect("delete unlinked provider");
    assert_eq!(deleted.id, "contacts-provider-b-1");
    assert_eq!(deleted.name, "Provider 35");

    common::seed(&connection, |connection| {
        connection.execute(
            "DELETE FROM Inventory WHERE id = ?1",
            ["contacts-inventory-b"],
        )
    })
    .expect("delete inventory B");
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM Provider WHERE inventoryId = ?1",
            ["contacts-inventory-b"],
            |row| row.get(0),
        )
        .expect("count cascaded providers");
    assert_eq!(remaining, 0);
}

#[test]
fn a_successful_write_logs_one_change_and_a_failed_one_logs_none() {
    let (_path, db) = contacts_db();
    let connection = db.0.lock().expect("database lock");
    let count = || -> i64 {
        connection
            .query_row("SELECT count(*) FROM \"Change\"", [], |row| row.get(0))
            .expect("count changes")
    };
    let assert_idle = || {
        let idle: bool = connection
            .query_row(
                "SELECT mode = 'none' AND currentChange IS NULL AND NOT EXISTS (SELECT 1 FROM PendingOp) FROM SyncState",
                [],
                |row| row.get(0),
            )
            .expect("sync state");
        assert!(idle);
    };
    let assert_logged_by_user = || {
        let user_id: String = connection
            .query_row(
                "SELECT userId FROM \"Change\" ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("newest change");
        assert_eq!(user_id, USER);
    };

    let before = count();
    let first = repo::create(
        &connection,
        "default",
        &input("Log one", Some("log-phone-1"), None),
        USER,
    )
    .expect("create");
    assert_eq!(count(), before + 1);
    assert_logged_by_user();
    repo::update(
        &connection,
        &first.id,
        &input("Log changed", Some("log-phone-1"), None),
        USER,
    )
    .expect("update");
    assert_eq!(count(), before + 2);
    assert_logged_by_user();
    assert_idle();

    let second = repo::create(
        &connection,
        "default",
        &input("Log two", Some("log-phone-2"), None),
        USER,
    )
    .expect("create second");
    let written = count();
    let taken = input("Log taken", Some("log-phone-1"), None);
    let free = input("Log free", None, None);
    let failures = [
        (
            repo::create(&connection, "default", &taken, USER),
            ErrorCode::PhoneConflict,
        ),
        (
            repo::create(&connection, "missing-inventory", &free, USER),
            ErrorCode::NotFound,
        ),
        (
            repo::create(&connection, "default", &free, "nobody"),
            ErrorCode::NotFound,
        ),
        (
            repo::update(&connection, &second.id, &taken, USER),
            ErrorCode::PhoneConflict,
        ),
        (
            repo::update(&connection, &second.id, &free, "nobody"),
            ErrorCode::NotFound,
        ),
        (
            repo::delete(&connection, "contacts-provider-a-001", USER),
            ErrorCode::ProviderHasPurchases,
        ),
        (
            repo::delete(&connection, &second.id, "nobody"),
            ErrorCode::NotFound,
        ),
    ];
    for (result, code) in failures {
        assert_eq!(result.expect_err("write should fail").code, code);
    }
    assert_eq!(count(), written);
    assert_eq!(
        repo::get_by_id(&connection, &second.id).expect("lookup"),
        Some(second.clone())
    );
    assert_idle();

    repo::delete(&connection, &second.id, USER).expect("delete");
    assert_eq!(count(), written + 1);
    assert_logged_by_user();
    assert_idle();
}
