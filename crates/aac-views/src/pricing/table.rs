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
