#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use inventory_management::startup::migrate;
use rusqlite::Connection;

#[test]
fn products_fixture_opens_and_matches_its_golden_manifest() {
    let (path, db) = common::products_fixture().expect("products fixture opens");
    let golden = common::products_golden().expect("products golden parses");
    let connection = Connection::open(&path).expect("fixture copy opens through SQLite");
    migrate::ensure_bookkeeping(&connection).expect("fixture bookkeeping table");
    migrate::apply_pending(&connection).expect("pending migrations apply to the fixture copy");
    common::assert_ledger_consistent(&connection)
        .expect("ledger invariants hold on the upgraded products fixture");

    assert_eq!(golden.inventories.len(), 2);
    let inventory_ids = golden
        .inventories
        .iter()
        .map(|inventory| inventory.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(inventory_ids.len(), 2);
    for inventory_id in &inventory_ids {
        let count: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM Product WHERE inventoryId = ?1",
                [inventory_id],
                |row| row.get(0),
            )
            .expect("inventory product count");
        assert!(count > 0, "inventory {inventory_id} has products");
    }

    let inventory_a = &golden.inventories[0].id;
    let batch_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM ProductBatch b JOIN Product p ON p.id = b.productId WHERE p.inventoryId = ?1",
            [inventory_a],
            |row| row.get(0),
        )
        .expect("inventory A batch count");
    assert!(batch_count >= 25);
    let all_batch_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM ProductBatch", [], |row| row.get(0))
        .expect("all inventory batch count");
    assert_eq!(golden.cases.len(), 520);
    assert_eq!(golden.pickers.len(), 2);
    assert_eq!(golden.date_text.len() as i64, all_batch_count);

    common::install_products_failure_trigger(
        &connection,
        common::ProductFixtureTable::ProductBatch,
        common::ProductFixtureWrite::Insert,
    )
    .expect("install temporary failure trigger");
    let forced_failure = common::seed(&connection, |connection| {
        connection.execute(
            "INSERT INTO ProductBatch (id, productId, quantity) VALUES ('products-trigger-probe', 'products-a-001', 1)",
            [],
        )
    });
    assert!(forced_failure.is_err());

    drop(connection);
    drop(db);
    std::fs::remove_file(path).expect("remove temporary fixture copy");
}
