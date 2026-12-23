use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection, Row};

use crate::contacts::{page_offset, Page, SortDirection};
use crate::error::AppError;
use crate::time;

use super::{
    ProviderPurchase, ProviderPurchaseItem, PurchaseFilter, PurchaseItemRow, PurchaseListParams,
    PurchaseRow, PurchaseSort, PurchaseStatus,
};

const PAGE_SIZE: i64 = 10;

/// The SQL expressions shared by purchase-list and provider-history reads.
#[derive(Clone, Copy)]
pub(crate) struct DerivedValueSql {
    pub(crate) items_count: &'static str,
    pub(crate) total_cost: &'static str,
    pub(crate) net_total: &'static str,
    pub(crate) remaining_cost: &'static str,
    pub(crate) status: &'static str,
}

pub(crate) const fn derived_values_sql() -> DerivedValueSql {
    DerivedValueSql {
        items_count: "COALESCE(a.itemsCount, 0)",
        total_cost: "COALESCE(a.totalCost, 0)",
        net_total: "COALESCE(a.totalCost, 0) - p.discount",
        // A purchase paid in full can differ from zero by float noise (3 x 0.7 is just under 2.1).
        remaining_cost: "(CASE WHEN ABS(COALESCE(a.totalCost, 0) - p.discount - p.paidAmount) < 0.000001 THEN 0.0 ELSE COALESCE(a.totalCost, 0) - p.discount - p.paidAmount END)",
        status: "CASE WHEN (COALESCE(a.totalCost, 0) - p.discount - p.paidAmount) < 0.005 THEN 'paid' ELSE 'partial' END",
    }
}

struct PurchaseRecord {
    id: String,
    user_id: String,
    provider_id: String,
    inventory_id: String,
    paid_amount: f64,
    discount: f64,
    date: String,
    pay_due_date: String,
    created_at: String,
    updated_at: String,
    items_count: i32,
    total_cost: f64,
    net_total: f64,
    remaining_cost: f64,
    status: PurchaseStatus,
    has_issue: bool,
}

struct PageQuery {
    from_clause: String,
    where_clause: String,
    values: Vec<Value>,
    order_clause: String,
}

fn aggregate_join() -> &'static str {
    "LEFT JOIN (SELECT purchaseId, COUNT(*) AS itemsCount, SUM(unitPrice * quantity) AS totalCost FROM PurchaseItem WHERE 1=1 GROUP BY purchaseId) AS a ON a.purchaseId = p.id"
}

fn add_value(values: &mut Vec<Value>, value: Value) -> String {
    values.push(value);
    format!("?{}", values.len())
}

fn storage_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&Value::Text(value.to_owned()))
        .map(time::now_db)
        .map_err(|error| AppError::internal(error.to_string()))
}

fn from_clause(
    sort: Option<PurchaseSort>,
    filter: &PurchaseFilter,
    include_aggregate: bool,
) -> String {
    let mut from = String::from("FROM Purchase p ");
    match sort {
        Some(PurchaseSort::ProviderName) => {
            from.push_str("LEFT JOIN Provider AS orderby_1 ON orderby_1.id = p.providerId ");
        }
        Some(PurchaseSort::PurchasedBy) => {
            from.push_str("LEFT JOIN User AS orderby_1 ON orderby_1.id = p.userId ");
        }
        Some(PurchaseSort::ItemsCount) => {
            from.push_str("LEFT JOIN (SELECT purchaseId, COUNT(*) AS orderby_aggregator FROM PurchaseItem WHERE 1=1 GROUP BY purchaseId) AS orderby_1_PurchaseItem ON orderby_1_PurchaseItem.purchaseId = p.id ");
        }
        _ => {}
    }
    if include_aggregate {
        from.push_str(aggregate_join());
        from.push(' ');
    }
    if filter
        .provider_name
        .as_deref()
        .is_some_and(|name| !name.is_empty())
    {
        from.push_str("LEFT JOIN Provider AS j1 ON j1.id = p.providerId ");
    }
    from
}

