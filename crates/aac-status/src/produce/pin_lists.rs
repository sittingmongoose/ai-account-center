use crate::pinned::{MachineProblemIn, PinListIn, PinListState};
use crate::pins::{MachinePins, MergedPin, PinsRead, merge_pins};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq)]
pub enum PinList {
    #[default]
    NotAnswered,
    Saved {
        list: PinsRead,
        read_at: i64,
        missed: bool,
    },
    Answered {
        list: PinsRead,
        read_at: i64,
        missed: bool,
    },
    Failed {
        code: String,
        since: i64,
    },
}

impl PinList {
    #[must_use]
    pub fn after(self, outcome: Result<PinsRead, String>, now: i64) -> Self {
        match (outcome, self) {
            (Ok(list), _) => Self::Answered {
                list,
                read_at: now,
                missed: false,
            },
            (
                Err(_),
                Self::Saved {
                    list,
                    read_at,
                    missed: false,
                },
            ) => Self::Saved {
                list,
                read_at,
                missed: true,
            },
            (
                Err(_),
                Self::Answered {
                    list,
                    read_at,
                    missed: false,
                },
            ) => Self::Answered {
                list,
                read_at,
                missed: true,
            },
            (Err(code), Self::Failed { code: held, since }) if held == code => Self::Failed { code, since },
            (Err(code), _) => Self::Failed { code, since: now },
        }
    }

    #[must_use]
    pub fn list(&self) -> Option<(&PinsRead, i64)> {
        match self {
            Self::Saved { list, read_at, .. } | Self::Answered { list, read_at, .. } => Some((list, *read_at)),
            Self::NotAnswered | Self::Failed { .. } => None,
        }
    }

    #[must_use]
    pub fn awaits_first_answer(&self) -> bool {
        matches!(self, Self::NotAnswered | Self::Saved { .. })
    }

    fn answered(&self) -> bool {
        matches!(self, Self::Answered { .. })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PinLists {
    computers: Vec<(String, PinList)>,
}

impl PinLists {
    #[must_use]
    pub fn not_answered<'a>(computers: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            computers: computers
                .into_iter()
                .map(|machine| (machine.to_owned(), PinList::NotAnswered))
                .collect(),
        }
    }

    pub fn get(&self, machine: &str) -> Option<&PinList> {
        self.computers
            .iter()
            .find(|(held, _)| held == machine)
            .map(|(_, list)| list)
    }

    pub fn put(&mut self, machine: &str, list: PinList) {
        if let Some((_, held)) = self.computers.iter_mut().find(|(held, _)| held == machine) {
            *held = list;
        }
    }

    pub fn answer(&mut self, machine: &str, outcome: Result<PinsRead, String>, now: i64) -> bool {
        let Some((_, held)) = self.computers.iter_mut().find(|(held, _)| held == machine) else {
            return false;
        };
        let awaited = held.awaits_first_answer();
        let before = held.clone();
        *held = std::mem::take(held).after(outcome, now);
        awaited && std::mem::discriminant(&before) != std::mem::discriminant(held)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &PinList)> {
        self.computers.iter().map(|(machine, list)| (machine.as_str(), list))
    }

    #[must_use]
    pub fn nothing_known(&self) -> bool {
        self.computers.iter().all(|(_, list)| *list == PinList::NotAnswered)
    }

    #[must_use]
    pub fn merged(&self) -> Vec<MergedPin> {
        merged_where(&self.computers, |_| true)
    }

