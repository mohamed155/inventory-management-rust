//! The checks of a version 2 change: a resolution (spec 012, contracts/resolution-format.md). A child
//! of [`super`], whose checks of the version 1 operations it uses; those are frozen.
//!
//! All of it follows from the change and what it had seen. What needs current figures, such as whether
//! the extra money is exactly right, is checked only where the decision is made.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{params, Connection};
use serde_json::Value as Json;

use super::{
    ensure, in_range, parent_field, record_type, schema, to_stored, Body, Check, Failure, Past,
    Record, Summary, Validator, MAX_CENTS,
};
use crate::error::AppError;
use crate::sync::compose::{COUNT_CORRECTION, ITEMS, PAID_CORRECTION};
use crate::sync::format::v2::{
    canonical_json, decision_key, derived_id, About, Also, Choice, ChoiceLine, Cover, Money,
    MovementEntry, Op, PaymentEntry, Resolve, SidePart,
};
use crate::sync::format::{
    Change, Delete, FieldChange, Items, Line, Operation, Replaces, WriteRef,
};
use crate::sync::replay::permission::{self, Class};

/// The largest `shown`.
const MAX_SHOWN_BYTES: usize = 256 * 1024;

/// How many originals an `about` may hold.
const MAX_ORIGINALS: usize = 8;

const RESOLUTION: &str = "resolution";

/// Every write a resolution names, for the ready check.
pub(super) fn writes_named(resolve: &Resolve) -> Vec<WriteRef> {
    let mut writes: Vec<WriteRef> = resolve
        .sides
        .parts
        .iter()
        .map(|part| WriteRef(part.0.clone(), part.1))
        .collect();
    for op in &resolve.ops {
        match op {
            Op::Create { .. } => {}
            Op::Set { fields, .. } => {
                writes.extend(fields.values().flat_map(|field| field.replaces.clone()));
            }
            Op::Items { replaces, .. } => writes.extend(replaces.clone()),
            Op::Movement(movement) => writes.extend(movement.replaces.iter().flatten().cloned()),
            Op::Payment(payment) => writes.extend(payment.replaces.iter().flatten().cloned()),
            Op::Delete { .. } => {}
            Op::Pick { write, .. } | Op::Adopt { write } => writes.push(write.clone()),
            Op::Restore { deletes, .. } => writes.extend(deletes.clone()),
        }
    }
    writes
}

/// What later changes ask of a stored resolution.
pub(super) fn summarize(
    validator: &mut Validator,
    connection: &Connection,
    resolve: Resolve,
    summary: &mut Summary,
) -> Result<(), AppError> {
    if let Some(conflict) = resolve.about.conflict_id() {
        summary.resolution = Some((conflict, resolve.round));
    }
    summary.sides = original_sides(validator, connection, &resolve)?;
    for op in resolve.ops {
        match op {
            Op::Create {
                record_type,
                id,
                fields,
            } => summary.add(Operation::Create {
                record_type,
                id,
                fields,
            }),
            Op::Set {
                record_type,
                id,
                fields,
            } => summary.add(Operation::Set {
                record_type,
                id,
                fields: fields_of(fields),
            }),
            Op::Items {
                record_type,
                id,
                lines,
                movements,
                replaces,
                ..
            } => summary.add(Operation::Items(Items {
                record_type,
                id,
                lines,
                movements: movements.iter().map(MovementEntry::columns).collect(),
                payment: None,
                replaces: Replaces::Writes(replaces),
            })),
            Op::Movement(movement) => {
                if movement.replaces.is_some() {
                    let key = ("ProductBatch", movement.batch_id);
                    summary.writes.insert((key, COUNT_CORRECTION.to_owned()));
                }
            }
            Op::Payment(payment) => {
                let Some(key) = target_of(&payment) else {
                    continue;
                };
                if payment.replaces.is_some() {
                    summary
                        .writes
                        .insert((key.clone(), PAID_CORRECTION.to_owned()));
                }
                summary.removed.extend(payment.removes);
                summary.payments.insert(payment.id, (key, payment.cents));
            }
            Op::Delete {
                record_type: name,
                id,
                ..
            } => {
                if let Some(kind) = record_type(&name) {
                    summary.deletes.insert((kind, id));
                }
            }
            Op::Pick {
                record_type: name,
                id,
                field,
                write,
            } => {
                let Some(kind) = record_type(&name) else {
                    continue;
                };
                let key = (kind, id);
                if field == ITEMS {
                    if let Some(chosen) = summary_of(validator, connection, &write)? {
                        if let Some(lines) = chosen.items.get(&key) {
                            summary.items.insert(key.clone(), lines.clone());
                        }
                    }
                }
                summary.writes.insert((key, field));
            }
            Op::Adopt { write } => {
                if let Some(chosen) = summary_of(validator, connection, &write)? {
                    summary.writes.extend(chosen.writes.iter().cloned());
                    summary.items.extend(chosen.items.clone());
                    summary.item_batches.extend(chosen.item_batches.clone());
                }
            }
            Op::Restore { .. } => {}
        }
    }
    Ok(())
}

/// The sides of the conflict itself. Those of a dispute name decisions, each with the first record it
/// wrote, so there they are the sides of those decisions, and the edits made on top of them.
fn original_sides(
    validator: &mut Validator,
    connection: &Connection,
    resolve: &Resolve,
) -> Result<Vec<SidePart>, AppError> {
    if resolve.about.conflict_type != RESOLUTION {
        return Ok(resolve.sides.parts.clone());
    }
    let mut sides = BTreeSet::new();
    for part in &resolve.sides.parts {
        let write = WriteRef(part.0.clone(), part.1);
        let Some(decision) = summary_of(validator, connection, &write)? else {
            continue;
        };
        if !decision.sides.is_empty() {
            sides.extend(decision.sides.iter().cloned());
        } else if !decision.settles.is_empty() {
            // Version 1 names what it settles. What each of those wrote is a side; its role is unknown.
            for settled in &decision.settles {
                let Some(summary) = summary_of(validator, connection, settled)? else {
                    continue;
                };
                let records = summary.writes.iter().map(|(record, _)| record);
                for record in summary.creates.keys().chain(records) {
                    sides.insert(SidePart(
                        settled.0.clone(),
                        settled.1,
                        "held".to_owned(),
                        record.0.to_owned(),
                        record.1.clone(),
                    ));
                }
            }
        } else {
            sides.insert(part.clone());
        }
    }
    Ok(sides.into_iter().collect())
}

/// The summary of the applied change `write` names, if there is one.
fn summary_of(
    validator: &mut Validator,
    connection: &Connection,
    write: &WriteRef,
) -> Result<Option<std::rc::Rc<Summary>>, AppError> {
    match row_of(connection, write)? {
        Some(row) => validator.summary(connection, row).map(Some),
        None => Ok(None),
    }
}

fn row_of(connection: &Connection, write: &WriteRef) -> Result<Option<i64>, AppError> {
    let mut statement = connection.prepare_cached(
        "SELECT c.id FROM \"Change\" c JOIN Device d ON d.localId = c.device
         WHERE d.deviceId = ?1 AND c.seq = ?2 AND c.status = 'ready'",
    )?;
    let mut rows = statement.query(params![write.0, to_stored(write.1)?])?;
    Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
}

fn fields_of(
    fields: BTreeMap<String, crate::sync::format::v2::SetField>,
) -> BTreeMap<String, FieldChange> {
    fields
        .into_iter()
        .map(|(column, field)| {
            (
                column,
                FieldChange {
                    value: field.value,
                    replaces: Replaces::Writes(field.replaces),
                },
            )
        })
        .collect()
}

