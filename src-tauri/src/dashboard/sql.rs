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

/// Batch-cost expression for a sale item. The surrounding query must provide `Sale s`,
/// `SaleItem si`, and `Product p` joined by `p.id = si.productId`; `si.batchId` selects
/// purchases and `s.date` supplies the as-of instant.
pub fn batch_cost_expression() -> String {
    let purchase_date = instant_ms("pu.date");
    let sale_date = instant_ms("s.date");
    format!(
        "COALESCE((SELECT SUM(pi.quantity * pi.unitPrice) / NULLIF(SUM(pi.quantity), 0)\n         FROM PurchaseItem pi JOIN Purchase pu ON pu.id = pi.purchaseId\n        WHERE pi.batchId = si.batchId AND {purchase_date} <= {sale_date}), p.unitPrice)"
    )
}

/// Cost of goods sold for the current `Sale s`; the expression reads its own
/// `SaleItem si` rows and joins each item to `Product p` for fallback unit cost.
pub fn sale_cost_of_goods_sold_expression() -> String {
    let batch_cost = batch_cost_expression();
    format!(
        "COALESCE((SELECT SUM(si.quantity * {batch_cost}) FROM SaleItem si JOIN Product p ON p.id = si.productId WHERE si.saleId = s.id), 0)"
    )
}

/// Per-sale gross profit. The surrounding query must provide `Sale s` and the
/// standard gross-items derived table as alias `a` (`a.gross`, grouped by saleId).
pub fn sale_gross_profit_expression() -> String {
    format!("({SALE_TOTAL} - {})", sale_cost_of_goods_sold_expression())
}