    #[must_use]
    pub fn owned(&self) -> OwnedPins {
        OwnedPins {
            answered: self
                .computers
                .iter()
                .filter(|(_, list)| list.answered())
                .map(|(machine, _)| machine.clone())
                .collect(),
            every_computer: self.computers.iter().all(|(_, list)| list.answered()),
            pins: merged_where(&self.computers, PinList::answered)
                .into_iter()
                .map(|pin| OwnedPin {
                    id: pin.id,
                    title: pin.title,
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn not_current(&self) -> Vec<PinListIn> {
        self.computers
            .iter()
            .filter_map(|(machine, list)| {
                let state = match list {
                    PinList::NotAnswered => PinListState::Waiting,
                    PinList::Saved { read_at, .. } => PinListState::Saved { read_at_ms: *read_at },
                    PinList::Failed { .. } => PinListState::Failed,
                    PinList::Answered { .. } => return None,
                };
                Some(PinListIn {
                    machine: machine.clone(),
                    state,
                })
            })
            .collect()
    }

    #[must_use]
    pub fn problems(&self) -> Vec<MachineProblemIn> {
        self.computers
            .iter()
            .filter_map(|(machine, list)| match list {
                PinList::Failed { code, since } => Some(MachineProblemIn {
                    machine: machine.clone(),
                    code: code.clone(),
                    not_shown: None,
                    since_ms: Some(*since),
                }),
                _ => {
                    let (read, _) = list.list()?;
                    (read.not_shown > 0).then(|| MachineProblemIn {
                        machine: machine.clone(),
                        code: "truncated".to_owned(),
                        not_shown: Some(u64::try_from(read.not_shown).unwrap_or(u64::MAX)),
                        since_ms: None,
                    })
                }
            })
            .collect()
    }
}

fn merged_where(computers: &[(String, PinList)], wanted: impl Fn(&PinList) -> bool) -> Vec<MergedPin> {
    let lists: Vec<MachinePins> = computers
        .iter()
        .filter(|(_, list)| wanted(list))
        .filter_map(|(machine, list)| {
            Some(MachinePins {
                name: machine.clone(),
                pinned: list.list()?.0.pinned.clone(),
            })
        })
        .collect();
    merge_pins(&lists)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedPins {
    pub answered: Vec<String>,
    pub every_computer: bool,
    pub pins: Vec<OwnedPin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedPin {
    pub id: String,
    pub title: String,
}

impl OwnedPins {
    #[must_use]
    pub fn knows(&self, computer: Option<&str>) -> bool {
        self.every_computer || computer.is_some_and(|name| self.answered.iter().any(|held| held == name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::PinnedThread;

    fn read(ids: &[&str]) -> PinsRead {
        PinsRead {
            pinned: ids
                .iter()
                .map(|id| PinnedThread {
                    id: (*id).to_owned(),
                    title: format!("Thread {id}"),
                    pinned_at: serde_json::json!("2026-11-28T01:00:00.000Z"),
                    pin_order_key: serde_json::json!("a0"),
                })
                .collect(),
            not_shown: 0,
        }
    }

    fn missed() -> Result<PinsRead, String> {
        Err("did_not_answer".to_owned())
    }

    #[test]
    fn one_missed_read_keeps_a_list_and_a_second_one_says_since_when_it_failed() {
        let saved = PinList::Saved {
            list: read(&["a"]),
            read_at: 10,
            missed: false,
        };
        for held in [saved, PinList::default().after(Ok(read(&["a"])), 10)] {
            let once = held.after(missed(), 20);
            assert_eq!(once.list(), Some((&read(&["a"]), 10)));
            let twice = once.after(missed(), 30);
            assert_eq!(twice.list(), None);
            let third = twice.after(missed(), 40);
            let since = |code: &str, since| PinList::Failed {
                code: code.to_owned(),
                since,
            };
            assert_eq!(third, since("did_not_answer", 30));
            assert_eq!(third.clone().after(Err("shape".to_owned()), 50), since("shape", 50));
            assert_eq!(third.after(Ok(read(&[])), 60).list(), Some((&read(&[]), 60)));
        }
        assert_eq!(PinList::default().after(missed(), 20).list(), None);
    }

    #[test]
    fn only_an_awaited_computers_first_answer_is_shown_at_once() {
        let mut lists = PinLists::not_answered(["vm", "mac"]);
        lists.put(
            "mac",
            PinList::Saved {
                list: read(&["b"]),
                read_at: 10,
                missed: false,
            },
        );
        assert!(!lists.answer("mac", missed(), 20), "the saved list still shows");
        assert!(lists.answer("mac", missed(), 30), "the list is gone");
        assert!(!lists.answer("mac", missed(), 40), "still failed");
        assert!(
            !lists.answer("mac", Ok(read(&["c"])), 50),
            "a computer that recovers is shown at the end of the pass"
        );
        assert!(matches!(lists.get("mac"), Some(PinList::Answered { .. })));
        assert!(lists.answer("vm", Ok(read(&["a"])), 20));
        assert!(!lists.answer("vm", Ok(read(&[])), 30));
        assert!(!lists.answer("elsewhere", Ok(read(&[])), 30));
    }

    #[test]
    fn the_writers_file_gets_only_lists_their_computer_gave_since_the_start() {
        let mut lists = PinLists::not_answered(["vm", "mac", "nas1"]);
        assert!(lists.nothing_known());
        assert_eq!(lists.owned(), OwnedPins::default());
        lists.put(
            "mac",
            PinList::Saved {
                list: read(&["b"]),
                read_at: 10,
                missed: false,
            },
        );
        lists.answer("vm", Ok(read(&["a"])), 20);
        let owned = lists.owned();
        assert_eq!(owned.pins.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(owned.knows(Some("vm")));
        for unread in [Some("mac"), Some("nas1"), Some("elsewhere"), None] {
            assert!(!owned.knows(unread), "{unread:?}");
        }
        assert_eq!(lists.merged().len(), 2);
        lists.answer("mac", Ok(read(&[])), 30);
        lists.answer("nas1", Ok(read(&[])), 30);
        assert!(lists.owned().knows(None));
    }
}
