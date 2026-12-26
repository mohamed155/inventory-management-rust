//! The inner parts of the write functions, run inside one open change (spec 012, T046 to T048).
//! Nothing that carries a purpose or a shortage is committed here: only a resolution may log those
//! (T036), so these tests read inside the transaction and drop it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::sync::{now_ms, Replica, Shop};
use inventory_management::customers::{repo as customers, CustomerInput};
use inventory_management::error::{AppError, ErrorCode};
use inventory_management::inventories::repo as inventories;
use inventory_management::ledger::movements::{record_covering, Purpose};
use inventory_management::ledger::payments::{remove_payment, return_payment, PaymentTarget};
use inventory_management::ledger::{OnProblem, Problem};
use inventory_management::products::{repo as products, ProductBatchInput};
use inventory_management::providers::{repo as providers, ProviderInput};
use inventory_management::purchases::{write as purchases, PurchaseInput, PurchaseLineInput};
use inventory_management::sales::write::{self as sales, ExactLine};
use inventory_management::sales::{SaleInput, SaleLineInput, SalePaymentInput};
use inventory_management::sync::actor::acting_user;
use inventory_management::sync::transaction::LoggedTransaction;
use inventory_management::users::repo::{self as users, NewUser, UserUpdate};
use rusqlite::Connection;

const CONFLICT: &str = "conflict-1";

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> ErrorCode {
    result.expect_err("refused").code
}

fn open() -> (Replica, Shop, String) {
    let replica = Replica::new_install();
    let shop = Shop::open_with_stock(&replica, "sam", 5);
    let inventory: String = replica
        .query_row("SELECT id FROM Inventory", [], |row| row.get(0))
        .unwrap();
    (replica, shop, inventory)
}

fn price(connection: &Connection, shop: &Shop) -> f64 {
    connection
        .query_row(
            "SELECT unitPrice FROM Product WHERE id = ?1",
            [&shop.product],
            |row| row.get(0),
        )
        .unwrap()
}

fn number(connection: &Connection, sql: &str, id: &str) -> i64 {
    connection.query_row(sql, [id], |row| row.get(0)).unwrap()
}

fn stock(connection: &Connection, batch: &str) -> i64 {
    number(
        connection,
        "SELECT quantity FROM ProductBatch WHERE id = ?1",
        batch,
    )
}

fn begin<'a>(replica: &'a Replica, shop: &Shop) -> LoggedTransaction<'a> {
    let actor = acting_user(replica, &shop.user).unwrap();
    LoggedTransaction::begin(replica, &actor).unwrap()
}

fn date() -> String {
    "2026-03-04T10:00:00.000Z".to_owned()
}

fn sale_input(shop: &Shop, quantity: i32, unit_price: f64, discount: f64) -> SaleInput {
    SaleInput {
        user_id: shop.user.clone(),
        paid_amount: 1.0,
        discount: Some(discount),
        date: date(),
        pay_due_date: date(),
        customer_id: Some(shop.customer.clone()),
        customer_firstname: None,
        customer_lastname: None,
        customer_phone: None,
        customer_address: None,
        products: vec![SaleLineInput {
            id: shop.product.clone(),
            quantity,
            unit_price,
        }],
    }
}

fn purchase_input(shop: &Shop, quantity: i32, unit_price: f64, discount: f64) -> PurchaseInput {
    PurchaseInput {
        user_id: shop.user.clone(),
        paid_amount: 1.0,
        discount: Some(discount),
        date: date(),
        pay_due_date: date(),
        provider_id: Some(shop.provider.clone()),
        provider_name: None,
        provider_phone: None,
        provider_address: None,
        products: vec![PurchaseLineInput {
            id: Some(shop.product.clone()),
            name: None,
            is_expirable: None,
            quantity,
            unit_price,
            production_date: None,
            expiration_date: None,
        }],
    }
}

