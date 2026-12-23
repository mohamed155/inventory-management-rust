/*
 * Current app parity map: tests/unit/prisma-actions/customers.test.ts
 * getAllCustomersPaginated / "returns page 1 of 10 with total of 15" -> paginated_customer_list_matches_current_page_examples
 * getAllCustomersPaginated / "returns page 2 with 5 remaining records" -> paginated_customer_list_matches_current_page_examples
 * getAllCustomersPaginated / "sorts by firstname ascending" -> paginated_customer_list_sorts_by_firstname_ascending
 * getAllCustomers / "returns only id, firstname, lastname fields" -> customer_picker_returns_only_id_and_name_fields_in_golden_order
 * phone uniqueness / "stores a blank phone as null and allows multiple phone-less customers" -> create_stores_blank_phone_as_null_and_allows_multiple_phone_less_customers
 * phone uniqueness / "rejects creating a customer with an already-used phone" -> create_and_update_enforce_trimmed_phone_uniqueness_per_inventory
 * phone uniqueness / "rejects updating a customer to a phone used by another customer" -> create_and_update_enforce_trimmed_phone_uniqueness_per_inventory
 * phone uniqueness / "allows updating a customer while keeping its own phone" -> create_and_update_enforce_trimmed_phone_uniqueness_per_inventory
 * CRUD round-trip / "creates, updates, and deletes a customer" -> create_and_update_preserve_untrimmed_names_and_addresses_and_refresh_dates; deleting_missing_customer_returns_not_found_and_success_returns_deleted_row
 */
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use inventory_management::contacts::SortDirection;
use inventory_management::customers::repo;
use inventory_management::customers::{
    Customer, CustomerFilter, CustomerInput, CustomerListParams, CustomerSort,
};
use inventory_management::error::ErrorCode;

mod common;

/// The admin in the contacts fixture.
const USER: &str = "contacts-fixture-user";

fn params_from_golden(case: &common::ContactsGoldenCase) -> CustomerListParams {
    let filter = &case.params.filter;
    CustomerListParams {
        page: case.params.page,
        sort: case.params.sort.as_deref().and_then(|sort| match sort {
            "firstname" => Some(CustomerSort::Firstname),
            "lastname" => Some(CustomerSort::Lastname),
            "phone" => Some(CustomerSort::Phone),
            "address" => Some(CustomerSort::Address),
            _ => None,
        }),
        direction: case
            .params
            .direction
            .as_deref()
            .and_then(|direction| match direction {
                "asc" => Some(SortDirection::Asc),
                "desc" => Some(SortDirection::Desc),
                _ => None,
            }),
        filter: CustomerFilter {
            firstname: filter.get("firstname").cloned().flatten(),
            lastname: filter.get("lastname").cloned().flatten(),
            phone: filter.get("phone").cloned().flatten(),
            address: filter.get("address").cloned().flatten(),
        },
    }
}

fn customer_ids(customers: &[Customer]) -> Vec<&str> {
    customers
        .iter()
        .map(|customer| customer.id.as_str())
        .collect()
}

#[test]
fn paginated_customer_list_matches_current_page_examples() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('page-example', 'Page example', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            [],
        ))
        .unwrap();
    for index in 0..15 {
        repo::create(
            &connection,
            "page-example",
            &input(
                &format!("First{index}"),
                &format!("Last{index}"),
                Some(&format!("010{:08}", index)),
                None,
            ),
            USER,
        )
        .unwrap();
    }
    let first = repo::list_paginated(
        &connection,
        "page-example",
        &CustomerListParams {
            page: 1,
            sort: None,
            direction: None,
            filter: CustomerFilter::default(),
        },
    )
    .unwrap();
    assert_eq!(first.data.len(), 10);
    assert_eq!(first.total, 15);

    let second = repo::list_paginated(
        &connection,
        "page-example",
        &CustomerListParams {
            page: 2,
            sort: None,
            direction: None,
            filter: CustomerFilter::default(),
        },
    )
    .unwrap();
    assert_eq!(second.data.len(), 5);
    assert_eq!(second.total, 15);
}

