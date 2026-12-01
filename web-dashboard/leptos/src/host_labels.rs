//! The computer registry's display labels, read from the one copy the repository keeps.
//!
//! `web-dashboard/public/computers.json` is canonical (`crates/aac-status/src/computers.rs` embeds the same bytes and
//! `scripts/build-ui.js`, `build-native.js`, `build-status-native.js` and `build-agent.js` fingerprint it), so the page
//! asks the runtime for its labels through the `globalThis.aacWasm` seam instead of carrying a second copy of the
//! table. Rows come back sorted by id: the order is stable for the pages and for the test below, while the JS
//! `computers.mjs` keeps the file's own order for the rows that need it.

use wasm_bindgen::prelude::*;

/// The canonical registry, byte for byte the file the Rust server reads.
const REGISTRY: &str = include_str!("../../public/computers.json");

/// Every registry row whose `label` is a string, as (id, label), sorted by id.
pub fn host_labels() -> Vec<(String, String)> {
    let rows: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(REGISTRY).unwrap_or_default();
    let mut labels: Vec<(String, String)> = rows
        .into_iter()
        .filter_map(|(id, row)| Some((id, row.get("label")?.as_str()?.to_string())))
        .collect();
    // Sort here, not by the map's order: `Map` is insertion-ordered whenever any dependency enables
    // serde_json's `preserve_order` (the page's aac-views does), and this function promises id order.
    labels.sort_by(|a, b| a.0.cmp(&b.0));
    labels
}

/// Every registry row whose `label` is a string, in the file's own order: the order `computers.mjs` gives
/// `HOST_IDS`, which is the order the header's Update tip and the Update app rows name the computers in.
pub fn host_rows() -> Vec<(String, String)> {
    struct InOrder(Vec<(String, String)>);

    impl<'de> serde::Deserialize<'de> for InOrder {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct Rows;
            impl<'de> serde::de::Visitor<'de> for Rows {
                type Value = Vec<(String, String)>;

                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("a table of computers")
                }

                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut rows = Vec::new();
                    while let Some((id, row)) = map.next_entry::<String, serde_json::Value>()? {
                        if let Some(label) = row.get("label").and_then(|v| v.as_str()) {
                            rows.push((id, label.to_string()));
                        }
                    }
                    Ok(rows)
                }
            }
            d.deserialize_map(Rows).map(InOrder)
        }
    }

    static ROWS: std::sync::LazyLock<Vec<(String, String)>> = std::sync::LazyLock::new(|| {
        serde_json::from_str::<InOrder>(REGISTRY)
            .map(|rows| rows.0)
            .unwrap_or_default()
    });
    ROWS.clone()
}

/// The same table as a plain object, for a page module that reads it through `globalThis.aacWasm`.
///
/// Call it inside a function, never at a module body: page modules are evaluated before the instance is bound
/// (`web-dashboard/leptos/index.html`, the seam block).
#[wasm_bindgen(js_name = hostLabels)]
pub fn host_labels_object() -> js_sys::Object {
    let out = js_sys::Object::new();
    for (id, label) in host_labels() {
        let _ = js_sys::Reflect::set(&out, &JsValue::from_str(&id), &JsValue::from_str(&label));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registry_row_carries_its_own_label() {
        let labels = host_labels();
        let file: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(REGISTRY).expect("the registry is JSON");
        assert!(!file.is_empty());
        assert_eq!(labels.len(), file.len());
        for (id, label) in &labels {
            assert_eq!(file[id]["label"].as_str(), Some(label.as_str()), "{id}");
        }
        assert!(
            labels
                .iter()
                .any(|(id, label)| id == "nas1" && label == "Nas1"),
            "the registry's rows reach the table"
        );
        // Sorted by id, so a page that shows the ids in order shows the same order every build.
        let mut sorted = labels.clone();
        sorted.sort();
        assert_eq!(labels, sorted);
    }

    #[test]
    fn the_file_order_is_the_order_the_header_names_computers_in() {
        let rows = host_rows();
        let ids: Vec<&str> = rows.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "ubuntu", "mac", "windows", "nas1", "alexis", "odroid", "1070ti"
            ]
        );
        assert_eq!(rows[4].1, "Alexis PC");
        // the same rows as the sorted lookup, only in the file's own order
        let mut sorted = host_labels();
        sorted.sort();
        let mut rows_sorted = rows.clone();
        rows_sorted.sort();
        assert_eq!(rows_sorted, sorted);
    }
}
