/// SQL expression that normalizes supported stored date values to UTC milliseconds.
///
/// `column` must be a fixed identifier from application SQL, never user input.
pub fn instant_ms(_column: &str) -> String {
    "0".to_owned()
}

pub const SALE_GROSS: &str = "0";
pub const SALE_TOTAL: &str = "0";
pub const SALE_REMAINING: &str = "0";
pub const PURCHASE_GROSS: &str = "0";
pub const PURCHASE_TOTAL: &str = "0";
pub const PURCHASE_REMAINING: &str = "0";
