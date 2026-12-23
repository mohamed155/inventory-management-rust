#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Spec 010, story 4 (the "needs attention" list, tasks T042): admin-only listing, the order of the
//! list, acknowledgement of `rounded` and `mismatch` issues, and refusal of the other kinds.

mod common;

use std::fs;
use std::path::PathBuf;

use inventory_management::error::{AppError, ErrorCode};
use inventory_management::ledger::issues::{acknowledge_data_issue, list_data_issues};
use inventory_management::ledger::{DataIssue, IssueKind};
use inventory_management::products::{
    repo as products, ProductBatchFilter, ProductBatchInput, ProductBatchListParams,
};
use inventory_management::startup::migrate;
use rusqlite::{params, Connection};

const INVENTORY: &str = "inv-1";
const PRODUCT: &str = "prod-1";
const BATCH: &str = "ba7c0000-0000-4000-8000-000000000001";
const OWNER: &str = "owner";
const CLERK: &str = "clerk";
const NOW: &str = "2026-01-02T03:04:05.000+00:00";

/// Removes the temporary folder when the test ends.
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A migrated database with an admin, a clerk, a product named "Rice" and one batch of it.
fn database() -> (TempDirGuard, Connection) {
    let directory = common::temp_dir().expect("temporary directory");
    let connection = Connection::open(directory.join("data-issues.db")).expect("new database");
    migrate::ensure_bookkeeping(&connection).expect("bookkeeping table");
    migrate::apply_pending(&connection).expect("apply migrations");
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .expect("enable foreign keys");
    common::seed_dashboard_inventory(&connection, INVENTORY, "Main").expect("inventory");
    common::seed(&connection, |connection| connection.execute(
            "INSERT INTO User (id, firstname, lastname, username, password, role, createdAt, updatedAt) VALUES (?1, 'Olga', 'Owner', ?1, 'fixture-only', 'admin', ?3, ?3), (?2, 'Carl', 'Clerk', ?2, 'fixture-only', 'user', ?3, ?3)",
            params![OWNER, CLERK, NOW],
        ))
        .expect("users");
    common::seed_dashboard_product(&connection, PRODUCT, "Rice", INVENTORY, 2.0).expect("product");
    products::create(
        &connection,
        INVENTORY,
        &ProductBatchInput {
            id: Some(BATCH.to_owned()),
            product_id: Some(PRODUCT.to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity: 10,
            production_date: None,
            expiration_date: None,
            user_id: OWNER.to_owned(),
            note: None,
        },
    )
    .expect("batch");
    (TempDirGuard(directory), connection)
}

fn insert_issue(
    connection: &Connection,
    id: &str,
    kind: &str,
    detected: &str,
    resolved: Option<&str>,
) {
    connection
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, batchId, detail, detectedAt, resolvedAt, resolvedBy) VALUES (?1, ?2, ?3, ?4, 'detail', ?5, ?6, ?7)",
            params![
                id,
                INVENTORY,
                kind,
                BATCH,
                detected,
                resolved,
                resolved.map(|_| OWNER)
            ],
        )
        .expect("issue");
}

fn code<T>(result: Result<T, AppError>) -> ErrorCode {
    result.err().expect("the operation should be refused").code
}

