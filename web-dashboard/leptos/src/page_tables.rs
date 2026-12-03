use wasm_bindgen::prelude::*;

const ANTIGRAVITY: &str = include_str!("../../../config/tables/antigravity-columns.json");
const CURSOR_PLANS: &str = include_str!("../../../config/tables/cursor-plans.json");
const MODEL_RATES: &str = include_str!("../../../crates/aac-views/src/pricing/data.json");

#[wasm_bindgen(js_name = antigravityColumnsJson)]
pub fn antigravity_columns_json() -> String {
    ANTIGRAVITY.to_string()
}

#[wasm_bindgen(js_name = cursorPlansJson)]
pub fn cursor_plans_json() -> String {
    CURSOR_PLANS.to_string()
}

#[wasm_bindgen(js_name = modelRatesJson)]
pub fn model_rates_json() -> String {
    MODEL_RATES.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn parsed(source: &str) -> Value {
        serde_json::from_str(source).expect("a page table is JSON")
    }

    #[test]
    fn every_table_crosses_the_seam_unchanged() {
        assert_eq!(antigravity_columns_json(), ANTIGRAVITY);
        assert_eq!(cursor_plans_json(), CURSOR_PLANS);
        assert_eq!(model_rates_json(), MODEL_RATES);
        assert!(!ANTIGRAVITY.is_empty() && !CURSOR_PLANS.is_empty() && !MODEL_RATES.is_empty());
    }

    #[test]
    fn each_table_keeps_the_shape_its_page_module_reads() {
        let columns = parsed(&antigravity_columns_json());
        let rows = columns["columns"].as_array().expect("columns");
        assert_eq!(rows.len(), 8, "antigravity columns");
        assert_eq!(rows[0]["key"], "cli-gemini-5h");
        assert!(rows[0]["label"].is_string() && rows[0]["short"].is_string());
        let plans = parsed(&cursor_plans_json());
        assert_eq!(plans["xPlans"].as_array().expect("x plans").len(), 4);
        assert_eq!(
            plans["legacyPlans"].as_array().expect("legacy plans").len(),
            6
        );
        assert_eq!(plans["xPlans"][0]["code"], "plus");
        let rates = parsed(&model_rates_json());
        assert!(rates["registry"].is_object() && rates["aliases"].is_object());
        assert_eq!(
            rates["registry"]["claude-opus-4-5"]["inputPerMillion"], 5.0,
            "a rate the page prints"
        );
    }
}
