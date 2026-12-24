use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) enum Listed<T, E> {
    Current(T),
    Held(T, E),
    Missing(T),
    Unknown(E),
}

impl<T, E> Listed<T, E> {
    pub(crate) fn known(self) -> Option<T> {
        match self {
            Self::Current(list) | Self::Held(list, _) | Self::Missing(list) => Some(list),
            Self::Unknown(_) => None,
        }
    }

    pub(crate) fn problem(&self, owner: &str) -> Option<String> {
        match self {
            Self::Current(_) => None,
            Self::Held(..) | Self::Missing(_) => Some(format!(
                "The {owner} account list cannot be read. These accounts come from the last list that could be read."
            )),
            Self::Unknown(_) => Some(format!(
                "The {owner} account list cannot be read, so its accounts are not shown."
            )),
        }
    }
}

struct Saved<T> {
    list: T,
    present: bool,
}

pub(crate) struct LastReadable<T>(Mutex<BTreeMap<PathBuf, Saved<T>>>);

impl<T: Clone> LastReadable<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    pub(crate) fn listed<E>(
        &self,
        root: &Path,
        empty: impl FnOnce() -> T,
        read: impl FnOnce(Option<&T>) -> Result<Option<T>, E>,
    ) -> Listed<T, E> {
        let mut lists = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let last = lists.get(root).map(|saved| &saved.list);
        match read(last) {
            Ok(Some(list)) => {
                lists.insert(
                    root.to_path_buf(),
                    Saved {
                        list: list.clone(),
                        present: true,
                    },
                );
                Listed::Current(list)
            }
            Ok(None) => {
                let kept = lists
                    .get(root)
                    .filter(|saved| saved.present)
                    .map(|saved| saved.list.clone());
                if let Some(list) = kept {
                    Listed::Missing(list)
                } else {
                    let list = empty();
                    lists.insert(
                        root.to_path_buf(),
                        Saved {
                            list: list.clone(),
                            present: false,
                        },
                    );
                    Listed::Current(list)
                }
            }
            Err(failure) => match lists.get(root) {
                Some(saved) => Listed::Held(saved.list.clone(), failure),
                None => Listed::Unknown(failure),
            },
        }
    }

    pub(crate) fn after_removal<E>(
        &self,
        root: &Path,
        empty: impl FnOnce() -> T,
        read: impl FnOnce(Option<&T>) -> Result<Option<T>, E>,
    ) {
        if !matches!(self.listed(root, empty, read), Listed::Current(_)) {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(root);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_read_answers_the_last_list_and_a_list_never_read_stays_unknown() {
        let lists = LastReadable::new();
        let (one, other) = (Path::new("/one"), Path::new("/other"));
        let damaged = |_: Option<&u8>| Err::<Option<u8>, _>("damaged");
        let reads = |list: u8| move |_: Option<&u8>| Ok::<Option<u8>, &str>(Some(list));
        assert!(matches!(
            lists.listed(one, || 0, damaged),
            Listed::Unknown("damaged")
        ));
        assert!(matches!(
            lists.listed(one, || 0, reads(1)),
            Listed::Current(1)
        ));
        assert!(matches!(
            lists.listed(one, || 0, damaged),
            Listed::Held(1, "damaged")
        ));
        assert!(matches!(
            lists.listed(other, || 0, damaged),
            Listed::Unknown("damaged")
        ));
        assert!(matches!(
            lists.listed(one, || 0, reads(2)),
            Listed::Current(2)
        ));
        assert!(matches!(
            lists.listed(one, || 0, damaged),
            Listed::Held(2, "damaged")
        ));
    }

    #[test]
    fn a_list_that_was_there_and_is_gone_is_kept_and_one_never_there_stays_empty() {
        let lists = LastReadable::new();
        let one = Path::new("/one");
        let absent = |_: Option<&u8>| Ok::<Option<u8>, &str>(None);
        let empty = || 7;
        assert!(matches!(
            lists.listed(one, empty, absent),
            Listed::Current(7)
        ));
        assert!(matches!(
            lists.listed(one, empty, absent),
            Listed::Current(7)
        ));
        assert!(matches!(
            lists.listed(one, empty, |_| Ok::<Option<u8>, &str>(Some(3))),
            Listed::Current(3)
        ));
        let gone = lists.listed(one, empty, absent);
        assert!(gone.problem("Claude").is_some());
        assert!(matches!(gone, Listed::Missing(3)));
        assert!(matches!(
            lists.listed(one, empty, absent),
            Listed::Missing(3)
        ));
        assert!(matches!(
            lists.listed(one, empty, |_| Ok::<Option<u8>, &str>(Some(4))),
            Listed::Current(4)
        ));
    }

    #[test]
    fn a_removal_leaves_the_list_saved_with_it_or_none() {
        let lists = LastReadable::new();
        let root = Path::new("/one");
        let damaged = |_: Option<&u8>| Err::<Option<u8>, _>("damaged");
        assert!(matches!(
            lists.listed(root, || 0, |_| Ok::<Option<u8>, &str>(Some(2))),
            Listed::Current(2)
        ));
        lists.after_removal(root, || 0, |_| Ok::<Option<u8>, &str>(Some(1)));
        assert!(matches!(
            lists.listed(root, || 0, damaged),
            Listed::Held(1, _)
        ));
        lists.after_removal(root, || 0, damaged);
        assert!(matches!(
            lists.listed(root, || 0, damaged),
            Listed::Unknown(_)
        ));
        lists.listed(root, || 0, |_| Ok::<Option<u8>, &str>(Some(2)));
        lists.after_removal(root, || 5, |_| Ok::<Option<u8>, &str>(None));
        assert!(matches!(
            lists.listed(root, || 5, |_| Ok::<Option<u8>, &str>(None)),
            Listed::Current(5)
        ));
    }
}
