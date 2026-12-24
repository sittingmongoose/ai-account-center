use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(crate) enum Listed<T, E> {
    Current(T),
    Held(T, E),
    Unknown(E),
}

impl<T, E> Listed<T, E> {
    pub(crate) fn known(self) -> Option<T> {
        match self {
            Self::Current(list) | Self::Held(list, _) => Some(list),
            Self::Unknown(_) => None,
        }
    }

    pub(crate) fn problem(&self, owner: &str) -> Option<String> {
        match self {
            Self::Current(_) => None,
            Self::Held(..) => Some(format!(
                "The {owner} account list cannot be read. These accounts come from the last list that could be read."
            )),
            Self::Unknown(_) => Some(format!(
                "The {owner} account list cannot be read, so its accounts are not shown."
            )),
        }
    }
}

pub(crate) struct LastReadable<T>(Mutex<BTreeMap<PathBuf, T>>);

impl<T: Clone> LastReadable<T> {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    pub(crate) fn listed<E>(
        &self,
        root: &Path,
        read: impl FnOnce(Option<&T>) -> Result<T, E>,
    ) -> Listed<T, E> {
        let mut lists = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match read(lists.get(root)) {
            Ok(list) => {
                lists.insert(root.to_path_buf(), list.clone());
                Listed::Current(list)
            }
            Err(failure) => match lists.get(root) {
                Some(list) => Listed::Held(list.clone(), failure),
                None => Listed::Unknown(failure),
            },
        }
    }

    pub(crate) fn after_removal<E>(
        &self,
        root: &Path,
        read: impl FnOnce(Option<&T>) -> Result<T, E>,
    ) {
        if !matches!(self.listed(root, read), Listed::Current(_)) {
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
        let damaged = |_: Option<&u8>| Err::<u8, _>("damaged");
        let reads = |list: u8| move |_: Option<&u8>| Ok::<_, &str>(list);
        assert!(matches!(
            lists.listed(one, damaged),
            Listed::Unknown("damaged")
        ));
        assert!(matches!(lists.listed(one, reads(1)), Listed::Current(1)));
        assert!(matches!(
            lists.listed(one, damaged),
            Listed::Held(1, "damaged")
        ));
        assert!(matches!(
            lists.listed(other, damaged),
            Listed::Unknown("damaged")
        ));
        assert!(matches!(lists.listed(one, reads(2)), Listed::Current(2)));
        assert!(matches!(
            lists.listed(one, damaged),
            Listed::Held(2, "damaged")
        ));
    }

    #[test]
    fn a_removal_leaves_the_list_saved_with_it_or_none() {
        let lists = LastReadable::new();
        let root = Path::new("/one");
        let damaged = |_: Option<&u8>| Err::<u8, _>("damaged");
        lists.listed(root, |_| Ok::<_, &str>(2));
        lists.after_removal(root, |_| Ok::<_, &str>(1));
        assert!(matches!(lists.listed(root, damaged), Listed::Held(1, _)));
        lists.after_removal(root, damaged);
        assert!(matches!(lists.listed(root, damaged), Listed::Unknown(_)));
    }
}
