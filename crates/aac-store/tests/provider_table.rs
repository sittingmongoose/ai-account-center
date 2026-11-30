//! `readonly/TEST-AUDIT.md` SMALL-1: `ACCOUNT_PROVIDERS` is a hand copy of the providers table and
//! aac-store sits outside the workspace drift scan, so nothing compared the two. This is the
//! equality the row asks for; the crate's provider *alias* tables still have to be derived from
//! aac-providers before the crate can leave the scan's skip list.

use std::path::Path;

#[test]
fn the_account_provider_list_matches_the_providers_table() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/tables/providers.json");
    let text = std::fs::read_to_string(&path).expect("providers table");
    let table: serde_json::Value = serde_json::from_str(&text).expect("providers table json");
    let order: Vec<String> = table["snapshotOrder"]
        .as_array()
        .expect("snapshotOrder")
        .iter()
        .map(|value| value.as_str().expect("provider id").to_owned())
        .collect();
    assert_eq!(
        order.len(),
        aac_store::secret::ACCOUNT_PROVIDERS.len(),
        "the table and ACCOUNT_PROVIDERS disagree on how many providers exist"
    );
    assert_eq!(
        order,
        aac_store::secret::ACCOUNT_PROVIDERS
            .iter()
            .map(|id| (*id).to_owned())
            .collect::<Vec<String>>(),
        "ACCOUNT_PROVIDERS drifted from config/tables/providers.json"
    );
}
