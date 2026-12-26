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
//! A version 2 resolution may also pick a side (spec 012, R8): that side applies as it was, and the
//! others stay held, the later edits of that side that the pick had seen among them (FR-021). A later
//! pick or resolution changes which.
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

/// One entry of the register of a batch's counts or a record's paid corrections.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// A correction, with the write it replaced.
    Write(Option<Write>),
    /// A correction made by a version 2 resolution, which goes under the side that applies.
    Resolution,
    /// The side whose latest write this is applies.
    Pick(Write),
}

/// [`Register::set_aside`] for the corrections of the register `key`, before it is built from
/// `entries`: a correction that replaced `chosen` and that the pick had seen replaces what `chosen`
/// replaced.
pub(super) fn set_aside<K: PartialEq>(
    entries: &mut [(K, Step, Write, Option<String>)],
    key: &K,
    chosen: Write,
    seen: impl Fn(Write) -> bool,
) {
    let before = entries.iter().find_map(|(of, step, write, _)| match step {
        Step::Write(replaced) if of == key && *write == chosen => Some(*replaced),
        _ => None,
    });
    let Some(before) = before else {
        return;
    };
    for (of, step, write, _) in entries {
        let on_chosen = matches!(step, Step::Write(Some(replaced)) if *replaced == chosen);
        if on_chosen && of == key && *write != chosen && seen(*write) {
            *step = Step::Write(before);
        }
    }
}

/// The paid corrections that are part of a picked side of items, and so are picked with it. `side`
/// holds the writes of the sets of items on the side, the picked one first and the earliest last.
/// Its corrections are those made with them, the paid ones between those, and the paid ones on top
/// that the picked write had seen. `items` holds the writes of all sets of items, whose corrections
/// go with their items, each with whether it applied before the pick. `None` when the side made no
/// correction with its items: the paid amount is not part of it.
pub(super) fn pick_corrections<K: PartialEq>(
    entries: &[(K, Step, Write, Option<String>)],
    key: &K,
    side: &[Write],
    items: &[(Write, bool)],
    had_seen: impl Fn(Write, Write) -> bool,
) -> Option<Corrected> {
    let (&chosen, &earliest) = (side.first()?, side.last()?);
    let writes = corrections_of(entries, key);
    let replaced_by: HashMap<Write, Option<Write>> = writes
        .iter()
        .map(|&(replaced, write)| (write, replaced))
        .collect();
    let with_items = |write: Write| items.iter().any(|(of, _)| *of == write);

    let mut own: HashSet<Write> = side
        .iter()
        .copied()
        .filter(|write| replaced_by.contains_key(write))
        .collect();
    for write in own.clone() {
        let mut below = replaced_by.get(&write).copied().flatten();
        while let Some(one) = below.filter(|&one| !with_items(one) && had_seen(one, earliest)) {
            own.insert(one);
            below = replaced_by.get(&one).copied().flatten();
        }
    }
    for &(replaced, write) in &writes {
        let on_own = replaced.is_some_and(|one| own.contains(&one));
        if on_own && !with_items(write) && had_seen(chosen, write) {
            own.insert(write);
        }
    }
    let &(before, _) = writes.iter().find(|(_, write)| own.contains(write))?;
    let &(_, head) = writes.iter().rfind(|(_, write)| own.contains(write))?;
    Some(Corrected { before, head, own })
}

/// What [`pick_corrections`] found.
#[derive(Debug)]
pub(super) struct Corrected {
    /// What the side's first correction replaced.
    pub before: Option<Write>,
    /// The correction that the pick then picks.
    pub head: Write,
    own: HashSet<Write>,
}

/// The paid corrections made in place of what the first one of the side of `corrected` replaced.
/// One of them that a decision had seen gives way to the side, unless it was already in a conflict,
/// which the pick does not decide: with that of a set of items that applied, which the flag says, or
/// with another one made beside that the same decision had seen.
pub(super) fn corrections_beside<K: PartialEq>(
    entries: &[(K, Step, Write, Option<String>)],
    key: &K,
    corrected: &Corrected,
    items: &[(Write, bool)],
) -> (Vec<Write>, bool) {
    let mut beside = Vec::new();
    let mut decided_elsewhere = false;
    for (replaced, write) in corrections_of(entries, key) {
        if replaced != corrected.before {
            continue;
        }
        match items.iter().find(|(of, _)| *of == write) {
            Some(&(_, applied)) => decided_elsewhere |= applied,
            None if !corrected.own.contains(&write) => beside.push(write),
            None => {}
        }
    }
    (beside, decided_elsewhere)
}