fn target_of(payment: &PaymentEntry) -> Option<Record> {
    match (&payment.sale_id, &payment.purchase_id) {
        (Some(id), None) => Some(("Sale", id.clone())),
        (None, Some(id)) => Some(("Purchase", id.clone())),
        _ => None,
    }
}

/// What the checks of the choice and its operations share.
struct Decision<'r> {
    resolve: &'r Resolve,
    /// The `about` the choice is made for: that of the innermost original of a dispute.
    subject: &'r About,
    record: Record,
    /// Whether this settles a `resolution` conflict.
    dispute: bool,
    /// [`original_sides`] of the resolution.
    original: Vec<SidePart>,
    /// The IDs of the originals of a dispute.
    originals: HashSet<String>,
    /// The records that operations may be about.
    targets: HashSet<Record>,
}

impl Decision<'_> {
    /// The sides of the conflict that are not `involved`: what a choice may be about.
    fn sides(&self) -> impl Iterator<Item = &SidePart> {
        self.original.iter().filter(|part| part.2 != "involved")
    }

    /// The same of the resolution's own `sides`: for a dispute, the decisions.
    fn own(&self) -> impl Iterator<Item = &SidePart> {
        self.resolve
            .sides
            .parts
            .iter()
            .filter(|part| part.2 != "involved")
    }

    fn is_side(&self, key: &Record) -> bool {
        self.sides().any(|part| part.3 == key.0 && part.4 == key.1)
    }

    fn also(&self) -> Option<&Also> {
        match &self.resolve.choice {
            Choice::KeepSide { also, .. }
            | Choice::Edit { also, .. }
            | Choice::Cover { also, .. }
            | Choice::Adopt { also, .. } => also.as_ref(),
            _ => None,
        }
    }

    /// The ways of covering missing units that the choice names.
    fn covering(&self) -> Vec<&Cover> {
        let chosen = match &self.resolve.choice {
            Choice::Cover { parts, .. } => parts.as_slice(),
            _ => &[],
        };
        let also = self.also().map_or(&[][..], |also| &also.cover);
        chosen.iter().chain(also).collect()
    }
}

/// The innermost original of `about`, or `about` itself.
fn innermost(about: &About) -> &About {
    let mut about = about;
    while about.conflict_type == RESOLUTION {
        match &about.original {
            Some(original) => about = original,
            None => break,
        }
    }
    about
}

/// Whether the conflict is about several records and none of them alone.
fn about_many(conflict_type: &str) -> bool {
    matches!(
        conflict_type,
        "duplicate_phone" | "duplicate_username" | "last_admin" | "last_inventory"
    )
}

/// The checks of a resolution.
pub(super) fn check(validator: &mut Validator, connection: &Connection, past: &Past<'_>) -> Check {
    let envelope = past.envelope;
    ensure(
        !envelope.start,
        "a resolution cannot be a change of the start",
    )?;
    let resolve = envelope
        .resolution()
        .map_err(|_| Failure::Rejected("the body cannot be read"))?;
    let mut body = Body {
        validator,
        connection,
        past,
        starting: false,
        own: Summary::default(),
        created: HashSet::new(),
        baselined: HashMap::new(),
        entries: HashSet::new(),
        touches: BTreeSet::new(),
    };
    body.about(&resolve.about, 0)?;
    body.sides(&resolve)?;

    let conflict = resolve
        .about
        .conflict_id()
        .ok_or(Failure::Rejected("about: an unknown type"))?;
    let highest = body.highest_round(&conflict)?;
    ensure(
        highest.checked_add(1) == Some(resolve.round),
        "round is not one more than the highest seen",
    )?;
    shown(&resolve)?;

    let subject = innermost(&resolve.about);
    let kind = record_type(&subject.record_type)
        .ok_or(Failure::Rejected("about: an unknown record type"))?;
    let mut originals = HashSet::new();
    let mut about = &resolve.about;
    while let Some(original) = &about.original {
        originals.extend(original.conflict_id());
        about = original;
    }
    let original = original_sides(body.validator, connection, &resolve)?;
    let mut decision = Decision {
        original,
        resolve: &resolve,
        subject,
        record: (kind, subject.id.clone()),
        dispute: resolve.about.conflict_type == RESOLUTION,
        originals,
        targets: HashSet::new(),
    };
    // A text decision causes no money or stock problem to answer, and everyone may make one (research
    // R2), so it carries no answer.
    let class = permission::class(
        &subject.conflict_type,
        &subject.record_type,
        subject.field.as_deref(),
        None,
    );
    ensure(
        class != Class::Text
            || decision
                .also()
                .is_none_or(|also| also.money.is_empty() && also.cover.is_empty()),
        "also: a text decision answers nothing",
    )?;
    decision.targets = targets(&decision);
    body.covers(&decision)?;
    // What a later operation refers to may be created by an earlier one.
    for op in &resolve.ops {
        if let (Op::Create { .. }, Some(create)) = (op, op.operation()) {
            body.collect_creates(&create);
        }
    }
    for op in &resolve.ops {
        body.op(&decision, op)?;
    }
    body.choice(&decision)?;

    let key = decision_key(&conflict, resolve.round, &resolve.choice, &resolve.ops)
        .map_err(|_| Failure::Rejected("the body cannot be read"))?;
    body.derived_ids(&resolve.ops, &key)?;
    body.resolution_touches(&decision)
}

/// The records an operation may be about: that of `about`, those of the sides, and those the choice
/// names. The sales and purchases that a `move` gives to another customer are allowed where they are.
fn targets(decision: &Decision<'_>) -> HashSet<Record> {
    let mut targets = HashSet::from([decision.record.clone()]);
    for part in decision
        .resolve
        .sides
        .parts
        .iter()
        .chain(&decision.original)
    {
        if let Some(kind) = record_type(&part.3) {
            targets.insert((kind, part.4.clone()));
        }
    }
    for cover in decision.covering() {
        match cover {
            Cover::HandedOver { batch_id, .. } => {
                targets.insert(("ProductBatch", batch_id.clone()));
            }
            Cover::OtherBatch {
                batch_id,
                other_batch_id,
                ..
            } => {
                targets.insert(("ProductBatch", batch_id.clone()));
                targets.insert(("ProductBatch", other_batch_id.clone()));
            }
            Cover::Reduce { sale_id, .. } | Cover::Cancel { sale_id } => {
                targets.insert(("Sale", sale_id.clone()));
            }
        }
    }
    for record in decision
        .also()
        .into_iter()
        .flat_map(|also| also.money.keys())
    {
        targets.insert(("Sale", record.clone()));
        targets.insert(("Purchase", record.clone()));
    }
    match &decision.resolve.choice {
        Choice::Promote { admin, .. } => {
            targets.insert(("User", admin.clone()));
        }
        Choice::Assign { keeper, others } => {
            // For a duplicate, `about.recordType` is the type of every side.
            let kind = decision.record.0;
            targets.extend(others.keys().chain([keeper]).map(|id| (kind, id.clone())));
        }
        Choice::Swap { inventory } => {
            targets.insert(("Inventory", inventory.clone()));
        }
        Choice::Confirm { counts } => {
            targets.extend(counts.keys().map(|id| ("ProductBatch", id.clone())));
        }
        _ => {}
    }
    targets
}

/// `shown` holds no password and is not too large. It is never checked against data.
fn shown(resolve: &Resolve) -> Check {
    fn holds_password(value: &Json) -> bool {
        match value {
            Json::Object(map) => {
                let named = map.get("field").and_then(Json::as_str) == Some("password")
                    && ["value", "before", "after"]
                        .iter()
                        .any(|key| map.get(*key).is_some_and(|value| !value.is_null()));
                named
                    || map.get("password").is_some_and(|value| !value.is_null())
                    || map.values().any(holds_password)
            }
            Json::Array(all) => all.iter().any(holds_password),
            _ => false,
        }
    }
    let value = serde_json::to_value(&resolve.shown)
        .map_err(|_| Failure::Rejected("shown cannot be read"))?;
    ensure(
        canonical_json(&value).len() <= MAX_SHOWN_BYTES,
        "shown is too large",
    )?;
    ensure(!holds_password(&value), "shown holds a password")
}

