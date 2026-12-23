//! Concurrent writes of one field or unit (spec 011, research R5). Each write names the write it
//! replaced, so the writes form a tree. Two or more values replacing the same write are a fork: the
//! branch that started first in agreed order applies, with its latest value. Writes of the same value
//! replacing the same write are one branch, unless the later one had seen the earlier: a write that
//! still replaces what that one replaced means it was held there, so it is a new edit (FR-044).
//!
//! A field is a register of its column's value. The items of a sale or purchase are a register of a
//! [`UnitValue`]. The count corrections of a batch and the paid corrections of a sale or purchase are
//! registers of a [`Correction`], which is never equal to another (FR-024).
//!
//! A resolution is a write too (FR-045). It goes under the side that applies, as far as its device had
//! seen it, and from then on that side applies whatever else turns up. Its siblings are not one of
//! the fork: an ordinary write it had not seen forks with the sides it settled, not with it.
//!
//! The combined rules bar a write that would break one. A barred write and everything that replaced it
//! never applies, and is not part of a fork: its own conflict holds it.

use std::collections::{HashMap, HashSet};

use rusqlite::types::Value as SqlValue;

use crate::sync::conflicts::hash;
use crate::sync::format::{Line, PaymentOp};

/// A change, by local device number and `seq`.
pub(super) type Write = (i64, i64);

/// What a register holds: equal values replacing the same write are one branch.
pub(super) trait Value: PartialEq {
    /// The same text on every device for equal values.
    fn text(&self) -> String;
}

impl Value for SqlValue {
    // Spelled out: these texts are part of conflict IDs, which the log keeps for good.
    fn text(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Integer(number) => format!("integer:{number}"),
            Self::Real(number) => format!("real:{}", number.to_bits()),
            Self::Text(text) => format!("text:{text}"),
            Self::Blob(bytes) => {
                let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                format!("blob:{hex}")
            }
        }
    }
}

/// A count or paid correction, by the IDs of what it recorded, so no two are equal.
#[derive(Debug, PartialEq)]
pub(super) struct Correction(pub String);

impl Value for Correction {
    fn text(&self) -> String {
        format!("correction:{}", self.0)
    }
}

/// The lines of a sale or purchase, with the correction payment made in the same edit.
#[derive(Debug)]
pub(super) struct UnitValue {
    pub lines: Vec<Line>,
    /// The ID of the correction. Corrections are never equal (FR-024), so two units with one are
    /// different even when their lines match.
    correction: Option<String>,
}

impl UnitValue {
    pub(super) fn new(lines: Vec<Line>, payment: Option<&PaymentOp>) -> Self {
        Self {
            lines,
            correction: payment
                .filter(|payment| payment.replaces.is_some())
                .map(|payment| payment.id.clone()),
        }
    }

    /// The lines without their IDs, which every edit makes anew, in a fixed order.
    fn content(&self) -> Vec<(&str, &str, i64, u64)> {
        let mut content: Vec<_> = self
            .lines
            .iter()
            .map(|line| {
                (
                    line.product_id.as_str(),
                    line.batch_id.as_str(),
                    line.quantity,
                    line.unit_price.to_bits(),
                )
            })
            .collect();
        content.sort_unstable();
        content
    }
}

impl PartialEq for UnitValue {
    fn eq(&self, other: &Self) -> bool {
        self.correction == other.correction && self.content() == other.content()
    }
}

impl Value for UnitValue {
    fn text(&self) -> String {
        let lines = self
            .content()
            .into_iter()
            .map(|(product, batch, quantity, price)| {
                hash(&[product, batch, &quantity.to_string(), &price.to_string()])
            });
        let correction = self
            .correction
            .as_ref()
            .map(|id| format!("correction:{id}"));
        let parts: Vec<String> = lines.chain(correction).collect();
        hash(&parts.iter().map(String::as_str).collect::<Vec<_>>())
    }
}

#[derive(Debug)]
struct Node<V> {
    value: V,
    /// The first write of this value here, in agreed order, so every device names the same one.
    write: Write,
    /// In the order they started.
    children: Vec<usize>,
    barred: bool,
    parent: usize,
    /// A resolution made it.
    resolution: bool,
    /// A resolution that applies is somewhere under it.
    resolved: bool,
}

