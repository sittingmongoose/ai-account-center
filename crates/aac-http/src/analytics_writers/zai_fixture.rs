#[cfg(test)]
mod fixture {
    use aac_agent::failover_additional::{
        self as additional, AdditionalEnv, CollectionError, PlanHttpBody, PlanTransport,
    };
    use aac_status::reset::Store;
    use aac_status::reset_zai::PackList;
    use serde_json::{Value, json};
    use std::collections::{BTreeMap, VecDeque};
    use std::future::Future;
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::Mutex;

    pub(crate) const ACCOUNT: &str = "zai:acct:cccccccc";
    pub(crate) const PRESS_S: i64 = 1_796_499_010;
    pub(crate) const OLD_RESET_MS: i64 = 1_796_911_366_000;
    pub(crate) const NEW_RESET_MS: i64 = 1_797_103_810_000;
    pub(crate) const EXPIRY: &str = "2027-01-03 08:00:00";

    struct Replies(Mutex<VecDeque<Value>>);

    impl PlanTransport for Replies {
        fn request<'a>(
            &'a self,
            _url: &'a str,
            _headers: &'a [(String, String)],
            _body: Option<&'a [u8]>,
            _text: bool,
        ) -> Pin<Box<dyn Future<Output = Result<PlanHttpBody, CollectionError>> + Send + 'a>>
        {
            let next = self
                .0
                .lock()
                .expect("zai fixture")
                .pop_front()
                .expect("reply");
            Box::pin(async move { Ok(PlanHttpBody::Json(next)) })
        }
    }

    pub(crate) fn private_dir(path: &Path) {
        std::fs::create_dir_all(path).expect("zai fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .expect("zai fixture");
        }
    }

    pub(crate) fn store_path(ccs: &Path) -> PathBuf {
        ccs.join("account-usage/reset-claims/claims.sqlite")
    }

    pub(crate) fn open_store(ccs: &Path) -> Store {
        let path = store_path(ccs);
        private_dir(
            path.parent()
                .expect("zai fixture")
                .parent()
                .expect("zai fixture"),
        );
        private_dir(path.parent().expect("zai fixture"));
        Store::open(&path).expect("zai fixture")
    }

    pub(crate) struct Lab {
        pub(crate) home: PathBuf,
        pub(crate) ccs: PathBuf,
        _temp: tempfile::TempDir,
    }

    impl Lab {
        pub(crate) fn new() -> Self {
            let temp = tempfile::tempdir().expect("zai fixture");
            let home = temp.path().canonicalize().expect("zai fixture");
            let ccs = home.join(".ccs");
            private_dir(&ccs);
            private_dir(&ccs.join("account-usage"));
            private_dir(&ccs.join("account-usage/keys"));
            let key = ccs.join("account-usage/keys/zai-cccccccc.json");
            std::fs::write(
            &key,
            json!({"version": 1, "provider": "zai", "keyId": "cccccccc", "secret": "sk-zai-test-secret"})
                .to_string(),
        )
        .expect("zai fixture");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600))
                    .expect("zai fixture");
            }
            Self {
                home,
                ccs,
                _temp: temp,
            }
        }

        pub(crate) async fn row(
            &self,
            account: &str,
            now_s: i64,
            percent: u32,
            reset_ms: i64,
            packs: Value,
        ) -> Value {
            let env_map = BTreeMap::new();
            let candidate = additional::inventory_with(
                "zai",
                &self.home,
                "ubuntu",
                Some(&self.ccs),
                &AdditionalEnv {
                    env_vars: Some(&env_map),
                    force_plaintext_keys: Some(true),
                    ..Default::default()
                },
            )
            .candidates[0]
                .clone();
            let quota = json!({"success": true, "code": 200, "data": {"level": "pro", "limits": [
                {"type": "TOKENS_LIMIT", "unit": 3, "number": 5, "percentage": 0},
                {"type": "TOKENS_LIMIT", "unit": 6, "number": 1, "percentage": percent, "nextResetTime": reset_ms}
            ]}});
            let inventory = json!({"success": true, "code": 200, "data": {
            "targetType": "PERSONAL", "customerId": 123, "organizationId": "org-1", "projectId": "project-1",
            "fiveHourResets": [], "weekResets": packs}});
            let transport = Replies(Mutex::new(VecDeque::from([quota, inventory])));
            let answer = additional::collect_with(
                &candidate,
                &self.home,
                "ubuntu",
                Some(&self.ccs),
                &AdditionalEnv {
                    now_secs: Some(now_s as f64),
                    env_vars: Some(&env_map),
                    plan_transport: Some(&transport),
                    ..Default::default()
                },
            )
            .await;
            let sample = &answer["sample"];
            json!({
                "id": account,
                "provider": "zai",
                "status": sample["status"],
                "plan": sample["plan"],
                "sampledAt": sample["sampledAt"],
                "fetchedAt": sample["fetchedAt"],
                "windows": sample["windows"]
            })
        }
    }

    pub(crate) fn feed(ccs: &Path, rows: &[Value]) {
        for row in rows {
            crate::analytics_writers::detect_zai_uses(std::slice::from_ref(row), ccs);
        }
    }

    pub(crate) fn used(ccs: &Path, account: &str) -> Vec<Value> {
        open_store(ccs)
            .zai_used_inventory(account)
            .expect("zai fixture")
            .as_array()
            .expect("zai fixture")
            .clone()
    }

    pub(crate) fn pack_snapshot(
        packs: Value,
        customer: u64,
        organization: &str,
        started_at_ms: i64,
    ) -> aac_status::reset::Snapshot {
        let response = json!({"success": true, "code": 200, "data": {
        "targetType": "PERSONAL", "customerId": customer, "organizationId": organization,
        "projectId": "project-1", "weekResets": packs, "fiveHourResets": []}});
        PackList::parse(&response).expect("zai fixture").snapshot(
            "slot",
            "nas1",
            "hash".to_string(),
            started_at_ms,
        )
    }
}

pub(crate) use fixture::*;