fn chosen_lines(lines: &[ChoiceLine]) -> Vec<(String, String, i64, String)> {
    let mut chosen: Vec<_> = lines
        .iter()
        .map(|line| {
            (
                line.product_id.clone(),
                line.batch_id.clone(),
                line.quantity,
                canonical_json(&Json::from(line.unit_price)),
            )
        })
        .collect();
    chosen.sort();
    chosen
}

fn same_value(one: &Json, other: &Json) -> bool {
    canonical_json(one) == canonical_json(other)
}

impl Body<'_, '_> {
    /// `about` names a known conflict type, and a known record of the type it says.
    fn about(&mut self, about: &About, depth: usize) -> Check {
        ensure(depth <= MAX_ORIGINALS, "about: originals too deep")?;
        let kind = record_type(&about.record_type)
            .ok_or(Failure::Rejected("about: an unknown record type"))?;
        ensure(
            about.original.is_some() == (about.conflict_type == RESOLUTION),
            "about: an original where none belongs, or none where one does",
        )?;
        let field = about.field.as_deref();
        let money = matches!(kind, "Sale" | "Purchase");
        let fits = match about.conflict_type.as_str() {
            "field" => field.is_some_and(|field| {
                schema(kind).is_some_and(|schema| schema.iter().any(|known| known.0 == field))
                    && parent_field(kind).is_none_or(|(_, parent)| parent != field)
            }),
            "items" => money && field == Some(ITEMS),
            "count_correction" => kind == "ProductBatch" && field == Some(COUNT_CORRECTION),
            "paid_correction" => money && field == Some(PAID_CORRECTION),
            "combined_rule" | "payment_range" => money && field.is_none(),
            "shortage" => kind == "ProductBatch" && field.is_none(),
            "edit_delete" | "add_delete" => field.is_none(),
            "duplicate_phone" => matches!(kind, "Customer" | "Provider") && field == Some("phone"),
            "duplicate_username" => kind == "User" && field == Some("username"),
            "last_admin" => kind == "User" && field.is_none(),
            "last_inventory" => kind == "Inventory" && field.is_none(),
            // It has its original's field, or none when it is about a dispute.
            RESOLUTION => true,
            _ => false,
        };
        ensure(fits, "about: a type, record type and field that do not fit")?;
        if let Some(original) = &about.original {
            self.about(original, depth + 1)?;
        }
        let shape = innermost(about).conflict_type.as_str();
        let scoped = match shape {
            "duplicate_phone" => self.known(&("Inventory", about.id.clone())).map(|_| ()),
            "duplicate_username" | "last_admin" => {
                ensure(about.id == "User", "about: not the scope of users")
            }
            "last_inventory" => ensure(
                about.id == "Inventory",
                "about: not the scope of inventories",
            ),
            _ => self.known(&(kind, about.id.clone())).map(|_| ()),
        };
        match scoped {
            // A dispute about a dispute is about the record that was written.
            Err(Failure::Rejected(_)) if about.conflict_type == RESOLUTION => {
                self.known(&(kind, about.id.clone())).map(|_| ())
            }
            other => other,
        }
    }

    /// The sides are sorted without repeats, were seen, and fit `about`.
    fn sides(&mut self, resolve: &Resolve) -> Check {
        let about = &resolve.about;
        let parts = &resolve.sides.parts;
        ensure(
            parts.iter().any(|part| part.2 != "involved"),
            "sides: none takes part",
        )?;
        ensure(
            if about.conflict_type == "shortage" {
                resolve.sides.units.is_some_and(|units| units > 0)
            } else {
                resolve.sides.units.is_none()
            },
            "sides: units that do not fit the conflict",
        )?;
        for part in parts {
            ensure(
                matches!(part.2.as_str(), "applied" | "held" | "involved"),
                "sides: an unknown role",
            )?;
            let summary = self.validator.seen_write(
                self.connection,
                self.past,
                &WriteRef(part.0.clone(), part.1),
            )?;
            let kind =
                record_type(&part.3).ok_or(Failure::Rejected("sides: an unknown record type"))?;
            let key = (kind, part.4.clone());
            self.known(&key)?;
            if part.2 == "involved" {
                continue;
            }
            let same = about.record_type == kind && about.id == part.4;
            let fits = match about.conflict_type.as_str() {
                "field" => {
                    same && (summary.creates.contains_key(&key)
                        || about.field.as_ref().is_some_and(|field| {
                            summary.writes.contains(&(key.clone(), field.clone()))
                        }))
                }
                "items" | "count_correction" | "paid_correction" | "combined_rule"
                | "payment_range" | "edit_delete" | "add_delete" => same,
                "shortage" => matches!(kind, "Sale" | "Purchase" | "ProductBatch"),
                "duplicate_phone" => {
                    about.record_type == kind && self.inventory_of(key)? == about.id
                }
                "duplicate_username" | "last_admin" => kind == "User",
                "last_inventory" => kind == "Inventory",
                // What the disputed decisions wrote first, and edits made on top of them.
                _ => true,
            };
            ensure(fits, "sides: a side that does not fit about")?;
        }
        ensure(
            parts.windows(2).all(|pair| pair[0] < pair[1]),
            "sides: not sorted, or repeated",
        )
    }

    /// The highest round of the conflict among the resolutions the change had seen. A version 1
    /// resolution is round 1.
    fn highest_round(&mut self, conflict: &str) -> Check<u64> {
        let rows = self
            .connection
            .prepare_cached(
                "SELECT c.id, d.deviceId, c.seq FROM \"Change\" c JOIN Device d ON d.localId = c.device
                 WHERE c.resolves = 1 AND c.status = 'ready'",
            )?
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut highest = 0;
        for (row, device, seq) in rows {
            if !u64::try_from(seq).is_ok_and(|seq| self.past.had_applied(&device, seq)) {
                continue;
            }
            if let Some((of, round)) = &self.validator.summary(self.connection, row)?.resolution {
                if of == conflict {
                    highest = highest.max(*round);
                }
            }
        }
        Ok(highest)
    }

    /// The lines that the writes of a sale or purchase gave it, as the change had seen them.
    fn seen_lines(&mut self, key: &Record) -> Check<Vec<Line>> {
        Ok(self
            .validator
            .lines_seen(self.connection, self.past, key)?
            .into_iter()
            .flatten()
            .collect())
    }

    /// Each covered batch is of the product of the conflict or of the choice's lines.
    fn covers(&mut self, decision: &Decision<'_>) -> Check {
        let resolve = decision.resolve;
        if resolve.covers.is_empty() {
            return Ok(());
        }
        let mut records = vec![decision.record.clone()];
        records.extend(
            decision
                .sides()
                .filter_map(|part| record_type(&part.3).map(|kind| (kind, part.4.clone()))),
        );
        records.extend(
            decision
                .also()
                .into_iter()
                .flat_map(|also| also.money.keys())
                .map(|id| ("Sale", id.clone())),
        );
        let mut products = HashSet::new();
        for record in records {
            match record.0 {
                "ProductBatch" => {
                    products.insert(self.product_of(&record.1)?);
                }
                "Sale" | "Purchase" => {
                    products.extend(
                        self.seen_lines(&record)?
                            .into_iter()
                            .map(|line| line.product_id),
                    );
                }
                _ => {}
            }
        }
        if let Choice::Edit { lines, .. } = &resolve.choice {
            products.extend(lines.iter().map(|line| line.product_id.clone()));
        }
        for (batch, &units) in &resolve.covers {
            ensure(
                units > 0 && in_range(units),
                "covers: units must be above 0",
            )?;
            ensure(
                products.contains(&self.product_of(batch)?),
                "covers: a batch of another product",
            )?;
        }
        Ok(())
    }

