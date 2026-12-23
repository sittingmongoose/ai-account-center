use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Cause {
    Unknown,
    TwoIds,
    Copied,
    CountedAgain,
    OtherComputer,
    SumTooLow,
    Refused,
    OtherReading,
    NoTokens,
    Price,
}

impl Cause {
    pub(super) fn text(self) -> &'static str {
        match self {
            Cause::Unknown => "NO CAUSE FOUND",
            Cause::TwoIds => "FAULT: one request under two ids",
            Cause::Copied => "a copied session counted the same requests again",
            Cause::CountedAgain => "the same session was counted more than once",
            Cause::OtherComputer => "another computer counted the same requests",
            Cause::SumTooLow => "the sum missed requests that have a record",
            Cause::Refused => "messages refused as from the future have no record",
            Cause::OtherReading => "the sum holds another reading of the same requests",
            Cause::NoTokens => "requests without tokens have no record",
            Cause::Price => "the price list",
        }
    }

    pub(super) fn stops(self) -> bool {
        matches!(self, Cause::Unknown | Cause::TwoIds)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct Counts {
    pub(super) requests: i64,
    pub(super) tokens: [i64; 4],
}

impl Counts {
    fn plus(self, other: Counts, sign: i64) -> Counts {
        let mut sum = self;
        sum.requests += sign * other.requests;
        for (total, value) in sum.tokens.iter_mut().zip(other.tokens) {
            *total += sign * value;
        }
        sum
    }

    fn times(self, times: i64) -> Counts {
        Counts {
            requests: self.requests * times,
            tokens: self.tokens.map(|value| value * times),
        }
    }

    fn divided(self, by: i64) -> Option<Counts> {
        let whole = self.requests % by == 0 && self.tokens.iter().all(|value| value % by == 0);
        whole.then(|| Counts {
            requests: self.requests / by,
            tokens: self.tokens.map(|value| value / by),
        })
    }

    fn is_more(&self) -> bool {
        self.requests > 0 && self.tokens.iter().all(|value| *value >= 0)
    }

    fn is_less(&self) -> bool {
        self.requests < 0 && self.tokens.iter().all(|value| *value <= 0)
    }

    pub(super) fn total_tokens(&self) -> i64 {
        self.tokens.iter().sum()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Amount {
    pub(super) counts: Counts,
    pub(super) logged: i64,
    pub(super) cost: i64,
}

impl Amount {
    pub(super) fn add(&mut self, other: Amount) {
        self.counts = self.counts.plus(other.counts, 1);
        self.logged += other.logged;
        self.cost += other.cost;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub(super) computer: String,
    pub(super) session: String,
}

#[derive(Clone, Debug)]
pub(super) struct Request {
    pub(super) place: Place,
    pub(super) later_sessions: Vec<String>,
    pub(super) key: String,
    pub(super) at: u64,
    pub(super) amount: Amount,
    pub(super) recounted: bool,
}

#[derive(Default)]
pub(super) struct Group {
    pub(super) before: BTreeMap<Place, Amount>,
    pub(super) requests: Vec<Request>,
    pub(super) nano_per_token: [f64; 4],
}

pub(super) struct Explained {
    pub(super) before: Amount,
    pub(super) after: Amount,
    pub(super) parts: Vec<(Cause, Amount)>,
}

const MOST_COUNTS_OF_ONE_REQUEST: i64 = 8;
const ROUNDING_NANO_PER_REQUEST: i64 = 1_000;

impl Group {
    fn sum<'a>(requests: impl IntoIterator<Item = &'a Request>) -> Amount {
        let mut sum = Amount::default();
        for request in requests {
            sum.add(request.amount);
        }
        sum
    }

    fn listed(&self, counts: Counts) -> i64 {
        counts
            .tokens
            .iter()
            .zip(self.nano_per_token)
            .map(|(tokens, rate)| *tokens as f64 * rate)
            .sum::<f64>()
            .round() as i64
    }

    pub(super) fn twins(&self) -> usize {
        let mut seen: HashMap<(u64, Counts), &str> = HashMap::new();
        self.requests
            .iter()
            .filter(|request| {
                seen.insert((request.at, request.amount.counts), &request.key)
                    .is_some_and(|key| key != request.key)
            })
            .count()
    }

    pub(super) fn explain(
        &mut self,
        refused: &mut BTreeMap<String, u64>,
    ) -> BTreeMap<Place, Explained> {
        self.requests
            .sort_by(|a, b| (a.at, &a.key).cmp(&(b.at, &b.key)));
        let mut own: BTreeMap<Place, Vec<&Request>> = BTreeMap::new();
        for request in &self.requests {
            own.entry(request.place.clone()).or_default().push(request);
        }
        let places: BTreeSet<Place> = self.before.keys().chain(own.keys()).cloned().collect();
        places
            .into_iter()
            .map(|place| {
                let before = self.before.get(&place).copied().unwrap_or_default();
                let after = Self::sum(own.get(&place).into_iter().flatten().copied());
                let counted =
                    self.count_parts(&place, &own, before.counts.plus(after.counts, -1), refused);
                let parts = self.with_costs(counted, before, after);
                (
                    place,
                    Explained {
                        before,
                        after,
                        parts,
                    },
                )
            })
            .collect()
    }

    fn count_parts(
        &self,
        place: &Place,
        own: &BTreeMap<Place, Vec<&Request>>,
        change: Counts,
        refused: &mut BTreeMap<String, u64>,
    ) -> Vec<(Cause, Counts)> {
        if change == Counts::default() {
            return Vec::new();
        }
        let held = own.get(place).map_or(&[][..], Vec::as_slice);
        if change.tokens == [0; 4] {
            let cause = if change.requests > 0 {
                Cause::NoTokens
            } else {
                Cause::Unknown
            };
            return vec![(cause, change)];
        }
        if change.requests == 0 {
            let cause = if held.iter().any(|request| request.recounted) {
                Cause::OtherReading
            } else {
                Cause::Unknown
            };
            return vec![(cause, change)];
        }
        let copied = Self::sum(self.requests.iter().filter(|request| {
            request.place.computer == place.computer
                && request.later_sessions.contains(&place.session)
        }))
        .counts;
        if copied.requests > 0 {
            let rest = change.plus(copied, -1);
            if rest == Counts::default() {
                return vec![(Cause::Copied, copied)];
            }
            if rest.is_less() {
                return vec![(Cause::Copied, copied), (Self::too_low(held, rest), rest)];
            }
        }
        if change.is_less() {
            return vec![(Self::too_low(held, change), change)];
        }
        if change.is_more() {
            if let Some(cause) = self.counted_again(place, own, change) {
                return vec![(cause, change)];
            }
            let left = refused.entry(place.computer.clone()).or_default();
            if *left >= change.requests as u64 {
                *left -= change.requests as u64;
                return vec![(Cause::Refused, change)];
            }
        }
        vec![(Cause::Unknown, change)]
    }

    fn counted_again(
        &self,
        place: &Place,
        own: &BTreeMap<Place, Vec<&Request>>,
        change: Counts,
    ) -> Option<Cause> {
        let of_computer = |here: bool| -> Vec<&Request> {
            self.requests
                .iter()
                .filter(|request| (request.place.computer == place.computer) == here)
                .collect()
        };
        let mut candidates: Vec<(Cause, Vec<&Request>)> = own
            .iter()
            .map(|(other, requests)| {
                let cause = if other == place {
                    Cause::CountedAgain
                } else if other.computer == place.computer {
                    Cause::Copied
                } else {
                    Cause::OtherComputer
                };
                (cause, requests.clone())
            })
            .collect();
        candidates.push((Cause::Copied, of_computer(true)));
        candidates.push((Cause::OtherComputer, of_computer(false)));
        let nearest = [Cause::CountedAgain, Cause::Copied, Cause::OtherComputer];
        (1..=MOST_COUNTS_OF_ONE_REQUEST)
            .filter_map(|times| change.divided(times))
            .find_map(|wanted| {
                nearest.into_iter().find(|cause| {
                    candidates.iter().any(|(found, requests)| {
                        found == cause && holds_run_worth(requests, wanted)
                    })
                })
            })
    }

    fn too_low(held: &[&Request], change: Counts) -> Cause {
        let mut at_once: HashMap<(u64, Counts), usize> = HashMap::new();
        let mut alike: HashMap<Counts, i64> = HashMap::new();
        for request in held {
            *at_once
                .entry((request.at, request.amount.counts))
                .or_default() += 1;
            *alike.entry(request.amount.counts).or_default() += 1;
        }
        let extra = alike
            .iter()
            .filter(|(_, count)| **count > 1)
            .fold(Counts::default(), |sum, (counts, count)| {
                sum.plus(counts.times(count - 1), 1)
            });
        let same_time = at_once.values().any(|count| *count > 1);
        if same_time || extra == change.times(-1) {
            Cause::TwoIds
        } else {
            Cause::SumTooLow
        }
    }

    fn with_costs(
        &self,
        counted: Vec<(Cause, Counts)>,
        before: Amount,
        after: Amount,
    ) -> Vec<(Cause, Amount)> {
        let change = before.cost - after.cost;
        let tool_priced = before.logged != 0 || after.logged != 0;
        let last = counted.len();
        let mut left = change;
        let mut parts: Vec<(Cause, Amount)> = counted
            .into_iter()
            .enumerate()
            .map(|(at, (cause, counts))| {
                let cost = if tool_priced && at + 1 == last {
                    left
                } else {
                    self.listed(counts)
                };
                left -= cost;
                let logged = if at + 1 == last {
                    before.logged - after.logged
                } else {
                    0
                };
                (
                    cause,
                    Amount {
                        counts,
                        logged,
                        cost,
                    },
                )
            })
            .collect();
        let requests = before.counts.requests.max(after.counts.requests).max(1);
        if left.abs() <= requests * ROUNDING_NANO_PER_REQUEST {
            return parts;
        }
        let logged = if parts.is_empty() {
            before.logged - after.logged
        } else {
            0
        };
        let cause = if logged.abs() <= requests {
            Cause::Price
        } else {
            Cause::Unknown
        };
        parts.push((
            cause,
            Amount {
                counts: Counts::default(),
                logged,
                cost: left,
            },
        ));
        parts
    }
}

fn holds_run_worth(requests: &[&Request], wanted: Counts) -> bool {
    let Some(length) = usize::try_from(wanted.requests).ok().filter(|n| *n > 0) else {
        return false;
    };
    if requests.len() < length {
        return false;
    }
    let (first, rest) = requests.split_at(length);
    let mut run = Group::sum(first.iter().copied()).counts;
    if run == wanted {
        return true;
    }
    requests.iter().zip(rest).any(|(leaves, enters)| {
        run = run
            .plus(leaves.amount.counts, -1)
            .plus(enters.amount.counts, 1);
        run == wanted
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(session: &str) -> Place {
        Place {
            computer: "one".into(),
            session: session.into(),
        }
    }

    fn worth(input: i64, output: i64, requests: i64) -> Amount {
        Amount {
            counts: Counts {
                requests,
                tokens: [input, output, 0, 0],
            },
            logged: 0,
            cost: input * 3 + output * 15,
        }
    }

    fn request(session: &str, at: u64, input: i64) -> Request {
        Request {
            place: place(session),
            later_sessions: Vec::new(),
            key: format!("{at}-{input}"),
            at,
            amount: worth(input, input % 7 + 1, 1),
            recounted: false,
        }
    }

    fn group(requests: Vec<Request>, before: &[(&str, Amount)]) -> Group {
        Group {
            before: before
                .iter()
                .map(|(session, amount)| (place(session), *amount))
                .collect(),
            requests,
            nano_per_token: [3.0, 15.0, 0.0, 0.0],
        }
    }

    fn causes(mut group: Group, session: &str) -> Vec<Cause> {
        let explained = group.explain(&mut BTreeMap::new());
        for told in explained.values() {
            let mut sum = told.after;
            told.parts.iter().for_each(|(_, part)| sum.add(*part));
            assert_eq!(
                sum.counts, told.before.counts,
                "the parts make up the change"
            );
        }
        explained[&place(session)]
            .parts
            .iter()
            .map(|(cause, _)| *cause)
            .collect()
    }

    fn three() -> Vec<Request> {
        vec![
            request("first", 1, 1_000),
            request("first", 2, 2_345),
            request("first", 3, 70_001),
        ]
    }

    #[test]
    fn a_copy_of_a_part_is_named_and_a_sum_no_request_makes_up_is_not() {
        let all = Group::sum(&three());
        let first_two = Group::sum(&three()[..2]);
        assert_eq!(
            causes(
                group(three(), &[("first", all), ("copy", first_two)]),
                "copy"
            ),
            [Cause::Copied]
        );
        let mut other = first_two;
        other.counts.tokens[0] += 1;
        assert_eq!(
            causes(group(three(), &[("first", all), ("copy", other)]), "copy")[0],
            Cause::Unknown
        );
    }

    #[test]
    fn a_session_counted_twice_is_named_and_one_counted_once_has_no_cause() {
        let all = Group::sum(&three());
        let mut twice = all;
        twice.add(all);
        assert_eq!(
            causes(group(three(), &[("first", twice)]), "first"),
            [Cause::CountedAgain]
        );
        assert_eq!(causes(group(three(), &[("first", all)]), "first"), []);
    }

    #[test]
    fn a_low_sum_is_named_unless_the_missing_request_is_a_twin() {
        let first_two = Group::sum(&three()[..2]);
        assert_eq!(
            causes(group(three(), &[("first", first_two)]), "first"),
            [Cause::SumTooLow]
        );
        let mut doubled = three();
        let mut again = request("first", 9, 70_001);
        again.key = "another-id".into();
        doubled.push(again);
        let all = Group::sum(&three());
        assert_eq!(
            causes(group(doubled, &[("first", all)]), "first"),
            [Cause::TwoIds]
        );
    }

    #[test]
    fn a_price_change_is_named_and_leaves_the_requests_alone() {
        let mut dearer = Group::sum(&three());
        dearer.cost *= 2;
        assert_eq!(
            causes(group(three(), &[("first", dearer)]), "first"),
            [Cause::Price]
        );
        let mut logged = Group::sum(&three());
        logged.logged = 5_000_000;
        logged.cost += 5_000_000;
        assert_eq!(
            causes(group(three(), &[("first", logged)]), "first"),
            [Cause::Unknown]
        );
    }

    #[test]
    fn requests_without_tokens_and_refused_messages_are_named_only_where_noted() {
        let mut empty = Group::sum(&three());
        empty.counts.requests += 2;
        assert_eq!(
            causes(group(three(), &[("first", empty)]), "first"),
            [Cause::NoTokens]
        );
        let mut more = Group::sum(&three());
        more.add(worth(31, 4, 1));
        let told = |noted: u64| {
            let mut refused = BTreeMap::from([("one".to_owned(), noted)]);
            group(three(), &[("first", more)]).explain(&mut refused)[&place("first")].parts[0].0
        };
        assert_eq!(told(1), Cause::Refused);
        assert_eq!(told(0), Cause::Unknown);
    }

    #[test]
    fn another_reading_is_named_only_when_the_ledger_holds_one() {
        let mut lower = Group::sum(&three());
        lower.counts.tokens[1] -= 1;
        let told = |recounted: bool| {
            let mut requests = three();
            requests[1].recounted = recounted;
            causes(group(requests, &[("first", lower)]), "first")[0]
        };
        assert_eq!(told(true), Cause::OtherReading);
        assert_eq!(told(false), Cause::Unknown);
    }
}