#[test]
fn paginated_customer_list_sorts_by_firstname_ascending() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let page = repo::list_paginated(
        &connection,
        "default",
        &CustomerListParams {
            page: 1,
            sort: Some(CustomerSort::Firstname),
            direction: Some(SortDirection::Asc),
            filter: CustomerFilter::default(),
        },
    )
    .unwrap();
    assert_eq!(page.data.len(), 10);
    assert!(page
        .data
        .windows(2)
        .all(|rows| rows[0].firstname <= rows[1].firstname));
}

#[test]
fn paginated_customer_list_is_scoped_to_inventory_even_with_filters() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let page = repo::list_paginated(
        &connection,
        "default",
        &CustomerListParams {
            page: 1,
            sort: None,
            direction: None,
            filter: CustomerFilter {
                firstname: Some("%".to_owned()),
                ..CustomerFilter::default()
            },
        },
    )
    .unwrap();
    assert_eq!(page.total, 34);
    assert!(page
        .data
        .iter()
        .all(|customer| customer.inventory_id == "default"));
}

#[test]
fn customer_list_params_reject_unknown_fields() {
    let result = serde_json::from_str::<CustomerListParams>(
        r#"{"page":1,"sort":null,"direction":null,"filter":{},"extra":true}"#,
    );
    assert!(result.is_err());
}

#[test]
fn customer_golden_paged_results_match_exact_order_and_total() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::contacts_golden().unwrap();
    for case in &golden.customers.cases {
        let actual =
            repo::list_paginated(&connection, &case.inventory_id, &params_from_golden(case))
                .unwrap();
        assert_eq!(
            customer_ids(&actual.data),
            case.expected_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            "case: {case:?}"
        );
        assert_eq!(
            actual.total,
            i32::try_from(case.total).unwrap(),
            "case: {case:?}"
        );
    }
}

fn input(
    firstname: &str,
    lastname: &str,
    phone: Option<&str>,
    address: Option<&str>,
) -> CustomerInput {
    CustomerInput {
        firstname: firstname.to_owned(),
        lastname: lastname.to_owned(),
        phone: phone.map(str::to_owned),
        address: address.map(str::to_owned),
    }
}

#[test]
fn create_stores_blank_phone_as_null_and_allows_multiple_phone_less_customers() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let first = repo::create(
        &connection,
        "default",
        &input("Blank", "One", Some("  "), None),
        USER,
    )
    .unwrap();
    let second = repo::create(
        &connection,
        "default",
        &input("Blank", "Two", Some(""), None),
        USER,
    )
    .unwrap();
    assert_eq!(first.phone, None);
    assert_eq!(second.phone, None);
}

#[test]
fn create_and_update_enforce_trimmed_phone_uniqueness_per_inventory() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let existing_phone: String = connection
        .query_row("SELECT phone FROM Customer WHERE inventoryId = 'default' AND phone IS NOT NULL AND phone <> '' LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let duplicate = repo::create(
        &connection,
        "default",
        &input(
            "Duplicate",
            "Phone",
            Some(&format!(" {existing_phone} ")),
            None,
        ),
        USER,
    )
    .unwrap_err();
    assert_eq!(duplicate.code, ErrorCode::PhoneConflict);

    let existing_id: String = connection
        .query_row(
            "SELECT id FROM Customer WHERE inventoryId = 'default' AND phone = ?",
            [&existing_phone],
            |row| row.get(0),
        )
        .unwrap();
    let (other_id, other_phone): (String, String) = connection
        .query_row("SELECT id, phone FROM Customer WHERE inventoryId = 'default' AND phone IS NOT NULL AND phone <> '' AND id <> ? LIMIT 1", [&existing_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    let update_duplicate = repo::update(
        &connection,
        &existing_id,
        &input("Keep", "Name", Some(&other_phone), None),
        USER,
    )
    .unwrap_err();
    assert_eq!(update_duplicate.code, ErrorCode::PhoneConflict);
    let keep_phone = repo::update(
        &connection,
        &existing_id,
        &input("Keep", "Name", Some(&format!(" {existing_phone} ")), None),
        USER,
    )
    .unwrap();
    assert_eq!(keep_phone.phone.as_deref(), Some(existing_phone.as_str()));

    let other_inventory = repo::create(
        &connection,
        "contacts-inventory-b",
        &input("Other", "Inventory", Some(&other_phone), None),
        USER,
    )
    .unwrap();
    assert_eq!(other_inventory.phone.as_deref(), Some(other_phone.as_str()));
    assert!(!other_id.is_empty());
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO Provider (id, name, phone, inventoryId, createdAt, updatedAt) VALUES ('5eed0000-0000-4000-8000-000000000002', 'Same phone', ?, 'default', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            [&existing_phone],
        ))
        .unwrap();
}

