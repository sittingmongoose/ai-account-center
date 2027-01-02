//! Rate resolution (`model-pricing.ts`) and the Analytics pricing wrapper
//! (`account-analytics-pricing.ts`): the CCS static table, the models.dev cache and the
//! unknown-model fallback, in that order, with the service-tier overlay. The [`Resolver`] mirrors
//! the TS module surface (`getModelPricingWithSource`, `defaultAccountAnalyticsPricing`, the
//! memoised variant and the `model\0route` facts table lane D's owned read consumes).
use std::collections::HashMap;
use std::path::Path;

use aac_num::holds::Holds;
use serde_json::{Map, Value};

use super::models_dev::{
    CachedRegistry, RegistryCache, resolve_provider_model, resolve_unambiguous_model,
};
use super::table::Table;

/// `PricingRates`: USD per million tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    /// `inputPerMillion`.
    pub input_per_million: f64,
    /// `outputPerMillion`.
    pub output_per_million: f64,
    /// `cacheCreationPerMillion`.
    pub cache_creation_per_million: f64,
    /// `cacheReadPerMillion`.
    pub cache_read_per_million: f64,
}

impl Rates {
    fn all_zero(&self) -> bool {
        [
            self.input_per_million,
            self.output_per_million,
            self.cache_creation_per_million,
            self.cache_read_per_million,
        ]
        .iter()
        .all(|rate| *rate == 0.0)
    }
}

pub(crate) type Price = Holds<Rates>;

/// `ModelPricing`: rates plus the optional per-service-tier overrides.
#[derive(Clone, Debug)]
pub struct Pricing {
    pub(crate) price: Price,
    /// `serviceTiers`, in table order.
    pub service_tiers: Option<Vec<(String, Rates)>>,
}

impl Pricing {
    /// The price itself: the endless rate, then each later one with the moment it holds from.
    pub fn holdings(&self) -> &Holds<Rates> {
        &self.price
    }

    /// The four rates of each segment, as input, output, cache creation and cache read.
    pub fn holdings_of_four(&self) -> Holds<[f64; 4]> {
        self.price.clone().map(|rates| {
            [
                rates.input_per_million,
                rates.output_per_million,
                rates.cache_creation_per_million,
                rates.cache_read_per_million,
            ]
        })
    }
}

fn later_rates_value(price: &Price) -> Value {
    Value::Array(
        price
            .later()
            .iter()
            .map(|(from, rates)| match rates_value(rates) {
                Value::Object(mut row) => {
                    row.insert("at".into(), Value::Number(serde_json::Number::from(*from)));
                    Value::Object(row)
                }
                _ => unreachable!("rates_value builds an object"),
            })
            .collect(),
    )
}

/// Which table supplied the rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The CCS static table.
    Builtin,
    /// The models.dev cache.
    ModelsDev,
    /// `UNKNOWN_MODEL_PRICING`.
    Fallback,
}

impl Source {
    /// The `source` field's text.
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::Builtin => "builtin",
            Source::ModelsDev => "models-dev",
            Source::Fallback => "fallback",
        }
    }
}

/// `ModelPricingResolution` (`getModelPricingWithSource`).
#[derive(Clone, Debug)]
pub struct Resolution {
    /// The resolved pricing (with the service tier applied).
    pub pricing: Pricing,
    /// Where the rates came from.
    pub source: Source,
}

/// `AccountAnalyticsModelRates` (`defaultAccountAnalyticsPricing`).
#[derive(Clone, Debug, PartialEq)]
pub struct AnalyticsRates {
    /// `inputPerMillion`.
    pub input_per_million: f64,
    /// `outputPerMillion`.
    pub output_per_million: f64,
    /// `cacheCreationPerMillion`.
    pub cache_creation_per_million: f64,
    /// `cacheReadPerMillion`.
    pub cache_read_per_million: f64,
    /// `source`.
    pub source: String,
}

