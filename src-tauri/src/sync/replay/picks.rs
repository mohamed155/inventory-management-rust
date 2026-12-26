//! A version 2 `pick` (spec 012, R8): which side applies, and what it sets aside.
//!
//! Equal decisions and the one that adopts them count as one (format contract, "Replay" 2): the side
//! sets aside what any of them had seen. So the set-aside is made where the pick is, and again where
//! each of the others is, at which everything that one had seen has been replayed. What had seen one
//! of them was made after the decision, and stays.

use std::collections::{HashMap, HashSet};

use crate::sync::format::WriteRef;
use crate::sync::replay::deletes::Deletes;
use crate::sync::replay::registers::{self, Corrected, Step, Write};
use crate::sync::replay::{
    record_table, resolutions, seen_by, Key, State, COUNT_CORRECTION, ITEMS, PAID_CORRECTION,
};

#[derive(Debug)]
pub(super) struct Picked {
    /// The writes of the decisions that count as one, the one with the pick first.
    members: Vec<Write>,
    chosen: Write,
    side: Side,
}

#[derive(Debug)]
enum Side {
    Count(String),
    Paid(Key),
    Items(Items),
}

#[derive(Debug)]
struct Items {
    key: Key,
    unit: usize,
    /// The sets of items as they were before the pick (see [`registers::pick_corrections`]).
    items: Vec<(Write, bool)>,
    corrected: Option<Corrected>,
    /// The paid corrections that give way to the side.
    aside: HashSet<Write>,
}

/// Whether the decisions `members` had seen a change, which had seen none of them.
fn seen_by_any<'a>(
    deletes: &'a Deletes,
    positions: &'a HashMap<Write, usize>,
    members: &'a [Write],
) -> impl Fn(Write) -> bool + 'a {
    move |write| {
        members
            .iter()
            .any(|&member| seen_by(deletes, positions, member)(write))
            && !members
                .iter()
                .any(|&member| seen_by(deletes, positions, write)(member))
    }
}

impl State {
    /// A version 2 `pick`, unless its resolution lost.
    pub(super) fn pick(&mut self, pick: resolutions::Pick, write: Write) {
        let WriteRef(device, seq) = pick.write;
        let (false, Some(&device), Ok(seq)) =
            (self.lost(), self.devices.get(&device), i64::try_from(seq))
        else {
            return;
        };
        let chosen = self.counting((device, seq));
        let Ok(table) = record_table(&pick.record_type) else {
            return;
        };
        let key = (table, pick.id);
        let side = match pick.field.as_str() {
            COUNT_CORRECTION => Side::Count(key.1),
            PAID_CORRECTION => Side::Paid(key),
            ITEMS => match self.pick_items(key, chosen) {
                Some(items) => Side::Items(items),
                None => return,
            },
            _ => return,
        };
        let mut picked = Picked {
            members: vec![write],
            chosen,
            side,
        };
        let earlier = std::mem::take(&mut self.picks);
        self.set_aside_for(&mut picked, &earlier);
        self.picks = earlier;
        match &picked.side {
            Side::Count(batch) => {
                self.counts
                    .push((batch.clone(), Step::Pick(chosen), write, None));
            }
            Side::Paid(key) => {
                self.corrections
                    .push((key.clone(), Step::Pick(chosen), write, None));
            }
            Side::Items(items) => {
                self.unit_edits[items.unit].register.pick(chosen, write);
                // The side applies with the payment it made, so its correction is picked too.
                if let Some(corrected) = &items.corrected {
                    let head = Step::Pick(corrected.head);
                    self.corrections
                        .push((items.key.clone(), head, write, None));
                }
            }
        }
        self.picks.push(picked);
    }