fn batch_input(shop: &Shop, quantity: i32) -> ProductBatchInput {
    ProductBatchInput {
        id: None,
        product_id: Some(shop.product.clone()),
        name: None,
        description: None,
        unit_price: Some(10.0),
        is_expirable: None,
        quantity,
        production_date: Some(date()),
        expiration_date: None,
        user_id: shop.user.clone(),
        note: None,
    }
}

// ---- T046 -----------------------------------------------------------------------------------------

#[test]
fn inner_parts_of_the_repositories_save_as_one_change() {
    let (replica, shop, inventory) = open();
    let spare_customer = replica.add_customer(&shop, "Spare", None);
    let spare_provider = replica.provider_at(now_ms(), &shop.user, "999");
    let third = inventories::create(&replica, "Third", None, &shop.user)
        .unwrap()
        .id;
    let clerk = replica.user_at(now_ms(), &shop.user, "clerk", "assistant");
    let temp = replica.user_at(now_ms(), &shop.user, "temp", "assistant");
    let changes = replica.count("Change");
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    let contact = CustomerInput {
        firstname: "New".to_owned(),
        lastname: "Name".to_owned(),
        phone: Some("555".to_owned()),
        address: None,
    };
    let updated = customers::update_in(&transaction, &shop.customer, &contact).unwrap();
    assert_eq!(updated.firstname, "New");
    customers::create_in_transaction(
        &transaction,
        &inventory,
        &CustomerInput {
            phone: None,
            ..contact
        },
    )
    .unwrap();
    customers::delete_in(&transaction, &spare_customer).unwrap();

    let supplier = ProviderInput {
        name: "Renamed".to_owned(),
        phone: None,
        address: None,
    };
    providers::update_in(&transaction, &shop.provider, &supplier).unwrap();
    providers::create_in_transaction(&transaction, &inventory, &supplier).unwrap();
    providers::delete_in(&transaction, &spare_provider).unwrap();

    let batch =
        products::create_in(&transaction, &actor, &inventory, &batch_input(&shop, 3)).unwrap();
    let edited =
        products::update_in(&transaction, &actor, &batch.id, &batch_input(&shop, 4)).unwrap();
    assert_eq!(edited.quantity, 4);
    products::delete_in(&transaction, &actor, &shop.batch).unwrap();

    let branch = inventories::create_in(&transaction, "Branch", None).unwrap();
    let renamed = inventories::update_in(&transaction, &branch.id, Some("Second"), None).unwrap();
    assert_eq!(renamed.name, "Second");
    inventories::delete_in(&transaction, &third).unwrap();

    let user = NewUser {
        firstname: "A".to_owned(),
        lastname: "B".to_owned(),
        username: "fresh".to_owned(),
        password: String::new(),
        role: Some("assistant".to_owned()),
    };
    let fresh = uuid::Uuid::new_v4().to_string();
    users::create_in(&transaction, &fresh, &user, "hash-1").unwrap();
    let changed = users::update_in(
        &transaction,
        &clerk,
        UserUpdate {
            firstname: Some("C".to_owned()),
            ..UserUpdate::default()
        },
        Some("hash-2".to_owned()),
    )
    .unwrap();
    assert_eq!(changed.firstname, "C");
    assert_eq!(
        transaction
            .query_row("SELECT password FROM User WHERE id = ?1", [&clerk], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
        "hash-2"
    );
    users::delete_in(&transaction, &temp).unwrap();
    transaction.commit().unwrap();

    assert_eq!(replica.count("Change"), changes + 1);
    assert_eq!(
        replica.value::<String>("Customer", &shop.customer, "firstname"),
        "New"
    );
}

#[test]
fn inner_parts_refuse_what_normal_work_refuses_and_nothing_is_kept() {
    let (replica, shop, _inventory) = open();
    let transaction = begin(&replica, &shop);
    let only: String = transaction
        .query_row("SELECT id FROM Inventory", [], |row| row.get(0))
        .unwrap();

    assert_eq!(
        code(inventories::delete_in(&transaction, &only)),
        ErrorCode::LastInventory
    );
    assert_eq!(
        code(users::delete_in(&transaction, &shop.user)),
        ErrorCode::LastAdminDelete
    );
    let demote = UserUpdate {
        role: Some("assistant".to_owned()),
        ..UserUpdate::default()
    };
    assert_eq!(
        code(users::update_in(&transaction, &shop.user, demote, None)),
        ErrorCode::LastAdminDemote
    );
}

// ---- T047 -----------------------------------------------------------------------------------------

#[test]
fn inner_parts_of_sales_and_purchases_save_as_one_change() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let doomed_sale = replica.sell(&shop, 1);
    let doomed_purchase = replica.buy(&shop, 1);
    let changes = replica.count("Change");
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    let sale = sales::create_in(
        &transaction,
        &actor,
        &inventory,
        &sale_input(&shop, 1, price, 0.0),
    )
    .unwrap();
    sales::update_payment_in(
        &transaction,
        &actor,
        &sale.id,
        &SalePaymentInput {
            user_id: shop.user.clone(),
            amount: 1.0,
            pay_due_date: date(),
        },
    )
    .unwrap();
    sales::delete_in(&transaction, &actor, &doomed_sale).unwrap();
    let purchase = purchases::create_in(
        &transaction,
        &actor,
        &inventory,
        &purchase_input(&shop, 2, price, 0.0),
    )
    .unwrap();
    purchases::update_payment_in(
        &transaction,
        &actor,
        &purchase.id,
        &inventory_management::purchases::PurchasePaymentInput {
            user_id: shop.user.clone(),
            amount: 1.0,
            pay_due_date: date(),
        },
    )
    .unwrap();
    purchases::delete_in(&transaction, &actor, &doomed_purchase).unwrap();
    transaction.commit().unwrap();

    assert_eq!(replica.count("Change"), changes + 1);
    assert_eq!(replica.value::<f64>("Sale", &sale.id, "paidAmount"), 2.0);
    // 5 in stock: the doomed sale gives its unit back, one is sold, two are bought, and the doomed
    // purchase takes its unit back.
    assert_eq!(stock(&replica, &shop.batch), 6);
}

