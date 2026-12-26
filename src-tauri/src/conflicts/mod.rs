//! Listing and resolving conflicts (spec 012). This is the only code outside `sync/` that may resolve,
//! and no code here lists, sends or receives changes (FR-070, `tests/sync_not_exposed.rs`).
//!
//! The types here are what the read commands return (contracts/ipc-and-ui.md "Types"). Dates are ISO
//! strings. A password is never in any of them: it is [`SideValue::Hidden`].

pub mod choices;
pub mod commands;
pub mod effects;
pub mod history;
pub mod view;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::ErrorCode;
use crate::handover::preferences::CurrencyCode;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictSummary {
    /// Unresolved and visible to the user.
    pub unresolved: u32,
    pub resolvable_ids: Vec<String>,
    /// Changes in a newer format.
    pub update_needed: u32,
    /// Whether the page and its entry exist.
    pub ever_had: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictMark {
    pub record_type: String,
    pub record_id: String,
    pub conflict_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictFilter {
    #[serde(rename = "type")]
    pub conflict_type: Option<String>,
    pub inventory_id: Option<String>,
}

/// The state of a listed conflict. A resolved one is in the history instead.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ConflictState {
    Open,
    NeedsReview,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    This,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
pub struct DeviceLabel {
    pub kind: DeviceKind,
    /// Only for another device, when there are several.
    pub number: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Maker {
    pub device: DeviceLabel,
    pub user_name: Option<String>,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictListItem {
    pub id: String,
    #[serde(rename = "type")]
    pub conflict_type: String,
    pub field: Option<String>,
    pub state: ConflictState,
    pub title: String,
    pub inventory_id: Option<String>,
    pub inventory_name: Option<String>,
    pub makers: Vec<Maker>,
    pub since: String,
    /// The missing units of a shortage.
    pub units: Option<i32>,
    pub can_resolve: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConflictDetails {
    #[serde(flatten)]
    pub item: ConflictListItem,
    pub token: String,
    pub currency: Option<CurrencyCode>,
    pub sides: Vec<Side>,
    pub records: Vec<RecordFigures>,
    /// Empty when the user may not resolve it.
    pub choices: Vec<ChoiceOption>,
    /// For a decision to check again, and for two different decisions.
    pub previous: Option<HistoryDetails>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Side {
    #[serde(flatten)]
    pub maker: Maker,
    /// What a choice names the side by.
    pub key: String,
    pub applied: bool,
    pub deleted: bool,
    pub value: Option<SideValue>,
    /// The field that `value` is, when it is one.
    pub field: Option<String>,
    /// Which parts differ between the sides.
    pub differs: Vec<String>,
    /// The lines of `value`, when it has lines, with what the edit form needs to start from them.
    pub edit_lines: Option<Vec<EditLine>>,
}

/// A side's line as the edit form takes it.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EditLine {
    pub product_id: String,
    pub quantity: i32,
    pub unit_price: f64,
    /// Of a purchase line, from its batch.
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
}

/// A value shown to the user: of a side, a current figure, or before and after in a preview.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SideValue {
    Text {
        value: Option<String>,
    },
    Number {
        value: f64,
    },
    /// The items of a sale or purchase.
    Lines {
        lines: Vec<LineValue>,
        discount: Option<f64>,
    },
    /// A password.
    Hidden,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LineValue {
    pub product_name: String,
    pub quantity: i32,
    pub unit_price: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Figure {
    pub field: String,
    pub value: SideValue,
}

/// A record of a conflict as it is now.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordFigures {
    pub record_type: String,
    pub record_id: String,
    pub title: String,
    pub figures: Vec<Figure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceOption {
    pub kind: String,
    pub available: bool,
    /// Why it isn't available.
    pub reason: Option<ErrorCode>,
    pub options: Vec<ChoiceTarget>,
    /// Whether it cancels, deletes or removes a payment, so the user confirms it.
    pub confirm: bool,
}

/// Something a choice can be applied to: a side, batch, sale, payment, user or inventory.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceTarget {
    pub record_type: String,
    pub id: String,
    pub title: String,
    /// Its stock, units or amount.
    pub amount: Option<f64>,
    /// Of a sale or payment: when it was made.
    pub date: Option<String>,
    /// Of a sale: what it comes to after its discount.
    pub total: Option<f64>,
    /// Of a batch.
    pub production_date: Option<String>,
    pub expiration_date: Option<String>,
    /// Of a side to keep: why it can't be kept now.
    pub reason: Option<ErrorCode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FigureChange {
    pub record_type: String,
    pub record_id: String,
    pub title: String,
    pub field: String,
    pub before: Option<SideValue>,
    pub after: Option<SideValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCount {
    pub record_type: String,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProblemCode {
    ExtraMoney,
    MissingUnits,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub code: ProblemCode,
    pub record_type: String,
    pub record_id: String,
    pub title: String,
    pub amount: f64,
    /// For missing units: the sales that can be reduced or cancelled, each with its units of the batch.
    pub sales: Vec<ChoiceTarget>,
    /// For missing units: the other batches of the product that have stock, as the choice leaves
    /// them.
    pub batches: Vec<ChoiceTarget>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionPreview {
    pub token: String,
    pub changes: Vec<FigureChange>,
    pub deletes: Vec<DeleteCount>,
    /// The paid amount that goes with cancelled sales.
    pub removed_payments: f64,
    /// Saving is possible only when empty.
    pub problems: Vec<Problem>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum HistorySource {
    Decision,
    ClosedByItself,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    RecordDeleted,
    ChangedHere,
    ChangesReceived,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: String,
    /// Empty for a note written before spec 012, and for a version 1 resolution.
    #[serde(rename = "type")]
    pub conflict_type: Option<String>,
    pub title: String,
    pub inventory_name: Option<String>,
    pub choice: Option<String>,
    pub user_name: Option<String>,
    pub device: DeviceLabel,
    pub at: String,
    pub source: HistorySource,
    /// `false` for a decision that another one took the place of.
    pub used: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDetails {
    #[serde(flatten)]
    pub item: HistoryItem,
    /// The field concerned, of a conflict about one field.
    pub field: Option<String>,
    /// The currency of the inventory's amounts.
    pub currency: Option<CurrencyCode>,
    pub sides: Vec<Side>,
    /// The values of the choice.
    pub values: Vec<Figure>,
    pub changes: Vec<FigureChange>,
    /// The number of changes left out.
    pub cut: u32,
    /// How many records of each kind went with a delete.
    pub deletes: Vec<DeleteCount>,
    /// Others who made the same decision.
    pub also_by: Vec<Maker>,
    /// Why it closed by itself.
    pub reason: Option<CloseReason>,
}

/// One page of the history, newest first.
#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct HistoryPage {
    pub items: Vec<HistoryItem>,
    pub total: u32,
}
