// Model rates for the Analytics per-type cost split. The registry and its aliases are the canonical table
// `crates/aac-views/src/pricing/data.json` (what the Rust pricing resolver prices with), read from the runtime
// through the page seam; `crates/aac-views/tests/` pins the table and `analytics-sources.test.mjs` pins the words
// this module prints for it.
//
// The backend logs one estimatedCostUsd per model; it never reports the cost of each token type. The page
// multiplies each model's token types by these rates and keeps the split only when the four parts add up to
// the logged estimate (reconcile below). A model that does not reconcile shows token shares and says so.
// Lookup order follows getModelPricing() for a model id without a provider prefix: the static table (exact,
// normalised, date-stripped, effort-stripped and aliased ids), then the models.dev rates CCS resolved for the logged models
// (MODELS_DEV below), then a known id that ends the model id, then the CCS fallback rate.

/**
 * USD per million tokens: [input, output, cache write, cache read], keyed by model id. The table and its
 * aliases are the canonical `crates/aac-views/src/pricing/data.json` (what the Rust pricing resolver reads),
 * read through the page seam and memoised: this file carries no rate of its own.
 */
import { pageTable } from './page-tables.mjs';

let tables;
/** Read in a function, memoised: a page module's body runs before the wasm instance is bound. */
function rateTables() {
  if (!tables) {
    const table = pageTable('modelRatesJson');
    const staticRates = Object.fromEntries(
      Object.entries(table.registry).map(([id, row]) => [
        id,
        [row.inputPerMillion, row.outputPerMillion, row.cacheCreationPerMillion, row.cacheReadPerMillion],
      ])
    );
    tables = {
      staticRates,
      aliases: { ...table.aliases },
      normalised: Object.fromEntries(Object.entries(staticRates).map(([key, rate]) => [normalise(key), rate])),
    };
  }
  return tables;
}

/** The canonical aliases, from the same table: `crates/aac-views/src/pricing/data.json`. */
const aliases = () => rateTables().aliases;

/** UNKNOWN_MODEL_PRICING: the rate CCS uses for a model it does not list. */
export const FALLBACK_RATES = [3, 15, 3.75, 0.3];

/**
 * The models.dev rates CCS resolved for the Codex models in the logs (resolveModelsDevPricing, base tier under
 * 272K context, ~/.ccs/models-dev-registry-cache.json fetched 2026-09-30), as recorded by the approved concept.
 * They are not in the static table; when the cache moves, reconcile() fails and the page shows token shares.
 */
export const MODELS_DEV = {
  'gpt-6-astra': [10, 50, 12.5, 1],
  'gpt-6-sol': [2, 10, 2.5, 0.2],
  'gpt-6.1-sol': [2, 10, 2.5, 0.1],
  'gpt-6-luna': [0.1, 0.5, 0.125, 0.01],
};

const stripProvider = model => { const t = model.trim(); const i = t.indexOf('/'); return i <= 0 ? t : t.slice(i + 1); };
const normalise = model => stripProvider(model).toLowerCase();
const stripDate = model => model.startsWith('claude-') ? model.replace(/-\d{8}(?=-thinking(?:$|:))/g, '').replace(/-\d{8}(?=$|:)/g, '') : model;
// a reasoning-effort suffix ("claude-opus-5-high") prices at its model's rates
const stripEffort = model => model.startsWith('claude-') ? model.replace(/-(?:low|medium|high|xhigh|max)(?=-thinking(?:$|:)|$|:)/g, '') : model;
function candidates(model) {
  const normalised = normalise(model), base = normalised.split(':')[0];
  const list = [normalised];
  if (base !== normalised) list.push(base);
  for (const value of [normalised, base]) {
    for (const variant of [stripDate(value), stripEffort(stripDate(value))]) if (!list.includes(variant)) list.push(variant);
  }
  return list;
}
function direct(model) {
  if (rateTables().staticRates[model]) return rateTables().staticRates[model];
  for (const candidate of candidates(model)) {
    if (rateTables().normalised[candidate]) return rateTables().normalised[candidate];
    const alias = aliases()[candidate];
    if (alias && rateTables().normalised[alias]) return rateTables().normalised[alias];
  }
  return null;
}
const named = (rate, source) => ({ in: rate[0], out: rate[1], cw: rate[2], cr: rate[3], source });

/** The rate CCS prices a model at, with where it came from: 'builtin' | 'models-dev' | 'fallback'. */
export function modelRates(model) {
  if (typeof model !== 'string' || !model.trim()) return named(FALLBACK_RATES, 'fallback');
  const found = direct(model) || (stripProvider(model) !== model.trim() ? direct(stripProvider(model)) : null);
  if (found) return named(found, 'builtin');
  const dev = MODELS_DEV[normalise(model)];
  if (dev) return named(dev, 'models-dev');
  for (const candidate of candidates(model)) {
    for (const [key, rate] of Object.entries(rateTables().normalised)) if (candidate.endsWith(key)) return named(rate, 'builtin');
  }
  return named(FALLBACK_RATES, 'fallback');
}

const TYPES = [['in', 'inputTokens'], ['out', 'outputTokens'], ['cw', 'cacheCreationTokens'], ['cr', 'cacheReadTokens']];
/**
 * Per-type costs of one logged model row at its rates. `reconciled` is true only when the four parts add up to the
 * logged estimatedCostUsd (to half a cent, or one part in a million of large totals); the parts are never rescaled.
 */
export function reconcile(row) {
  const rate = modelRates(row?.model);
  const cost = Object.fromEntries(TYPES.map(([key, field]) => [key, (Number(row?.[field]) || 0) * rate[key] / 1e6]));
  const sum = cost.in + cost.out + cost.cw + cost.cr;
  const logged = typeof row?.estimatedCostUsd === 'number' && Number.isFinite(row.estimatedCostUsd) ? row.estimatedCostUsd : null;
  const reconciled = logged !== null && Math.abs(sum - logged) <= Math.max(0.005, logged * 1e-6);
  return { rate, cost, sum, logged, reconciled };
}