#[test]
fn a_sale_edit_below_the_paid_amount_reports_the_extra_money_only_when_asked() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let input = sale_input(&shop, 2, price, 2.0 * price - 0.25);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    assert_eq!(
        code(sales::update_with_items_in(
            &transaction,
            &actor,
            &inventory,
            &sale,
            &input,
            OnProblem::Refuse
        )),
        ErrorCode::PaidExceedsTotal
    );
    let (_, problems) = sales::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &sale,
        &input,
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(
        problems,
        [Problem::ExtraMoney {
            record_type: "Sale",
            record_id: sale.clone(),
            cents: 75
        }]
    );
}

#[test]
fn a_sale_edit_beyond_the_stock_writes_the_lines_and_reports_the_missing_units() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let input = sale_input(&shop, 8, price, 0.0);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    assert_eq!(
        code(sales::update_with_items_in(
            &transaction,
            &actor,
            &inventory,
            &sale,
            &input,
            OnProblem::Refuse
        )),
        ErrorCode::InsufficientStock
    );
    drop(transaction);
    let transaction = begin(&replica, &shop);
    let (_, problems) = sales::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &sale,
        &input,
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(
        problems,
        [Problem::MissingUnits {
            batch_id: shop.batch.clone(),
            units: 3
        }]
    );
    assert_eq!(stock(&transaction, &shop.batch), 0);
    assert_eq!(
        number(
            &transaction,
            "SELECT SUM(quantity) FROM SaleItem WHERE saleId = ?1",
            &sale
        ),
        8
    );
    // The movement holds the whole change; only what it applies is cut.
    assert_eq!(
        number(
            &transaction,
            "SELECT change FROM StockMovement WHERE saleId = ?1 AND type = 'sale_edited'",
            &sale
        ),
        -6
    );
}

