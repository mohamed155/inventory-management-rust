use std::collections::{HashMap, HashSet};

use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection, Row};

use crate::contacts::{page_offset, Page, SortDirection};
use crate::error::AppError;
use crate::time;

use super::{
    CustomerSale, Page as SalesPage, SaleFilter, SaleItemRow, SaleListParams, SaleRow, SaleSort,
    SaleStatus,
};

const PAGE_SIZE: i64 = 10;

/// SQL expressions shared by sale list and customer-history reads.
#[derive(Clone, Copy)]
pub(crate) struct DerivedValueSql {
    pub(crate) items_count: &'static str,
    pub(crate) gross: &'static str,
    pub(crate) total_cost: &'static str,
    pub(crate) remaining_cost: &'static str,
    pub(crate) status: &'static str,
}

pub(crate) const fn derived_values_sql() -> DerivedValueSql {
    DerivedValueSql {
        items_count: "COALESCE(a.itemsCount, 0)",
        gross: "COALESCE(a.gross, 0)",
        total_cost: "(COALESCE(a.gross, 0) - s.discount)",
        // A sale paid in full can differ from zero by float noise (3 x 0.7 is just under 2.1).
        remaining_cost: "(CASE WHEN ABS(COALESCE(a.gross, 0) - s.discount - s.paidAmount) < 0.000001 THEN 0.0 ELSE COALESCE(a.gross, 0) - s.discount - s.paidAmount END)",
        status: "CASE WHEN (COALESCE(a.gross, 0) - s.discount - s.paidAmount) < 0.005 THEN 'paid' ELSE 'partial' END",
    }
}

struct SaleRecord {
    id: String,
    user_id: String,
    customer_id: String,
    inventory_id: String,
    paid_amount: f64,
    discount: f64,
    date: String,
    pay_due_date: String,
    created_at: String,
    updated_at: String,
    items_count: i32,
    gross: f64,
    total_cost: f64,
    remaining_cost: f64,
    status: SaleStatus,
    has_issue: bool,
}

struct PageQuery {
    from_clause: String,
    where_clause: String,
    values: Vec<Value>,
    order_clause: String,
}

fn aggregate_join() -> &'static str {
    "LEFT JOIN (SELECT saleId, COUNT(*) AS itemsCount, SUM(unitPrice * quantity) AS gross FROM SaleItem WHERE 1=1 GROUP BY saleId) AS a ON a.saleId = s.id"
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

fn has_customer_name(filter: &SaleFilter) -> bool {
    filter
        .customer_name
        .as_deref()
        .is_some_and(|name| !name.is_empty())
}

fn from_clause(sort: Option<SaleSort>, filter: &SaleFilter, include_aggregate: bool) -> String {
    let mut from = String::from("FROM Sale s ");
    match sort {
        Some(SaleSort::CustomerName) => {
            from.push_str("LEFT JOIN Customer AS orderby_1 ON orderby_1.id = s.customerId ");
        }
        Some(SaleSort::SoldBy) => {
            from.push_str("LEFT JOIN User AS orderby_1 ON orderby_1.id = s.userId ");
        }
        Some(SaleSort::ItemsCount) => {
            from.push_str("LEFT JOIN (SELECT saleId, COUNT(*) AS orderby_aggregator FROM SaleItem WHERE 1=1 GROUP BY saleId) AS orderby_1_SaleItem ON orderby_1_SaleItem.saleId = s.id ");
        }
        _ => {}
    }
    if include_aggregate {
        from.push_str(aggregate_join());
        from.push(' ');
    }
    if has_customer_name(filter) {
        from.push_str("LEFT JOIN Customer AS j0 ON j0.id = s.customerId ");
    }
    from
}

