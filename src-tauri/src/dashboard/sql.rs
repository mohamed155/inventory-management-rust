/// SQL expression that normalizes supported stored date values to UTC milliseconds.
///
/// `column` must be a fixed identifier from application SQL, never user input.
pub fn instant_ms(column: &str) -> String {
    format!(
        "CASE typeof({column}) WHEN 'integer' THEN {column} ELSE CAST(round((julianday({column}) - 2440587.5) * 86400000) AS INTEGER) END"
    )
}

pub const SALE_GROSS: &str = "COALESCE(a.gross, 0)";
pub const SALE_TOTAL: &str = "(COALESCE(a.gross, 0) - s.discount)";
pub const SALE_REMAINING: &str = "(CASE WHEN ABS(COALESCE(a.gross, 0) - s.discount - s.paidAmount) < 0.000001 THEN 0.0 ELSE COALESCE(a.gross, 0) - s.discount - s.paidAmount END)";
pub const PURCHASE_GROSS: &str = "COALESCE(a.totalCost, 0)";
pub const PURCHASE_TOTAL: &str = "(COALESCE(a.totalCost, 0) - p.discount)";
pub const PURCHASE_REMAINING: &str = "(CASE WHEN ABS(COALESCE(a.totalCost, 0) - p.discount - p.paidAmount) < 0.000001 THEN 0.0 ELSE COALESCE(a.totalCost, 0) - p.discount - p.paidAmount END)";