#[test]
fn create_and_update_preserve_untrimmed_names_and_addresses_and_refresh_dates() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let created = repo::create(
        &connection,
        "default",
        &input(" A ", " B ", None, Some("  ")),
        USER,
    )
    .unwrap();
    assert_eq!(created.firstname, " A ");
    assert_eq!(created.lastname, " B ");
    assert_eq!(created.address.as_deref(), Some("  "));
    assert!(created.created_at.ends_with('Z'));
    assert_eq!(created.created_at, created.updated_at);

    std::thread::sleep(std::time::Duration::from_millis(3));
    let updated = repo::update(
        &connection,
        &created.id,
        &input("Changed", "Name", None, Some(" C ")),
        USER,
    )
    .unwrap();
    assert_eq!(updated.address.as_deref(), Some(" C "));
    assert!(updated.updated_at.ends_with('Z'));
    assert!(updated.updated_at > created.updated_at);
}

#[test]
fn create_and_update_store_long_names_and_addresses_unchanged() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let long_value = "x".repeat(10_000);
    let created = repo::create(
        &connection,
        "default",
        &input(&long_value, "Long", None, Some(&long_value)),
        USER,
    )
    .unwrap();
    assert_eq!(created.firstname, long_value);
    assert_eq!(created.address.as_deref(), Some(long_value.as_str()));
    let updated = repo::update(
        &connection,
        &created.id,
        &input("Long", "Updated", None, Some(&long_value)),
        USER,
    )
    .unwrap();
    assert_eq!(updated.address.as_deref(), Some(long_value.as_str()));
}

#[test]
fn update_missing_customer_and_create_missing_inventory_return_not_found() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    assert_eq!(
        repo::update(
            &connection,
            "missing-customer",
            &input("X", "Y", None, None),
            USER
        )
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        repo::create(
            &connection,
            "missing-inventory",
            &input("X", "Y", None, None),
            USER
        )
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
}

#[test]
fn unique_index_guards_create_and_update_inside_the_write_transaction() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    connection.execute_batch(
        "CREATE TEMP TRIGGER customer_conflict_before_insert BEFORE INSERT ON main.Customer BEGIN
           INSERT INTO Customer (id, firstname, lastname, phone, inventoryId, createdAt, updatedAt)
           VALUES ('trigger-conflict', 'Trigger', 'Row', NEW.phone, NEW.inventoryId, NEW.createdAt, NEW.updatedAt);
         END;
         CREATE TEMP TRIGGER customer_conflict_before_update BEFORE UPDATE ON main.Customer BEGIN
           INSERT INTO Customer (id, firstname, lastname, phone, inventoryId, createdAt, updatedAt)
           VALUES ('trigger-update-conflict', 'Trigger', 'Row', NEW.phone, NEW.inventoryId, NEW.createdAt, NEW.updatedAt);
         END;",
    ).unwrap();
    let create_error = repo::create(
        &connection,
        "default",
        &input("Trigger", "Create", Some("07111111111"), None),
        USER,
    )
    .unwrap_err();
    assert_eq!(create_error.code, ErrorCode::PhoneConflict);
    let created_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Customer WHERE phone = '07111111111'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(created_count, 0);

    connection
        .execute_batch("DROP TRIGGER customer_conflict_before_insert;")
        .unwrap();
    let target_id: String = connection
        .query_row(
            "SELECT id FROM Customer WHERE inventoryId='default' LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let update_error = repo::update(
        &connection,
        &target_id,
        &input("Trigger", "Update", Some("07111111112"), None),
        USER,
    )
    .unwrap_err();
    assert_eq!(update_error.code, ErrorCode::PhoneConflict);
    let update_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Customer WHERE phone = '07111111112'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(update_count, 0);
}

