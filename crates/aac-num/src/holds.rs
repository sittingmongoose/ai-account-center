//! A value that holds from a moment: the endless one first, then each later one with the instant it
//! holds from, in order.
use alloc::vec::Vec;

/// `Holds`: the value before its first change, always present, then each later value with the moment
/// it holds from.
#[derive(Clone, Debug, PartialEq)]
pub struct Holds<T> {
    first: T,
    later: Vec<(i64, T)>,
}

impl<T> Holds<T> {
    /// A value that never changes.
    pub fn one(first: T) -> Self {
        Holds {
            first,
            later: Vec::new(),
        }
    }

    /// The endless value and the later ones with their moments, in order.
    pub fn new(first: T, later: Vec<(i64, T)>) -> Self {
        Holds { first, later }
    }

    /// The value before its first change.
    pub fn first_ref(&self) -> &T {
        &self.first
    }

    /// The later values with the moments they hold from, in order.
    pub fn later(&self) -> &[(i64, T)] {
        &self.later
    }

    /// Whether any later value exists at all.
    pub fn changed(&self) -> bool {
        !self.later.is_empty()
    }

    /// The value that held at a moment.
    pub fn at_ref(&self, at_ms: i64) -> &T {
        self.later
            .iter()
            .rev()
            .find(|(from, _)| *from <= at_ms)
            .map_or(&self.first, |(_, value)| value)
    }

    /// The moments that fall in `(from_ms, to_ms]`, in order.
    pub fn changes_between(&self, from_ms: i64, to_ms: i64) -> Vec<i64> {
        self.later
            .iter()
            .map(|(from, _)| *from)
            .filter(|from| *from > from_ms && *from <= to_ms)
            .collect()
    }

    /// Whether any later value holds in `(from_ms, to_ms]`.
    pub fn changes_within(&self, from_ms: i64, to_ms: i64) -> bool {
        self.later
            .iter()
            .any(|(from, _)| *from > from_ms && *from <= to_ms)
    }

    /// The same shape with every value turned into another type, the moments kept as they are.
    pub fn map<U>(self, mut each: impl FnMut(T) -> U) -> Holds<U> {
        Holds {
            first: each(self.first),
            later: self
                .later
                .into_iter()
                .map(|(from, value)| (from, each(value)))
                .collect(),
        }
    }
}

impl<T: Copy> Holds<T> {
    /// The value before its first change, copied.
    pub fn first(&self) -> T {
        self.first
    }

    /// The value that held at a moment, copied.
    pub fn at(&self, at_ms: i64) -> T {
        *self.at_ref(at_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_value_that_never_changed_holds_at_every_moment() {
        let holds = Holds::one(2.0);
        for at in [i64::MIN, 0, 1_797_724_800_000, i64::MAX] {
            assert_eq!(holds.at(at), 2.0);
        }
        assert!(!holds.changed());
        assert!(holds.changes_between(i64::MIN, i64::MAX).is_empty());
    }

    #[test]
    fn a_later_value_holds_from_its_moment_and_not_a_millisecond_before() {
        let holds = Holds::new(2.0, vec![(1_000, 4.0), (2_000, 8.0)]);
        assert_eq!(holds.at(-1), 2.0);
        assert_eq!(holds.at(999), 2.0);
        assert_eq!(holds.at(1_000), 4.0);
        assert_eq!(holds.at(1_999), 4.0);
        assert_eq!(holds.at(2_000), 8.0);
        assert!(holds.changed());
    }

    #[test]
    fn the_moments_between_two_instants_are_the_ones_inside_the_span() {
        let holds = Holds::new(1.0, vec![(1_000, 2.0), (2_000, 4.0)]);
        assert_eq!(holds.changes_between(0, 3_000), vec![1_000, 2_000]);
        assert_eq!(holds.changes_between(1_000, 3_000), vec![2_000]);
        assert_eq!(holds.changes_between(2_000, 3_000), Vec::<i64>::new());
        assert!(holds.changes_within(0, 1_000));
        assert!(holds.changes_within(1_000, 3_000));
        let at_the_edge = Holds::new(1.0, vec![(1_000, 2.0)]);
        assert!(!at_the_edge.changes_within(1_000, 2_000));
    }

    #[test]
    fn a_mapped_value_keeps_the_moments_it_held_from() {
        let holds = Holds::new(1.0, vec![(1_000, 2.0)]).map(|value| value * 10.0);
        assert_eq!(holds.first(), 10.0);
        assert_eq!(holds.later(), &[(1_000, 20.0)]);
        assert_eq!(holds.at(1_000), 20.0);
        assert_eq!(holds.at(0), 10.0);
    }
}