#[test]
fn exact_lines_move_units_to_a_batch_and_reduce_a_sale() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    let other =
        products::create_in(&transaction, &actor, &inventory, &batch_input(&shop, 4)).unwrap();
    let line = |batch: &str, quantity| ExactLine {
        product_id: shop.product.clone(),
        batch_id: batch.to_owned(),
        quantity,
        unit_price: price,
    };

    let (_, problems) = sales::replace_exact_lines_in(
        &transaction,
        &actor,
        &sale,
        &[line(&shop.batch, 1), line(&other.id, 1)],
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(problems, []);
    assert_eq!(stock(&transaction, &shop.batch), 4);
    assert_eq!(stock(&transaction, &other.id), 3);

    // Taking units off the sale returns them, and the money paid may then be too much.
    let (_, problems) =
        sales::replace_exact_lines_in(&transaction, &actor, &sale, &[], OnProblem::Report).unwrap();

    assert_eq!(stock(&transaction, &other.id), 4);
    assert_eq!(
        problems,
        [Problem::ExtraMoney {
            record_type: "Sale",
            record_id: sale.clone(),
            cents: 100
        }]
    );
}

#[test]
fn exact_lines_report_what_a_batch_does_not_have_and_refuse_another_products_batch() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    let other =
        products::create_in(&transaction, &actor, &inventory, &batch_input(&shop, 1)).unwrap();
    let mut line = ExactLine {
        product_id: shop.product.clone(),
        batch_id: other.id.clone(),
        quantity: 2,
        unit_price: price,
    };

    assert_eq!(
        code(sales::replace_exact_lines_in(
            &transaction,
            &actor,
            &sale,
            std::slice::from_ref(&line),
            OnProblem::Refuse
        )),
        ErrorCode::InsufficientStock
    );
    drop(transaction);
    let transaction = begin(&replica, &shop);
    let other =
        products::create_in(&transaction, &actor, &inventory, &batch_input(&shop, 1)).unwrap();
    line.batch_id.clone_from(&other.id);
    let (_, problems) = sales::replace_exact_lines_in(
        &transaction,
        &actor,
        &sale,
        std::slice::from_ref(&line),
        OnProblem::Report,
    )
    .unwrap();
    assert_eq!(
        problems,
        [Problem::MissingUnits {
            batch_id: other.id.clone(),
            units: 1
        }]
    );
    assert_eq!(stock(&transaction, &other.id), 0);

    line.batch_id = "no-such-batch".to_owned();
    assert_eq!(
        code(sales::replace_exact_lines_in(
            &transaction,
            &actor,
            &sale,
            &[line],
            OnProblem::Report
        )),
        ErrorCode::NotFound
    );
}

#[test]
fn a_purchase_edit_reports_sold_units_and_extra_money_only_when_asked() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let purchase = replica.buy(&shop, 10);
    replica.sell(&shop, 12);
    let input = purchase_input(&shop, 2, price, 2.0 * price - 0.25);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    assert_eq!(
        code(purchases::update_with_items_in(
            &transaction,
            &actor,
            &inventory,
            &purchase,
            &input,
            OnProblem::Refuse
        )),
        ErrorCode::InsufficientStock
    );
    drop(transaction);
    let transaction = begin(&replica, &shop);
    let (_, problems) = purchases::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &purchase,
        &input,
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(
        problems,
        [
            Problem::MissingUnits {
                batch_id: shop.batch.clone(),
                units: 5
            },
            Problem::ExtraMoney {
                record_type: "Purchase",
                record_id: purchase.clone(),
                cents: 75
            },
        ]
    );
    assert_eq!(stock(&transaction, &shop.batch), 0);
}

