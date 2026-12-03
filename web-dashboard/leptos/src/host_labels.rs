use wasm_bindgen::prelude::*;

const REGISTRY: &str = include_str!("../../public/computers.json");

pub fn host_labels() -> Vec<(String, String)> {
    let rows: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(REGISTRY).unwrap_or_default();
    let mut labels: Vec<(String, String)> = rows
        .into_iter()
        .filter_map(|(id, row)| Some((id, row.get("label")?.as_str()?.to_string())))
        .collect();
    labels.sort_by(|a, b| a.0.cmp(&b.0));
    labels
}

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
        let mut sorted = host_labels();
        sorted.sort();
        let mut rows_sorted = rows.clone();
        rows_sorted.sort();
        assert_eq!(rows_sorted, sorted);
    }
}
