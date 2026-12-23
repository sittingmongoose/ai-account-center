#[cfg(test)]
mod tests {
    use crate::analytics_writers::zai_fixture::{
        ACCOUNT, EXPIRY, Lab, NEW_RESET_MS, OLD_RESET_MS, PRESS_S, feed, open_store, pack_snapshot,
        private_dir, used,
    };
    use aac_status::reset::Outcome;
    use aac_status::reset::Snapshot;
    use aac_status::reset::Store;
    use aac_status::reset_zai::apply_quota;
    use serde_json::{Value, json};
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    const DAY: i64 = 86_400_000;
    const WEEK: i64 = 7 * DAY;

    fn one_pack() -> Value {
        json!([{"recordId": 1, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true}])
    }

    fn two_packs() -> Value {
        json!([
            {"recordId": 1, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true},
            {"recordId": 2, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true}
        ])
    }

    fn quota(percent: u32, reset_ms: i64) -> Value {
        json!({"success": true, "code": 200, "data": {"limits": [
            {"type": "TOKENS_LIMIT", "unit": 3, "number": 5, "percentage": 0},
            {"type": "TOKENS_LIMIT", "unit": 6, "number": 1, "percentage": percent, "nextResetTime": reset_ms}
        ]}})
    }

    fn snapshot_with(packs: Value, percent: u32, reset_ms: i64, at_ms: i64) -> Snapshot {
        let mut snap = pack_snapshot(packs, 123, "org-1", at_ms);
        apply_quota(&mut snap, &quota(percent, reset_ms)).expect("zai test");
        snap
    }

    fn capture(store: &mut Store, at_ms: i64, mut snap: Snapshot) -> Snapshot {
        let (_, ticket) = store.capture_read(ACCOUNT, || Ok(())).expect("zai test");
        store
            .bind_zai_read(ACCOUNT, &ticket, &snap.identity)
            .expect("zai test");
        snap.read_ticket = Some(ticket);
        snap.observed_at_ms = at_ms;
        snap
    }

    fn bind_customer(
        store: &mut Store,
        customer: u64,
        organization: &str,
        packs: Value,
        at_ms: i64,
    ) {
        let snap = pack_snapshot(packs, customer, organization, at_ms);
        let (_, ticket) = store.capture_read(ACCOUNT, || Ok(())).expect("zai test");
        store
            .bind_zai_read(ACCOUNT, &ticket, &snap.identity)
            .expect("zai test");
    }

    fn claim_pack(
        store: &mut Store,
        at_ms: i64,
        old_reset_ms: i64,
        after_packs: Value,
        after_reset_ms: i64,
    ) -> Snapshot {
        let before = capture(
            store,
            at_ms,
            snapshot_with(two_packs(), 80, old_reset_ms, at_ms),
        );
        let inv = store
            .inventory(ACCOUNT, &before, at_ms, &"a".repeat(64))
            .expect("zai test");
        let key = inv["grants"][0]["grantKey"]
            .as_str()
            .expect("zai test")
            .to_string();
        let token = "b".repeat(64);
        store
            .prepare(ACCOUNT, &key, "local", &before, at_ms, &token)
            .expect("zai test");
        let attempt = "c".repeat(64);
        let reserved = store
            .begin(ACCOUNT, &key, "local", &token, &before, at_ms, &attempt)
            .expect("zai test");
        let write = json!({"method": reserved.method, "body": reserved.body, "attemptKey": attempt,
        "routeAccount": ACCOUNT, "identity": reserved.identity, "sourceBinding": reserved.source_binding});
        let sent = at_ms + 500;
        store.mark_zai_send(&write, sent).expect("zai test");
        let after = capture(
            store,
            sent + 1_000,
            snapshot_with(after_packs, 0, after_reset_ms, sent + 1_000),
        );
        let result = store
            .finish(
                ACCOUNT,
                &attempt,
                Outcome::Reset,
                Some(&after),
                sent + 2_000,
                None,
            )
            .expect("zai test");
        assert_eq!(result["outcome"], "claimed", "{result}");
        after
    }