/// The paid corrections that give way to the side of `corrected`, so that it applies with the payment
/// it made: `beside`, and those that the pick had seen, as `seen` says, made on top of these or of
/// the side's.
pub(super) fn corrections_aside<K: PartialEq>(
    entries: &[(K, Step, Write, Option<String>)],
    key: &K,
    corrected: &Corrected,
    beside: HashSet<Write>,
    seen: impl Fn(Write) -> bool,
) -> HashSet<Write> {
    let own = &corrected.own;
    let mut aside = beside;
    for (replaced, write) in corrections_of(entries, key) {
        let on_top = replaced.is_some_and(|one| own.contains(&one) || aside.contains(&one));
        if on_top && !own.contains(&write) && seen(write) {
            aside.insert(write);
        }
    }
    aside
}

/// Takes the corrections `aside` out of `entries` and returns the IDs of their payments, which are
/// held. One that replaced such a correction without the pick having seen it replaces `before`, what
/// the side's first one replaced, instead, so that the two show as a conflict.
pub(super) fn take_out<K: PartialEq>(
    entries: &mut Vec<(K, Step, Write, Option<String>)>,
    key: &K,
    before: Option<Write>,
    aside: &HashSet<Write>,
) -> Vec<String> {
    let mut held = Vec::new();
    entries.retain_mut(|(of, step, write, payment)| {
        if of != key {
            return true;
        }
        if aside.contains(write) {
            held.extend(payment.take());
            return false;
        }
        if matches!(step, Step::Write(Some(replaced)) if aside.contains(replaced)) {
            *step = Step::Write(before);
        }
        true
    });
    held
}

