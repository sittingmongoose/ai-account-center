use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::resolver::{Price, Pricing, Rates, normalize_model_name};

const DATA: &str = include_str!("data.json");

fn rate_of(row: &Value, field: &str) -> Option<f64> {
    row.get(field).and_then(Value::as_f64)
}

fn rates_of(row: &Value) -> Option<Rates> {
    Some(Rates {
        input_per_million: rate_of(row, "inputPerMillion")?,
        output_per_million: rate_of(row, "outputPerMillion")?,
        cache_creation_per_million: rate_of(row, "cacheCreationPerMillion")?,
        cache_read_per_million: rate_of(row, "cacheReadPerMillion")?,
    })
}

fn stated_rates(row: &Value) -> Rates {
    rates_of(row).unwrap_or_else(|| panic!("a priced row states its four rates: {row}"))
}

pub fn states_a_dated_price(row: &Pricing, dev: Rates) -> bool {
    let states = |rates: Rates| {
        let stated = [
            (dev.input_per_million, rates.input_per_million),
            (dev.output_per_million, rates.output_per_million),
            (
                dev.cache_creation_per_million,
                rates.cache_creation_per_million,
            ),
            (dev.cache_read_per_million, rates.cache_read_per_million),
        ];
        stated
            .iter()
            .all(|(outside, dated)| *outside == 0.0 || *outside == *dated)
    };
    row.price.changed()
        && (states(row.price.first()) || row.price.later().iter().any(|(_, rates)| states(*rates)))
}

fn dated_rates(row: &Value) -> Vec<(i64, Rates)> {
    let Some(entries) = row.get("ratesFrom").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut dated = Vec::with_capacity(entries.len());
    let mut previous = i64::MIN;
    for entry in entries {
        let from = entry
            .get("from")
            .and_then(Value::as_str)
            .and_then(aac_num::ecma::parse_instant)
            .unwrap_or_else(|| panic!("a dated price states the instant it holds from: {entry}"));
        assert!(
            from > previous,
            "the dated prices come in order, each moment once: {entry}"
        );
        previous = from;
        dated.push((from, stated_rates(entry)));
    }
    dated
}

/// The parsed table. A malformed row or entry panics: the file is generated, and the parity corpus
/// proves every entry reads.
pub struct Table {
    entries: Vec<(String, Pricing)>,
    normalized: Vec<(String, Pricing)>,
    aliases: Map<String, Value>,
}

fn parse_pricing(value: &Value) -> Pricing {
    let row = value
        .as_object()
        .unwrap_or_else(|| panic!("a priced row is an object: {value}"));
    let service_tiers = row
        .get("serviceTiers")
        .and_then(Value::as_object)
        .map(|tiers| {
            tiers
                .iter()
                .filter_map(|(name, rates)| Some((name.clone(), rates_of(rates)?)))
                .collect::<Vec<(String, Rates)>>()
        });
    Pricing {
        price: Price::new(stated_rates(value), dated_rates(value)),
        service_tiers,
    }
}

fn js_assign<V>(map: &mut Vec<(String, V)>, key: String, value: V) {
    match map.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => map.push((key, value)),
    }
}

impl Table {
    fn load() -> Self {
        let data: Value = serde_json::from_str(DATA).expect("generated pricing table parses");
        let registry = data
            .get("registry")
            .and_then(Value::as_object)
            .expect("table registry");
        let entries: Vec<(String, Pricing)> = registry
            .iter()
            .map(|(key, value)| (key.clone(), parse_pricing(value)))
            .collect();
        let mut normalized = Vec::with_capacity(entries.len());
        for (key, pricing) in &entries {
            js_assign(&mut normalized, normalize_model_name(key), pricing.clone());
        }
        let aliases = data
            .get("aliases")
            .and_then(Value::as_object)
            .expect("table aliases")
            .clone();
        Table {
            entries,
            normalized,
            aliases,
        }
    }

    /// The one process-wide table.
    pub fn get() -> &'static Table {
        static TABLE: OnceLock<Table> = OnceLock::new();
        TABLE.get_or_init(Table::load)
    }

    /// `PRICING_REGISTRY[model]`: the exact (un-normalized) key.
    pub fn direct(&self, model: &str) -> Option<&Pricing> {
        self.entries
            .iter()
            .find(|(k, _)| k == model)
            .map(|(_, p)| p)
    }

    /// `NORMALIZED_PRICING_REGISTRY[key]`.
    pub fn normalized(&self, key: &str) -> Option<&Pricing> {
        self.normalized
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, p)| p)
    }

    /// `Object.entries(NORMALIZED_PRICING_REGISTRY)` in order (the suffix-match scan).
    pub fn normalized_entries(&self) -> &[(String, Pricing)] {
        &self.normalized
    }

    /// `MODEL_PRICING_ALIASES[candidate]`.
    pub fn alias(&self, candidate: &str) -> Option<&str> {
        self.aliases.get(candidate).and_then(Value::as_str)
    }
}

