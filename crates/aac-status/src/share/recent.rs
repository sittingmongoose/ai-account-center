use super::{ShareFs, compare, is_missing};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const REDATE_PASSES: usize = 6;

#[derive(Default)]
struct MostRecent {
    dates: HashMap<Box<str>, f64>,
    kept: HashSet<Box<str>>,
    cursor: usize,
}

impl MostRecent {
    fn select(
        &mut self,
        mut names: Vec<String>,
        limit: usize,
        always: impl Fn(&str) -> bool,
        mut date: impl FnMut(&str, Option<f64>) -> f64,
    ) -> Vec<String> {
        let listed: HashSet<&str> = names.iter().map(String::as_str).collect();
        self.dates.retain(|name, _| listed.contains(name.as_ref()));
        self.kept.retain(|name| listed.contains(name.as_ref()));
        if names.len() <= limit {
            self.kept = names.iter().map(|name| name.as_str().into()).collect();
            names.sort_by_cached_key(|name| !always(name));
            return names;
        }
        let mut fresh: HashSet<&str> = HashSet::new();
        for name in &names {
            if !self.dates.contains_key(name.as_str()) {
                self.dates.insert(name.as_str().into(), date(name, None));
                fresh.insert(name.as_str());
            }
        }
        let mut unkept: Vec<&String> = names
            .iter()
            .filter(|name| !self.kept.contains(name.as_str()) && !fresh.contains(name.as_str()))
            .collect();
        unkept.sort_unstable();
        if !unkept.is_empty() {
            let slice = unkept.len().div_ceil(REDATE_PASSES).max(1);
            let start = self.cursor % unkept.len();
            for step in 0..slice {
                let name = unkept[(start + step) % unkept.len()];
                let held = self.dates.get(name.as_str()).copied();
                self.dates.insert(name.as_str().into(), date(name, held));
            }
            self.cursor = (start + slice) % unkept.len();
        }
        let mut dated: Vec<(String, bool, f64)> = names
            .into_iter()
            .map(|name| {
                let first = always(&name);
                let at = self.dates.get(name.as_str()).copied().unwrap_or(0.0);
                (name, first, at)
            })
            .collect();
        dated.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| compare(&a.0, &b.0))
        });
        let first = dated.iter().filter(|(_, first, _)| *first).count();
        dated.truncate(limit.max(first));
        let kept: Vec<String> = dated.into_iter().map(|(name, _, _)| name).collect();
        self.kept = kept.iter().map(|name| name.as_str().into()).collect();
        kept
    }

    fn redate(&mut self, name: &str, date: impl FnOnce(f64) -> Option<f64>) {
        if let Some(held) = self.dates.get_mut(name)
            && let Some(at) = date(*held)
        {
            *held = at;
        }
    }
}

#[derive(Default)]
pub struct WriterFolders {
    recent: MostRecent,
    with_cards: HashSet<Box<str>>,
}

fn note_card_folder(with_cards: &mut HashSet<Box<str>>, fs: &dyn ShareFs, dir: &Path, name: &str) {
    match fs.stat(&dir.join(name).join("cards")) {
        Err(error) if is_missing(&error) => {
            with_cards.remove(name);
        }
        _ => {
            with_cards.insert(name.into());
        }
    }
}

impl WriterFolders {
    pub fn select(&mut self, names: Vec<String>, limit: usize, fs: &dyn ShareFs, dir: &Path) -> Vec<String> {
        let listed: HashSet<&str> = names.iter().map(String::as_str).collect();
        self.with_cards.retain(|name| listed.contains(name.as_ref()));
        let with_cards = &mut self.with_cards;
        self.recent.select(
            names,
            limit,
            |_| false,
            |name, held| {
                let at = fs.stat(&dir.join(name)).map(|stat| stat.mtime_ms).unwrap_or(0.0);
                if held != Some(at) {
                    note_card_folder(with_cards, fs, dir, name);
                }
                at
            },
        )
    }

    pub fn redate(&mut self, fs: &dyn ShareFs, dir: &Path, name: &str) {
        let with_cards = &mut self.with_cards;
        self.recent.redate(name, |held| {
            let at = fs.stat(&dir.join(name)).ok()?.mtime_ms;
            if held != at {
                note_card_folder(with_cards, fs, dir, name);
            }
            Some(at)
        });
    }

    pub fn past_the_limit_with_cards(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .with_cards
            .iter()
            .filter(|name| !self.recent.kept.contains(*name))
            .map(|name| name.to_string())
            .collect();
        names.sort_by(|a, b| compare(a, b));
        names
    }
}

#[derive(Default)]
pub struct CardFiles {
    recent: MostRecent,
    judged: HashSet<Box<str>>,
}

impl CardFiles {
    pub fn select(
        &mut self,
        files: Vec<String>,
        limit: usize,
        fs: &dyn ShareFs,
        dir: &Path,
        is_open: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let listed: HashSet<&str> = files.iter().map(String::as_str).collect();
        self.judged.retain(|file| listed.contains(file.as_ref()));
        let judged = &self.judged;
        self.recent.select(
            files,
            limit,
            |file| !judged.contains(file) || is_open(file),
            |file, _| fs.stat(&dir.join(file)).map(|stat| stat.mtime_ms).unwrap_or(0.0),
        )
    }

    pub fn visited(&mut self, fs: &dyn ShareFs, dir: &Path, file: &str, changed: bool, judged: bool) {
        if judged {
            self.judged.insert(file.into());
        } else {
            self.judged.remove(file);
        }
        if changed {
            self.recent
                .redate(file, |_| fs.stat(&dir.join(file)).ok().map(|stat| stat.mtime_ms));
        }
    }
}