    #[tokio::test]
    async fn real_collector_readings_record_the_seen_use_at_the_press_time() {
        let lab = Lab::new();
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[before, after]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], PRESS_S * 1000);
        assert_eq!(rows[0]["lastUsedSource"], "seen");
    }

    #[tokio::test]
    async fn an_unused_zai_pack_leaves_no_seen_line() {
        let lab = Lab::new();
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 50, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 50, OLD_RESET_MS, one_pack())
            .await;
        feed(&lab.ccs, &[before, after]);
        assert_eq!(used(&lab.ccs, ACCOUNT).len(), 0);
    }

    #[tokio::test]
    async fn a_late_pack_list_still_records_the_press_once_the_new_week_arrives() {
        let lab = Lab::new();
        let old = lab
            .row(ACCOUNT, PRESS_S - 67, 100, OLD_RESET_MS, one_pack())
            .await;
        let packs_first = lab
            .row(ACCOUNT, PRESS_S - 30, 100, OLD_RESET_MS, json!([]))
            .await;
        let new_week = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[old, packs_first, new_week]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], PRESS_S * 1000);
    }

    #[tokio::test]
    async fn a_late_weekly_window_still_records_the_press_once_the_pack_list_drops() {
        let lab = Lab::new();
        let old = lab
            .row(ACCOUNT, PRESS_S - 67, 100, OLD_RESET_MS, one_pack())
            .await;
        let week_first = lab
            .row(ACCOUNT, PRESS_S + 10, 0, NEW_RESET_MS, one_pack())
            .await;
        let packs_late = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[old, week_first, packs_late]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], PRESS_S * 1000);
    }

    #[tokio::test]
    async fn a_pack_that_expires_between_readings_leaves_no_seen_line() {
        let lab = Lab::new();
        let expiring = json!([{"recordId": 1, "grantType": "GLOBAL", "expireTime": "2026-12-06 08:00:00", "available": true}]);
        let old = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, expiring)
            .await;
        let after_expiry_s = 1_796_517_000;
        let new_week = lab
            .row(
                ACCOUNT,
                after_expiry_s,
                0,
                after_expiry_s * 1000 + WEEK,
                json!([]),
            )
            .await;
        feed(&lab.ccs, &[old, new_week]);
        assert_eq!(used(&lab.ccs, ACCOUNT).len(), 0);
    }

    #[tokio::test]
    async fn an_ordinary_weekly_reset_with_unchanged_packs_does_not_wait_and_a_later_press_is_seen()
    {
        let lab = Lab::new();
        let old = lab
            .row(ACCOUNT, PRESS_S - 67, 100, OLD_RESET_MS, one_pack())
            .await;
        let ordinary = lab
            .row(
                ACCOUNT,
                OLD_RESET_MS / 1000 + 60,
                0,
                OLD_RESET_MS + WEEK,
                one_pack(),
            )
            .await;
        let press2_s = OLD_RESET_MS / 1000 + 3_600;
        let press2 = lab
            .row(
                ACCOUNT,
                press2_s + 30,
                0,
                (press2_s * 1000) + WEEK,
                json!([]),
            )
            .await;
        feed(&lab.ccs, &[old, ordinary, press2]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], press2_s * 1000);
    }

    #[tokio::test]
    async fn a_listed_unavailable_pack_and_the_seen_line_are_one_use() {
        let lab = Lab::new();
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[before, after]);
        let mut store = open_store(&lab.ccs);
        let at_ms = PRESS_S * 1000 + 30_000;
        let mut snap = snapshot_with(
            json!([{"recordId": 7, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": false}]),
            0,
            NEW_RESET_MS,
            at_ms,
        );
        let (_, ticket) = store.capture_read(ACCOUNT, || Ok(())).expect("zai test");
        store
            .bind_zai_read(ACCOUNT, &ticket, &snap.identity)
            .expect("zai test");
        snap.read_ticket = Some(ticket);
        snap.observed_at_ms = at_ms;
        let inv = store
            .inventory(ACCOUNT, &snap, at_ms, &"7".repeat(64))
            .expect("zai test");
        let used_rows: Vec<_> = inv["grants"]
            .as_array()
            .expect("zai test")
            .iter()
            .filter(|grant| grant["resetsLeft"] == 0)
            .cloned()
            .collect();
        assert_eq!(used_rows.len(), 1, "{inv}");
        assert_eq!(used_rows[0]["lastUsedAtMs"], PRESS_S * 1000);
        assert_eq!(used_rows[0]["lastUsedSource"], "seen");
    }

    #[tokio::test]
    async fn a_dropped_pack_and_the_seen_line_are_one_use() {
        let lab = Lab::new();
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[before, after]);
        let mut store = open_store(&lab.ccs);
        let at_ms = PRESS_S * 1000 + 30_000;
        let mut snap = snapshot_with(json!([]), 0, NEW_RESET_MS, at_ms);
        let (_, ticket) = store.capture_read(ACCOUNT, || Ok(())).expect("zai test");
        store
            .bind_zai_read(ACCOUNT, &ticket, &snap.identity)
            .expect("zai test");
        snap.read_ticket = Some(ticket);
        snap.observed_at_ms = at_ms;
        let inv = store
            .inventory(ACCOUNT, &snap, at_ms, &"7".repeat(64))
            .expect("zai test");
        let used_rows: Vec<_> = inv["grants"]
            .as_array()
            .expect("zai test")
            .iter()
            .filter(|grant| grant["resetsLeft"] == 0)
            .cloned()
            .collect();
        assert_eq!(used_rows.len(), 1, "{inv}");
        assert_eq!(used_rows[0]["lastUsedAtMs"], PRESS_S * 1000);
        assert_eq!(used_rows[0]["lastUsedSource"], "seen");
    }

    #[tokio::test]
    async fn only_the_newest_seen_use_is_kept_without_a_known_customer() {
        let lab = Lab::new();
        let first_before = lab
            .row(ACCOUNT, PRESS_S - 37, 85, OLD_RESET_MS, one_pack())
            .await;
        let first_after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        let regranted_s = PRESS_S + 3_600;
        let regranted = lab
            .row(ACCOUNT, regranted_s, 0, NEW_RESET_MS, one_pack())
            .await;
        let second_press_s = regranted_s + 10;
        let second_after = lab
            .row(
                ACCOUNT,
                regranted_s + 60,
                0,
                second_press_s * 1000 + WEEK,
                json!([]),
            )
            .await;
        feed(
            &lab.ccs,
            &[first_before, first_after, regranted, second_after],
        );
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], second_press_s * 1000);
        assert_eq!(rows[0]["lastUsedSource"], "seen");
    }

    #[tokio::test]
    async fn a_claim_days_before_a_website_press_keeps_both_dates() {
        let lab = Lab::new();
        let t0_s = PRESS_S - 3_600;
        let claim_ms = PRESS_S * 1000;
        let old_reset_ms = claim_ms + 5 * DAY;
        let website_press_ms = claim_ms + 2 * DAY;
        let mut store = open_store(&lab.ccs);
        claim_pack(
            &mut store,
            claim_ms,
            old_reset_ms,
            json!([{"recordId": 2, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true}]),
            claim_ms + WEEK,
        );
        let old = lab.row(ACCOUNT, t0_s, 80, old_reset_ms, two_packs()).await;
        let website = lab
            .row(
                ACCOUNT,
                (website_press_ms / 1000) + 30,
                0,
                website_press_ms + WEEK,
                json!([]),
            )
            .await;
        feed(&lab.ccs, &[old, website]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], claim_ms);
        assert_eq!(rows[0]["lastUsedSource"], "claim");
        assert_eq!(rows[1]["lastUsedAtMs"], website_press_ms);
        assert_eq!(rows[1]["lastUsedSource"], "seen");
    }

    #[tokio::test]
    async fn a_claimed_press_through_aac_is_one_line() {
        let lab = Lab::new();
        let t0_s = PRESS_S - 3_600;
        let claim_ms = PRESS_S * 1000;
        let old_reset_ms = claim_ms + 5 * DAY;
        let mut store = open_store(&lab.ccs);
        claim_pack(
            &mut store,
            claim_ms,
            old_reset_ms,
            json!([{"recordId": 2, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true}]),
            claim_ms + WEEK,
        );
        let old = lab.row(ACCOUNT, t0_s, 80, old_reset_ms, two_packs()).await;
        let claimed = lab
        .row(
            ACCOUNT,
            (claim_ms / 1000) + 30,
            0,
            claim_ms + WEEK,
            json!([{"recordId": 2, "grantType": "GLOBAL", "expireTime": EXPIRY, "available": true}]),
        )
        .await;
        feed(&lab.ccs, &[old, claimed]);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], claim_ms);
        assert_eq!(rows[0]["lastUsedSource"], "claim");
    }

    #[tokio::test]
    async fn a_replacement_key_of_another_customer_hides_the_old_seen_line() {
        let lab = Lab::new();
        let mut store = open_store(&lab.ccs);
        bind_customer(&mut store, 123, "org-1", one_pack(), PRESS_S * 1000);
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[before, after]);
        assert_eq!(used(&lab.ccs, ACCOUNT).len(), 1);
        bind_customer(
            &mut store,
            456,
            "org-2",
            one_pack(),
            PRESS_S * 1000 + 60_000,
        );
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 0, "{rows:?}");
        let mut snap = pack_snapshot(one_pack(), 456, "org-2", PRESS_S * 1000 + 120_000);
        apply_quota(&mut snap, &quota(20, NEW_RESET_MS)).expect("zai test");
        let (_, ticket) = store.capture_read(ACCOUNT, || Ok(())).expect("zai test");
        store
            .bind_zai_read(ACCOUNT, &ticket, &snap.identity)
            .expect("zai test");
        snap.read_ticket = Some(ticket);
        snap.observed_at_ms = PRESS_S * 1000 + 120_000;
        let inv = store
            .inventory(ACCOUNT, &snap, PRESS_S * 1000 + 120_000, &"8".repeat(64))
            .expect("zai test");
        assert!(
            inv["grants"]
                .as_array()
                .expect("zai test")
                .iter()
                .all(|grant| grant["lastUsedAtMs"].is_null()),
            "{inv}"
        );
    }

    #[tokio::test]
    async fn a_replacement_customer_does_not_inherit_the_old_reading_state() {
        let lab = Lab::new();
        let mut store = open_store(&lab.ccs);
        bind_customer(&mut store, 123, "org-1", one_pack(), PRESS_S * 1000);
        let old = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        feed(&lab.ccs, &[old]);
        bind_customer(&mut store, 456, "org-2", one_pack(), PRESS_S * 1000 + 1_000);
        let new_customer = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[new_customer]);
        assert_eq!(used(&lab.ccs, ACCOUNT).len(), 0);
    }

    #[tokio::test]
    async fn a_press_before_the_first_customer_binding_shows_once_the_customer_is_known() {
        let lab = Lab::new();
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        feed(&lab.ccs, &[before, after]);
        assert_eq!(used(&lab.ccs, ACCOUNT).len(), 1);
        let mut store = open_store(&lab.ccs);
        bind_customer(&mut store, 123, "org-1", one_pack(), PRESS_S * 1000);
        let rows = used(&lab.ccs, ACCOUNT);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0]["lastUsedAtMs"], PRESS_S * 1000);
    }

    #[derive(Clone)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("zai test").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
        type Writer = CaptureWriter;

        fn make_writer(&'a self) -> Self::Writer {
            CaptureWriter(self.0.clone())
        }
    }

    #[tokio::test]
    async fn a_zai_storage_error_is_logged_once() {
        let lab = Lab::new();
        let dir = lab.ccs.join("account-usage/reset-claims");
        private_dir(&lab.ccs.join("account-usage"));
        private_dir(&dir);
        let db = dir.join("claims.sqlite");
        std::fs::write(&db, b"this is not a database, at all, at all, at all").expect("zai test");
        let before = lab
            .row(ACCOUNT, PRESS_S - 37, 100, OLD_RESET_MS, one_pack())
            .await;
        let after = lab
            .row(ACCOUNT, PRESS_S + 23, 0, NEW_RESET_MS, json!([]))
            .await;
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let capture = Capture(bytes.clone());
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture)
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            feed(&lab.ccs, std::slice::from_ref(&before));
            feed(&lab.ccs, &[after]);
            feed(&lab.ccs, std::slice::from_ref(&before));
        });
        let text = String::from_utf8(bytes.lock().expect("zai test").clone()).expect("zai test");
        assert_eq!(
            text.matches("Z.ai seen-use storage unavailable").count(),
            1,
            "{text}"
        );
    }
}