#[test]
fn customer_picker_returns_only_id_and_name_fields_in_golden_order() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::contacts_golden().unwrap();
    for picker in &golden.customers.pickers {
        let actual = repo::list_all(&connection, &picker.inventory_id).unwrap();
        assert_eq!(
            actual
                .iter()
                .map(|customer| customer.id.as_str())
                .collect::<Vec<_>>(),
            picker
                .expected_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        for customer in &actual {
            let serialized = serde_json::to_value(customer).unwrap();
            let fields = serialized
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>();
            assert_eq!(fields, ["firstname", "id", "lastname"]);
        }
    }
}

#[test]
fn customer_picker_query_uses_inventory_index() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let details = connection
        .prepare("EXPLAIN QUERY PLAN SELECT id, firstname, lastname FROM Customer WHERE inventoryId = ? LIMIT -1 OFFSET 0")
        .unwrap()
        .query_map(["default"], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        details
            .iter()
            .any(|detail| detail.contains("Customer_inventoryId_idx")),
        "{details:?}"
    );
}

#[test]
fn customer_lookup_returns_full_record_or_none() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let golden = common::contacts_golden().unwrap();
    let existing = golden
        .customers
        .lookups
        .iter()
        .find(|lookup| lookup.expected_id.is_some())
        .unwrap();
    let customer = repo::get_by_id(&connection, &existing.id).unwrap().unwrap();
    assert_eq!(customer.id, existing.expected_id.clone().unwrap());
    assert_eq!(customer.inventory_id, "default");
    assert!(customer.created_at.ends_with('Z'));
    let missing = golden
        .customers
        .lookups
        .iter()
        .find(|lookup| lookup.expected_id.is_none())
        .unwrap();
    assert_eq!(repo::get_by_id(&connection, &missing.id).unwrap(), None);
}

#[test]
fn customer_with_a_sale_cannot_be_deleted_and_sale_is_preserved() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let (id, sale_count): (String, i64) = connection
        .query_row("SELECT Customer.id, count(Sale.id) FROM Customer JOIN Sale ON Sale.customerId = Customer.id GROUP BY Customer.id LIMIT 1", [], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap();
    let error = repo::delete(&connection, &id, USER).unwrap_err();
    assert_eq!(error.code, ErrorCode::CustomerHasSales, "{error:?}");
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM Sale WHERE customerId = ?",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, sale_count);
    assert_eq!(repo::get_by_id(&connection, &id).unwrap().unwrap().id, id);
}

#[test]
fn foreign_key_guard_rejects_a_sale_created_during_customer_delete() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let customer = repo::create(
        &connection,
        "default",
        &input("Race", "Delete", None, None),
        USER,
    )
    .unwrap();
    connection.execute_batch(
        "CREATE TEMP TRIGGER customer_sale_before_delete BEFORE DELETE ON main.Customer BEGIN
           INSERT INTO Sale (id, userId, customerId, inventoryId, paidAmount, date, payDueDate, createdAt, updatedAt)
           SELECT 'customer-delete-race-sale', userId, OLD.id, OLD.inventoryId, 0, date, payDueDate, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP FROM Sale LIMIT 1;
         END;",
    ).unwrap();
    let error = repo::delete(&connection, &customer.id, USER).unwrap_err();
    assert_eq!(error.code, ErrorCode::CustomerHasSales, "{error:?}");
    assert!(repo::get_by_id(&connection, &customer.id)
        .unwrap()
        .is_some());
    let sale_count: i64 = connection
        .query_row(
            "SELECT count(*) FROM Sale WHERE customerId = ?",
            [&customer.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sale_count, 0);
}