/// Two or more values that replaced the same write.
#[derive(Debug)]
pub(super) struct Fork {
    /// Names the value they replaced, the same on every device (research R5).
    pub point: String,
    /// The first write of the branch that applies.
    pub applied: Write,
    /// The write of the latest value of each other branch.
    pub held: Vec<Write>,
}

/// The writes of one field of one record, or of one unit. Node 0 is the value it was created with.
#[derive(Debug)]
pub(super) struct Register<V> {
    nodes: Vec<Node<V>>,
    node_of: HashMap<Write, usize>,
}

impl<V: Value> Register<V> {
    pub(super) fn new(created_with: V) -> Self {
        Self {
            nodes: vec![Node {
                value: created_with,
                write: (0, 0),
                children: Vec::new(),
                barred: false,
                parent: 0,
                resolution: false,
                resolved: false,
            }],
            node_of: HashMap::new(),
        }
    }

    /// Adds a write. Writes must come in agreed order, so what a write replaced is already there.
    /// Anything that is not an earlier write of this register (`None`, the creating change) is the
    /// created value. `seen` says whether this write had seen another one.
    pub(super) fn write(
        &mut self,
        replaced: Option<Write>,
        value: V,
        write: Write,
        seen: impl Fn(Write) -> bool,
    ) {
        let parent = replaced
            .and_then(|replaced| self.node_of.get(&replaced))
            .copied()
            .unwrap_or(0);
        let same = self.nodes[parent].children.iter().copied().find(|&child| {
            let node = &self.nodes[child];
            !node.resolution && node.value == value && !seen(node.write)
        });
        let node = same.unwrap_or_else(|| self.add(parent, value, write, false));
        self.node_of.insert(write, node);
    }

    /// Adds the write of a resolution, in agreed order like [`Self::write`]. A resolution that lost
    /// to another one is held, with everything that replaces it.
    pub(super) fn resolve(
        &mut self,
        value: V,
        write: Write,
        seen: impl Fn(Write) -> bool,
        lost: bool,
    ) {
        // The applied side, as far as this resolution had seen it.
        let seen_nodes: HashSet<usize> = self
            .node_of
            .iter()
            .filter(|(&written, _)| seen(written))
            .map(|(_, &node)| node)
            .collect();
        let mut base = 0;
        while let Some(child) =
            self.preferred(self.live(base).filter(|one| seen_nodes.contains(one)))
        {
            base = child;
        }
        // The same resolution made twice is one.
        let same = self.live(base).find(|&child| {
            let node = &self.nodes[child];
            !lost && node.resolution && node.value == value && !seen(node.write)
        });
        let node = same.unwrap_or_else(|| self.add(base, value, write, true));
        self.node_of.insert(write, node);
        if lost {
            self.nodes[node].barred = true;
            return;
        }
        let mut above = node;
        while above != 0 {
            above = self.nodes[above].parent;
            self.nodes[above].resolved = true;
        }
    }

    fn add(&mut self, parent: usize, value: V, write: Write, resolution: bool) -> usize {
        let node = self.nodes.len();
        self.nodes.push(Node {
            value,
            write,
            children: Vec::new(),
            barred: false,
            parent,
            resolution,
            resolved: false,
        });
        self.nodes[parent].children.push(node);
        node
    }

    /// Holds what `write` wrote, and everything that replaced it.
    pub(super) fn bar(&mut self, write: Write) {
        if let Some(&node) = self.node_of.get(&write) {
            self.nodes[node].barred = true;
        }
    }

    /// The latest write of the side that `write` is on: what is held when it is barred.
    pub(super) fn latest_under(&self, write: Write) -> Write {
        self.node_of
            .get(&write)
            .map_or(write, |&node| self.nodes[self.leaf(node)].write)
    }

    /// The children of `node` that may apply, in the order they started.
    fn live(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[node]
            .children
            .iter()
            .copied()
            .filter(|&child| !self.nodes[child].barred)
    }

    fn settled(&self, node: usize) -> bool {
        self.nodes[node].resolution || self.nodes[node].resolved
    }

