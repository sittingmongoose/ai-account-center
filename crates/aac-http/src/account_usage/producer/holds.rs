use super::Producer;
use serde_json::json;
use std::collections::HashMap;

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

    fn unsaved(&self, now: f64) -> Vec<(String, f64)> {
        let mut entries = self.entries();
        entries.retain(|_, hold| hold.until > now);
        entries
            .iter()
            .filter(|(_, hold)| !hold.saved)
            .map(|(key, hold)| (key.clone(), hold.until))
            .collect()
    }

    fn mark_saved(&self, key: &str, until: f64) {
        if let Some(hold) = self
            .entries()
            .get_mut(key)
            .filter(|hold| hold.until == until)
        {
            hold.saved = true;
        }
    }
}

impl Producer {
    pub(super) fn held_here(&self, key: &str, now: f64) -> bool {
        self.holds
            .entries()
            .get(key)
            .is_some_and(|hold| hold.until > now)
    }

    pub(super) async fn hold(&self, key: &str, now: f64, until: f64) {
        {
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
        }
        self.retry_holds(now).await;
    }

    pub(super) async fn retry_holds(&self, now: f64) {
        if self.saved_only.is_some() {
            return;
        }
        for (key, until) in self.holds.unsaved(now) {
            let owners = self.owners.clone();
            let root = self.root.clone();
            let name = key.clone();
            let saved = tokio::task::spawn_blocking(move || {
                let record = json!({"now":now,"until":until});
                super::super::failover::save(
                    &owners,
                    &root,
                    &name,
                    &aac_views::js_json::write(&record),
                )
            })
            .await
            .is_ok_and(|result| result.is_ok());
            if saved {
                self.holds.mark_saved(&key, until);
            }
        }
    }
}