    /// What a pick of a side of items needs to know from before it applies.
    fn pick_items(&self, key: Key, chosen: Write) -> Option<Items> {
        let &unit = self.unit_index.get(&key)?;
        let register = &self.unit_edits[unit].register;
        let items: Vec<(Write, bool)> = self.unit_edits[unit]
            .edits
            .iter()
            .map(|edit| (edit.write, register.applies(edit.write)))
            .collect();
        let side = register.own_side(chosen);
        let entries = self.corrections_after(&self.picks, &key);
        let (deletes, positions) = (&self.deletes, &self.positions);
        let corrected =
            registers::pick_corrections(&entries, &key, &side, &items, |later, earlier| {
                seen_by(deletes, positions, later)(earlier)
            });
        Some(Items {
            key,
            unit,
            items,
            corrected,
            aside: HashSet::new(),
        })
    }

    /// The decision of `write` counts as one with those of `joined`: their picks set aside what it
    /// had seen too.
    pub(super) fn join_picks(&mut self, joined: &[Write], write: Write) {
        let mut picks = std::mem::take(&mut self.picks);
        for index in 0..picks.len() {
            let (earlier, rest) = picks.split_at_mut(index);
            let Some(picked) = rest.first_mut() else {
                continue;
            };
            if picked.members.iter().any(|one| joined.contains(one)) {
                picked.members.push(write);
                self.set_aside_for(picked, earlier);
            }
        }
        self.picks = picks;
    }

    /// The paid corrections of `key` without what the picks `earlier` take out.
    fn corrections_after(
        &self,
        earlier: &[Picked],
        key: &Key,
    ) -> Vec<(Key, Step, Write, Option<String>)> {
        let mut entries: Vec<_> = self
            .corrections
            .iter()
            .filter(|(of, ..)| of == key)
            .cloned()
            .collect();
        for picked in earlier {
            if let Side::Items(Items {
                key: of,
                corrected: Some(corrected),
                aside,
                ..
            }) = &picked.side
            {
                if of == key {
                    registers::take_out(&mut entries, key, corrected.before, aside);
                }
            }
        }
        entries
    }

    /// `earlier` are the picks made before `picked`.
    fn set_aside_for(&mut self, picked: &mut Picked, earlier: &[Picked]) {
        let chosen = picked.chosen;
        let seen = seen_by_any(&self.deletes, &self.positions, &picked.members);
        match &mut picked.side {
            Side::Count(batch) => registers::set_aside(&mut self.counts, batch, chosen, seen),
            Side::Paid(key) => registers::set_aside(&mut self.corrections, key, chosen, seen),
            Side::Items(side) => {
                let unit = &mut self.unit_edits[side.unit];
                unit.register.set_aside(chosen, &seen);
                for edit in &unit.edits {
                    if !side.items.iter().any(|(of, _)| *of == edit.write) {
                        side.items.push((edit.write, false));
                    }
                }
                if let Some(corrected) = &side.corrected {
                    let entries = self.corrections_after(earlier, &side.key);
                    let (beside, decided_elsewhere) =
                        registers::corrections_beside(&entries, &side.key, corrected, &side.items);
                    // One that a decision had seen alone gives way. Those that one decision had seen
                    // together were a conflict already.
                    let (mut alone, mut together) = (HashSet::new(), HashSet::new());
                    for &member in &picked.members {
                        let had = seen_by(&self.deletes, &self.positions, member);
                        let found: Vec<Write> = beside
                            .iter()
                            .copied()
                            .filter(|&write| had(write) && seen(write))
                            .collect();
                        match found[..] {
                            [only] => {
                                alone.insert(only);
                            }
                            _ => together.extend(found),
                        }
                    }
                    if decided_elsewhere {
                        alone.clear();
                    }
                    alone.retain(|write| !together.contains(write));
                    side.aside =
                        registers::corrections_aside(&entries, &side.key, corrected, alone, &seen);
                }
            }
        }
    }

    /// Holds the paid corrections that gave way to picked sides of items. Once all changes are in, so
    /// that what replaced one of them is known.
    pub(super) fn take_picked_out(&mut self) {
        for picked in std::mem::take(&mut self.picks) {
            if let Side::Items(Items {
                key,
                corrected: Some(corrected),
                aside,
                ..
            }) = picked.side
            {
                let held =
                    registers::take_out(&mut self.corrections, &key, corrected.before, &aside);
                self.held_payments.extend(held);
            }
        }
    }
}