/// `Object.keys(PRICING_REGISTRY)` in table order (`getKnownModels` keeps that order).
pub fn known_table_models() -> Vec<String> {
    Table::get()
        .entries
        .iter()
        .map(|(k, _)| k.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLASH_DAY: i64 = 1_798_790_400_000;
    const SWE_DAY: i64 = 1_801_382_400_000;
    const ARGON_DAY: i64 = 1_796_112_000_000;
    const FAR_BEFORE: i64 = 946_684_800_000;
    const FAR_AFTER: i64 = 4_102_444_800_000;

    fn at(name: &str, at_ms: i64) -> [f64; 4] {
        let row = Table::get().direct(name).expect("a table row");
        let rates = row.price.at(at_ms);
        [
            rates.input_per_million,
            rates.output_per_million,
            rates.cache_creation_per_million,
            rates.cache_read_per_million,
        ]
    }

    fn rates(input: f64, output: f64) -> Rates {
        Rates {
            input_per_million: input,
            output_per_million: output,
            cache_creation_per_million: 0.0,
            cache_read_per_million: 0.0,
        }
    }

    #[test]
    fn a_price_holds_from_its_moment_and_not_before() {
        assert_eq!(
            at("gemini-3.8-flash", FLASH_DAY - 1),
            [0.75, 3.75, 0.0, 0.075]
        );
        assert_eq!(at("gemini-3.8-flash", FLASH_DAY), [1.5, 7.5, 0.0, 0.15]);
        assert_eq!(at("swe-2-1", SWE_DAY - 1), [0.5, 2.5, 0.0, 0.05]);
        assert_eq!(at("swe-2-1", SWE_DAY), [2.0, 10.0, 0.0, 0.2]);
        assert_eq!(at("gemini-4-argon", ARGON_DAY - 1), [2.0, 10.0, 0.0, 0.1]);
        assert_eq!(at("gemini-4-argon", ARGON_DAY), [4.0, 20.0, 0.0, 0.2]);
    }

    #[test]
    fn a_price_that_never_changed_holds_at_every_moment() {
        for moment in [FAR_BEFORE, FLASH_DAY - 1, FLASH_DAY, FAR_AFTER] {
            assert_eq!(at("claude-sonnet-4-6", moment), [3.0, 15.0, 3.75, 0.3]);
        }
        assert_eq!(at("gemini-3.8-flash", FAR_BEFORE), [0.75, 3.75, 0.0, 0.075]);
        assert_eq!(at("gemini-3.8-flash", FAR_AFTER), [1.5, 7.5, 0.0, 0.15]);
        assert_eq!(at("gemini-4-argon", FAR_BEFORE), [2.0, 10.0, 0.0, 0.1]);
        assert_eq!(at("gemini-4-argon", FAR_AFTER), [4.0, 20.0, 0.0, 0.2]);
    }

    #[test]
    fn a_models_dev_row_is_the_makers_when_it_states_a_price_the_table_dates() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        assert!(states_a_dated_price(flash, rates(1.5, 7.5)));
        assert!(states_a_dated_price(flash, rates(0.75, 3.75)));
        assert!(!states_a_dated_price(flash, rates(1.05, 5.25)));
        let plain = Table::get().direct("claude-sonnet-4-6").expect("row");
        assert!(!states_a_dated_price(plain, rates(3.0, 15.0)));
    }

    fn rates_with_cache(input: f64, output: f64, cache_write: f64, cache_read: f64) -> Rates {
        Rates {
            input_per_million: input,
            output_per_million: output,
            cache_creation_per_million: cache_write,
            cache_read_per_million: cache_read,
        }
    }

    #[test]
    fn an_outside_row_is_the_makers_only_when_every_rate_it_states_agrees_with_one_price() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        assert!(
            states_a_dated_price(flash, rates_with_cache(1.5, 7.5, 0.0, 0.15)),
            "google's row states January's price in input, output and cache read"
        );
        assert!(
            !states_a_dated_price(flash, rates_with_cache(0.75, 3.75, 0.0, 0.15)),
            "vivgrid states December's input and output beside January's cache read, so it is a reseller's"
        );
        assert!(
            states_a_dated_price(flash, rates(1.5, 7.5)),
            "a row that leaves the cache rates out is decided by what it states"
        );
    }

    #[test]
    fn every_dated_entry_in_the_file_is_in_its_row() {
        let data: Value = serde_json::from_str(DATA).expect("the generated file parses");
        let registry = data["registry"].as_object().expect("the registry");
        let mut dated = 0;
        for (key, value) in registry {
            let row = Table::get().direct(key).expect("every row is in the table");
            let entries = value
                .get("ratesFrom")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let later = row.price.later();
            assert_eq!(later.len(), entries.len(), "{key}");
            for (index, entry) in entries.iter().enumerate() {
                let from = entry["from"]
                    .as_str()
                    .and_then(aac_num::ecma::parse_instant)
                    .expect("a stated moment");
                assert_eq!(later[index].0, from, "{key}");
                assert_eq!(later[index].1, stated_rates(entry), "{key}");
                dated += 1;
            }
        }
        assert_eq!(dated, 3, "the table dates three prices, each one moment");
    }

    #[test]
    fn the_dated_rows_carry_their_moments_in_order() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        assert_eq!(flash.price.first().input_per_million, 0.75);
        let later = flash.price.later();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].0, FLASH_DAY);
        assert_eq!(later[0].1.input_per_million, 1.5);
        assert_eq!(later[0].1.cache_read_per_million, 0.15);
        let plain = Table::get().direct("claude-sonnet-4-6").expect("row");
        assert!(!plain.price.changed());
    }
}