    /// The one of `children` that applies: a resolved one, or else the one that started first.
    fn preferred(&self, children: impl Iterator<Item = usize>) -> Option<usize> {
        let mut first = None;
        for child in children {
            if self.settled(child) {
                return Some(child);
            }
            first.get_or_insert(child);
        }
        first
    }

    fn next(&self, node: usize) -> Option<usize> {
        self.preferred(self.live(node))
    }

    /// The latest write of a side, leaving out what resolutions added to it.
    fn head(&self, mut node: usize) -> Write {
        while let Some(child) = self.live(node).find(|&child| !self.nodes[child].resolution) {
            node = child;
        }
        self.nodes[node].write
    }

    /// The value the register was created with.
    pub(super) fn created(&self) -> &V {
        &self.nodes[0].value
    }

    /// The applied branch: the first write of each of its values, and the value, oldest first. Empty
    /// while the created value applies.
    pub(super) fn steps(&self) -> Vec<(Write, &V)> {
        let mut steps = Vec::new();
        let mut node = 0;
        while let Some(first) = self.next(node) {
            node = first;
            steps.push((self.nodes[node].write, &self.nodes[node].value));
        }
        steps
    }

    /// The writes of [`Self::steps`].
    pub(super) fn path(&self) -> Vec<Write> {
        self.steps().into_iter().map(|(write, _)| write).collect()
    }

    fn leaf(&self, mut node: usize) -> usize {
        while let Some(first) = self.next(node) {
            node = first;
        }
        node
    }

    /// The value that applies.
    pub(super) fn value(&self) -> &V {
        &self.nodes[self.leaf(0)].value
    }

    /// The value that applies and the write that made it, or `None` while it is the created one.
    pub(super) fn applied(&self) -> Option<(&V, Write)> {
        let leaf = self.leaf(0);
        (leaf != 0).then(|| (&self.nodes[leaf].value, self.nodes[leaf].write))
    }

    /// Every fork of the tree, held branches included: a fork inside a branch is its own conflict.
    /// `seen` says whether the first write had seen the second.
    pub(super) fn forks(&self, seen: impl Fn(Write, Write) -> bool) -> Vec<Fork> {
        let mut forks = Vec::new();
        // The point of a node is a hash of its parent's point and its own value.
        // Whether a fork above already holds what is under the node.
        let mut pending = vec![(0, hash(&["created"]), false)];
        while let Some((node, point, covered)) = pending.pop() {
            let mut sides = Vec::new();
            let mut resolutions = Vec::new();
            let mut resolved = false;
            for child in self.live(node) {
                let text = self.nodes[child].value.text();
                let child_point = if self.nodes[child].resolution {
                    resolutions.push(child);
                    hash(&[&point, "resolved", &text])
                } else {
                    sides.push(child);
                    hash(&[&point, &text])
                };
                resolved |= self.settled(child);
                pending.push((child, child_point, false));
            }
            let covered = covered || sides.len() > 1;
            for entry in pending
                .iter_mut()
                .rev()
                .take(sides.len() + resolutions.len())
            {
                entry.2 = covered;
            }
            let [first, others @ ..] = sides.as_slice() else {
                continue;
            };
            // One side and a resolution fork only when no resolution here had seen the side.
            if others.is_empty() {
                let head = self.head(*first);
                let unseen = !covered
                    && resolutions.iter().all(|&one| {
                        !seen(self.nodes[one].write, head)
                            && self.nodes[one].value != self.nodes[*first].value
                    });
                if let (true, Some(&resolution)) = (unseen, resolutions.first()) {
                    forks.push(Fork {
                        point,
                        applied: self.nodes[resolution].write,
                        held: vec![head],
                    });
                }
                continue;
            }
            // After a resolution every side is held, and what the resolution wrote applies.
            let (applied, held) = if resolved {
                let mut applied = node;
                while let Some(child) = self.next(applied) {
                    applied = child;
                    if self.nodes[applied].resolution {
                        break;
                    }
                }
                (applied, sides.as_slice())
            } else {
                (*first, others)
            };
            forks.push(Fork {
                point,
                applied: self.nodes[applied].write,
                held: held.iter().map(|&side| self.head(side)).collect(),
            });
        }
        forks
    }
}