    /// Every side that wrote `field` of the record is among the writes that are replaced.
    fn replaces_sides(
        &mut self,
        decision: &Decision<'_>,
        key: &Record,
        field: &str,
        replaces: &[WriteRef],
    ) -> Check {
        for part in decision.own() {
            if part.3 != key.0 || part.4 != key.1 {
                continue;
            }
            let write = WriteRef(part.0.clone(), part.1);
            let summary = self
                .validator
                .seen_write(self.connection, self.past, &write)?;
            let wrote = summary.creates.contains_key(key)
                || summary.writes.contains(&(key.clone(), field.to_owned()));
            ensure(
                !wrote || replaces.contains(&write),
                "replaces misses a side that wrote the field",
            )?;
        }
        Ok(())
    }

    /// An operation is well formed, is about a record it may be about, and names writes that were
    /// seen. Also lists what it touches.
    fn op(&mut self, decision: &Decision<'_>, op: &Op) -> Check {
        let allowed = |kind: &str, id: &str| {
            record_type(kind).is_some_and(|kind| decision.targets.contains(&(kind, id.to_owned())))
        };
        const NOT_A_TARGET: &str = "choice: a record that it does not name";
        match op {
            Op::Create {
                record_type: name,
                id,
                fields,
            } => {
                let made = record_type(name)
                    .filter(|kind| matches!(*kind, "Product" | "ProductBatch"))
                    .ok_or(Failure::Rejected("create: only a product or a batch"))?;
                self.check(
                    Operation::Create {
                        record_type: name.clone(),
                        id: id.clone(),
                        fields: fields.clone(),
                    },
                    true,
                )?;
                let inventory = self.inventory_of((made, id.clone()))?;
                ensure(
                    inventory == self.inventory_of(decision.record.clone())?,
                    "create: in another inventory",
                )
            }
            Op::Set {
                record_type: name,
                id,
                fields,
            } => {
                // A move reaches the sales and purchases of the deleted record, which are not named.
                let moved = matches!(decision.resolve.choice, Choice::Move { .. })
                    && matches!(name.as_str(), "Sale" | "Purchase");
                if moved {
                    self.referred(&decision.record, name, id, fields.keys())?;
                } else {
                    ensure(allowed(name, id), NOT_A_TARGET)?;
                }
                let kind = record_type(name).ok_or(Failure::Rejected("an unknown record type"))?;
                ensure(!fields.is_empty(), "a set of nothing")?;
                for (column, field) in fields {
                    self.replaces_sides(decision, &(kind, id.clone()), column, &field.replaces)?;
                }
                self.set(name, id.clone(), &fields_of(fields.clone()), true)
            }
            Op::Items {
                record_type: name,
                id,
                lines,
                movements,
                payment,
                replaces,
            } => {
                ensure(allowed(name, id), NOT_A_TARGET)?;
                ensure(payment.is_none(), "choice: a payment inside items")?;
                ensure(
                    movements
                        .iter()
                        .all(|movement| movement.purpose.is_none() && movement.replaces.is_none()),
                    "a purpose inside items",
                )?;
                if let Some(kind) = record_type(name) {
                    self.replaces_sides(decision, &(kind, id.clone()), ITEMS, replaces)?;
                }
                let items = Items {
                    record_type: name.clone(),
                    id: id.clone(),
                    lines: lines.clone(),
                    movements: movements.iter().map(MovementEntry::columns).collect(),
                    payment: None,
                    replaces: Replaces::Writes(replaces.clone()),
                };
                self.items(items, true, true)
            }
            Op::Movement(movement) => {
                ensure(allowed("ProductBatch", &movement.batch_id), NOT_A_TARGET)?;
                self.resolution_movement(decision, movement)
            }
            Op::Payment(payment) => {
                let target = target_of(payment)
                    .ok_or(Failure::Rejected("a payment needs one sale or purchase"))?;
                ensure(decision.targets.contains(&target), NOT_A_TARGET)?;
                self.resolution_payment(decision, payment, target)
            }
            Op::Delete {
                record_type: name,
                id,
                movements,
            } => {
                ensure(allowed(name, id), NOT_A_TARGET)?;
                ensure(
                    movements
                        .iter()
                        .all(|movement| movement.purpose.is_none() && movement.replaces.is_none()),
                    "a purpose inside a delete",
                )?;
                let delete = Delete {
                    record_type: name.clone(),
                    id: id.clone(),
                    movements: movements.iter().map(MovementEntry::columns).collect(),
                };
                self.check(Operation::Delete(delete), true)
            }
            Op::Pick {
                record_type: name,
                id,
                field,
                write,
            } => self.pick(decision, name, id, field, write),
            Op::Restore {
                record_type: name,
                id,
                deletes,
            } => {
                ensure(name == "Inventory", "restore: only of an inventory")?;
                ensure(allowed(name, id), NOT_A_TARGET)?;
                self.restore(id, deletes)
            }
            Op::Adopt { write } => self.adopt(decision, write),
        }
    }