fn build_where(
    filter: &PurchaseFilter,
    inventory_id: &str,
) -> Result<(String, Vec<Value>), AppError> {
    let derived = derived_values_sql();
    let mut values = vec![Value::Text(inventory_id.to_owned())];
    let mut conditions = vec!["p.inventoryId = ?1".to_owned()];

    if let Some(range) = &filter.date {
        let from = add_value(&mut values, Value::Text(storage_date(&range.from)?));
        let to = add_value(&mut values, Value::Text(storage_date(&range.to)?));
        conditions.push(format!("p.date >= {from} AND p.date <= {to}"));
    }
    if let Some(name) = filter
        .provider_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        let parameter = add_value(&mut values, Value::Text(name.to_owned()));
        conditions.push(format!("j1.name LIKE ('%' || {parameter} || '%')"));
    }
    if let Some(items_count) = filter.items_count {
        let parameter = add_value(&mut values, Value::Integer(i64::from(items_count)));
        conditions.push(format!("{} = {parameter}", derived.items_count));
    }
    if let Some(total_cost) = filter.total_cost {
        let parameter = add_value(&mut values, Value::Real(total_cost));
        conditions.push(format!("ABS({} - {parameter}) < 0.005", derived.total_cost));
    }
    if let Some(paid_amount) = filter.paid_amount {
        let parameter = add_value(&mut values, Value::Real(paid_amount));
        conditions.push(format!("ABS(p.paidAmount - {parameter}) < 0.005"));
    }
    if let Some(remaining_cost) = filter.remaining_cost {
        let parameter = add_value(&mut values, Value::Real(remaining_cost));
        conditions.push(format!(
            "ABS({} - {parameter}) < 0.005",
            derived.remaining_cost
        ));
    }
    if let Some(status) = filter.status {
        match status {
            PurchaseStatus::Paid => conditions.push(format!("{} < 0.005", derived.remaining_cost)),
            PurchaseStatus::Partial => {
                conditions.push(format!("{} >= 0.005", derived.remaining_cost))
            }
        }
    }

    Ok((conditions.join(" AND "), values))
}

fn order_clause(sort: Option<PurchaseSort>, direction: Option<SortDirection>) -> String {
    let direction = match direction {
        Some(SortDirection::Desc) => "DESC",
        Some(SortDirection::Asc) | None => "ASC",
    };
    match sort {
        Some(PurchaseSort::ProviderName) => format!("orderby_1.name {direction}"),
        Some(PurchaseSort::PurchasedBy) => format!("orderby_1.firstname {direction}"),
        Some(PurchaseSort::ItemsCount) => {
            format!("COALESCE(orderby_1_PurchaseItem.orderby_aggregator, 0) {direction}")
        }
        Some(PurchaseSort::Date) => format!("p.date {direction}"),
        Some(PurchaseSort::PayDueDate) => format!("p.payDueDate {direction}"),
        Some(PurchaseSort::PaidAmount) => format!("p.paidAmount {direction}"),
        Some(PurchaseSort::Discount) => format!("p.discount {direction}"),
        Some(PurchaseSort::CreatedAt) => format!("p.createdAt {direction}"),
        Some(PurchaseSort::TotalCost) => {
            format!("COALESCE(a.totalCost, 0) {direction}, p.rowid ASC")
        }
        Some(PurchaseSort::RemainingCost) => format!(
            "(COALESCE(a.totalCost, 0) - p.discount - p.paidAmount) {direction}, p.rowid ASC"
        ),
        None => "p.id ASC".to_owned(),
    }
}

fn build_page_query(
    params: &PurchaseListParams,
    inventory_id: &str,
) -> Result<PageQuery, AppError> {
    let (where_clause, values) = build_where(&params.filter, inventory_id)?;
    let effective_sort = if params.direction.is_some()
        || matches!(
            params.sort,
            Some(PurchaseSort::TotalCost | PurchaseSort::RemainingCost)
        ) {
        params.sort
    } else {
        None
    };
    let order = order_clause(effective_sort, params.direction);
    Ok(PageQuery {
        from_clause: from_clause(effective_sort, &params.filter, true),
        where_clause,
        values,
        order_clause: order,
    })
}

fn read_record(row: &Row<'_>) -> rusqlite::Result<PurchaseRecord> {
    let status = match row.get::<_, String>(14)?.as_str() {
        "paid" => PurchaseStatus::Paid,
        _ => PurchaseStatus::Partial,
    };
    Ok(PurchaseRecord {
        id: row.get(0)?,
        user_id: row.get(1)?,
        provider_id: row.get(2)?,
        inventory_id: row.get(3)?,
        paid_amount: row.get(4)?,
        discount: row.get(5)?,
        date: row.get(6)?,
        pay_due_date: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        items_count: row.get(10)?,
        total_cost: row.get(11)?,
        net_total: row.get(12)?,
        remaining_cost: row.get(13)?,
        status,
        has_issue: row.get(15)?,
    })
}

fn purchase_select(derived: DerivedValueSql) -> String {
    format!(
        "SELECT p.id, p.userId, p.providerId, p.inventoryId, p.paidAmount, p.discount, p.date, p.payDueDate, p.createdAt, p.updatedAt, {} AS itemsCount, {} AS totalCost, {} AS netTotal, {} AS remainingCost, {} AS status, {} AS hasIssue ",
        derived.items_count, derived.total_cost, derived.net_total, derived.remaining_cost, derived.status,
        crate::ledger::issues::has_open_issue_sql("p.id")
    )
}

