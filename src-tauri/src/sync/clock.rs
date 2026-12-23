//! The hybrid clock, the agreed order and the `seen` vector of a change (spec 011, research R2 and R3,
//! contracts/change-format.md). Changes are ordered by `(clock, device)`. A new change takes the later
//! of the device's wall time and the highest clock it had seen, so it always sorts after everything its
//! device had, even when a clock is wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The largest counter: `2^31 - 1` (contracts/change-format.md, envelope checks).
pub const MAX_COUNTER: u32 = 2_147_483_647;

/// 2200-01-01T00:00:00Z in milliseconds since the Unix epoch. Clock times must be before it.
pub const CLOCK_LIMIT_MS: i64 = 7_258_118_400_000;

/// A hybrid logical clock: wall time in milliseconds, and a counter for changes made in the same
/// millisecond. Ordered by `ms`, then `counter`. Stored and sent as the two-element array `[ms, counter]`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct Clock {
    pub ms: i64,
    pub counter: u32,
}

impl Clock {
    /// Whether the envelope limits hold: `ms` from 0 to before the year 2200, `counter` up to `MAX_COUNTER`.
    pub fn in_range(&self) -> bool {
        (0..CLOCK_LIMIT_MS).contains(&self.ms) && self.counter <= MAX_COUNTER
    }
}

impl Serialize for Clock {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.ms, self.counter).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Clock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (ms, counter) = <(i64, u32)>::deserialize(deserializer)?;
        Ok(Self { ms, counter })
    }
}

/// The agreed order of two changes: by clock, then by device ID (research R3). Device IDs are compared
/// as their text, which is the lowercase canonical form the envelope check requires.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct AgreedKey {
    pub clock: Clock,
    pub device: String,
}

/// The clock of a new change made on a device whose wall time is `now_ms`, after the changes in
/// `highest_seen`. Pass the highest clock among all changes the device had seen, applied or not, its own
/// included (research R3). The result is later than all of them:
///
/// - when the wall time is past that clock, it is used with counter 0;
/// - when the time did not move (equal or set back), the counter goes up by one;
/// - when the counter is full, the next millisecond is used with counter 0.
pub fn next_clock(now_ms: i64, highest_seen: Option<Clock>) -> Clock {
    match highest_seen {
        Some(seen) if now_ms <= seen.ms => {
            if seen.counter < MAX_COUNTER {
                Clock {
                    ms: seen.ms,
                    counter: seen.counter + 1,
                }
            } else {
                Clock {
                    ms: seen.ms.saturating_add(1),
                    counter: 0,
                }
            }
        }
        _ => Clock {
            ms: now_ms,
            counter: 0,
        },
    }
}

/// Where a device's wall time comes from. The app uses `SystemClock`; tests give a fixed time.
pub trait TimeSource {
    /// The wall time in milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// The operating system's clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl TimeSource for SystemClock {
    fn now_ms(&self) -> i64 {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    }
}

/// The `seen` vector of a change, for the other devices (research R2): for each device, the highest
/// `seq` that is no longer waiting here, and the changes within that range that are `needs_update` here
/// (`unapplied`). The device's own earlier changes are implied and are not stored.
///
/// A change is in the vector only when every earlier change of its device is in it too, so the vector
/// never includes a waiting change and has no gaps.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SeenVector {
    highest: BTreeMap<String, u64>,
    unapplied: BTreeSet<(String, u64)>,
}

impl SeenVector {
    pub fn new() -> Self {
        Self::default()
    }

    /// The highest `seq` of `device` in the vector, or 0 when none is.
    pub fn highest(&self, device: &str) -> u64 {
        self.highest.get(device).copied().unwrap_or(0)
    }

    /// Whether the change `(device, seq)` is covered by the vector (in `seen`).
    pub fn covers(&self, device: &str, seq: u64) -> bool {
        (1..=self.highest(device)).contains(&seq)
    }

    /// Adds the change `(device, seq)` to the vector. Only the next `seq` of a device can be added, so
    /// a waiting change never gets in and a later one cannot jump a gap. Returns whether it was added.
    pub fn settle(&mut self, device: &str, seq: u64) -> bool {
        if seq != self.highest(device) + 1 {
            return false;
        }
        self.highest.insert(device.to_owned(), seq);
        true
    }

    /// Marks a covered change as `needs_update` here. Returns false, changing nothing, when the change
    /// is not covered.
    pub fn mark_unapplied(&mut self, device: &str, seq: u64) -> bool {
        if !self.covers(device, seq) {
            return false;
        }
        self.unapplied.insert((device.to_owned(), seq));
        true
    }