// ---- T048 -----------------------------------------------------------------------------------------

#[test]
fn a_covering_correction_carries_its_purpose_and_conflict() {
    let (replica, shop, _inventory) = open();
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    let cover = |change, purpose| {
        record_covering(&transaction, &actor, &shop.batch, change, purpose, CONFLICT)
    };

    cover(2, Purpose::HandedOver).unwrap();
    cover(-3, Purpose::OtherBatch).unwrap();
    cover(1, Purpose::Recount).unwrap();
    cover(0, Purpose::Recount).unwrap();

    let written: Vec<(i64, String, String, String)> = transaction
        .prepare(
            "SELECT change, type, purpose, conflictId FROM StockMovement
             WHERE purpose IS NOT NULL ORDER BY rowid",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let row = |change, purpose: &str| {
        (
            change,
            "stock_correction".to_owned(),
            purpose.to_owned(),
            CONFLICT.to_owned(),
        )
    };
    assert_eq!(
        written,
        [
            row(2, "handed_over"),
            row(-3, "other_batch"),
            row(1, "recount")
        ]
    );
    assert_eq!(stock(&transaction, &shop.batch), 5);
    assert_eq!(
        code(cover(-6, Purpose::OtherBatch)),
        ErrorCode::InsufficientStock
    );
    assert_eq!(
        code(cover(-1, Purpose::HandedOver)),
        ErrorCode::ChoiceNotAvailable
    );
}

#[test]
fn a_payment_is_removed_once_by_an_opposite_entry() {
    let (replica, shop, _inventory) = open();
    let sale = replica.sell(&shop, 2);
    let payment: String = replica
        .query_row("SELECT id FROM Payment WHERE saleId = ?1", [&sale], |row| {
            row.get(0)
        })
        .unwrap();
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    remove_payment(&transaction, &actor, &payment, CONFLICT).unwrap();

    let (id, cents, kind, conflict, removes): (String, i64, String, String, String) = transaction
        .query_row(
            "SELECT id, amountCents, kind, conflictId, removesId FROM Payment WHERE purpose = 'removed'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        (cents, kind.as_str(), conflict.as_str(), removes.as_str()),
        (-100, "correction", CONFLICT, payment.as_str())
    );
    assert_eq!(
        number(
            &transaction,
            "SELECT CAST(paidAmount AS INTEGER) FROM Sale WHERE id = ?1",
            &sale
        ),
        0
    );
    for target in [payment.as_str(), id.as_str()] {
        assert_eq!(
            code(remove_payment(&transaction, &actor, target, CONFLICT)),
            ErrorCode::ChoiceNotAvailable
        );
    }
    assert_eq!(
        code(remove_payment(
            &transaction,
            &actor,
            "no-such-payment",
            CONFLICT
        )),
        ErrorCode::NotFound
    );
}

#[test]
fn returned_money_is_its_own_negative_entry() {
    let (replica, shop, _inventory) = open();
    let sale = replica.sell(&shop, 2);
    let purchase = replica.buy(&shop, 1);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    for target in [
        PaymentTarget::Sale(&sale),
        PaymentTarget::Purchase(&purchase),
    ] {
        return_payment(&transaction, &actor, target, 40, CONFLICT).unwrap();
        for extra in [0, -1] {
            assert_eq!(
                code(return_payment(
                    &transaction,
                    &actor,
                    target,
                    extra,
                    CONFLICT
                )),
                ErrorCode::InvalidPaymentAmount
            );
        }
    }

    assert_eq!(
        number(
            &transaction,
            "SELECT COUNT(*) FROM Payment WHERE purpose = 'returned' AND amountCents = -40
                 AND kind = 'correction' AND removesId IS NULL AND conflictId = ?1",
            CONFLICT
        ),
        2
    );
    assert_eq!(
        number(
            &transaction,
            "SELECT CAST(ROUND(paidAmount * 100) AS INTEGER) FROM Sale WHERE id = ?1",
            &sale
        ),
        60
    );
}