fn names_by_user(
    connection: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let unique = ids.iter().collect::<std::collections::HashSet<_>>();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; unique.len()].join(", ");
    let sql = format!("SELECT id, firstname, lastname FROM User WHERE id IN ({placeholders})");
    let parameters = unique
        .into_iter()
        .map(|id| Value::Text(id.clone()))
        .collect::<Vec<_>>();
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(parameters.iter()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut names = HashMap::new();
    for row in rows {
        let (id, first, last) = row?;
        names.insert(id, format!("{first} {last}"));
    }
    Ok(names)
}

fn names_by_provider(
    connection: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let unique = ids.iter().collect::<std::collections::HashSet<_>>();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; unique.len()].join(", ");
    let sql = format!("SELECT id, name FROM Provider WHERE id IN ({placeholders})");
    let parameters = unique
        .into_iter()
        .map(|id| Value::Text(id.clone()))
        .collect::<Vec<_>>();
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(parameters.iter()), |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.collect::<rusqlite::Result<HashMap<_, _>>>()
        .map_err(Into::into)
}

fn bridge_date(value: &str) -> Result<String, AppError> {
    time::parse_db(&Value::Text(value.to_owned()))
        .map(time::to_bridge)
        .map_err(|error| AppError::internal(error.to_string()))
}

fn bridge_optional_date(value: Option<String>) -> Result<Option<String>, AppError> {
    value.as_deref().map(bridge_date).transpose()
}

pub fn list_paginated(
    connection: &Connection,
    inventory_id: &str,
    params: &PurchaseListParams,
) -> Result<Page<PurchaseRow>, AppError> {
    let page_offset = page_offset(params.page)?;
    let query = build_page_query(params, inventory_id)?;
    let derived = derived_values_sql();
    let mut values = query.values.clone();
    let limit_parameter = add_value(&mut values, Value::Integer(PAGE_SIZE));
    let offset_parameter = add_value(&mut values, Value::Integer(i64::from(page_offset)));
    let sql = format!(
        "{}{} WHERE {} ORDER BY {} LIMIT {} OFFSET {}",
        purchase_select(derived),
        query.from_clause,
        query.where_clause,
        query.order_clause,
        limit_parameter,
        offset_parameter
    );
    let mut statement = connection.prepare(&sql)?;
    let records = statement
        .query_map(params_from_iter(values.iter()), read_record)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let users = names_by_user(
        connection,
        &records
            .iter()
            .map(|record| record.user_id.clone())
            .collect::<Vec<_>>(),
    )?;
    let providers = names_by_provider(
        connection,
        &records
            .iter()
            .map(|record| record.provider_id.clone())
            .collect::<Vec<_>>(),
    )?;

    let include_aggregate = params.filter.items_count.is_some()
        || params.filter.total_cost.is_some()
        || params.filter.remaining_cost.is_some()
        || params.filter.status.is_some();
    let count_from = from_clause(None, &params.filter, include_aggregate);
    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT p.id {} WHERE {} LIMIT -1 OFFSET 0)",
        count_from, query.where_clause
    );
    let total: i64 =
        connection.query_row(&count_sql, params_from_iter(query.values.iter()), |row| {
            row.get(0)
        })?;
    let total = i32::try_from(total)
        .map_err(|_| AppError::internal("purchase count exceeds IPC number range"))?;

    let mut data = Vec::with_capacity(records.len());
    for record in records {
        data.push(PurchaseRow {
            id: record.id.clone(),
            user_id: record.user_id.clone(),
            provider_id: record.provider_id.clone(),
            inventory_id: record.inventory_id.clone(),
            paid_amount: record.paid_amount,
            discount: record.discount,
            date: bridge_date(&record.date)?,
            pay_due_date: bridge_date(&record.pay_due_date)?,
            created_at: bridge_date(&record.created_at)?,
            updated_at: bridge_date(&record.updated_at)?,
            purchased_by: users.get(&record.user_id).cloned().unwrap_or_default(),
            provider_name: providers
                .get(&record.provider_id)
                .cloned()
                .unwrap_or_default(),
            items_count: record.items_count,
            total_cost: record.total_cost,
            net_total: record.net_total,
            remaining_cost: record.remaining_cost,
            status: record.status,
            has_issue: record.has_issue,
        });
    }
    Ok(Page { data, total })
}

