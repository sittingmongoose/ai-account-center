use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::resolver::{Pricing, Rates, normalize_model_name};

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

/// The price that holds at `at_ms` over a row's segments, in ascending order of their moments: a
/// segment holds from its moment until the next one, and the segment with no moment holds before
/// all of them.
pub fn holds_at(segments: &[(Option<i64>, Rates)], at_ms: i64) -> Rates {
    let none = Rates {
        input_per_million: 0.0,
        output_per_million: 0.0,
        cache_creation_per_million: 0.0,
        cache_read_per_million: 0.0,
    };
    let mut chosen = segments.first().map_or(none, |(_, rates)| *rates);
    for (from, rates) in segments {
        if from.is_none_or(|from| from <= at_ms) {
            chosen = *rates;
        }
    }
    chosen
}

/// The price that holds at `at_ms` when a models.dev row states the newest price of a table row
/// that carries dated prices: models.dev holds only the newest price, so a row whose input and
/// output are that price is it, and it holds from its moment; before it the earlier price holds.
/// A models.dev row with other numbers is a reseller's own price and is left alone.
pub fn dated_price_of(row: &Pricing, dev: Rates, at_ms: i64) -> Option<Rates> {
    let newest = (*row.segments.last()?).1;
    (row.segments.len() > 1
        && newest.input_per_million == dev.input_per_million
        && newest.output_per_million == dev.output_per_million)
        .then(|| row.rates_at(at_ms))
}

fn dated_rates(row: &Value) -> Vec<(i64, Rates)> {
    let mut dated: Vec<(i64, Rates)> = row
        .get("ratesFrom")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let from = entry
                        .get("from")
                        .and_then(Value::as_str)
                        .and_then(aac_num::ecma::parse_instant)?;
                    Some((from, rates_of(entry)?))
                })
                .collect()
        })
        .unwrap_or_default();
    dated.sort_by_key(|(from, _)| *from);
    dated
}

/// The parsed table. Entry parse failures (impossible for the generated file) are skipped the way
/// a TS reader would skip a malformed row, and the parity corpus catches any real drift.
pub struct Table {
    entries: Vec<(String, Pricing)>,
    normalized: Vec<(String, Pricing)>,
    aliases: Map<String, Value>,
}

fn parse_pricing(value: &Value) -> Option<Pricing> {
    let row = value.as_object()?;
    let service_tiers = row
        .get("serviceTiers")
        .and_then(Value::as_object)
        .map(|tiers| {
            tiers
                .iter()
                .filter_map(|(name, rates)| Some((name.clone(), rates_of(rates)?)))
                .collect::<Vec<(String, Rates)>>()
        });
    let base = rates_of(value)?;
    let mut segments = vec![(None, base)];
    segments.extend(
        dated_rates(value)
            .into_iter()
            .map(|(from, rates)| (Some(from), rates)),
    );
    let latest = segments.last().map_or(base, |(_, rates)| *rates);
    Some(Pricing {
        rates: latest,
        segments,
        service_tiers,
    })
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
            .filter_map(|(key, value)| parse_pricing(value).map(|pricing| (key.clone(), pricing)))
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

    /// The moments the table's three dated rows hold from: Pacific midnight of the day each maker
    /// names, written as instants.
    const FLASH_DAY: i64 = 1_798_790_400_000;
    const SWE_DAY: i64 = 1_801_382_400_000;
    const ARGON_DAY: i64 = 1_796_112_000_000;
    const FAR_BEFORE: i64 = 946_684_800_000;
    const FAR_AFTER: i64 = 4_102_444_800_000;

    fn at(name: &str, at_ms: i64) -> [f64; 4] {
        let row = Table::get().direct(name).expect("a table row");
        let rates = row.rates_at(at_ms);
        [
            rates.input_per_million,
            rates.output_per_million,
            rates.cache_creation_per_million,
            rates.cache_read_per_million,
        ]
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
    fn the_dated_rows_carry_their_segments_oldest_first() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        assert_eq!(flash.segments.len(), 2);
        assert_eq!(flash.segments[0].0, None);
        assert_eq!(flash.segments[0].1.input_per_million, 0.75);
        assert_eq!(flash.segments[1].0, Some(FLASH_DAY));
        assert_eq!(flash.segments[1].1.input_per_million, 1.5);
        assert_eq!(flash.rates.input_per_million, 1.5);
        let plain = Table::get().direct("claude-sonnet-4-6").expect("row");
        assert_eq!(plain.segments.len(), 1);
    }

    #[test]
    fn a_models_dev_row_is_dated_when_it_states_the_newest_price() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        let newest = Rates {
            input_per_million: 1.5,
            output_per_million: 7.5,
            cache_creation_per_million: 0.0,
            cache_read_per_million: 0.15,
        };
        assert_eq!(
            dated_price_of(&flash, newest, FLASH_DAY - 1).map(|rates| rates.input_per_million),
            Some(0.75)
        );
        assert_eq!(
            dated_price_of(&flash, newest, FLASH_DAY).map(|rates| rates.input_per_million),
            Some(1.5)
        );
    }

    #[test]
    fn a_models_dev_row_with_its_own_price_is_left_alone() {
        let flash = Table::get().direct("gemini-3.8-flash").expect("row");
        let reseller = Rates {
            input_per_million: 1.05,
            output_per_million: 5.25,
            cache_creation_per_million: 0.0,
            cache_read_per_million: 0.105,
        };
        assert!(dated_price_of(&flash, reseller, FLASH_DAY).is_none());
        let plain = Table::get().direct("claude-sonnet-4-6").expect("row");
        let newest = Rates {
            input_per_million: 1.5,
            output_per_million: 7.5,
            cache_creation_per_million: 0.0,
            cache_read_per_million: 0.15,
        };
        assert!(dated_price_of(&plain, newest, FLASH_DAY).is_none());
    }
}