fn build_where(filter: &SaleFilter, inventory_id: &str) -> Result<(String, Vec<Value>), AppError> {
    let derived = derived_values_sql();
    let mut values = vec![Value::Text(inventory_id.to_owned())];
    let mut conditions = vec!["s.inventoryId = ?1".to_owned()];

    if let Some(range) = &filter.date {
        let from = add_value(&mut values, Value::Text(storage_date(&range.from)?));
        let to = add_value(&mut values, Value::Text(storage_date(&range.to)?));
        conditions.push(format!("s.date >= {from} AND s.date <= {to}"));
    }
    if let Some(name) = filter
        .customer_name
        .as_deref()
        .filter(|name| !name.is_empty())
    {
        let firstname = add_value(&mut values, Value::Text(name.to_owned()));
        let lastname = add_value(&mut values, Value::Text(name.to_owned()));
        conditions.push(format!(
            "((j0.firstname LIKE ('%' || {firstname} || '%') OR j0.lastname LIKE ('%' || {lastname} || '%')) AND j0.id IS NOT NULL)"
        ));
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
        conditions.push(format!("ABS(s.paidAmount - {parameter}) < 0.005"));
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
            SaleStatus::Paid => conditions.push(format!("{} < 0.005", derived.remaining_cost)),
            SaleStatus::Partial => {
                conditions.push(format!("{} >= 0.005", derived.remaining_cost));
            }
        }
    }

    Ok((conditions.join(" AND "), values))
}

fn order_clause(sort: Option<SaleSort>, direction: Option<SortDirection>) -> String {
    let direction = match direction {
        Some(SortDirection::Desc) => "DESC",
        Some(SortDirection::Asc) | None => "ASC",
    };
    match sort {
        Some(SaleSort::CustomerName) => format!("orderby_1.firstname {direction}"),
        Some(SaleSort::SoldBy) => format!("orderby_1.firstname {direction}"),
        Some(SaleSort::ItemsCount) => {
            format!("COALESCE(orderby_1_SaleItem.orderby_aggregator, 0) {direction}")
        }
        Some(SaleSort::Date) => format!("s.date {direction}"),
        Some(SaleSort::PayDueDate) => format!("s.payDueDate {direction}"),
        Some(SaleSort::PaidAmount) => format!("s.paidAmount {direction}"),
        Some(SaleSort::Discount) => format!("s.discount {direction}"),
        Some(SaleSort::CreatedAt) => format!("s.createdAt {direction}"),
        Some(SaleSort::TotalCost) => {
            format!(
                "{} {direction}, s.rowid ASC",
                derived_values_sql().total_cost
            )
        }
        Some(SaleSort::RemainingCost) => format!(
            "{} {direction}, s.rowid ASC",
            derived_values_sql().remaining_cost
        ),
        None => "s.id ASC".to_owned(),
    }
}

fn build_page_query(params: &SaleListParams, inventory_id: &str) -> Result<PageQuery, AppError> {
    let (where_clause, values) = build_where(&params.filter, inventory_id)?;
    let effective_sort = if params.direction.is_some()
        || matches!(
            params.sort,
            Some(SaleSort::TotalCost | SaleSort::RemainingCost)
        ) {
        params.sort
    } else {
        None
    };
    Ok(PageQuery {
        from_clause: from_clause(effective_sort, &params.filter, true),
        where_clause,
        values,
        order_clause: order_clause(effective_sort, params.direction),
    })
}

fn read_sale(row: &Row<'_>) -> rusqlite::Result<SaleRecord> {
    let status = match row.get::<_, String>(14)?.as_str() {
        "paid" => SaleStatus::Paid,
        _ => SaleStatus::Partial,
    };
    Ok(SaleRecord {
        id: row.get(0)?,
        user_id: row.get(1)?,
        customer_id: row.get(2)?,
        inventory_id: row.get(3)?,
        paid_amount: row.get(4)?,
        discount: row.get(5)?,
        date: row.get(6)?,
        pay_due_date: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        items_count: row.get(10)?,
        gross: row.get(11)?,
        total_cost: row.get(12)?,
        remaining_cost: row.get(13)?,
        status,
        has_issue: row.get(15)?,
    })
}

fn sale_select(derived: DerivedValueSql) -> String {
    format!(
        "SELECT s.id, s.userId, s.customerId, s.inventoryId, s.paidAmount, s.discount, s.date, s.payDueDate, s.createdAt, s.updatedAt, {} AS itemsCount, {} AS gross, {} AS totalCost, {} AS remainingCost, {} AS status, {} AS hasIssue ",
        derived.items_count, derived.gross, derived.total_cost, derived.remaining_cost, derived.status,
        crate::ledger::issues::has_open_issue_sql("s.id")
    )
}