fn resolved_by(connection: &Connection, id: &str) -> (Option<String>, Option<String>) {
    connection
        .query_row(
            "SELECT resolvedAt, resolvedBy FROM DataIssue WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("issue row")
}

#[test]
fn story_4_the_list_is_for_admins_only() {
    let (_guard, connection) = database();
    insert_issue(
        &connection,
        "issue-1",
        "mismatch",
        "2026-03-01T00:00:00.000Z",
        None,
    );

    assert_eq!(
        code(list_data_issues(&connection, INVENTORY, CLERK)),
        ErrorCode::NotAdmin
    );
    let issues = list_data_issues(&connection, INVENTORY, OWNER).expect("admin sees the list");
    assert_eq!(issues.len(), 1);
}

#[test]
fn story_4_open_issues_come_first_then_the_latest_resolved_ones() {
    let (_guard, connection) = database();
    insert_issue(
        &connection,
        "resolved-old",
        "rounded",
        "2026-01-01T00:00:00.000Z",
        Some("2026-01-05T00:00:00.000Z"),
    );
    insert_issue(
        &connection,
        "open-old",
        "mismatch",
        "2026-02-01T00:00:00.000Z",
        None,
    );
    insert_issue(
        &connection,
        "open-new",
        "rounded",
        "2026-03-01T00:00:00.000Z",
        None,
    );
    for index in 0..60 {
        insert_issue(
            &connection,
            &format!("resolved-{index:02}"),
            "mismatch",
            "2025-01-01T00:00:00.000Z",
            Some(&format!("2025-02-{:02}T00:00:00.000Z", index % 28 + 1)),
        );
    }

    let issues: Vec<DataIssue> = list_data_issues(&connection, INVENTORY, OWNER).expect("list");
    let ids: Vec<&str> = issues.iter().map(|issue| issue.id.as_str()).collect();
    assert_eq!(
        ids[0], "open-new",
        "the open issues come first, newest first"
    );
    assert_eq!(ids[1], "open-old");
    assert!(issues[2..].iter().all(|issue| issue.resolved_at.is_some()));
    assert_eq!(
        issues.len(),
        2 + 50,
        "two open issues and the 50 latest resolved ones"
    );
    assert!(
        issues.iter().all(|issue| issue.label.contains("Rice")),
        "the label names the product"
    );
}

#[test]
fn story_4_an_admin_acknowledges_a_rounded_or_mismatch_issue() {
    let (_guard, connection) = database();
    insert_issue(&connection, "rounded-1", "rounded", NOW, None);
    insert_issue(&connection, "mismatch-1", "mismatch", NOW, None);

    let closed = acknowledge_data_issue(&connection, "rounded-1", OWNER).expect("acknowledged");
    assert!(closed.resolved_at.is_some());
    assert_eq!(closed.kind, IssueKind::Rounded);
    assert_eq!(
        resolved_by(&connection, "rounded-1").1.as_deref(),
        Some(OWNER)
    );
    acknowledge_data_issue(&connection, "mismatch-1", OWNER).expect("acknowledged");
    assert!(resolved_by(&connection, "mismatch-1").0.is_some());

    // Acknowledging again changes nothing.
    let again = acknowledge_data_issue(&connection, "rounded-1", OWNER).expect("still there");
    assert_eq!(again.resolved_at, closed.resolved_at);
}

#[test]
fn story_4_negative_stock_and_paid_out_of_range_only_close_through_a_correction() {
    let (_guard, connection) = database();
    insert_issue(&connection, "negative-1", "negative_stock", NOW, None);
    insert_issue(&connection, "range-1", "paid_out_of_range", NOW, None);

    assert_eq!(
        code(acknowledge_data_issue(&connection, "negative-1", OWNER)),
        ErrorCode::IssueNotAcknowledgeable
    );
    assert_eq!(
        code(acknowledge_data_issue(&connection, "range-1", OWNER)),
        ErrorCode::IssueNotAcknowledgeable
    );
    assert!(resolved_by(&connection, "negative-1").0.is_none());
    assert!(resolved_by(&connection, "range-1").0.is_none());
}

#[test]
fn story_4_a_clerk_cannot_acknowledge_and_an_unknown_issue_is_not_found() {
    let (_guard, connection) = database();
    insert_issue(&connection, "rounded-1", "rounded", NOW, None);

    assert_eq!(
        code(acknowledge_data_issue(&connection, "rounded-1", CLERK)),
        ErrorCode::NotAdmin
    );
    assert!(resolved_by(&connection, "rounded-1").0.is_none());
    assert_eq!(
        code(acknowledge_data_issue(&connection, "missing", OWNER)),
        ErrorCode::NotFound
    );
}

#[test]
fn story_4_has_issue_on_batch_rows_marks_only_the_batch_with_an_open_issue() {
    let (_guard, connection) = database();
    products::create(
        &connection,
        INVENTORY,
        &ProductBatchInput {
            id: Some("ba7c0000-0000-4000-8000-000000000002".to_owned()),
            product_id: Some(PRODUCT.to_owned()),
            name: None,
            description: None,
            unit_price: None,
            is_expirable: None,
            quantity: 4,
            production_date: None,
            expiration_date: None,
            user_id: OWNER.to_owned(),
            note: None,
        },
    )
    .expect("second batch");
    insert_issue(&connection, "issue-batch", "mismatch", NOW, None);

    let page = products::list_paginated(
        &connection,
        INVENTORY,
        &ProductBatchListParams {
            page: 1,
            sort: None,
            direction: None,
            filter: ProductBatchFilter::default(),
        },
    )
    .expect("page");

    assert_eq!(page.data.len(), 2);
    let flagged: Vec<&str> = page
        .data
        .iter()
        .filter(|row| row.has_issue)
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(flagged, vec![BATCH]);
}