    /// Clears the `needs_update` mark of a change, once it is applied again.
    pub fn mark_applied(&mut self, device: &str, seq: u64) {
        self.unapplied.remove(&(device.to_owned(), seq));
    }

    /// Whether the change is `needs_update` here.
    pub fn is_unapplied(&self, device: &str, seq: u64) -> bool {
        self.unapplied.contains(&(device.to_owned(), seq))
    }

    /// Whether a rule may treat the change as seen: covered by the vector and not `needs_update`
    /// (research R2). Every "had this change seen that one?" check uses this.
    pub fn had_seen(&self, device: &str, seq: u64) -> bool {
        self.covers(device, seq) && !self.is_unapplied(device, seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE_A: &str = "00000000-0000-4000-8000-00000000000a";
    const DEVICE_B: &str = "00000000-0000-4000-8000-00000000000b";
    const NOW: i64 = 1_766_361_600_000;

    /// A time source that always reports the same time.
    struct FixedTime(i64);

    impl TimeSource for FixedTime {
        fn now_ms(&self) -> i64 {
            self.0
        }
    }

    fn clock(ms: i64, counter: u32) -> Clock {
        Clock { ms, counter }
    }

    /// Reads the wall time through the trait, so any source can be used.
    fn stamp_with(source: &impl TimeSource, highest_seen: Option<Clock>) -> Clock {
        next_clock(source.now_ms(), highest_seen)
    }

    #[test]
    fn a_new_clock_uses_the_device_time_when_it_is_past_everything_seen() {
        let seen = clock(NOW - 5_000, 3);

        assert_eq!(next_clock(NOW, Some(seen)), clock(NOW, 0));
        assert_eq!(next_clock(NOW, None), clock(NOW, 0));
    }

    #[test]
    fn a_clock_set_back_follows_the_highest_seen_change_and_raises_the_counter() {
        let seen = clock(NOW, 2);

        // The device's wall time is 10 seconds behind the change it had seen.
        let next = next_clock(NOW - 10_000, Some(seen));

        assert_eq!(next, clock(NOW, 3));
        assert!(next > seen);
    }

    #[test]
    fn a_device_years_ahead_pushes_the_others_to_its_clock_and_order_continues_by_counter() {
        let far_ahead = clock(NOW + 3 * 365 * 24 * 3_600_000, 7);

        // This device's time is correct, but it has seen a change from a device years ahead.
        let next = next_clock(NOW, Some(far_ahead));
        assert_eq!(next, clock(far_ahead.ms, 8));

        // A later change on this device keeps counting from there, not from its own wall time.
        assert_eq!(next_clock(NOW + 1_000, Some(next)), clock(far_ahead.ms, 9));
    }

    #[test]
    fn equal_times_raise_the_counter_so_the_order_keeps_increasing() {
        let first = next_clock(NOW, None);
        let second = next_clock(NOW, Some(first));
        let third = next_clock(NOW, Some(second));

        assert_eq!(first, clock(NOW, 0));
        assert_eq!(second, clock(NOW, 1));
        assert_eq!(third, clock(NOW, 2));
        assert!(first < second && second < third);
    }

    #[test]
    fn a_full_counter_moves_to_the_next_millisecond() {
        let full = clock(NOW, MAX_COUNTER);

        let next = next_clock(NOW, Some(full));

        assert_eq!(next, clock(NOW + 1, 0));
        assert!(next > full);
        assert!(next.in_range());
    }

    #[test]
    fn a_new_clock_follows_every_change_seen_applied_or_not() {
        // A set-aside or unapplied change may carry the highest clock the device saw.
        let seen_changes = [
            (DEVICE_A, 1, clock(NOW, 0)),
            (DEVICE_B, 1, clock(NOW + 40, 5)),
            (DEVICE_A, 2, clock(NOW + 10, 0)),
        ];
        let mut vector = SeenVector::new();
        for (device, seq, _) in seen_changes {
            assert!(vector.settle(device, seq));
        }
        assert!(vector.mark_unapplied(DEVICE_B, 1));
        let highest = seen_changes.iter().map(|(_, _, clock)| *clock).max();

        let next = next_clock(NOW, highest);

        assert_eq!(next, clock(NOW + 40, 6));
        assert!(!vector.had_seen(DEVICE_B, 1));
        assert!(vector.covers(DEVICE_B, 1));
    }

    #[test]
    fn a_change_is_settled_only_when_every_earlier_change_of_its_device_is() {
        let mut vector = SeenVector::new();

        // Change 2 waits for change 1: it cannot enter the vector and cannot be covered.
        assert!(!vector.settle(DEVICE_A, 2));
        assert_eq!(vector.highest(DEVICE_A), 0);
        assert!(!vector.covers(DEVICE_A, 2));

        assert!(vector.settle(DEVICE_A, 1));
        assert!(vector.settle(DEVICE_A, 2));
        assert_eq!(vector.highest(DEVICE_A), 2);
        assert!(vector.covers(DEVICE_A, 1) && vector.covers(DEVICE_A, 2));
        assert!(!vector.covers(DEVICE_A, 3));
        assert!(!vector.covers(DEVICE_A, 0));
    }

    #[test]
    fn needs_update_changes_are_covered_but_not_counted_as_seen() {
        let mut vector = SeenVector::new();
        assert!(vector.settle(DEVICE_B, 1));

        assert!(vector.had_seen(DEVICE_B, 1));
        assert!(vector.mark_unapplied(DEVICE_B, 1));
        assert!(vector.covers(DEVICE_B, 1));
        assert!(!vector.had_seen(DEVICE_B, 1));
        assert!(vector.is_unapplied(DEVICE_B, 1));

        vector.mark_applied(DEVICE_B, 1);
        assert!(vector.had_seen(DEVICE_B, 1));
    }

    #[test]
    fn a_change_outside_the_vector_cannot_be_marked_needs_update() {
        let mut vector = SeenVector::new();

        assert!(!vector.mark_unapplied(DEVICE_A, 1));
        assert!(!vector.is_unapplied(DEVICE_A, 1));
        assert!(!vector.had_seen(DEVICE_A, 1));
    }

    #[test]
    fn clocks_order_by_time_then_counter() {
        assert!(clock(NOW, 9) < clock(NOW + 1, 0));
        assert!(clock(NOW, 1) < clock(NOW, 2));
        assert!(clock(NOW, 2) > clock(NOW, 1));
    }

    #[test]
    fn two_devices_with_equal_times_are_ordered_by_device_id() {
        // Both devices read the same wall time and have seen nothing: their clocks are equal.
        let on_a = AgreedKey {
            clock: stamp_with(&FixedTime(NOW), None),
            device: DEVICE_A.to_owned(),
        };
        let on_b = AgreedKey {
            clock: stamp_with(&FixedTime(NOW), None),
            device: DEVICE_B.to_owned(),
        };

        assert_eq!(on_a.clock, on_b.clock);
        assert!(on_a < on_b);
        assert!(on_b > on_a);
        assert_ne!(on_a, on_b);
    }

    #[test]
    fn a_later_clock_wins_over_the_device_id() {
        let earlier_on_b = AgreedKey {
            clock: clock(NOW, 0),
            device: DEVICE_B.to_owned(),
        };
        let later_on_a = AgreedKey {
            clock: clock(NOW, 1),
            device: DEVICE_A.to_owned(),
        };

        assert!(earlier_on_b < later_on_a);
    }

    #[test]
    fn the_clock_is_stored_and_sent_as_a_two_element_array() {
        let value = clock(NOW, 2);

        let text = serde_json::to_string(&value).unwrap();

        assert_eq!(text, format!("[{NOW},2]"));
        let back: Clock = serde_json::from_str(&text).unwrap();
        assert_eq!(back, value);
    }

    #[test]
    fn a_clock_with_another_number_of_elements_is_refused() {
        assert!(serde_json::from_str::<Clock>("[1]").is_err());
        assert!(serde_json::from_str::<Clock>("[1,2,3]").is_err());
        assert!(serde_json::from_str::<Clock>("{\"ms\":1,\"counter\":2}").is_err());
    }

    #[test]
    fn the_clock_limit_is_the_start_of_the_year_2200() {
        let start = chrono::NaiveDate::from_ymd_opt(2200, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis();

        assert_eq!(CLOCK_LIMIT_MS, start);
        assert!(clock(CLOCK_LIMIT_MS - 1, MAX_COUNTER).in_range());
        assert!(!clock(CLOCK_LIMIT_MS, 0).in_range());
        assert!(!clock(-1, 0).in_range());
        assert!(!clock(NOW, MAX_COUNTER + 1).in_range());
    }

    #[test]
    fn the_system_clock_reads_the_current_time_and_a_fixed_source_is_used_through_the_trait() {
        let system = SystemClock.now_ms();
        // Later than 2020-01-01, and not beyond the clock limit.
        assert!(system > 1_577_836_800_000 && system < CLOCK_LIMIT_MS);

        assert_eq!(FixedTime(NOW).now_ms(), NOW);
        assert_eq!(stamp_with(&FixedTime(NOW), None), clock(NOW, 0));
    }
}