fn read_item(row: &Row<'_>) -> rusqlite::Result<PurchaseItemRow> {
    Ok(PurchaseItemRow {
        id: row.get(0)?,
        purchase_id: row.get(1)?,
        product_id: row.get(2)?,
        batch_id: row.get(3)?,
        quantity: row.get(4)?,
        unit_price: row.get(5)?,
        name: row.get(6)?,
        description: row.get(7)?,
        is_expirable: row.get(8)?,
        inventory_id: row.get(9)?,
        updated_at: row.get(10)?,
        production_date: row.get(11)?,
        expiration_date: row.get(12)?,
        created_at: row.get(13)?,
    })
}

fn bridge_item(mut item: PurchaseItemRow) -> Result<PurchaseItemRow, AppError> {
    item.updated_at = bridge_date(&item.updated_at)?;
    item.production_date = bridge_optional_date(item.production_date)?;
    item.expiration_date = bridge_optional_date(item.expiration_date)?;
    item.created_at = bridge_date(&item.created_at)?;
    Ok(item)
}

pub fn get_purchase_items(
    connection: &Connection,
    purchase_id: &str,
) -> Result<Vec<PurchaseItemRow>, AppError> {
    let mut statement = connection.prepare(
        "SELECT i.id, i.purchaseId, i.productId, i.batchId, i.quantity, i.unitPrice, p.name, p.description, p.isExpirable, p.inventoryId, p.updatedAt, b.productionDate, b.expirationDate, b.createdAt FROM PurchaseItem i JOIN Product p ON p.id = i.productId JOIN ProductBatch b ON b.id = i.batchId WHERE i.purchaseId = ?1 ORDER BY i.rowid",
    )?;
    let rows = statement
        .query_map([purchase_id], read_item)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(bridge_item).collect()
}

struct ProviderHistoryRecord {
    id: String,
    date: String,
    pay_due_date: String,
    total_cost: f64,
    paid_amount: f64,
    remaining_cost: f64,
    status: PurchaseStatus,
}

fn read_history_record(row: &Row<'_>) -> rusqlite::Result<ProviderHistoryRecord> {
    let status = match row.get::<_, String>(6)?.as_str() {
        "paid" => PurchaseStatus::Paid,
        _ => PurchaseStatus::Partial,
    };
    Ok(ProviderHistoryRecord {
        id: row.get(0)?,
        date: row.get(1)?,
        pay_due_date: row.get(2)?,
        total_cost: row.get(3)?,
        paid_amount: row.get(4)?,
        remaining_cost: row.get(5)?,
        status,
    })
}

pub fn get_provider_purchases(
    connection: &Connection,
    inventory_id: &str,
    provider_id: &str,
) -> Result<Vec<ProviderPurchase>, AppError> {
    let derived = derived_values_sql();
    let sql = format!(
        "SELECT p.id, p.date, p.payDueDate, {} AS totalCost, p.paidAmount, {} AS remainingCost, {} AS status FROM Purchase p {} WHERE p.providerId = ?1 AND p.inventoryId = ?2 ORDER BY p.date DESC",
        derived.total_cost, derived.remaining_cost, derived.status, aggregate_join()
    );
    let mut statement = connection.prepare(&sql)?;
    let records = statement
        .query_map((provider_id, inventory_id), read_history_record)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if records.is_empty() {
        return Ok(Vec::new());
    }

    let purchase_ids = records
        .iter()
        .map(|record| record.id.clone())
        .collect::<Vec<_>>();
    let placeholders = vec!["?"; purchase_ids.len()].join(", ");
    let items_sql = format!(
        "SELECT i.purchaseId, p.name, i.quantity FROM PurchaseItem i JOIN Product p ON p.id = i.productId WHERE i.purchaseId IN ({placeholders})"
    );
    let parameters = purchase_ids
        .iter()
        .map(|id| Value::Text(id.clone()))
        .collect::<Vec<_>>();
    let mut items_statement = connection.prepare(&items_sql)?;
    let item_rows = items_statement.query_map(params_from_iter(parameters.iter()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            ProviderPurchaseItem {
                name: row.get(1)?,
                quantity: row.get(2)?,
            },
        ))
    })?;
    let mut items_by_purchase: HashMap<String, Vec<ProviderPurchaseItem>> = HashMap::new();
    for item in item_rows {
        let (purchase_id, item) = item?;
        items_by_purchase.entry(purchase_id).or_default().push(item);
    }

    records
        .into_iter()
        .map(|record| {
            Ok(ProviderPurchase {
                id: record.id.clone(),
                date: bridge_date(&record.date)?,
                pay_due_date: bridge_date(&record.pay_due_date)?,
                total_cost: record.total_cost,
                paid_amount: record.paid_amount,
                remaining_cost: record.remaining_cost,
                status: record.status,
                items: items_by_purchase.remove(&record.id).unwrap_or_default(),
            })
        })
        .collect()
}