#[test]
fn deleting_missing_customer_returns_not_found_and_success_returns_deleted_row() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    assert_eq!(
        repo::delete(&connection, "missing-customer", USER)
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    let customer = repo::create(
        &connection,
        "default",
        &input("Delete", "Me", None, None),
        USER,
    )
    .unwrap();
    assert_eq!(
        repo::delete(&connection, &customer.id, USER).unwrap(),
        customer
    );
    assert_eq!(repo::get_by_id(&connection, &customer.id).unwrap(), None);
}

#[test]
fn deleting_an_inventory_still_cascades_to_its_customers() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    common::seed(&connection, |connection| connection.execute("INSERT INTO Inventory (id, name, createdAt, updatedAt) VALUES ('cascade-test', 'Cascade', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)", [])).unwrap();
    let customer = repo::create(
        &connection,
        "cascade-test",
        &input("Cascade", "Me", None, None),
        USER,
    )
    .unwrap();
    common::seed(&connection, |connection| {
        connection.execute("DELETE FROM Inventory WHERE id = 'cascade-test'", [])
    })
    .unwrap();
    assert_eq!(repo::get_by_id(&connection, &customer.id).unwrap(), None);
}

#[test]
fn a_successful_write_logs_one_change_and_a_failed_one_logs_none() {
    let (_path, db) = common::contacts_fixture().unwrap();
    let connection = db.0.lock().unwrap();
    let count = || -> i64 {
        connection
            .query_row("SELECT count(*) FROM \"Change\"", [], |row| row.get(0))
            .unwrap()
    };
    let assert_idle = || {
        let idle: bool = connection
            .query_row(
                "SELECT mode = 'none' AND currentChange IS NULL AND NOT EXISTS (SELECT 1 FROM PendingOp) FROM SyncState",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(idle);
    };
    let assert_logged_by_user = || {
        let user_id: String = connection
            .query_row(
                "SELECT userId FROM \"Change\" ORDER BY id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(user_id, USER);
    };

    let before = count();
    let first = repo::create(
        &connection,
        "default",
        &input("Log", "One", Some("log-phone-1"), None),
        USER,
    )
    .unwrap();
    assert_eq!(count(), before + 1);
    assert_logged_by_user();
    repo::update(
        &connection,
        &first.id,
        &input("Log", "Changed", Some("log-phone-1"), None),
        USER,
    )
    .unwrap();
    assert_eq!(count(), before + 2);
    assert_logged_by_user();
    assert_idle();

    let second = repo::create(
        &connection,
        "default",
        &input("Log", "Two", Some("log-phone-2"), None),
        USER,
    )
    .unwrap();
    let with_sales: String = connection
        .query_row("SELECT customerId FROM Sale LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let written = count();
    let taken = input("Log", "Taken", Some("log-phone-1"), None);
    let free = input("Log", "Free", None, None);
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
            repo::delete(&connection, &with_sales, USER),
            ErrorCode::CustomerHasSales,
        ),
        (
            repo::delete(&connection, &second.id, "nobody"),
            ErrorCode::NotFound,
        ),
    ];
    for (result, code) in failures {
        assert_eq!(result.unwrap_err().code, code);
    }
    assert_eq!(count(), written);
    assert_eq!(
        repo::get_by_id(&connection, &second.id).unwrap(),
        Some(second.clone())
    );
    assert_idle();

    repo::delete(&connection, &second.id, USER).unwrap();
    assert_eq!(count(), written + 1);
    assert_logged_by_user();
    assert_idle();
}