    /// A `set` of a move changes only the customer or provider, of a record that a seen change gave
    /// the deleted one.
    fn referred<'f>(
        &mut self,
        deleted: &Record,
        name: &str,
        id: &str,
        columns: impl Iterator<Item = &'f String>,
    ) -> Check {
        const WRONG: &str = "choice: a record that did not refer to the deleted one";
        let column = match deleted.0 {
            "Customer" => "customerId",
            "Provider" => "providerId",
            _ => return Err(Failure::Rejected(WRONG)),
        };
        ensure(columns.eq([column]), WRONG)?;
        let kind = record_type(name).ok_or(Failure::Rejected(WRONG))?;
        let key = ((kind, id.to_owned()), deleted.1.clone());
        for writer in super::writers(self.connection, kind, id, super::Status::Ready)? {
            if self.past.had_applied(&writer.device, writer.seq)
                && self
                    .validator
                    .summary(self.connection, writer.row_id)?
                    .referred
                    .contains(&key)
            {
                return Ok(());
            }
        }
        Err(Failure::Rejected(WRONG))
    }

    fn resolution_movement(&mut self, decision: &Decision<'_>, movement: &MovementEntry) -> Check {
        let columns = movement.columns();
        self.movement(&columns)?;
        self.links(&columns)?;
        let batch = ("ProductBatch", columns.batch_id.clone());
        let purpose = movement.purpose.as_deref();
        ensure(
            movement.kind == "stock_correction"
                && matches!(purpose, Some("handed_over" | "other_batch" | "recount")),
            "a movement without the purpose of a correction",
        )?;
        let recount = purpose == Some("recount");
        ensure(
            recount == movement.replaces.is_some(),
            "replaces of a movement",
        )?;
        if let Some(replaces) = &movement.replaces {
            self.replaces(
                &Replaces::Writes(replaces.clone()),
                &batch,
                COUNT_CORRECTION,
                true,
            )?;
            self.replaces_sides(decision, &batch, COUNT_CORRECTION, replaces)?;
        }
        self.touch(&batch, if recount { "write" } else { "child" })
    }

    fn resolution_payment(
        &mut self,
        decision: &Decision<'_>,
        payment: &PaymentEntry,
        target: Record,
    ) -> Check {
        self.new_id(&payment.id)?;
        ensure(self.entries.insert(payment.id.clone()), "a repeated id")?;
        self.target(&target)?;
        ensure(
            payment.cents != 0 && payment.cents.unsigned_abs() <= MAX_CENTS.unsigned_abs(),
            "an amount out of range",
        )?;
        ensure(payment.kind == "correction", "an unknown payment kind")?;
        self.date(&payment.created_at)?;
        match (payment.purpose.as_deref(), &payment.removes) {
            (None, None) => {
                let replaces = payment
                    .replaces
                    .as_ref()
                    .ok_or(Failure::Rejected("replaces of a payment"))?;
                self.replaces(
                    &Replaces::Writes(replaces.clone()),
                    &target,
                    PAID_CORRECTION,
                    true,
                )?;
                self.replaces_sides(decision, &target, PAID_CORRECTION, replaces)?;
                return self.touch(&target, "write");
            }
            (Some("removed"), Some(removes)) => {
                self.removable(decision, &target, removes, payment.cents)?;
                // Once in this change too.
                ensure(
                    self.entries.insert(format!("removes {removes}")),
                    "a payment removed twice",
                )?;
            }
            (Some("returned"), None) => {
                ensure(payment.cents < 0, "a payment returned must be below 0")?;
            }
            _ => return Err(Failure::Rejected("a payment with a wrong purpose")),
        }
        ensure(payment.replaces.is_none(), "replaces of a payment")?;
        self.touch(&target, "child")
    }

    /// The payment `removes` is one of the record that was seen, `cents` takes it back, and no other
    /// decision removed it. The decisions of a dispute may remove the same one.
    fn removable(
        &mut self,
        decision: &Decision<'_>,
        record: &Record,
        removes: &str,
        cents: i64,
    ) -> Check {
        let rows = self
            .connection
            .prepare_cached(
                "SELECT DISTINCT c.id, d.deviceId, c.seq FROM ChangeTouch t
                 JOIN \"Change\" c ON c.device = t.device AND c.seq = t.seq
                 JOIN Device d ON d.localId = c.device
                 WHERE t.recordType = ?1 AND t.recordId = ?2 AND c.status = 'ready'",
            )?
            .query_map(params![record.0, record.1], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut found = false;
        for (row, device, seq) in rows {
            if !u64::try_from(seq).is_ok_and(|seq| self.past.had_applied(&device, seq)) {
                continue;
            }
            let summary = self.validator.summary(self.connection, row)?;
            found |= summary
                .payments
                .get(removes)
                .is_some_and(|(of, amount)| of == record && amount.checked_neg() == Some(cents));
            let disputed = summary
                .resolution
                .as_ref()
                .is_some_and(|(of, _)| decision.originals.contains(of));
            ensure(
                disputed || !summary.removed.contains(removes),
                "a payment removed already",
            )?;
        }
        ensure(found, "a payment that does not fit the one it removes")
    }

    fn pick(
        &mut self,
        decision: &Decision<'_>,
        name: &str,
        id: &str,
        field: &str,
        write: &WriteRef,
    ) -> Check {
        let key = decision.record.clone();
        ensure(
            key.0 == name && key.1 == id && decision.subject.field.as_deref() == Some(field),
            "choice: a pick of something else",
        )?;
        ensure(
            decision
                .sides()
                .any(|part| part.0 == write.0 && part.1 == write.1),
            "choice: a pick of a change that is no side",
        )?;
        let summary = self
            .validator
            .seen_write(self.connection, self.past, write)?;
        ensure(
            summary.creates.contains_key(&key)
                || summary.writes.contains(&(key.clone(), field.to_owned())),
            "a change that did not write the field",
        )?;
        if field == ITEMS {
            for line in summary.items.get(&key).into_iter().flatten() {
                self.refer("Product", &line.product_id);
                self.refer("ProductBatch", &line.batch_id);
            }
            for batch in summary.item_batches.get(&key).into_iter().flatten() {
                self.touch(&("ProductBatch", batch.clone()), "child")?;
            }
        }
        self.touch(&key, "write")
    }

    /// `deletes` names every delete of the inventory that was seen, and nothing else.
    fn restore(&mut self, id: &str, deletes: &[WriteRef]) -> Check {
        let key = ("Inventory", id.to_owned());
        self.known(&key)?;
        let listed: BTreeSet<(&str, u64)> = deletes
            .iter()
            .map(|write| (write.0.as_str(), write.1))
            .collect();
        let mut seen = BTreeSet::new();
        for writer in super::writers(self.connection, key.0, &key.1, super::Status::Ready)? {
            if self.past.had_applied(&writer.device, writer.seq)
                && self
                    .validator
                    .summary(self.connection, writer.row_id)?
                    .deletes
                    .contains(&key)
            {
                seen.insert((writer.device, writer.seq));
            }
        }
        let seen: BTreeSet<(&str, u64)> = seen
            .iter()
            .map(|(device, seq)| (device.as_str(), *seq))
            .collect();
        ensure(
            !listed.is_empty() && listed.len() == deletes.len() && listed == seen,
            "restore: not every delete of the inventory",
        )?;
        self.touch(&key, "write")
    }

    /// The adopted change is a disputed decision of the original; all it touches is touched again.
    fn adopt(&mut self, decision: &Decision<'_>, write: &WriteRef) -> Check {
        ensure(
            decision.dispute
                && decision
                    .own()
                    .any(|part| part.0 == write.0 && part.1 == write.1),
            "adopt: not a side of a dispute",
        )?;
        let summary = self
            .validator
            .seen_write(self.connection, self.past, write)?;
        let original = decision
            .resolve
            .about
            .original
            .as_ref()
            .and_then(|original| original.conflict_id());
        ensure(
            summary.resolution.as_ref().map(|(of, _)| of) == original.as_ref(),
            "adopt: not a decision of the original",
        )?;
        let row = row_of(self.connection, write)?.ok_or(Failure::Rejected("adopt: unknown"))?;
        let payload: Vec<u8> = self
            .connection
            .prepare_cached("SELECT payload FROM \"Change\" WHERE id = ?1")?
            .query_row([row], |row| row.get(0))?;
        let adopted = Change::from_stored(&payload)
            .map_err(|_| AppError::internal("a stored change cannot be read"))?;
        for touch in adopted.envelope.touches {
            let kind = record_type(&touch.0).ok_or(Failure::Rejected("adopt: unknown type"))?;
            let role = ["write", "child", "refer"]
                .into_iter()
                .find(|role| *role == touch.2)
                .ok_or(Failure::Rejected("adopt: unknown role"))?;
            self.touches.insert((kind, touch.1, role));
        }
        Ok(())
    }

    /// The operations are exactly those of the choice, and the choice is one of the conflict's type.
    fn choice(&mut self, decision: &Decision<'_>) -> Check {
        const WRONG: &str = "choice: operations that do not fit it";
        let resolve = decision.resolve;
        let choice = &resolve.choice;
        let subject = decision.subject.conflict_type.as_str();
        let allowed = match choice {
            Choice::Adopt { .. } => decision.dispute,
            Choice::Confirm { .. } => true,
            Choice::Value { .. } => subject == "field",
            Choice::Keep {} => matches!(
                subject,
                "edit_delete" | "add_delete" | "combined_rule" | "last_admin" | "last_inventory"
            ),
            Choice::Delete {} => {
                matches!(subject, "edit_delete" | "last_inventory")
                    || (subject == "add_delete" && decision.record.0 == "Inventory")
            }
            Choice::KeepSide { .. } => {
                matches!(subject, "items" | "count_correction" | "paid_correction")
            }
            Choice::Edit { .. } => {
                matches!(subject, "items" | "combined_rule" | "payment_range")
            }
            Choice::Count { .. } => subject == "count_correction",
            Choice::Amount { .. } => matches!(subject, "paid_correction" | "payment_range"),
            Choice::Assign { .. } => {
                matches!(subject, "duplicate_phone" | "duplicate_username")
            }
            Choice::Promote { .. } => subject == "last_admin",
            Choice::Swap { .. } => subject == "last_inventory",
            Choice::Move { .. } => subject == "add_delete",
            Choice::Remove { .. } | Choice::Returned {} => subject == "payment_range",
            Choice::Cover { .. } => subject == "shortage",
        };
        ensure(allowed, "choice: not one of this conflict's type")?;

        // Each operation must be accounted for.
        let mut used = vec![false; resolve.ops.len()];
        let ops = resolve.ops.as_slice();
        let record = &decision.record;
        let on_record = |name: &str, id: &str| name == record.0 && id == record.1;
        let mut returned: BTreeSet<String> = BTreeSet::new();
        let mut removed: BTreeSet<String> = BTreeSet::new();
        // The one operation `wanted` picks, if there is at most one; it is used.
        let take = |used: &mut Vec<bool>, wanted: &dyn Fn(&Op) -> bool| -> Check<Option<usize>> {
            let found: Vec<usize> = (0..ops.len())
                .filter(|&at| !used[at] && wanted(&ops[at]))
                .collect();
            ensure(found.len() <= 1, WRONG)?;
            if let Some(&at) = found.first() {
                used[at] = true;
            }
            Ok(found.first().copied())
        };

        match choice {
            Choice::Value { value, write } => {
                let field = decision.subject.field.clone().unwrap_or_default();
                let at = take(&mut used, &|op| {
                    matches!(op, Op::Set { record_type, id, fields }
                        if on_record(record_type, id) && fields.len() == 1
                            && fields.contains_key(&field))
                })?
                .ok_or(Failure::Rejected(WRONG))?;
                let Some(Op::Set { fields, .. }) = ops.get(at) else {
                    return Err(Failure::Rejected(WRONG));
                };
                let set = fields.get(&field).ok_or(Failure::Rejected(WRONG))?;
                match (value, write) {
                    (Some(value), None) => ensure(same_value(value, &set.value), WRONG)?,
                    (None, Some(write)) if field == "password" => {
                        let summary =
                            self.validator
                                .seen_write(self.connection, self.past, write)?;
                        ensure(summary.passwords.get(record) == Some(&set.value), WRONG)?;
                    }
                    _ => return Err(Failure::Rejected("choice: a value or a write")),
                }
            }
            Choice::Keep {} | Choice::Returned {} | Choice::Remove { .. } => {}
            Choice::Cover { parts, .. } => {
                ensure(!parts.is_empty(), WRONG)?;
                // Both are the missing units that were seen. A dispute's sides hold none.
                ensure(
                    decision.dispute
                        || resolve.covers.get(&record.1).copied() == resolve.sides.units,
                    "covers differ from the missing units seen",
                )?;
            }
            Choice::Delete {} => {
                let at = take(&mut used, &|op| matches!(op, Op::Delete { .. }))?
                    .ok_or(Failure::Rejected(WRONG))?;
                let Some(Op::Delete {
                    record_type: name,
                    id,
                    ..
                }) = ops.get(at)
                else {
                    return Err(Failure::Rejected(WRONG));
                };
                if subject == "last_inventory" {
                    ensure(
                        name == "Inventory" && decision.is_side(&("Inventory", id.clone())),
                        WRONG,
                    )?;
                } else {
                    ensure(on_record(name, id), WRONG)?;
                }
            }
            Choice::KeepSide { write, .. } => {
                take(
                    &mut used,
                    &|op| matches!(op, Op::Pick { write: picked, .. } if picked == write),
                )?
                .ok_or(Failure::Rejected(WRONG))?;
            }
            Choice::Edit {
                lines, discount, ..
            } => {
                let items = take(
                    &mut used,
                    &|op| matches!(op, Op::Items { record_type, id, .. } if on_record(record_type, id)),
                )?;
                let set = take(&mut used, &|op| {
                    matches!(op, Op::Set { record_type, id, fields }
                        if on_record(record_type, id) && fields.len() == 1
                            && fields.contains_key("discount"))
                })?;
                ensure(items.is_some() || set.is_some(), WRONG)?;
                // The new products and batches that lines of the purchase name.
                for (at, op) in ops.iter().enumerate() {
                    let Op::Create {
                        record_type: name,
                        id,
                        ..
                    } = op
                    else {
                        continue;
                    };
                    let named = lines.iter().any(|line| {
                        if name == "Product" {
                            &line.product_id == id
                        } else {
                            &line.batch_id == id
                        }
                    });
                    ensure(record.0 == "Purchase" && named, WRONG)?;
                    used[at] = true;
                }
                if let Some(Op::Items { lines: new, .. }) = items.and_then(|at| ops.get(at)) {
                    let new: Vec<ChoiceLine> = new
                        .iter()
                        .map(|line| ChoiceLine {
                            product_id: line.product_id.clone(),
                            batch_id: line.batch_id.clone(),
                            quantity: line.quantity,
                            unit_price: line.unit_price,
                        })
                        .collect();
                    ensure(chosen_lines(&new) == chosen_lines(lines), WRONG)?;
                }
                if let Some(Op::Set { fields, .. }) = set.and_then(|at| ops.get(at)) {
                    ensure(
                        fields
                            .get("discount")
                            .is_some_and(|field| same_value(&field.value, &Json::from(*discount))),
                        WRONG,
                    )?;
                }
            }
            Choice::Count { count } => {
                ensure(
                    *count >= 0 && in_range(*count),
                    "choice: a count out of range",
                )?;
                take(&mut used, &|op| {
                    matches!(op, Op::Movement(movement)
                        if movement.purpose.as_deref() == Some("recount")
                            && movement.batch_id == record.1)
                })?;
            }
            Choice::Amount { .. } => {
                take(&mut used, &|op| {
                    matches!(op, Op::Payment(payment)
                        if payment.purpose.is_none()
                            && target_of(payment).as_ref() == Some(record))
                })?;
            }
            Choice::Assign { keeper, others } => {
                let column = decision.subject.field.clone().unwrap_or_default();
                ensure(!others.contains_key(keeper), WRONG)?;
                ensure(
                    others
                        .keys()
                        .chain([keeper])
                        .all(|id| decision.is_side(&(record.0, id.clone()))),
                    "choice: a record that is no side",
                )?;
                ensure(
                    decision
                        .sides()
                        .all(|part| part.4 == *keeper || others.contains_key(&part.4)),
                    "choice: a side without an answer",
                )?;
                let set_of = |op: &Op, wanted: &str| {
                    matches!(op, Op::Set { record_type, id, fields }
                        if record_type == record.0 && id == wanted && fields.len() == 1
                            && fields.contains_key(&column))
                };
                let mut last = 0;
                for (other, value) in others {
                    ensure(value.is_some() || column == "phone", WRONG)?;
                    let at = take(&mut used, &|op| set_of(op, other))?
                        .ok_or(Failure::Rejected(WRONG))?;
                    let value = value.clone().map_or(Json::Null, Json::String);
                    ensure(
                        matches!(ops.get(at), Some(Op::Set { fields, .. })
                            if fields.get(&column).is_some_and(|field| field.value == value)),
                        WRONG,
                    )?;
                    last = last.max(at);
                }
                // The values are given up before they are taken.
                if let Some(at) = take(&mut used, &|op| set_of(op, keeper))? {
                    ensure(at > last || others.is_empty(), WRONG)?;
                }
            }
            Choice::Promote { admin, user } => {
                let role = |op: Option<&Op>, wanted: &str, value: &str| {
                    matches!(op, Some(Op::Set { record_type, id, fields })
                        if record_type == "User" && id == wanted && fields.len() == 1
                            && fields.get("role").is_some_and(|field| field.value == value))
                };
                let held = match ops.get(1) {
                    Some(Op::Delete {
                        record_type, id, ..
                    }) => record_type == "User" && id == user,
                    other => role(other, user, "assistant"),
                };
                ensure(
                    ops.len() == 2
                        && admin != user
                        && role(ops.first(), admin, "admin")
                        && held
                        && decision.is_side(&("User", user.clone())),
                    WRONG,
                )?;
                used.fill(true);
            }
            Choice::Swap { inventory } => {
                let back = matches!(ops.first(), Some(Op::Restore { id, .. }) if id == inventory);
                let gone = matches!(ops.get(1), Some(Op::Delete { record_type, id, .. })
                    if record_type == "Inventory" && id != inventory
                        && decision.is_side(&("Inventory", id.clone())));
                ensure(ops.len() == 2 && back && gone, WRONG)?;
                used.fill(true);
            }
            Choice::Move { to } => {
                let column = match record.0 {
                    "Customer" => "customerId",
                    "Provider" => "providerId",
                    _ => return Err(Failure::Rejected(WRONG)),
                };
                ensure(*to != record.1, WRONG)?;
                self.known(&(record.0, to.clone()))?;
                let delete = take(
                    &mut used,
                    &|op| matches!(op, Op::Delete { record_type, id, .. } if on_record(record_type, id)),
                )?;
                // The delete comes last.
                ensure(delete == ops.len().checked_sub(1), WRONG)?;
                let mut moved = 0;
                for (at, op) in ops.iter().enumerate() {
                    if matches!(op, Op::Set { fields, .. } if fields.len() == 1
                        && fields.get(column).is_some_and(|field| field.value == to.as_str()))
                    {
                        used[at] = true;
                        moved += 1;
                    }
                }
                ensure(moved > 0, WRONG)?;
            }
            Choice::Adopt { write, .. } => {
                take(
                    &mut used,
                    &|op| matches!(op, Op::Adopt { write: adopted } if adopted == write),
                )?
                .ok_or(Failure::Rejected(WRONG))?;
            }
            Choice::Confirm { counts } => {
                ensure(
                    resolve.round >= 2,
                    "choice: confirm without an earlier decision",
                )?;
                ensure((subject == "shortage") != counts.is_empty(), WRONG)?;
                for (batch, &count) in counts {
                    ensure(
                        count >= 0 && in_range(count),
                        "choice: a count out of range",
                    )?;
                    take(&mut used, &|op| {
                        matches!(op, Op::Movement(movement)
                            if movement.purpose.as_deref() == Some("recount")
                                && movement.batch_id == *batch)
                    })?;
                }
            }
        }

        // The money, of the choice and of its answers.
        if let Choice::Remove { payments } = choice {
            ensure(!payments.is_empty(), WRONG)?;
            removed.extend(payments.iter().cloned());
        }
        if matches!(choice, Choice::Returned {}) {
            returned.insert(record.1.clone());
        }
        for (id, money) in decision.also().into_iter().flat_map(|also| &also.money) {
            match money {
                Money::Returned(_) => {
                    returned.insert(id.clone());
                }
                Money::Removed(payments) => {
                    ensure(!payments.is_empty(), WRONG)?;
                    removed.extend(payments.iter().cloned());
                }
            }
        }
        for (at, op) in ops.iter().enumerate() {
            let Op::Payment(payment) = op else {
                continue;
            };
            match (payment.purpose.as_deref(), &payment.removes) {
                (Some("removed"), Some(removes)) => used[at] = removed.remove(removes),
                (Some("returned"), None) => {
                    used[at] = target_of(payment).is_some_and(|(_, id)| returned.remove(&id));
                }
                _ => {}
            }
        }
        ensure(
            removed.is_empty() && returned.is_empty(),
            "choice: payments that do not add up to it",
        )?;

        self.covering(decision, &mut used)?;
        ensure(
            used.iter().all(|&used| used),
            "choice: an operation it does not allow",
        )
    }

    /// The operations of the covering parts: stock and lines add up to them, and `handed_over` and
    /// `other_batch` cover no more than is missing.
    fn covering(&mut self, decision: &Decision<'_>, used: &mut [bool]) -> Check {
        const WRONG: &str = "choice: stock that does not add up to it";
        let parts = decision.covering();
        if parts.is_empty() {
            return Ok(());
        }
        let ops = decision.resolve.ops.as_slice();
        // Takes one unused movement of this purpose, batch and change.
        let take = |used: &mut [bool], purpose: &str, batch: &str, change: i64| -> Option<()> {
            let at = (0..ops.len()).find(|&at| {
                !used[at]
                    && matches!(&ops[at], Op::Movement(movement)
                        if movement.purpose.as_deref() == Some(purpose)
                            && movement.batch_id == batch && movement.change == change)
            })?;
            used[at] = true;
            Some(())
        };
        // Units the lines of sales give back to each batch.
        let mut back: BTreeMap<String, i64> = BTreeMap::new();
        let mut covered: BTreeMap<&str, i64> = BTreeMap::new();
        let mut sales: HashSet<&str> = HashSet::new();
        let mut reduced: Vec<&str> = Vec::new();
        let mut cancelled: Vec<&str> = Vec::new();
        let mut moved_by_lines = false;
        for part in &parts {
            match part {
                Cover::HandedOver { batch_id, units } => {
                    ensure(*units > 0 && in_range(*units), WRONG)?;
                    let sum = covered.entry(batch_id).or_default();
                    *sum += units;
                    take(used, "handed_over", batch_id, *units).ok_or(Failure::Rejected(WRONG))?;
                }
                Cover::OtherBatch {
                    batch_id,
                    other_batch_id,
                    units,
                } => {
                    ensure(*units > 0 && in_range(*units), WRONG)?;
                    ensure(batch_id != other_batch_id, WRONG)?;
                    ensure(
                        self.product_of(batch_id)? == self.product_of(other_batch_id)?,
                        "choice: a batch of another product",
                    )?;
                    *covered.entry(batch_id).or_default() += units;
                    if take(used, "other_batch", other_batch_id, -units).is_some() {
                        take(used, "other_batch", batch_id, *units)
                            .ok_or(Failure::Rejected(WRONG))?;
                        ensure(
                            !decision
                                .sides()
                                .any(|side| side.3 == "Sale" && side.2 == "held"),
                            "choice: a shortage of a sale moves its lines",
                        )?;
                    } else {
                        moved_by_lines = true;
                        *back.entry(batch_id.clone()).or_default() += units;
                        *back.entry(other_batch_id.clone()).or_default() -= units;
                    }
                }
                Cover::Reduce {
                    sale_id,
                    batch_id,
                    units,
                } => {
                    ensure(*units > 0 && in_range(*units), WRONG)?;
                    *back.entry(batch_id.clone()).or_default() += units;
                    reduced.push(sale_id);
                }
                Cover::Cancel { sale_id } => cancelled.push(sale_id),
            }
        }
        for (batch, units) in covered {
            ensure(
                decision
                    .resolve
                    .covers
                    .get(batch)
                    .is_some_and(|&missing| units <= missing),
                "choice: more than the missing units",
            )?;
        }
        // Only a sale of the conflict itself. Those of a problem that an answer covers are not among
        // its sides.
        let own_sides = matches!(decision.resolve.choice, Choice::Cover { .. });
        for sale in reduced.iter().chain(&cancelled) {
            ensure(sales.insert(sale), "choice: a sale twice")?;
            ensure(
                !own_sides || decision.is_side(&("Sale", (*sale).to_owned())),
                "choice: a sale that is no side",
            )?;
        }
        // An answer only takes units from a sale that holds a covered batch.
        for part in decision.also().into_iter().flat_map(|also| &also.cover) {
            let (sale, batch) = match part {
                Cover::Reduce {
                    sale_id, batch_id, ..
                } => (sale_id, Some(batch_id)),
                Cover::Cancel { sale_id } => (sale_id, None),
                _ => continue,
            };
            let covers = &decision.resolve.covers;
            let holds = self
                .seen_lines(&("Sale", sale.clone()))?
                .iter()
                .any(|line| match batch {
                    Some(batch) => line.batch_id == *batch && covers.contains_key(batch),
                    None => covers.contains_key(&line.batch_id),
                });
            ensure(holds, "choice: a sale without the missing units")?;
        }
        for sale in cancelled {
            let at = (0..ops.len())
                .find(|&at| {
                    !used[at]
                        && matches!(&ops[at], Op::Delete { record_type, id, .. }
                            if record_type == "Sale" && id == sale)
                })
                .ok_or(Failure::Rejected(WRONG))?;
            used[at] = true;
        }

        // Batches whose units move by the lines of the sales.
        let moved: HashSet<&str> = parts
            .iter()
            .filter_map(|part| match part {
                Cover::OtherBatch {
                    batch_id,
                    other_batch_id,
                    ..
                } => Some([batch_id.as_str(), other_batch_id.as_str()]),
                _ => None,
            })
            .flatten()
            .collect();
        // The lines of the sales that are reduced or move to another batch.
        let mut items_of: HashSet<&str> = HashSet::new();
        for (at, op) in ops.iter().enumerate() {
            let Op::Items {
                record_type,
                id,
                lines,
                movements,
                replaces,
                ..
            } = op
            else {
                continue;
            };
            if used[at] || record_type != "Sale" {
                continue;
            }
            ensure(moved_by_lines || reduced.contains(&id.as_str()), WRONG)?;
            used[at] = true;
            items_of.insert(id);
            let mut reduce: BTreeMap<&str, i64> = BTreeMap::new();
            for part in &parts {
                if let Cover::Reduce {
                    sale_id,
                    batch_id,
                    units,
                } = part
                {
                    if sale_id == id {
                        *reduce.entry(batch_id).or_default() += units;
                    }
                }
            }
            self.only_covers(id, lines, replaces, &reduce, &moved)?;
            for movement in movements {
                *back.entry(movement.batch_id.clone()).or_default() -= movement.change;
            }
        }
        ensure(reduced.iter().all(|sale| items_of.contains(sale)), WRONG)?;
        ensure(back.values().all(|&units| units == 0), WRONG)
    }

    /// Against one of the versions it replaces, the lines of a sale change only by the units taken
    /// off them and by moving to another batch: no product or price changes.
    fn only_covers(
        &mut self,
        sale: &str,
        lines: &[Line],
        replaces: &[WriteRef],
        reduce: &BTreeMap<&str, i64>,
        moved: &HashSet<&str>,
    ) -> Check {
        let key = ("Sale", sale.to_owned());
        let mut reduced_products: BTreeMap<String, i64> = BTreeMap::new();
        for (batch, units) in reduce {
            *reduced_products.entry(self.product_of(batch)?).or_default() += units;
        }
        // By product and price, and by batch.
        type Sums = (BTreeMap<(String, String), i64>, BTreeMap<String, i64>);
        let sums = |lines: &[Line]| -> Sums {
            let mut sums = Sums::default();
            for line in lines {
                let price = canonical_json(&Json::from(line.unit_price));
                *sums.0.entry((line.product_id.clone(), price)).or_default() += line.quantity;
                *sums.1.entry(line.batch_id.clone()).or_default() += line.quantity;
            }
            sums
        };
        let new = sums(lines);
        for write in replaces {
            let summary = self
                .validator
                .seen_write(self.connection, self.past, write)?;
            let Some(version) = summary.items.get(&key) else {
                continue;
            };
            let old = sums(version);
            let no_more = new
                .0
                .iter()
                .all(|(line, quantity)| old.0.get(line).is_some_and(|had| quantity <= had));
            let mut taken: BTreeMap<String, i64> = BTreeMap::new();
            for ((product, _), quantity) in &old.0 {
                *taken.entry(product.clone()).or_default() += quantity;
            }
            for ((product, _), quantity) in &new.0 {
                *taken.entry(product.clone()).or_default() -= quantity;
            }
            taken.retain(|_, units| *units != 0);
            let by_batch = old.1.keys().chain(new.1.keys()).all(|batch| {
                moved.contains(batch.as_str())
                    || old.1.get(batch).unwrap_or(&0) - new.1.get(batch).unwrap_or(&0)
                        == reduce.get(batch.as_str()).copied().unwrap_or(0)
            });
            if no_more && taken == reduced_products && by_batch {
                return Ok(());
            }
        }
        Err(Failure::Rejected(
            "choice: lines that change more than the units covered",
        ))
    }

    /// Each new movement, payment and line has the ID that follows from the key and its place. A line
    /// that a replaced version had keeps its ID.
    fn derived_ids(&mut self, ops: &[Op], key: &str) -> Check {
        let derived = |id: &str, op: usize, kind: &str, index: usize| {
            ensure(
                id == derived_id(key, op, kind, index),
                "an id that is not derived from the decision",
            )
        };
        for (at, op) in ops.iter().enumerate() {
            match op {
                Op::Create { id, .. } => derived(id, at, "record", 0)?,
                Op::Movement(movement) => derived(&movement.id, at, "movement", 0)?,
                Op::Payment(payment) => derived(&payment.id, at, "payment", 0)?,
                Op::Items {
                    record_type: name,
                    id,
                    lines,
                    movements,
                    replaces,
                    ..
                } => {
                    let mut kept = HashSet::new();
                    if let Some(kind) = record_type(name) {
                        let record = (kind, id.clone());
                        for write in replaces {
                            let summary =
                                self.validator
                                    .seen_write(self.connection, self.past, write)?;
                            kept.extend(
                                summary
                                    .items
                                    .get(&record)
                                    .into_iter()
                                    .flatten()
                                    .map(|line| line.id.clone()),
                            );
                        }
                    }
                    for (index, line) in lines.iter().enumerate() {
                        if !kept.contains(&line.id) {
                            derived(&line.id, at, "line", index)?;
                        }
                    }
                    for (index, movement) in movements.iter().enumerate() {
                        derived(&movement.id, at, "movement", index)?;
                    }
                }
                Op::Delete { movements, .. } => {
                    for (index, movement) in movements.iter().enumerate() {
                        derived(&movement.id, at, "movement", index)?;
                    }
                }
                Op::Set { .. } | Op::Pick { .. } | Op::Restore { .. } | Op::Adopt { .. } => {}
            }
        }
        Ok(())
    }

    /// Adds what `about`, the covered batches and the sides touch, and compares with the envelope.
    fn resolution_touches(&mut self, decision: &Decision<'_>) -> Check {
        let resolve = decision.resolve;
        if about_many(&decision.subject.conflict_type) {
            for part in decision.own() {
                if let Some(kind) = record_type(&part.3) {
                    self.touch(&(kind, part.4.clone()), "write")?;
                }
            }
        } else {
            let kind = record_type(&resolve.about.record_type)
                .ok_or(Failure::Rejected("about: an unknown record type"))?;
            self.touch(&(kind, resolve.about.id.clone()), "write")?;
        }
        for batch in resolve.covers.keys() {
            self.touch(&("ProductBatch", batch.clone()), "child")?;
        }
        for part in &resolve.sides.parts {
            if let Some(kind @ ("Sale" | "Purchase")) = record_type(&part.3) {
                self.touch(&(kind, part.4.clone()), "child")?;
            }
        }
        self.listed_touches()
    }
}
