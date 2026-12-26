//! Converts payment amounts to cents and writes payment records (spec 010, FR-003, FR-020 to FR-024,
//! research R6, R7, R10).

use rusqlite::{params, OptionalExtension, Transaction};
use uuid::Uuid;

use crate::error::{AppError, ErrorCode};
use crate::ledger::{Actor, PaymentKind};
use crate::sync::format::PaymentOp;
use crate::time;

/// Largest cent value that `f64` holds exactly (2^53). Beyond it the amount cannot be trusted.
const MAX_CENTS: f64 = 9_007_199_254_740_992.0;

/// The sale or purchase a payment belongs to (data-model.md `Payment`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaymentTarget<'a> {
    Sale(&'a str),
    Purchase(&'a str),
}

/// Converts an amount entered in currency units to whole cents (research R6).
///
/// Refused with `INVALID_PAYMENT_AMOUNT` when the amount is not finite, is out of range, or has
/// more than two decimals. The decimal check allows 1e-9 of float error, scaled up for large
/// amounts so a valid two-decimal amount of any realistic size is accepted.
pub fn to_cents(amount: f64) -> Result<i64, AppError> {
    let invalid = || AppError::new(ErrorCode::InvalidPaymentAmount);
    if !amount.is_finite() {
        return Err(invalid());
    }
    let scaled = amount * 100.0;
    let rounded = scaled.round();
    let tolerance = (scaled.abs() * 1e-13).max(1e-9);
    if (scaled - rounded).abs() > tolerance || rounded.abs() > MAX_CENTS {
        return Err(invalid());
    }
    Ok(rounded as i64)
}

/// Writes one payment record in the caller's transaction. The database trigger recomputes the
/// stored paid amount from all payments (never incremented, research R6).
///
/// A `payment` must be above 0 (`INVALID_PAYMENT_AMOUNT`). A `correction` or `before_upgrade` of
/// 0 cents saves nothing. The caller checks the amount against the remaining balance (FR-021).
pub fn record_payment(
    transaction: &Transaction<'_>,
    actor: &Actor,
    target: PaymentTarget<'_>,
    cents: i64,
    kind: PaymentKind,
) -> Result<(), AppError> {
    if kind == PaymentKind::Payment && cents <= 0 {
        return Err(AppError::new(ErrorCode::InvalidPaymentAmount));
    }
    if cents == 0 {
        return Ok(());
    }

    let (sale_id, purchase_id) = existing_target(transaction, target)?;

    transaction.execute(
        "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            Uuid::new_v4().to_string(),
            sale_id,
            purchase_id,
            cents,
            kind.as_str(),
            time::current_db_time(),
            actor.id,
            actor.user_name,
        ],
    )?;
    Ok(())
}

/// Removes a payment, as a resolution of `conflict_id` does (spec 012, FR-043): an opposite entry
/// that names it. The payment itself stays. `CHOICE_NOT_AVAILABLE` for one that is held, is removed
/// already, or is such an entry.
pub fn remove_payment(
    transaction: &Transaction<'_>,
    actor: &Actor,
    payment_id: &str,
    conflict_id: &str,
) -> Result<(), AppError> {
    let (sale_id, purchase_id, cents, removable): (Option<String>, Option<String>, i64, bool) =
        transaction
            .query_row(
                "SELECT p.saleId, p.purchaseId, p.amountCents,
                    p.purpose IS NOT 'removed'
                    AND NOT EXISTS (SELECT 1 FROM AppliedAmount a WHERE a.recordId = p.id AND a.held = 1)
                    AND NOT EXISTS (SELECT 1 FROM Payment r
                        LEFT JOIN AppliedAmount a ON a.recordId = r.id
                        WHERE r.removesId = p.id AND COALESCE(a.held, 0) = 0)
                 FROM Payment p WHERE p.id = ?1",
                [payment_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| AppError::new(ErrorCode::NotFound))?;
    if !removable {
        return Err(AppError::new(ErrorCode::ChoiceNotAvailable));
    }
    insert_settlement(
        transaction,
        actor,
        Settlement {
            sale_id: sale_id.as_deref(),
            purchase_id: purchase_id.as_deref(),
            cents: -cents,
            purpose: "removed",
            conflict_id,
            removes_id: Some(payment_id),
        },
    )
}

/// Records that the extra money of a sale or purchase was returned, as a resolution of `conflict_id`
/// does (spec 012, FR-044). `INVALID_PAYMENT_AMOUNT` unless `extra_cents` is above 0.
pub fn return_payment(
    transaction: &Transaction<'_>,
    actor: &Actor,
    target: PaymentTarget<'_>,
    extra_cents: i64,
    conflict_id: &str,
) -> Result<(), AppError> {
    if extra_cents <= 0 {
        return Err(AppError::new(ErrorCode::InvalidPaymentAmount));
    }
    let (sale_id, purchase_id) = existing_target(transaction, target)?;
    insert_settlement(
        transaction,
        actor,
        Settlement {
            sale_id,
            purchase_id,
            cents: -extra_cents,
            purpose: "returned",
            conflict_id,
            removes_id: None,
        },
    )
}

/// A payment entry that only a resolution makes.
struct Settlement<'a> {
    sale_id: Option<&'a str>,
    purchase_id: Option<&'a str>,
    cents: i64,
    purpose: &'static str,
    conflict_id: &'a str,
    removes_id: Option<&'a str>,
}