/// What each correction of the register `key` replaced, in agreed order, so what a correction
/// replaced comes before it.
fn corrections_of<K: PartialEq>(
    entries: &[(K, Step, Write, Option<String>)],
    key: &K,
) -> Vec<(Option<Write>, Write)> {
    entries
        .iter()
        .filter_map(|(of, step, write, _)| match step {
            Step::Write(replaced) if of == key => Some((*replaced, *write)),
            _ => None,
        })
        .collect()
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
#[derive(Clone, Debug)]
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
    /// The child a pick chose, which then applies before any other.
    picked: Option<usize>,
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
    /// Each ordinary write and the one it replaced, in agreed order.
    written: Vec<(Write, Option<Write>)>,
    /// Each pick of a side that did not apply, with the first value of what it switched to.
    switched: Vec<(Write, usize)>,
    /// The latest pick and the value it chose.
    latest_pick: Option<(Write, usize)>,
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
                picked: None,
            }],
            node_of: HashMap::new(),
            written: Vec::new(),
            switched: Vec::new(),
            latest_pick: None,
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
        self.written.push((write, replaced));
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
        while let Some(child) = self
            .picked(base)
            .filter(|one| seen_nodes.contains(one))
            .or_else(|| self.preferred(self.live(base).filter(|one| seen_nodes.contains(one))))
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
        self.lead_to(node);
    }

    /// The writes of the side that `write` is on and that does not apply, `write` first and the
    /// earliest last. Only `write` when its value applies.
    pub(super) fn own_side(&self, write: Write) -> Vec<Write> {
        let mut side = vec![write];
        let mut node = self.node_of.get(&write).copied().unwrap_or(0);
        loop {
            node = self.nodes[node].parent;
            if node == 0 || self.applies(self.nodes[node].write) {
                return side;
            }
            side.push(self.nodes[node].write);
        }
    }

    /// Whether the value that `write` wrote is one that applies.
    pub(super) fn applies(&self, write: Write) -> bool {
        self.node_of.get(&write).is_some_and(|&node| {
            std::iter::successors(self.next(0), |&one| self.next(one)).any(|one| one == node)
        })
    }

    /// Picks the side whose latest write is `chosen`: every value down to it applies before its
    /// siblings, and what an earlier resolution had put on top of it no longer does. The pick's own
    /// `write` names the same value.
    pub(super) fn pick(&mut self, chosen: Write, write: Write) {
        let Some(&node) = self.node_of.get(&chosen) else {
            return;
        };
        let top = std::iter::successors(Some(node), |&one| Some(self.nodes[one].parent))
            .take_while(|&one| one != 0 && !self.applies(self.nodes[one].write))
            .last();
        self.switched.extend(top.map(|top| (write, top)));
        self.latest_pick = Some((write, node));
        self.node_of.insert(write, node);
        for child in self.nodes[node].children.clone() {
            if self.nodes[child].resolution {
                self.nodes[child].barred = true;
            }
        }
        let mut below = node;
        while below != 0 {
            let parent = self.nodes[below].parent;
            self.nodes[parent].picked = Some(below);
            self.nodes[parent].resolved = true;
            below = parent;
        }
    }

    /// The write of the latest pick that switched to the side holding what `write` wrote.
    pub(super) fn switched_by(&self, write: Write) -> Option<Write> {
        let &node = self.node_of.get(&write)?;
        self.switched
            .iter()
            .rev()
            .find(|&&(_, top)| {
                std::iter::successors(Some(node), |&one| Some(self.nodes[one].parent))
                    .take_while(|&one| one != 0)
                    .any(|one| one == top)
            })
            .map(|&(pick, _)| pick)
    }

    /// The write of the latest pick, and what to hold if the rules refuse it: the first value of the
    /// side it switched to, or else the chosen one. `None` when what it chose no longer applies.
    pub(super) fn latest_pick(&self) -> Option<(Write, Write)> {
        let (pick, node) = self.latest_pick?;
        let switched = self.switched.iter().find(|&&(write, _)| write == pick);
        let held = switched.map_or(node, |&(_, top)| top);
        // Both: holding the side can move what a decision wrote on it out from under it.
        [node, held]
            .iter()
            .all(|&one| self.applies(self.nodes[one].write))
            .then(|| (pick, self.nodes[held].write))
    }

    /// Marks what a resolution at `node` settles, and moves earlier picks on the way towards it.
    fn lead_to(&mut self, node: usize) {
        let mut below = node;
        while below != 0 {
            let parent = self.nodes[below].parent;
            self.nodes[parent].resolved = true;
            if self.nodes[parent].picked.is_some() {
                self.nodes[parent].picked = Some(below);
            }
            below = parent;
        }
    }

    /// Whether a resolution's value applies at `node` or under it.
    fn written_over(&self, mut node: usize) -> bool {
        loop {
            if self.nodes[node].resolution {
                return true;
            }
            match self.next(node) {
                Some(child) => node = child,
                None => return false,
            }
        }
    }

    /// The child of `node` that a pick chose, unless it is held.
    fn picked(&self, node: usize) -> Option<usize> {
        self.nodes[node]
            .picked
            .filter(|&child| !self.nodes[child].barred)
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
            picked: None,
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

    /// [`Self::bar`], except for what a version 2 resolution wrote on top of `write`, as `decides`
    /// says of its write: that goes under the value before, to be judged at its own place (spec 012,
    /// R8). Deciding to apply a held change is such a write.
    pub(super) fn bar_keeping(&mut self, write: Write, decides: impl Fn(Write) -> bool) {
        let Some(&node) = self.node_of.get(&write) else {
            return;
        };
        self.nodes[node].barred = true;
        let parent = self.nodes[node].parent;
        for child in self.nodes[node].children.clone() {
            if !self.nodes[child].resolution || !decides(self.nodes[child].write) {
                continue;
            }
            self.nodes[node].children.retain(|&one| one != child);
            self.nodes[parent].children.push(child);
            self.nodes[child].parent = parent;
        }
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
        self.picked(node)
            .or_else(|| self.preferred(self.live(node)))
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
            // A picked side applies and the others are held, until a resolution writes on top of it.
            let picked = self.picked(node).filter(|one| sides.contains(one));
            if let Some(picked) = picked.filter(|&one| !self.written_over(one)) {
                forks.push(Fork {
                    point,
                    applied: self.nodes[picked].write,
                    held: sides
                        .iter()
                        .filter(|&&side| side != picked)
                        .map(|&side| self.head(side))
                        .collect(),
                });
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

impl<V: Value + Clone> Register<V> {
    /// Makes the edits on top of `chosen` that a pick had seen, as `seen` says, siblings of it: the
    /// side is picked as it was then, so they are held like any other side, with what was made on top
    /// of them without seeing the pick. What the pick had not seen stays on the side, also when it
    /// equals an edit that the pick had seen. Call it before [`Self::pick`], and again for each
    /// decision that counts as one with the pick.
    pub(super) fn set_aside(&mut self, chosen: Write, seen: impl Fn(Write) -> bool) {
        let Some(&node) = self.node_of.get(&chosen) else {
            return;
        };
        let parent = self.nodes[node].parent;
        for child in self.nodes[node].children.clone() {
            // What a resolution put there is for [`Self::pick`].
            if self.nodes[child].resolution
                || !self
                    .node_of
                    .iter()
                    .any(|(&write, &of)| of == child && seen(write))
            {
                continue;
            }
            let unseen: HashSet<Write> = self
                .written
                .iter()
                .map(|&(write, _)| write)
                .filter(|write| self.node_of.get(write) == Some(&child) && !seen(*write))
                .collect();
            if !unseen.is_empty() {
                self.separate(child, &unseen, node);
            }
            self.move_under(child, parent);
            self.order(node);
            self.order(parent);
        }
    }

    /// Gives the writes `taken` of `node`, which are equal values, a node of their own under `under`,
    /// with what replaced them.
    fn separate(&mut self, node: usize, taken: &HashSet<Write>, under: usize) {
        let first = |register: &Self, of: usize| {
            let mut writes = register.written.iter().map(|&(write, _)| write);
            writes.find(|write| register.node_of.get(write) == Some(&of))
        };
        let value = self.nodes[node].value.clone();
        let Some(&(write, _)) = self.written.iter().find(|(write, _)| taken.contains(write)) else {
            return;
        };
        let new = self.add(under, value, write, false);
        self.nodes[new].barred = self.nodes[node].barred;
        for write in taken {
            self.node_of.insert(*write, new);
        }
        if let Some(remaining) = first(self, node) {
            self.nodes[node].write = remaining;
        }
        for child in self.nodes[node].children.clone() {
            let ordinary: Vec<(Write, Option<Write>)> = self
                .written
                .iter()
                .copied()
                .filter(|(write, _)| self.node_of.get(write) == Some(&child))
                .collect();
            let on_taken: HashSet<Write> = ordinary
                .iter()
                .filter(|(_, replaced)| replaced.is_some_and(|one| taken.contains(&one)))
                .map(|&(write, _)| write)
                .collect();
            if on_taken.is_empty() {
                continue;
            }
            if on_taken.len() == ordinary.len() {
                self.move_under(child, new);
            } else {
                self.separate(child, &on_taken, new);
            }
        }
        self.order(node);
        self.order(new);
        self.order(under);
    }

    /// Puts the children of `node` that ordinary writes made back in the order they started, which a
    /// split or a move changes. What a resolution made keeps its place.
    fn order(&mut self, node: usize) {
        let started = |child: usize| {
            self.written
                .iter()
                .position(|(write, _)| self.node_of.get(write) == Some(&child))
        };
        let mut ordinary: Vec<usize> = self.nodes[node]
            .children
            .iter()
            .copied()
            .filter(|&child| !self.nodes[child].resolution)
            .collect();
        ordinary.sort_by_key(|&child| started(child));
        let mut ordinary = ordinary.into_iter();
        for position in 0..self.nodes[node].children.len() {
            if !self.nodes[self.nodes[node].children[position]].resolution {
                if let Some(child) = ordinary.next() {
                    self.nodes[node].children[position] = child;
                }
            }
        }
    }

    fn move_under(&mut self, child: usize, parent: usize) {
        let from = self.nodes[child].parent;
        self.nodes[from].children.retain(|&one| one != child);
        self.nodes[parent].children.push(child);
        self.nodes[child].parent = parent;
        if self.nodes[from].picked == Some(child) {
            self.nodes[from].picked = None;
        }
    }
}
