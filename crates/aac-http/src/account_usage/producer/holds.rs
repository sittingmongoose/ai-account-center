use super::Producer;
use aac_files::registry::Owners;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

#[derive(Default)]
pub(super) struct Holds {
    entries: std::sync::Mutex<HashMap<String, Hold>>,
}

struct Hold {
    until: f64,
    saved: bool,
}

impl Holds {
    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, Hold>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Producer {
    pub(super) fn held_here(&self, key: &str, now: f64) -> bool {
        self.holds
            .entries()
            .get(key)
            .is_some_and(|hold| hold.until > now)
    }

    pub(super) fn hold(&self, key: &str, now: f64, until: f64) {
        let mut entries = self.holds.entries();
        if !entries.get(key).is_some_and(|hold| hold.until >= until) {
            entries.insert(
                key.to_owned(),
                Hold {
                    until,
                    saved: false,
                },
            );
        }
        save_unsaved(&mut entries, &self.owners, &self.root, now);
    }

    pub(super) fn retry_holds(&self, now: f64) {
        save_unsaved(&mut self.holds.entries(), &self.owners, &self.root, now);
    }
}

fn save_unsaved(entries: &mut HashMap<String, Hold>, owners: &Owners, root: &Path, now: f64) {
    entries.retain(|_, hold| hold.until > now);
    for (key, hold) in entries.iter_mut().filter(|(_, hold)| !hold.saved) {
        let record = json!({"now":now,"until":hold.until});
        hold.saved =
            super::super::failover::save(owners, root, key, &aac_views::js_json::write(&record))
                .is_ok();
    }
}