/// Neither is a paid correction by purpose, so neither conflicts with one (research R8).
fn insert_settlement(
    transaction: &Transaction<'_>,
    actor: &Actor,
    entry: Settlement<'_>,
) -> Result<(), AppError> {
    transaction.execute(
        "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName, purpose, conflictId, removesId) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            Uuid::new_v4().to_string(),
            entry.sale_id,
            entry.purchase_id,
            entry.cents,
            PaymentKind::Correction.as_str(),
            time::current_db_time(),
            actor.id,
            actor.user_name,
            entry.purpose,
            entry.conflict_id,
            entry.removes_id,
        ],
    )?;
    Ok(())
}

/// The sale and purchase columns of a payment for `target`, which must exist.
fn existing_target<'a>(
    transaction: &Transaction<'_>,
    target: PaymentTarget<'a>,
) -> Result<(Option<&'a str>, Option<&'a str>), AppError> {
    let (query, id, columns) = match target {
        PaymentTarget::Sale(id) => (
            "SELECT EXISTS(SELECT 1 FROM Sale WHERE id = ?1)",
            id,
            (Some(id), None),
        ),
        PaymentTarget::Purchase(id) => (
            "SELECT EXISTS(SELECT 1 FROM Purchase WHERE id = ?1)",
            id,
            (None, Some(id)),
        ),
    };
    ensure_exists(transaction, query, id)?;
    Ok(columns)
}

/// Writes back a payment exactly as a logged change holds it (spec 011, replay). Only for capture mode
/// `apply`: the payment triggers are silent there, and replay sets the paid amount itself.
pub(crate) fn restore(
    connection: &rusqlite::Connection,
    payment: &PaymentOp,
    mark: &crate::sync::format::Mark,
) -> Result<(), AppError> {
    connection.execute(
        "INSERT INTO Payment (id, saleId, purchaseId, amountCents, kind, createdAt, userId, userName, conflictId, purpose, removesId) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            payment.id,
            payment.sale_id,
            payment.purchase_id,
            payment.cents,
            payment.kind,
            payment.created_at,
            payment.user_id,
            payment.user_name,
            mark.conflict_id,
            mark.purpose,
            mark.removes,
        ],
    )?;
    Ok(())
}

fn ensure_exists(transaction: &Transaction<'_>, query: &str, id: &str) -> Result<(), AppError> {
    let exists: bool = transaction.query_row(query, [id], |row| row.get(0))?;
    if exists {
        Ok(())
    } else {
        Err(AppError::new(ErrorCode::NotFound))
    }
}

/// The payments of one sale, newest first, for its payment history (contracts/ipc-commands.md).
pub fn sale_payments(
    connection: &rusqlite::Connection,
    sale_id: &str,
) -> Result<Vec<crate::ledger::PaymentRecord>, AppError> {
    payments_of(connection, "saleId", sale_id)
}

/// The payments of one purchase, newest first.
pub fn purchase_payments(
    connection: &rusqlite::Connection,
    purchase_id: &str,
) -> Result<Vec<crate::ledger::PaymentRecord>, AppError> {
    payments_of(connection, "purchaseId", purchase_id)
}