// ---- report mode: what stays refused, and the other places it applies ------------------------------

/// Money can settle a total that is too low for what was paid, but not a total below 0.
#[test]
fn a_total_below_zero_is_refused_even_when_problems_are_reported() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let purchase = replica.buy(&shop, 2);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    let sale = sales::create_in(
        &transaction,
        &actor,
        &inventory,
        &sale_input(&shop, 2, price, 2.0 * price - 1.0),
    )
    .unwrap();

    assert_eq!(
        code(sales::replace_exact_lines_in(
            &transaction,
            &actor,
            &sale.id,
            &[],
            OnProblem::Report
        )),
        ErrorCode::PaidExceedsTotal
    );
    drop(transaction);
    let transaction = begin(&replica, &shop);
    assert_eq!(
        code(purchases::update_with_items_in(
            &transaction,
            &actor,
            &inventory,
            &purchase,
            &purchase_input(&shop, 2, price, 2.0 * price + 1.0),
            OnProblem::Report
        )),
        ErrorCode::PaidExceedsTotal
    );
}

#[test]
fn a_purchase_edit_that_drops_a_sold_line_reports_the_units_of_its_batch() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let purchase = replica.buy(&shop, 10);
    replica.sell(&shop, 12);
    let mut input = purchase_input(&shop, 10, price, 0.0);
    input.products[0].production_date = Some(date());
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();

    let (_, problems) = purchases::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &purchase,
        &input,
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(
        problems,
        [Problem::MissingUnits {
            batch_id: shop.batch.clone(),
            units: 7
        }]
    );
    assert_eq!(stock(&transaction, &shop.batch), 0);
}

/// The batch that the sale already held takes what no batch has.
#[test]
fn a_sale_edit_beyond_every_batch_puts_the_missing_units_on_the_batch_it_held() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    let other =
        products::create_in(&transaction, &actor, &inventory, &batch_input(&shop, 1)).unwrap();

    let (_, problems) = sales::update_with_items_in(
        &transaction,
        &actor,
        &inventory,
        &sale,
        &sale_input(&shop, 20, price, 0.0),
        OnProblem::Report,
    )
    .unwrap();

    assert_eq!(
        problems,
        [Problem::MissingUnits {
            batch_id: shop.batch.clone(),
            units: 14
        }]
    );
    assert_eq!(stock(&transaction, &shop.batch), 0);
    assert_eq!(stock(&transaction, &other.id), 0);
}

#[test]
fn a_flagged_paid_amount_stays_flagged_until_it_fits_the_total() {
    let (replica, shop, inventory) = open();
    let price = price(&replica, &shop);
    let sale = replica.sell(&shop, 2);
    let transaction = begin(&replica, &shop);
    let actor = acting_user(&replica, &shop.user).unwrap();
    transaction
        .execute(
            "INSERT INTO DataIssue (id, inventoryId, kind, saleId, detectedAt)
             SELECT 'issue', inventoryId, 'paid_out_of_range', id, ?2 FROM Sale WHERE id = ?1",
            [&sale, &date()],
        )
        .unwrap();
    let open_issues = |transaction: &LoggedTransaction<'_>| {
        number(
            transaction,
            "SELECT COUNT(*) FROM DataIssue WHERE saleId = ?1 AND resolvedAt IS NULL",
            &sale,
        )
    };
    let edit = |discount| {
        sales::update_with_items_in(
            &transaction,
            &actor,
            &inventory,
            &sale,
            &sale_input(&shop, 2, price, discount),
            OnProblem::Report,
        )
        .unwrap()
    };

    assert_eq!(edit(2.0 * price - 0.25).1.len(), 1);
    assert_eq!(open_issues(&transaction), 1);
    assert_eq!(edit(0.0).1, []);
    assert_eq!(open_issues(&transaction), 0);
}