fn names_by_user(
    connection: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let unique = ids.iter().collect::<HashSet<_>>();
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

fn names_by_customer(
    connection: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let unique = ids.iter().collect::<HashSet<_>>();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; unique.len()].join(", ");
    let sql = format!("SELECT id, firstname, lastname FROM Customer WHERE id IN ({placeholders})");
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
    params: &SaleListParams,
) -> Result<Page<SaleRow>, AppError> {
    let offset = page_offset(params.page)?;
    let query = build_page_query(params, inventory_id)?;
    let mut values = query.values.clone();
    let limit_parameter = add_value(&mut values, Value::Integer(PAGE_SIZE));
    let offset_parameter = add_value(&mut values, Value::Integer(i64::from(offset)));
    let sql = format!(
        "{}{} WHERE {} ORDER BY {} LIMIT {} OFFSET {}",
        sale_select(derived_values_sql()),
        query.from_clause,
        query.where_clause,
        query.order_clause,
        limit_parameter,
        offset_parameter
    );
    let mut statement = connection.prepare(&sql)?;
    let records = statement
        .query_map(params_from_iter(values.iter()), read_sale)?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let users = names_by_user(
        connection,
        &records
            .iter()
            .map(|record| record.user_id.clone())
            .collect::<Vec<_>>(),
    )?;
    let customers = names_by_customer(
        connection,
        &records
            .iter()
            .map(|record| record.customer_id.clone())
            .collect::<Vec<_>>(),
    )?;

    let include_aggregate = params.filter.items_count.is_some()
        || params.filter.total_cost.is_some()
        || params.filter.remaining_cost.is_some()
        || params.filter.status.is_some();
    let count_from = from_clause(None, &params.filter, include_aggregate);
    let count_sql = format!(
        "SELECT COUNT(*) FROM (SELECT s.id {} WHERE {} LIMIT -1 OFFSET 0)",
        count_from, query.where_clause
    );
    let total: i64 =
        connection.query_row(&count_sql, params_from_iter(query.values.iter()), |row| {
            row.get(0)
        })?;
    let total = i32::try_from(total)
        .map_err(|_| AppError::internal("sale count exceeds IPC number range"))?;

    let data = records
        .into_iter()
        .map(|record| {
            Ok(SaleRow {
                id: record.id.clone(),
                user_id: record.user_id.clone(),
                customer_id: record.customer_id.clone(),
                inventory_id: record.inventory_id.clone(),
                paid_amount: record.paid_amount,
                discount: record.discount,
                date: bridge_date(&record.date)?,
                pay_due_date: bridge_date(&record.pay_due_date)?,
                created_at: bridge_date(&record.created_at)?,
                updated_at: bridge_date(&record.updated_at)?,
                sold_by: users.get(&record.user_id).cloned().unwrap_or_default(),
                customer_name: customers
                    .get(&record.customer_id)
                    .cloned()
                    .unwrap_or_default(),
                items_count: record.items_count,
                gross: record.gross,
                total_cost: record.total_cost,
                remaining_cost: record.remaining_cost,
                status: record.status,
                has_issue: record.has_issue,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;

    Ok(SalesPage { data, total })
}

fn read_sale_item(row: &Row<'_>) -> rusqlite::Result<SaleItemRow> {
    Ok(SaleItemRow {
        id: row.get(0)?,
        sale_id: row.get(1)?,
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

fn bridge_sale_item(mut item: SaleItemRow) -> Result<SaleItemRow, AppError> {
    item.updated_at = bridge_date(&item.updated_at)?;
    item.production_date = bridge_optional_date(item.production_date)?;
    item.expiration_date = bridge_optional_date(item.expiration_date)?;
    item.created_at = bridge_date(&item.created_at)?;
    Ok(item)
}

pub fn get_sale_items(
    connection: &Connection,
    sale_id: &str,
) -> Result<Vec<SaleItemRow>, AppError> {
    let mut statement = connection.prepare(
        "SELECT i.id, i.saleId, i.productId, i.batchId, i.quantity, i.unitPrice, p.name, p.description, p.isExpirable, p.inventoryId, p.updatedAt, b.productionDate, b.expirationDate, b.createdAt FROM SaleItem i JOIN Product p ON p.id = i.productId JOIN ProductBatch b ON b.id = i.batchId WHERE i.saleId = ?1 ORDER BY i.rowid",
    )?;
    let rows = statement
        .query_map([sale_id], read_sale_item)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(bridge_sale_item).collect()
}

struct CustomerSaleRecord {
    id: String,
    date: String,
    pay_due_date: String,
    total_cost: f64,
    paid_amount: f64,
    remaining_cost: f64,
    status: SaleStatus,
}

fn read_customer_sale(row: &Row<'_>) -> rusqlite::Result<CustomerSaleRecord> {
    let status = match row.get::<_, String>(6)?.as_str() {
        "paid" => SaleStatus::Paid,
        _ => SaleStatus::Partial,
    };
    Ok(CustomerSaleRecord {
        id: row.get(0)?,
        date: row.get(1)?,
        pay_due_date: row.get(2)?,
        total_cost: row.get(3)?,
        paid_amount: row.get(4)?,
        remaining_cost: row.get(5)?,
        status,
    })
}

fn product_names(
    connection: &Connection,
    ids: &[String],
) -> Result<HashMap<String, String>, AppError> {
    let unique = ids.iter().collect::<HashSet<_>>();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; unique.len()].join(", ");
    let sql = format!("SELECT id, name FROM Product WHERE id IN ({placeholders})");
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

pub fn get_customer_sales(
    connection: &Connection,
    inventory_id: &str,
    customer_id: &str,
) -> Result<Vec<CustomerSale>, AppError> {
    let derived = derived_values_sql();
    let sql = format!(
        "SELECT s.id, s.date, s.payDueDate, {} AS totalCost, s.paidAmount, {} AS remainingCost, {} AS status FROM Sale s {} WHERE s.customerId = ?1 AND s.inventoryId = ?2 ORDER BY s.date DESC",
        derived.total_cost,
        derived.remaining_cost,
        derived.status,
        aggregate_join()
    );
    let mut statement = connection.prepare(&sql)?;
    let records = statement
        .query_map((customer_id, inventory_id), read_customer_sale)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if records.is_empty() {
        return Ok(Vec::new());
    }

    let sale_ids = records
        .iter()
        .map(|record| record.id.clone())
        .collect::<Vec<_>>();
    let placeholders = vec!["?"; sale_ids.len()].join(", ");
    let items_sql = format!(
        "SELECT saleId, productId, quantity FROM SaleItem WHERE saleId IN ({placeholders})"
    );
    let sale_parameters = sale_ids
        .iter()
        .map(|id| Value::Text(id.clone()))
        .collect::<Vec<_>>();
    let mut items_statement = connection.prepare(&items_sql)?;
    let rows = items_statement.query_map(params_from_iter(sale_parameters.iter()), |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i32>(2)?,
        ))
    })?;
    let item_rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let names = product_names(
        connection,
        &item_rows
            .iter()
            .map(|(_, product_id, _)| product_id.clone())
            .collect::<Vec<_>>(),
    )?;
    let mut items_by_sale: HashMap<String, Vec<super::CustomerSaleItem>> = HashMap::new();
    for (sale_id, product_id, quantity) in item_rows {
        items_by_sale
            .entry(sale_id)
            .or_default()
            .push(super::CustomerSaleItem {
                name: names.get(&product_id).cloned().unwrap_or_default(),
                quantity,
            });
    }

    records
        .into_iter()
        .map(|record| {
            Ok(CustomerSale {
                id: record.id.clone(),
                date: bridge_date(&record.date)?,
                pay_due_date: bridge_date(&record.pay_due_date)?,
                total_cost: record.total_cost,
                paid_amount: record.paid_amount,
                remaining_cost: record.remaining_cost,
                status: record.status,
                items: items_by_sale.remove(&record.id).unwrap_or_default(),
            })
        })
        .collect()
}