fn number(x: f64) -> Value {
    serde_json::Number::from_f64(x)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn rates_value(rates: &Rates) -> Value {
    let mut value = Map::new();
    value.insert("inputPerMillion".into(), number(rates.input_per_million));
    value.insert("outputPerMillion".into(), number(rates.output_per_million));
    value.insert(
        "cacheCreationPerMillion".into(),
        number(rates.cache_creation_per_million),
    );
    value.insert(
        "cacheReadPerMillion".into(),
        number(rates.cache_read_per_million),
    );
    Value::Object(value)
}

impl Pricing {
    /// The pricing object in the field order the TS table writes.
    pub fn to_value(&self, at_ms: i64) -> Value {
        let mut value = match rates_value(&self.price.at(at_ms)) {
            Value::Object(value) => value,
            _ => unreachable!("rates_value builds an object"),
        };
        if let Some(tiers) = &self.service_tiers {
            let mut map = Map::new();
            for (name, rates) in tiers {
                map.insert(name.clone(), rates_value(rates));
            }
            value.insert("serviceTiers".into(), Value::Object(map));
        }
        Value::Object(value)
    }
}

impl Resolution {
    /// `{pricing, source}` as `getModelPricingWithSource` returns it.
    pub fn to_value(&self, at_ms: i64) -> Value {
        let mut value = Map::new();
        value.insert("pricing".into(), self.pricing.to_value(at_ms));
        value.insert(
            "source".into(),
            Value::String(self.source.as_str().to_owned()),
        );
        Value::Object(value)
    }
}

impl AnalyticsRates {
    fn of(price: &Price, source: Source, at_ms: i64) -> Option<AnalyticsRates> {
        AnalyticsRates::of_rates(price.at(at_ms), source)
    }

    fn of_rates(rates: Rates, source: Source) -> Option<AnalyticsRates> {
        let row = AnalyticsRates {
            input_per_million: rates.input_per_million,
            output_per_million: rates.output_per_million,
            cache_creation_per_million: rates.cache_creation_per_million,
            cache_read_per_million: rates.cache_read_per_million,
            source: source.as_str().to_owned(),
        };
        [
            row.input_per_million,
            row.output_per_million,
            row.cache_creation_per_million,
            row.cache_read_per_million,
        ]
        .iter()
        .all(|rate| rate.is_finite() && *rate >= 0.0)
        .then_some(row)
    }

    /// The 5-field row `defaultAccountAnalyticsPricing` returns.
    pub fn to_value(&self) -> Value {
        let mut value = Map::new();
        value.insert("inputPerMillion".into(), number(self.input_per_million));
        value.insert("outputPerMillion".into(), number(self.output_per_million));
        value.insert(
            "cacheCreationPerMillion".into(),
            number(self.cache_creation_per_million),
        );
        value.insert(
            "cacheReadPerMillion".into(),
            number(self.cache_read_per_million),
        );
        value.insert("source".into(), Value::String(self.source.clone()));
        Value::Object(value)
    }
}

fn unknown_model_pricing() -> Pricing {
    Pricing {
        price: Price::one(Rates {
            input_per_million: 3.0,
            output_per_million: 15.0,
            cache_creation_per_million: 3.75,
            cache_read_per_million: 0.3,
        }),
        service_tiers: None,
    }
}

/// `stripProviderPrefix` (`model-pricing.ts`): everything after the first `/`.
pub fn strip_provider_prefix(model: &str) -> String {
    let trimmed = model.trim();
    match trimmed.find('/') {
        Some(index) if index > 0 => trimmed[index + 1..].to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// `normalizeModelName`: the provider prefix stripped and lowercased.
pub fn normalize_model_name(model: &str) -> String {
    strip_provider_prefix(model).to_lowercase()
}

fn remove_date_segments(text: &str, require_thinking: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let matched = bytes[i] == b'-'
            && i + 9 <= bytes.len()
            && bytes[i + 1..i + 9].iter().all(u8::is_ascii_digit)
            && {
                let after = i + 9;
                if require_thinking {
                    text[after..].starts_with("-thinking")
                        && (after + "-thinking".len() == bytes.len()
                            || bytes[after + "-thinking".len()] == b':')
                } else {
                    after == bytes.len() || bytes[after] == b':'
                }
            };
        if matched {
            i += 9;
            continue;
        }
        let piece = text[i..].chars().next().expect("index at a char boundary");
        out.push(piece);
        i += piece.len_utf8();
    }
    out
}

/// `stripClaudeDateSuffix` / `stripDateSuffix`: drop `-\d{8}` before `-thinking`, the end or a
/// `:` (Claude session ids can carry the date before a `-thinking` segment). Claude ids only —
/// other families keep their date-like segments.
pub fn strip_claude_date_suffix(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_owned();
    }
    remove_date_segments(&remove_date_segments(model, true), false)
}

const EFFORT_SUFFIXES: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// `stripEffortSuffix`: drop a trailing `-(low|medium|high|xhigh|max)` reasoning-effort segment
/// (Claude ids only; effort is a request setting, not a price).
pub fn strip_effort_suffix(model: &str) -> String {
    if !model.starts_with("claude-") {
        return model.to_owned();
    }
    let bytes = model.as_bytes();
    let mut out = String::with_capacity(model.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = None;
        if bytes[i] == b'-' {
            for effort in EFFORT_SUFFIXES {
                let end = i + 1 + effort.len();
                if end <= bytes.len()
                    && &bytes[i + 1..end] == effort.as_bytes()
                    && (end == bytes.len()
                        || bytes[end] == b':'
                        || (bytes[end..].starts_with(b"-thinking")
                            && (end + "-thinking".len() == bytes.len()
                                || bytes[end + "-thinking".len()] == b':')))
                {
                    matched = Some(end);
                    break;
                }
            }
        }
        if let Some(end) = matched {
            i = end;
            continue;
        }
        let piece = model[i..].chars().next().expect("index at a char boundary");
        out.push(piece);
        i += piece.len_utf8();
    }
    out
}

/// `getLookupCandidates` (`model-pricing.ts`): normalized, base-before-`:`, then their
/// date-stripped and effort-stripped variants, first occurrence kept.
pub fn lookup_candidates(model: &str) -> Vec<String> {
    let normalized = normalize_model_name(model);
    let base = normalized.split(':').next().unwrap_or_default().to_owned();
    let mut candidates = vec![normalized.clone()];
    if base != normalized {
        candidates.push(base.clone());
    }
    for value in [normalized, base] {
        let date_stripped = strip_claude_date_suffix(&value);
        for variant in [date_stripped.clone(), strip_effort_suffix(&date_stripped)] {
            if !candidates.contains(&variant) {
                candidates.push(variant);
            }
        }
    }
    candidates
}

/// `normalizeId` (`pricing-resolver.ts`): trimmed and lowercased.
pub fn normalize_id(value: &str) -> String {
    value.trim().to_lowercase()
}

fn has_provider_context(model: &str, provider: Option<&str>) -> bool {
    provider.is_some_and(|p| !p.is_empty()) || model.trim().find('/').is_some_and(|index| index > 0)
}

fn direct_or_alias_pricing(table: &Table, model: &str) -> Option<Pricing> {
    if let Some(direct) = table.direct(model) {
        return Some(direct.clone());
    }
    for candidate in lookup_candidates(model) {
        if let Some(pricing) = table.normalized(&candidate) {
            return Some(pricing.clone());
        }
        if let Some(alias) = table.alias(&candidate)
            && let Some(pricing) = table.normalized(alias)
        {
            return Some(pricing.clone());
        }
    }
    None
}

fn ccs_static_pricing(table: &Table, model: &str) -> Option<Pricing> {
    if let Some(pricing) = direct_or_alias_pricing(table, model) {
        return Some(pricing);
    }
    let providerless = strip_provider_prefix(model);
    if providerless != model.trim() {
        return direct_or_alias_pricing(table, &providerless);
    }
    None
}

fn ccs_policy_override_pricing(table: &Table, model: &str) -> Option<Pricing> {
    let providerless = strip_provider_prefix(model);
    let normalized = normalize_model_name(&providerless);
    for candidate in lookup_candidates(&providerless) {
        if let Some(alias) = table.alias(&candidate)
            && let Some(pricing) = table.normalized(alias)
        {
            return Some(pricing.clone());
        }
        if candidate != normalized
            && let Some(pricing) = table.normalized(&candidate)
        {
            return Some(pricing.clone());
        }
    }
    None
}

fn apply_service_tier(pricing: Pricing, tier: Option<&str>) -> Pricing {
    let Some(tier) = tier.filter(|tier| !tier.is_empty()) else {
        return pricing;
    };
    match pricing.service_tiers.as_ref().and_then(|tiers| {
        tiers
            .iter()
            .find(|(name, _)| name == tier)
            .map(|(_, rates)| *rates)
    }) {
        Some(rates) => Pricing {
            price: Price::one(rates),
            service_tiers: pricing.service_tiers,
        },
        None => pricing,
    }
}

struct ModelsDevMatch {
    rates: Rates,
}

fn models_dev_resolution(table: &Table, model: &str, dev: Rates) -> Resolution {
    if let Some(row) = ccs_static_pricing(table, model)
        && super::table::states_a_dated_price(&row, dev)
    {
        return Resolution {
            pricing: row,
            source: Source::Builtin,
        };
    }
    Resolution {
        pricing: Pricing {
            price: Price::one(dev),
            service_tiers: None,
        },
        source: Source::ModelsDev,
    }
}

/// The TS module surface over one cache file: every lookup reads the cache (memoised on the
/// file's identity) exactly as `getCachedModelsDevRegistry` does.
pub struct Resolver {
    cache: RegistryCache,
    analytics_memo: HashMap<String, (Price, Source)>,
}

impl Resolver {
    /// A resolver over `<ccs_dir>/models-dev-registry-cache.json`.
    pub fn new(ccs_dir: &Path) -> Self {
        Resolver::over(super::models_dev::cache_path(ccs_dir))
    }

    /// A resolver over one cache file path.
    pub fn over(path: impl Into<std::path::PathBuf>) -> Self {
        Resolver {
            cache: RegistryCache::new(path.into()),
            analytics_memo: HashMap::new(),
        }
    }

    /// The bound cache (for refresh/clear/identity).
    pub fn cache(&mut self) -> &mut RegistryCache {
        &mut self.cache
    }

    fn cached(&mut self) -> Option<&CachedRegistry> {
        self.cache.read(true, 0.0)
    }

    fn resolve_models_dev(
        &mut self,
        model: &str,
        provider: Option<&str>,
    ) -> Option<ModelsDevMatch> {
        let (prefixed_provider, model_id) = super::models_dev::split_provider_prefix(model);
        let provider = provider.or(prefixed_provider.as_deref());
        let cached = self.cached()?;
        let found = match provider {
            Some(provider) => resolve_provider_model(cached, provider, &model_id),
            None => resolve_unambiguous_model(cached, &model_id),
        };
        found.map(|(_, _, rates)| ModelsDevMatch { rates })
    }

    fn resolve_base_pricing(&mut self, model: &str, provider: Option<&str>) -> Resolution {
        let table = Table::get();
        if has_provider_context(model, provider) {
            if let Some(pricing) = ccs_policy_override_pricing(table, model) {
                return Resolution {
                    pricing,
                    source: Source::Builtin,
                };
            }
            if let Some(found) = self.resolve_models_dev(model, provider)
                && (!found.rates.all_zero()
                    || ccs_static_pricing(table, model)
                        .is_none_or(|maker| maker.price.first().all_zero()))
            {
                return models_dev_resolution(table, model, found.rates);
            }
        }
        if let Some(pricing) = ccs_static_pricing(table, model) {
            return Resolution {
                pricing,
                source: Source::Builtin,
            };
        }
        if let Some(found) = self.resolve_models_dev(model, provider) {
            return models_dev_resolution(table, model, found.rates);
        }
        for candidate in lookup_candidates(model) {
            for (key, pricing) in table.normalized_entries() {
                if candidate.ends_with(key.as_str()) {
                    return Resolution {
                        pricing: pricing.clone(),
                        source: Source::Builtin,
                    };
                }
            }
        }
        Resolution {
            pricing: unknown_model_pricing(),
            source: Source::Fallback,
        }
    }

    /// `getModelPricingWithSource`.
    pub fn get_model_pricing_with_source(
        &mut self,
        model: &str,
        provider: Option<&str>,
        service_tier: Option<&str>,
    ) -> Resolution {
        let resolved = self.resolve_base_pricing(model, provider);
        Resolution {
            pricing: apply_service_tier(resolved.pricing, service_tier),
            source: resolved.source,
        }
    }

    /// `defaultAccountAnalyticsPricing`: the rates plus their source, or `None` unless all four
    /// are finite and non-negative.
    pub fn default_account_analytics_pricing(
        &mut self,
        model: &str,
        provider: Option<&str>,
        at: i64,
    ) -> Option<AnalyticsRates> {
        let resolution = self.get_model_pricing_with_source(model, provider, None);
        AnalyticsRates::of(&resolution.pricing.price, resolution.source, at)
    }

    /// `memoiseAccountAnalyticsPricing(defaultAccountAnalyticsPricing)`: per `provider\0model`
    /// memoisation, cleared whole at 4096 entries, returning a fresh copy like the TS spread.
    pub fn memoised_default_account_analytics_pricing(
        &mut self,
        model: &str,
        provider: Option<&str>,
        at: i64,
    ) -> Option<AnalyticsRates> {
        let key = format!("{}\0{model}", provider.unwrap_or(""));
        let found = match self.analytics_memo.get(&key).cloned() {
            Some(found) => found,
            None => {
                if self.analytics_memo.len() >= 4096 {
                    self.analytics_memo.clear();
                }
                let found = self.get_model_pricing_with_source(model, provider, None);
                let entry = (found.pricing.price, found.source);
                self.analytics_memo.insert(key, entry.clone());
                entry
            }
        };
        AnalyticsRates::of(&found.0, found.1, at)
    }

    /// The pricing facts table the owned Analytics read consumes: `model\0route` → the analytics
    /// rates row (or null), built over the store dictionary's models and routes the way
    /// `rust-analytics-owned-input.ts` forwards them today.
    pub fn facts_table(&mut self, models: &[String], routes: &[String]) -> Map<String, Value> {
        let mut table = Map::new();
        for model in models {
            for route in routes
                .iter()
                .map(|route| Some(route.as_str()))
                .chain(std::iter::once(None))
            {
                let key = format!("{model}\0{}", route.unwrap_or(""));
                let resolved = self.get_model_pricing_with_source(model, route, None);
                let price = &resolved.pricing.price;
                let every_rate_is_a_price = std::iter::once(price.first())
                    .chain(price.later().iter().map(|(_, rates)| *rates))
                    .all(|rates| AnalyticsRates::of_rates(rates, resolved.source).is_some());
                let mut value = match AnalyticsRates::of_rates(price.first(), resolved.source) {
                    Some(rates) if every_rate_is_a_price => rates.to_value(),
                    _ => {
                        table.insert(key, Value::Null);
                        continue;
                    }
                };
                if price.changed()
                    && let Value::Object(row) = &mut value
                {
                    row.insert("holdsFrom".into(), later_rates_value(price));
                }
                table.insert(key, value);
            }
        }
        table
    }

    /// `calculateCost`: the four token terms in the TS evaluation order.
    pub fn calculate_cost(
        &mut self,
        usage: &[f64; 4],
        model: &str,
        provider: Option<&str>,
        service_tier: Option<&str>,
        at: i64,
    ) -> f64 {
        let rates = self
            .get_model_pricing_with_source(model, provider, service_tier)
            .pricing
            .price
            .at(at);
        (usage[0] / 1_000_000.0) * rates.input_per_million
            + (usage[1] / 1_000_000.0) * rates.output_per_million
            + (usage[2] / 1_000_000.0) * rates.cache_creation_per_million
            + (usage[3] / 1_000_000.0) * rates.cache_read_per_million
    }

    /// `getKnownModels`: table ids then models.dev ids, first occurrence kept.
    pub fn get_known_models(&mut self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut models = Vec::new();
        for key in super::table::known_table_models() {
            if seen.insert(key.clone()) {
                models.push(key);
            }
        }
        if let Some(cached) = self.cached() {
            for id in super::models_dev::get_known_models_dev_models(cached) {
                if seen.insert(id.clone()) {
                    models.push(id);
                }
            }
        }
        models
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECEMBER: i64 = 1_797_724_800_000;

    fn cacheless() -> Resolver {
        let root = tempfile::tempdir().expect("tempdir");
        Resolver::over(root.path().join("no-cache.json"))
    }

    #[test]
    fn the_analytics_memo_repeats_answers_and_survives_the_cap() {
        let mut resolver = cacheless();
        let first =
            resolver.memoised_default_account_analytics_pricing("claude-opus-4-6", None, DECEMBER);
        let second =
            resolver.memoised_default_account_analytics_pricing("claude-opus-4-6", None, DECEMBER);
        assert_eq!(first, second);
        assert!(first.is_some());
        for i in 0..5000 {
            resolver.memoised_default_account_analytics_pricing(
                &format!("model-{i}"),
                None,
                DECEMBER,
            );
        }
        let again =
            resolver.memoised_default_account_analytics_pricing("claude-opus-4-6", None, DECEMBER);
        assert_eq!(again, first);
    }

    #[test]
    fn provider_context_gates_the_policy_and_models_dev_paths() {
        let mut resolver = cacheless();
        assert_eq!(
            resolver
                .get_model_pricing_with_source("claude-sonnet-4-5", None, None)
                .source,
            Source::Builtin
        );
        assert_eq!(
            resolver
                .get_model_pricing_with_source("claude-sonnet-4-5", Some(""), None)
                .source,
            Source::Builtin
        );
        assert_eq!(
            resolver
                .get_model_pricing_with_source("anthropic/claude-sonnet-4-5", None, None)
                .source,
            Source::Builtin
        );
    }

    #[test]
    fn the_candidates_strip_only_claude_date_and_effort_segments() {
        assert_eq!(
            strip_claude_date_suffix("claude-opus-4-6-20260101-thinking"),
            "claude-opus-4-6-thinking"
        );
        assert_eq!(
            strip_claude_date_suffix("claude-opus-4-6-20260101:session"),
            "claude-opus-4-6:session"
        );
        assert_eq!(
            strip_claude_date_suffix("claude-opus-4-6-20260101"),
            "claude-opus-4-6"
        );
        assert_eq!(
            strip_claude_date_suffix("minimax-m2-20260101"),
            "minimax-m2-20260101"
        );
        assert_eq!(
            strip_claude_date_suffix("claude-20260101-x"),
            "claude-20260101-x"
        );
        assert_eq!(strip_effort_suffix("claude-opus-5-high"), "claude-opus-5");
        assert_eq!(
            strip_effort_suffix("claude-opus-4-6-medium-thinking"),
            "claude-opus-4-6-thinking"
        );
        assert_eq!(
            strip_effort_suffix("claude-opus-5-thinking-high"),
            "claude-opus-5-thinking"
        );
        assert_eq!(
            strip_effort_suffix("gemini-3-pro-high"),
            "gemini-3-pro-high"
        );
        assert_eq!(
            strip_effort_suffix("claude-opus-5-maximum"),
            "claude-opus-5-maximum"
        );
        assert_eq!(strip_effort_suffix("claude-opus-5-max:"), "claude-opus-5:");
    }

    const PRICED_MODELS: [(&str, Option<&str>, [f64; 4]); 27] = [
        ("gemini-4-neon", None, [3.0, 15.0, 0.0, 0.15]),
        ("gemini-4-hydrogen", None, [1.5, 7.5, 0.0, 0.075]),
        ("gemini-4-argon-a", None, [4.0, 20.0, 0.0, 0.2]),
        ("gemini-4-argon-high", None, [4.0, 20.0, 0.0, 0.2]),
        ("gemini-4-argon-trial", None, [4.0, 20.0, 0.0, 0.2]),
        ("gemini-3.8-flash-n", None, [0.75, 3.75, 0.0, 0.075]),
        ("muse-spark-1.3", None, [1.25, 4.25, 0.0, 0.15]),
        ("muse-ember-1.1", None, [0.07, 0.35, 0.0, 0.002]),
        (
            "qwen4-max-preview",
            Some("alibaba-token-plan"),
            [1.5, 4.5, 1.875, 0.075],
        ),
        ("swe-2-1-max", None, [0.5, 2.5, 0.0, 0.05]),
        ("swe-2-1-high", None, [0.5, 2.5, 0.0, 0.05]),
        (
            "GLM-5.4",
            Some("account:zai-individual-coding-plan"),
            [1.4, 4.4, 0.0, 0.26],
        ),
        ("grok-4.7", None, [2.0, 6.0, 0.0, 0.5]),
        ("grok-4.6", None, [2.0, 6.0, 0.0, 0.5]),
        ("mistral-large-4-0", Some("mistral"), [0.7, 2.1, 0.0, 0.07]),
        ("gpt-6.3-astra", None, [8.0, 40.0, 10.0, 0.4]),
        ("gemini-4-argon", None, [4.0, 20.0, 0.0, 0.2]),
        (
            "qwen4-max",
            Some("alibaba-token-plan"),
            [1.5, 4.5, 1.875, 0.075],
        ),
        ("muse-wonder-1.0", None, [4.0, 20.0, 0.0, 0.2]),
        ("gpt-6-astra", None, [10.0, 50.0, 12.5, 1.0]),
        ("gpt-6.2-astra", None, [8.0, 40.0, 10.0, 0.4]),
        ("gpt-6.1-sol", None, [2.0, 10.0, 2.5, 0.1]),
        ("gpt-6.2-sol", None, [2.0, 10.0, 2.5, 0.1]),
        ("gpt-6.1-terra", None, [1.0, 5.0, 1.25, 0.05]),
        ("gpt-6-luna", None, [0.1, 0.5, 0.125, 0.01]),
        ("deepseek-v4.1-flash", None, [0.15, 0.6, 0.0, 0.003]),
        ("kimi-k3.1-pro", None, [2.0, 10.0, 2.0, 0.2]),
    ];

    fn wrong_prices(
        resolver: &mut Resolver,
        cases: &[(&str, Option<&str>, [f64; 4])],
    ) -> Vec<String> {
        cases
            .iter()
            .filter_map(|(model, route, expected)| {
                let found = resolver.get_model_pricing_with_source(model, *route, None);
                let rates = found.pricing.price.at(DECEMBER);
                let got = [
                    rates.input_per_million,
                    rates.output_per_million,
                    rates.cache_creation_per_million,
                    rates.cache_read_per_million,
                ];
                (got != *expected)
                    .then(|| format!("{model} {route:?}: {got:?} from {:?}", found.source))
            })
            .collect()
    }

    #[test]
    fn every_listed_model_gets_its_makers_price() {
        assert_eq!(
            wrong_prices(&mut cacheless(), &PRICED_MODELS),
            Vec::<String>::new()
        );
    }

    fn over_listed_rows(rows: &[(&str, &[&str], f64)]) -> (tempfile::TempDir, Resolver) {
        let providers: Map<String, Value> = rows
            .iter()
            .map(|(provider, ids, price)| {
                let models: Map<String, Value> = ids
                    .iter()
                    .map(|id| {
                        let id = id.to_lowercase();
                        let cost = serde_json::json!({ "input": price, "output": price });
                        let model = serde_json::json!({ "id": id, "cost": cost });
                        (id, model)
                    })
                    .collect();
                (
                    (*provider).to_owned(),
                    serde_json::json!({ "models": models }),
                )
            })
            .collect();
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("cache.json");
        RegistryCache::new(file.clone()).write(&providers, 0.0);
        (root, Resolver::over(file))
    }

    #[test]
    fn resellers_and_free_plan_rows_do_not_displace_the_makers_price() {
        let ids: Vec<&str> = PRICED_MODELS.iter().map(|(model, ..)| *model).collect();
        let (_root, mut resolver) = over_listed_rows(&[
            ("reseller-one", &ids, 11.0),
            ("reseller-two", &ids, 13.0),
            (
                "alibaba-token-plan",
                &["qwen4-max", "qwen4-max-preview"],
                0.0,
            ),
            ("zai-coding-plan", &["glm-5.4"], 0.0),
        ]);
        assert_eq!(
            wrong_prices(&mut resolver, &PRICED_MODELS),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_plan_row_at_zero_gives_way_to_the_makers_price() {
        let (_root, mut resolver) = over_listed_rows(&[
            (
                "alibaba-token-plan",
                &["qwen4-max", "deepseek-v4.1-flash"],
                0.0,
            ),
            ("zai-coding-plan", &["glm-5.3", "glm-5.4"], 0.0),
        ]);
        assert_eq!(
            wrong_prices(
                &mut resolver,
                &[
                    ("glm-5.3", Some("zai-coding-plan"), [1.4, 4.4, 0.0, 0.26]),
                    ("glm-5.4", Some("zai-coding-plan"), [1.4, 4.4, 0.0, 0.26]),
                    (
                        "qwen4-max",
                        Some("alibaba-token-plan"),
                        [1.5, 4.5, 1.875, 0.075]
                    ),
                    (
                        "alibaba-token-plan/deepseek-v4.1-flash",
                        None,
                        [0.15, 0.6, 0.0, 0.003]
                    ),
                ]
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_free_row_stays_free_when_no_makers_price_is_known() {
        let (_root, mut resolver) = over_listed_rows(&[
            (
                "zai-coding-plan",
                &["a-free-model-nobody-sells", "union-alpha"],
                0.0,
            ),
            ("opencode-go", &["hungerg-free"], 0.0),
        ]);
        for (model, provider) in [
            ("a-free-model-nobody-sells", "zai-coding-plan"),
            ("union-alpha", "zai-coding-plan"),
            ("hungerg-free", "opencode-go"),
        ] {
            let found = resolver.get_model_pricing_with_source(model, Some(provider), None);
            assert!(found.pricing.price.first().all_zero(), "{model}: {found:?}");
            assert_eq!(found.source, Source::ModelsDev, "{model}");
        }
    }

    #[test]
    fn a_plan_provider_with_a_price_of_its_own_keeps_it() {
        let (_root, mut resolver) = over_listed_rows(&[("zai-coding-plan", &["glm-5.3"], 0.5)]);
        assert_eq!(
            wrong_prices(
                &mut resolver,
                &[("glm-5.3", Some("zai-coding-plan"), [0.5, 0.5, 0.0, 0.0])]
            ),
            Vec::<String>::new()
        );
    }

    const FLASH_DAY: i64 = 1_798_790_400_000;
    const LAST_OLD_HOUR: i64 = 1_798_786_800_000;
    const SWE_DAY: i64 = 1_801_382_400_000;
    const ARGON_DAY: i64 = 1_796_112_000_000;

    fn named(rates: Rates) -> [f64; 4] {
        [
            rates.input_per_million,
            rates.output_per_million,
            rates.cache_creation_per_million,
            rates.cache_read_per_million,
        ]
    }

    #[test]
    fn the_same_tokens_cost_the_price_of_their_hour() {
        let mut resolver = cacheless();
        let million = [1_000_000.0, 1_000_000.0, 0.0, 1_000_000.0];
        let old = resolver.calculate_cost(&million, "gemini-3.8-flash", None, None, LAST_OLD_HOUR);
        let new = resolver.calculate_cost(&million, "gemini-3.8-flash", None, None, FLASH_DAY);
        assert!((old - (0.75 + 3.75 + 0.075)).abs() < 1e-9, "{old}");
        assert!((new - (1.5 + 7.5 + 0.15)).abs() < 1e-9, "{new}");
        let swe_old =
            resolver.calculate_cost(&million, "swe-2-1-max", None, None, SWE_DAY - 3_600_000);
        let swe_new = resolver.calculate_cost(&million, "swe-2-1-max", None, None, SWE_DAY);
        assert!((swe_old - (0.5 + 2.5 + 0.05)).abs() < 1e-9, "{swe_old}");
        assert!((swe_new - (2.0 + 10.0 + 0.2)).abs() < 1e-9, "{swe_new}");
    }

    #[test]
    fn a_memoised_answer_does_not_cross_a_change() {
        let mut resolver = cacheless();
        let january = resolver
            .memoised_default_account_analytics_pricing("gemini-3.8-flash", None, FLASH_DAY)
            .expect("a January price");
        let december = resolver
            .memoised_default_account_analytics_pricing("gemini-3.8-flash", None, LAST_OLD_HOUR)
            .expect("a December price");
        assert_eq!(january.input_per_million, 1.5);
        assert_eq!(december.input_per_million, 0.75);
        let again = resolver
            .memoised_default_account_analytics_pricing("gemini-3.8-flash", None, FLASH_DAY)
            .expect("the January price again");
        assert_eq!(again, january);
    }

    #[test]
    fn the_filed_facts_carry_every_price_an_hour_can_need() {
        let mut resolver = cacheless();
        let models = vec![
            "gemini-3.8-flash".to_owned(),
            "claude-sonnet-4-6".to_owned(),
        ];
        let facts = resolver.facts_table(&models, &[]);
        let flash = &facts["gemini-3.8-flash\u{0}"];
        assert_eq!(flash["inputPerMillion"], 0.75);
        let segments = flash["holdsFrom"].as_array().expect("the row's segments");
        assert_eq!(segments.len(), 1);
        assert_eq!(flash["inputPerMillion"], 0.75);
        assert_eq!(segments[0]["at"].as_i64(), Some(FLASH_DAY));
        assert_eq!(segments[0]["inputPerMillion"], 1.5);
        let plain = &facts["claude-sonnet-4-6\u{0}"];
        assert!(plain.get("holdsFrom").is_none());
    }

    #[test]
    fn a_rate_that_is_not_a_price_costs_only_its_own_row() {
        let (_root, mut resolver) = over_priced_rows(&[(
            "a-reseller",
            &[("a-good-model", 1.0, 2.0), ("a-bad-model", -1.0, 2.0)],
        )]);
        let models = vec!["a-good-model".to_owned(), "a-bad-model".to_owned()];
        let facts = resolver.facts_table(&models, &["a-reseller".to_owned()]);
        assert!(
            facts["a-bad-model\u{0}a-reseller"].is_null(),
            "a rate below zero is filed as no price"
        );
        assert_eq!(facts["a-good-model\u{0}a-reseller"]["inputPerMillion"], 1.0);
        assert!(
            crate::analytics_activity::Pricing::decode(Some(&Value::Object(facts))).is_ok(),
            "one bad rate does not refuse the whole table"
        );
    }

    #[test]
    fn a_rate_of_zero_is_still_a_price() {
        let (_root, mut resolver) =
            over_priced_rows(&[("a-reseller", &[("a-free-model", 0.0, 0.0)])]);
        let facts = resolver.facts_table(&["a-free-model".to_owned()], &["a-reseller".to_owned()]);
        let row = &facts["a-free-model\u{0}a-reseller"];
        assert_eq!(row["inputPerMillion"], 0.0);
        assert_eq!(row["outputPerMillion"], 0.0);
        assert_eq!(row["source"], "models-dev");
    }

    #[test]
    fn an_alias_reads_the_price_of_the_hour() {
        let mut resolver = cacheless();
        for (model, before, after) in [
            (
                "gemini-3.8-flash-n",
                [0.75, 3.75, 0.0, 0.075],
                [1.5, 7.5, 0.0, 0.15],
            ),
            (
                "gemini-4-argon-a",
                [2.0, 10.0, 0.0, 0.1],
                [4.0, 20.0, 0.0, 0.2],
            ),
            ("swe-2-1-max", [0.5, 2.5, 0.0, 0.05], [2.0, 10.0, 0.0, 0.2]),
        ] {
            let moment = if model.starts_with("gemini-4") {
                ARGON_DAY
            } else if model.starts_with("swe") {
                SWE_DAY
            } else {
                FLASH_DAY
            };
            let old = resolver
                .get_model_pricing_with_source(model, None, None)
                .pricing
                .price
                .at(moment - 3_600_000);
            let new = resolver
                .get_model_pricing_with_source(model, None, None)
                .pricing
                .price
                .at(moment);
            assert_eq!(named(old), before, "{model} before");
            assert_eq!(named(new), after, "{model} after");
        }
    }

    type DevRow<'a> = (&'a str, &'a [(&'a str, f64, f64)]);

    fn over_priced_rows(rows: &[DevRow<'_>]) -> (tempfile::TempDir, Resolver) {
        let providers: Map<String, Value> = rows
            .iter()
            .map(|(provider, models)| {
                let models: Map<String, Value> = models
                    .iter()
                    .map(|(id, input, output)| {
                        let id = id.to_lowercase();
                        let cost = serde_json::json!({ "input": input, "output": output });
                        let model = serde_json::json!({ "id": id, "cost": cost });
                        (id, model)
                    })
                    .collect();
                (
                    (*provider).to_owned(),
                    serde_json::json!({ "models": models }),
                )
            })
            .collect();
        let root = tempfile::tempdir().expect("tempdir");
        let file = root.path().join("cache.json");
        RegistryCache::new(file.clone()).write(&providers, 0.0);
        (root, Resolver::over(file))
    }

    #[test]
    fn a_models_dev_row_that_states_a_price_the_table_dates_reads_the_table() {
        let (_root, mut resolver) = over_priced_rows(&[
            (
                "google",
                &[
                    ("gemini-3.8-flash", 1.5, 7.5),
                    ("gemini-4-argon", 4.0, 20.0),
                ],
            ),
            (
                "a-lagging-maker",
                &[
                    ("gemini-3.8-flash", 0.75, 3.75),
                    ("gemini-4-argon", 2.0, 10.0),
                ],
            ),
            (
                "a-reseller",
                &[("gemini-3.8-flash", 1.05, 5.25), ("gpt-5.5", 4.0, 20.0)],
            ),
        ]);
        for (route, moment, input) in [
            ("google", DECEMBER, 0.75),
            ("google", FLASH_DAY, 1.5),
            ("a-lagging-maker", DECEMBER, 0.75),
            ("a-lagging-maker", FLASH_DAY, 1.5),
            ("a-lagging-maker", FLASH_DAY + 90 * 86_400_000, 1.5),
        ] {
            let found =
                resolver.get_model_pricing_with_source("gemini-3.8-flash", Some(route), None);
            assert_eq!(
                found.pricing.price.at(moment).input_per_million,
                input,
                "{route} at {moment}"
            );
            assert_eq!(found.source, Source::Builtin, "{route}");
        }
        let november = DECEMBER - 21 * 86_400_000;
        for (route, moment, input) in [
            ("google", november, 2.0),
            ("google", DECEMBER, 4.0),
            ("a-lagging-maker", november, 2.0),
            ("a-lagging-maker", DECEMBER, 4.0),
        ] {
            let found = resolver.get_model_pricing_with_source("gemini-4-argon", Some(route), None);
            assert_eq!(
                found.pricing.price.at(moment).input_per_million,
                input,
                "{route} at {moment}"
            );
        }
        for moment in [DECEMBER, FLASH_DAY] {
            let reseller = resolver.get_model_pricing_with_source(
                "gemini-3.8-flash",
                Some("a-reseller"),
                None,
            );
            assert_eq!(reseller.pricing.price.at(moment).input_per_million, 1.05);
            assert_eq!(reseller.source, Source::ModelsDev);
            let undated =
                resolver.get_model_pricing_with_source("gpt-5.5", Some("a-reseller"), None);
            assert_eq!(undated.pricing.price.at(moment).input_per_million, 4.0);
            assert_eq!(undated.source, Source::ModelsDev);
        }
    }

    #[test]
    fn a_model_without_a_published_price_keeps_the_stand_in() {
        let mut resolver = cacheless();
        for model in [
            "muse-wonder-full-1.0",
            "gemini-4-neon-2",
            "swe-2-1-lightning",
            "grok-4.8",
            "a-model-nobody-lists",
        ] {
            let found = resolver.get_model_pricing_with_source(model, None, None);
            assert_eq!(found.source, Source::Fallback, "{model}");
        }
        assert_eq!(
            wrong_prices(
                &mut resolver,
                &[("muse-spark-1.3-contributor", None, [0.1, 0.2, 0.0, 0.002])]
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn nexus_and_opencode_go_deepseek_flash_keep_separate_prices() {
        let mut resolver = cacheless();
        assert_eq!(
            wrong_prices(
                &mut resolver,
                &[
                    (
                        "accounts/fireworks/routers/deepseek-v4p1-flash-1214-flex",
                        Some("nexus"),
                        [0.075, 0.6, 0.0, 0.0],
                    ),
                    (
                        "nexus/accounts/fireworks/routers/deepseek-v4p1-flash-1214-flex",
                        None,
                        [0.075, 0.6, 0.0, 0.0],
                    ),
                    (
                        "deepseek-v4p1-flash-1214-flex",
                        Some("nexus"),
                        [0.075, 0.6, 0.0, 0.0],
                    ),
                    (
                        "deepseek-v4.1-flash",
                        Some("opencode-go"),
                        [0.15, 0.6, 0.0, 0.003],
                    ),
                ]
            ),
            Vec::<String>::new()
        );
    }
}