/// Payments a merge holds are left out, and the amounts are the applied ones. A payment is removed
/// while an entry that names it counts.
/// `column` is one of two fixed column names above, never a value from a caller.
fn payments_of(
    connection: &rusqlite::Connection,
    column: &str,
    id: &str,
) -> Result<Vec<crate::ledger::PaymentRecord>, AppError> {
    let mut statement = connection.prepare(&format!(
        "SELECT p.id, p.createdAt, COALESCE(a.applied, p.amountCents), p.kind, p.userName,
                p.purpose, p.conflictId,
                EXISTS (SELECT 1 FROM Payment r
                    LEFT JOIN AppliedAmount ra ON ra.recordId = r.id
                    WHERE r.{column} = ?1 AND r.removesId = p.id AND COALESCE(ra.held, 0) = 0)
         FROM Payment p
         LEFT JOIN AppliedAmount a ON a.recordId = p.id
         WHERE p.{column} = ?1 AND COALESCE(a.held, 0) = 0
         ORDER BY p.createdAt DESC, p.rowid DESC"
    ))?;
    let rows = statement
        .query_map([id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, bool>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(id, created_at, cents, kind, user_name, purpose, conflict_entry_id, removed)| {
                Ok(crate::ledger::PaymentRecord {
                    id,
                    created_at,
                    amount: cents as f64 / 100.0,
                    kind: crate::ledger::parse_stored(&kind)?,
                    user_name,
                    purpose: purpose
                        .as_deref()
                        .map(crate::ledger::parse_stored)
                        .transpose()?,
                    conflict_entry_id,
                    removed,
                })
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(amount: f64) {
        let error = to_cents(amount).unwrap_err();
        assert_eq!(
            error.code,
            ErrorCode::InvalidPaymentAmount,
            "amount {amount}"
        );
    }

    #[test]
    fn two_decimal_amounts_convert_exactly() {
        assert_eq!(to_cents(33.33).unwrap(), 3333);
        assert_eq!(to_cents(0.1 + 0.2).unwrap(), 30);
        assert_eq!(to_cents(0.01).unwrap(), 1);
        assert_eq!(to_cents(0.0).unwrap(), 0);
        assert_eq!(to_cents(-5.5).unwrap(), -550);
        assert_eq!(to_cents(1_234_567.89).unwrap(), 123_456_789);
        assert_eq!(to_cents(12_345_678.91).unwrap(), 1_234_567_891);
    }

    #[test]
    fn more_than_two_decimals_are_refused() {
        invalid(33.333);
        invalid(0.001);
        invalid(12_345_678.915);
        invalid(0.1 + 0.2 + 0.001);
    }

    #[test]
    fn non_finite_and_out_of_range_amounts_are_refused() {
        invalid(f64::NAN);
        invalid(f64::INFINITY);
        invalid(f64::NEG_INFINITY);
        invalid(1.0e15);
    }

    fn payment_connection() -> rusqlite::Connection {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE Sale (id TEXT PRIMARY KEY);
                 CREATE TABLE Purchase (id TEXT PRIMARY KEY);
                 CREATE TABLE Payment (id TEXT PRIMARY KEY, saleId TEXT, purchaseId TEXT, amountCents INTEGER NOT NULL, kind TEXT NOT NULL, createdAt TEXT NOT NULL, userId TEXT, userName TEXT);
                 INSERT INTO Sale VALUES ('s1');
                 INSERT INTO Purchase VALUES ('p1');",
            )
            .unwrap();
        connection
    }

    fn owner() -> Actor {
        Actor {
            id: "u1".to_owned(),
            user_name: "owner".to_owned(),
            is_admin: true,
        }
    }

    fn payment_count(connection: &rusqlite::Connection) -> i64 {
        connection
            .query_row("SELECT COUNT(*) FROM Payment", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn payment_saves_cents_kind_and_user_on_the_sale() {
        let mut connection = payment_connection();
        let transaction = connection.transaction().unwrap();

        record_payment(
            &transaction,
            &owner(),
            PaymentTarget::Sale("s1"),
            3333,
            PaymentKind::Payment,
        )
        .unwrap();

        let row: (i64, String, String, Option<String>, Option<String>) = transaction
            .query_row(
                "SELECT amountCents, kind, saleId, purchaseId, userName FROM Payment",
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
            row,
            (
                3333,
                "payment".to_owned(),
                "s1".to_owned(),
                None,
                Some("owner".to_owned())
            )
        );
    }

    #[test]
    fn payment_must_be_above_zero() {
        let mut connection = payment_connection();
        let transaction = connection.transaction().unwrap();

        for cents in [0, -100] {
            let error = record_payment(
                &transaction,
                &owner(),
                PaymentTarget::Purchase("p1"),
                cents,
                PaymentKind::Payment,
            )
            .unwrap_err();
            assert_eq!(error.code, ErrorCode::InvalidPaymentAmount);
        }
        assert_eq!(payment_count(&transaction), 0);
    }

    #[test]
    fn zero_correction_saves_nothing_and_negative_correction_is_kept() {
        let mut connection = payment_connection();
        let transaction = connection.transaction().unwrap();

        record_payment(
            &transaction,
            &owner(),
            PaymentTarget::Sale("s1"),
            0,
            PaymentKind::Correction,
        )
        .unwrap();
        record_payment(
            &transaction,
            &owner(),
            PaymentTarget::Sale("s1"),
            -250,
            PaymentKind::Correction,
        )
        .unwrap();

        assert_eq!(payment_count(&transaction), 1);
    }

    #[test]
    fn payment_for_a_missing_sale_is_not_found() {
        let mut connection = payment_connection();
        let transaction = connection.transaction().unwrap();

        let error = record_payment(
            &transaction,
            &owner(),
            PaymentTarget::Sale("missing"),
            100,
            PaymentKind::Payment,
        )
        .unwrap_err();

        assert_eq!(error.code, ErrorCode::NotFound);
    }
}
