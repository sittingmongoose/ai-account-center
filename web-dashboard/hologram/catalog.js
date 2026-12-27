const list = value => Array.isArray(value) ? value : [];
const runs = parts => list(parts).map(part => part.text).join('');
const detail = (...parts) => [...new Set(parts.filter(Boolean))].join(' · ');
const percent = text => text && `${text}%`;
const link = accountId => accountId ? { accountId } : {};

function card(id, label, text, note, state) {
  return {
    id, label: label || 'Details', text: text || 'Unavailable', value: null,
    ...(note && { note }), ...(state && { state }),
  };
}

function add(exhibits, id, label, items, note, kind = 'deck') {
  if (!items.length) return;
  const seen = new Map();
  for (const item of items) {
    const key = JSON.stringify(item.id);
    const count = (seen.get(key) || 0) + 1;
    seen.set(key, count);
    item.id = JSON.stringify([id, item.id, count]);
  }
  const columns = kind === 'columns';
  const max = columns ? items.reduce((n, item) => Math.max(n, item.value ?? n), 100) : 1;
  exhibits.push({ id, label, kind, unit: columns ? '%' : '', max, ...(note && { note }), items });
}

const sentence = text => text ? text[0].toUpperCase() + text.slice(1) : '';
const healthy = new Set(['Live', 'Selected', 'Saved login']);
export const aged = age => !/^(|just now|[0-2]?\dm ago)$/.test(age);

function meterItem(meter, column, accountId, owner, status, note, provider) {
  const series = column?.label || meter.label || meter.fullLabel || 'Usage';
  const value = meter.hasValue === true && Number.isFinite(meter.value) && meter.value >= 0
    ? meter.value : null;
  const provenance = meter.source?.split(' · ').at(-1);
  const cached = status === 'Cached' || provenance === 'Cached window' || provenance === 'Cached';
  const state = value === null ? 'unavailable' : value > 100 ? 'over'
    : cached ? 'cached' : 'measured';
  const age = value !== null && meter.sampled?.split(' · ').at(-1) || '';
  const standing = status?.split(' · ').at(-1);
  const trouble = cached ? 'Cached' : standing && !healthy.has(standing) ? standing : aged(age) ? 'Old reading' : '';
  const brief = sentence(value === null ? meter.naSub : meter.reset);
  return {
    id: [accountId, column?.key || meter.key || series],
    label: detail(owner, series),
    text: value === null ? meter.naText || 'Unavailable' : percent(meter.valueText || String(value)),
    value, state, series, owner, provider, ...link(accountId), ...(cached && state === 'over' && { cached: true }),
    ...(brief && { brief }), ...(trouble && { lapse: [trouble, age].filter(Boolean).join(', '), overdue: trouble !== 'Cached' || aged(age) }),
    note: detail(
      meter.fullLabel !== series && meter.fullLabel, meter.naSub,
      value !== null && meter.overText && `${meter.overText}% over`,
      meter.amount, meter.left, meter.reset, meter.resetExact, meter.sampled, meter.source,
      meter.caption, meter.captionTip, note,
    ),
  };
}

function home(view, kept) {
  const exhibits = [];
  const balance = kept && 'cached';
  const meters = [];
  const amounts = [];
  const status = [];
  const chrome = view.chrome || {};
  const freshness = detail(chrome.statusLead, chrome.statusStrong, chrome.statusMore, chrome.statusTip);
  for (const section of list(view.sections)) {
    const label = section.label || section.longLabel || section.id;
    const foot = section.foot;
    const summary = detail(section.meta || runs(section.metaRuns),
      foot?.shown && runs(foot.runs), foot?.shown && foot.when);
    const items = [];
    for (const row of list(section.rows)) {
      const owner = row.email || row.profile || label;
      const amount = row.amountsLine || runs(row.amountsRuns);
      const note = detail(row.subEmail, row.meta, row.plan, row.platform, row.status, row.note);
      const account = detail(label, owner);
      if (amount) {
        amounts.push({ ...card(row.id, account, amount, detail(note, summary), balance), ...link(row.id) });
      }
      const start = items.length;
      const cells = list(row.cells);
      const blank = (amount || row.status === 'No quota') && cells.every(cell => !cell.key);
      for (const [i, meter] of cells.entries()) {
        if (!meter.key && !meter.hasValue && (!meter.naText || blank)) continue;
        items.push(meterItem(meter, section.columns?.[i], row.id, owner, row.status, detail(note, amount), label));
      }
      if (items.length === start && !amount) {
        status.push({
          ...card(row.id, account, row.status || row.note, detail(note, summary), 'unavailable'),
          ...link(row.id),
        });
      }
    }
    if (!section.rows?.length) {
      status.push(card(section.id, label, section.empty, summary, 'unavailable'));
    }
    add(exhibits, `home-${section.id}`, label, items, detail(summary, freshness), 'columns');
  }
  const titled = provider => provider.label || provider.provider;
  for (const provider of list(view.cards)) {
    const id = provider.accountId || provider.id;
    const label = titled(provider);
    const account = view.cards.filter(other => titled(other) === label).length > 1 ? detail(label, provider.identity) : label;
    const note = detail(provider.identity, provider.identitySub, provider.plan, provider.planNote,
      provider.flag, provider.status, provider.note, provider.source, provider.sampled,
      provider.platform, provider.packsNote);
    for (const meter of list(provider.meters)) {
      meters.push(meterItem(meter, null, id, provider.identity || label, provider.status, note, label));
    }
    for (const amount of list(provider.amounts)) {
      const text = [amount.value, amount.unit].filter(Boolean).join(' ');
      amounts.push({
        ...card(amount.key || id, detail(account, amount.label), text,
          detail(amount.sub, amount.spent && 'Spent', note), balance),
        ...link(id),
      });
    }
    if (!provider.meters?.length && !provider.amounts?.length) {
      status.push({
        ...card(id, account, provider.note || provider.flag || provider.status, note, 'unavailable'),
        ...link(id),
      });
    }
  }
  add(exhibits, 'home-cards', 'Provider meters', meters, freshness, 'columns');
  add(exhibits, 'home-amounts', 'Balances, credits and spend', amounts, freshness);
  add(exhibits, 'home-status', 'Account status', status, freshness);
  return exhibits;
}

function agendaItems(agenda, groups, state) {
  const services = new Map(groups.map(group => [group.provider, group.label]));
  const items = [];
  let day;
  for (const row of [...list(agenda?.a), ...list(agenda?.b)]) {
    if (row.kind === 'day') {
      day = detail(row.day, row.hint);
    } else {
      const { who: owner, what: series } = row, provider = services.get(row.provider);
      items.push({
        ...card([row.provider, owner, series], detail(provider, owner, series), detail(day, row.time, row.rel),
          detail(sentence(runs(row.now)), row.tip), state),
        owner, provider, series,
      });
    }
  }
  return items;
}

const coverageTitles = {
  terminal: ['Usage', 'From the CLI logs'],
  wallet: ['Cost', 'Estimated, not a bill'],
  users: ['Activity', 'All accounts together'],
  layers: ['Cost per type', 'How it is worked out'],
  clock: ['Hours', 'Shown in local time'],
  database: ['History', 'Kept in AAC'],
  download: ['Older usage', 'Importing from the logs'],
  info: ['Note', 'Not everything is counted'],
};

function coverageCard({ icon, text }) {
  const title = text && coverageTitles[icon];
  return title ? card(icon, ...title, text) : card(icon, 'Coverage', text);
}

function usageDetails(exhibits, usage, recentKeys) {
  const { head = {}, providers = {}, sessions = {}, included = {}, cbm = {}, cache = {} } = usage;
  const context = detail(head.date, usage.cached && 'Cached', usage.statusNote, head.updateNote);
  const cached = usage.cached ? 'cached' : undefined;
  const savings = exhibits.find(e => e.id === 'cache-cost')?.items.find(i => i.id === 'cache-cost-save');
  const partialSavings = savings?.state === 'partial' || cache.savePartial === true;
  const coverage = savings?.note || (partialSavings ? 'Partial savings estimate. Some cache reads lack model rates.'
    : cache.hasSave && !savings && cache.savePartial == null ? 'This saved estimate has no record of price coverage.' : '');
  const stat = item => card(item.key, item.label, item.text,
    detail(runs(item.sub), item.tip, item.apport && usage.apportTip),
    item.has === false ? 'unavailable' : cached);
  add(exhibits, 'info-kpis', 'Usage totals', list(usage.kpis).map(stat), context);
  if (providers.shown) {
    add(exhibits, 'info-providers', providers.label || 'Tokens by provider',
      list(providers.items).map(p => card(p.key, p.label, p.value, p.tip, cached)),
      detail(providers.note, context));
  }
  add(exhibits, 'info-sessions', 'Session stats', [
    ...list(sessions.stats).map(stat),
    ...list(sessions.rows).map(r => card(r.provider, r.label, r.sessions && `${r.sessions} sessions`,
      detail(r.per && `${r.per} per session`, r.events && `${r.events} events per session`, r.eventsTip),
      cached)),
  ], detail(sessions.sub, sessions.note, sessions.foot, context));
  const recent = [...list(sessions.recent), ...list(sessions.recentMore)];
  const keyed = recentKeys?.length === recent.length;
  add(exhibits, 'info-recent', 'Recent sessions', recent.map((r, i) => card(
    keyed ? recentKeys[i] : [r.tool, r.models, r.tip, r.tokens, r.cost], detail(r.tool, r.models),
    detail(r.tokens && `${r.tokens} tokens`, r.cost), detail(r.when, r.tip), cached,
  )), detail(sessions.sub, sessions.foot, context));
  if (included.shown) {
    add(exhibits, 'info-included', included.label || 'Included usage',
      list(included.rows).flatMap(row => list(row.cells).map((cell, i) => card(
        [row.tool, cell.id], detail(row.tool, included.hosts?.[i] || cell.id),
        cell.text, cell.tip, ['cached', 'unavailable'].includes(cell.tone) ? cell.tone : cached,
      ))), detail(included.line, included.foot));
  }
  add(exhibits, 'info-models', 'Model details', list(cbm.rows).map(r => card(
    r.key, r.name, detail(r.tok && `${r.tok} tokens`, r.cost),
    detail(r.sub, r.tokTip, r.rate, r.io, r.ioNote, r.ioQuiet, r.tipIn, r.tipOut, r.tipCw, r.tipCr),
    r.partial ? 'partial' : cached,
  )), detail(cbm.sub, cbm.note, cbm.foot, context));
  const unavailable = usage.available === false;
  const cacheItems = [
    ['hit', 'Cache hit rate', cache.hasHit ? percent(cache.hitText) : cache.hitText, cache.hasHit],
    ['save', 'Estimated savings', cache.saveText, cache.hasSave, coverage],
    ['cost', 'Cache cost', cache.ccostText, cache.hasCcost, percent(cache.ccostShare)],
  ].filter(([, , text]) => text).map(([key, label, text, has, note]) =>
    unavailable ? card(key, label, 'Unavailable', undefined, 'unavailable')
      : card(key, label, text, note, !has ? 'unavailable' : key === 'save' && partialSavings ? 'partial' : cached));
  for (const [key, side] of [['Reads', cache.reads], ['Writes', cache.writes]]) {
    if (side?.tok) cacheItems.push(unavailable ? card(key, key, 'Unavailable', undefined, 'unavailable')
      : card(key, key, detail(side.tok, side.cost), detail(side.tip, percent(side.share), side.note), cached));
  }
  add(exhibits, 'info-cache', 'Cache details', cacheItems, detail(cache.sub, cache.note, context));
  const scope = list(usage.scope).map(coverageCard);
  const logs = detail(`${head.scope || ''}${head.read || ''}`.trim(), head.readTip, context);
  if (logs) scope.unshift(card('read', 'Logs last read', sentence(head.read), logs, cached));
  add(exhibits, 'info-scope', 'What this page covers', scope);
}

function fallback(exhibits, usage) {
  const { trend = {}, daily = {}, tokens = {}, donut = {}, heat = {} } = usage;
  const cached = usage.cached ? 'cached' : undefined;
  add(exhibits, 'info-trend', 'Usage over time', list(trend.buckets).map(b => card(
    b.time, b.time, detail(b.all, b.cost), detail(b.byProvider, b.foot, b.foot2),
    b.gap ? 'unavailable' : cached,
  )), detail(trend.sub, trend.clipNote));
  add(exhibits, 'info-daily', daily.title || 'Daily usage', list(daily.bars).map(b => card(
    b.time, b.time || b.label, b.total, detail(...list(b.rows).map(r => detail(r.label, r.value)), b.foot),
    b.gap ? 'unavailable' : cached,
  )), daily.sub);
  add(exhibits, 'info-tokens', 'Token breakdown', list(tokens.rows).map(r => card(
    r.key, r.label, detail(r.tok, r.cost), detail(r.tokTip, percent(r.tokShare)), cached,
  )), tokens.sub);
  add(exhibits, 'info-donut', 'Model share', list(donut.segs).map(r => card(
    r.key, r.name, detail(r.value, percent(r.share)), detail(r.valueTip, r.tip), cached,
  )), detail(donut.sub, donut.note));
  add(exhibits, 'info-heat', 'Activity by hour', list(heat.cells).map((cell, i) =>
    card(i, 'Activity', cell.tip, undefined, cached)), detail(heat.sub, heat.busiest));
}

export function historyId(item) {
  return item.id.startsWith('quota-') ? 'focus-' + item.id.slice(6) + '-0' : 'info-focus-' + item.accountId;
}

function analytics(view, kept) {
  const groups = list(view.quota?.groups);
  const accounts = new Map(groups.flatMap(group => list(group.rows).map(r => [r.id, r])));
  const spatial = validSpatial(view.spatial, accounts) ? view.spatial : undefined;
  const upcoming = i => sentence(accounts.get(i.accountId)?.next);
  const exhibits = spatial ? spatial.exhibits.map(e => e.id !== 'quota' ? e
    : { ...e, items: e.items.map(i => upcoming(i) ? { ...i, brief: upcoming(i) } : i) }) : [];
  const numeric = new Set(exhibits.filter(e => e.items.length).map(e => e.id));
  const usage = { ...view.usage, ...kept && { cached: true } };
  usageDetails(exhibits, usage, spatial?.recentKeys);
  const meters = new Map(exhibits.find(e => e.id === 'quota')?.items.map(item => [item.accountId, item]));
  const quota = groups.flatMap(group => list(group.rows).map(r => {
    const meter = meters.get(r.id);
    const state = meter?.state ?? (!r.hasValue ? 'unavailable' : r.cached ? 'cached' : 'measured');
    return {
      ...card(r.id, detail(group.label, r.label), meter?.text ?? (r.hasValue ? percent(r.valueText) : r.na),
        detail(group.meta, r.plan, r.win, r.next, r.nextTip, meter?.note), state),
      ...(r.next && { brief: sentence(r.next) }),
      ...link(r.id), ...(meter?.cached && { cached: true }),
    };
  }));
  add(exhibits, 'info-quota', 'Quota and next reset', quota, view.quota?.sub);
  add(exhibits, 'info-agenda', 'Upcoming resets and expiries', agendaItems(view.agenda, groups, kept && 'cached'));
  const decks = [];
  fallback(decks, usage);
  exhibits.push(...decks.filter(e => !numeric.has(e.id.slice(5))));
  for (const focus of list(view.quota?.focus)) {
    const row = accounts.get(focus.id);
    const meter = meters.get(focus.id);
    if (!row || (meter && numeric.has(historyId(meter)))) continue;
    const name = detail(focus.compare ? 'Compare quota' : 'Quota history', row.label);
    const stops = list(focus.stops).map(stop => card([stop.time, stop.proj], stop.time,
      detail(...list(stop.rows).map(r => detail(r.name, r.value, r.cached && 'Cached'))), focus.foot,
      stop.proj ? 'projected' : kept || list(stop.rows).some(r => r.cached) ? 'cached' : undefined));
    add(exhibits, meter ? historyId(meter) : 'info-focus-' + row.id, name, stops, focus.foot);
  }
  return exhibits;
}

const saved = item => item.state === 'measured' ? { ...item, state: 'cached' }
  : item.state === 'over' ? { ...item, cached: true } : item;

export function catalogue(page, view, kept = false) {
  const exhibits = page === 'home' && view?.version === 3 ? home(view, kept)
    : page === 'analytics' && view?.version === 7 ? analytics(view, kept) : [];
  return kept ? exhibits.map(chart => ({ ...chart, items: chart.items.map(saved) })) : exhibits;
}

const charts = new Map([
  ['trend', ['ribbon', 'tokens']], ['trend-cost', ['ribbon', 'USD']],
  ['models', ['stack', 'USD']], ['donut', ['ring', 'tokens', 'USD']],
  ['tokens', ['stack', 'tokens']], ['token-cost', ['stack', 'USD']],
  ['cache', ['ring', 'tokens']], ['cache-cost', ['columns', 'USD']],
  ['heat', ['heat', 'tokens', 'USD']], ['daily', ['stack', 'USD']],
  ['quota', ['columns', '%']],
]);
export const sceneOf = chart => chart?.id === 'models' && chart.kind === 'stack' ? 'beams' : chart?.kind;

export function inTurn(exhibits, opener) {
  const scenes = new Map();
  for (const chart of [...exhibits].sort((a, b) => (b.id === opener) - (a.id === opener))) {
    scenes.set(sceneOf(chart), [...scenes.get(sceneOf(chart)) ?? [], chart]);
  }
  return [...scenes.values()]
    .flatMap((shown, scene) => shown.map((chart, i) => ({ chart, scene, turn: i ? i / shown.length : -1 })))
    .sort((a, b) => a.turn - b.turn || a.scene - b.scene)
    .map(({ chart }) => chart);
}

export const followsFilters = chart => charts.has(chart.id);
export const joinsHome = chart => chart.id === 'info-agenda' || followsFilters(chart) && chart.id !== 'quota';

const states = new Set(['measured', 'projected', 'over', 'partial', 'cached', 'unavailable']);
const blockFields = new Set(['version', 'snapshot', 'exhibits', 'recentKeys']);
const chartFields = new Set(['id', 'label', 'kind', 'unit', 'max', 'note', 'items']);
const itemFields = new Set(['id', 'label', 'text', 'value', 'state', 'note']);
const fields = {
  quota: new Set([...itemFields, 'accountId', 'cached']),
  heat: new Set([...itemFields, 'row', 'col', 'spans']),
  daily: new Set([...itemFields, 'row', 'col', 'series', 'at', 'end', 'stackTotal']),
  trend: new Set([...itemFields, 'series', 'at', 'end']),
  focus: new Set([...itemFields, 'series', 'at', 'cached']),
};

function record(value, allowed) {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    && Object.keys(value).every(key => allowed.has(key));
}

const word = value => typeof value === 'string' && value.length <= 256 && value.trim().length > 0;
const time = value => Number.isSafeInteger(value) && Math.abs(value) <= 8640000000000000;
const index = (value, size) => Number.isInteger(value) && value >= 0 && value < size;
const maxClockShift = 180;
export const clockShift = span => span[1] - span[0] - 60;
export const hourSpan = (span, hour) => Array.isArray(span) && span.length === 2
  && Number.isInteger(span[0]) && Number.isInteger(span[1]) && Number.isInteger(hour)
  && span[0] >= hour * 60 && span[0] < hour * 60 + 60
  && clockShift(span) % 15 === 0 && Math.abs(clockShift(span)) <= maxClockShift;
const validSpans = (spans, hour) => Array.isArray(spans) && spans.length > 0 && spans.length <= 120
  && spans.every((span, i) => hourSpan(span, hour)
    && (i === 0 || span[0] > spans[i - 1][0] || (span[0] === spans[i - 1][0] && span[1] > spans[i - 1][1])));

function named(value, ids) {
  if (typeof value.id !== 'string' || !/^[a-z0-9-]{1,96}$/.test(value.id) || ids.has(value.id)
    || !word(value.label) || ('note' in value && !word(value.note))) return false;
  ids.add(value.id);
  return true;
}

function validChart(chart, ids, accounts) {
  if (!record(chart, chartFields) || !named(chart, ids) || !Array.isArray(chart.items)
    || chart.items.length > 4096 || !Number.isFinite(chart.max) || chart.max <= 0) return false;
  const focus = /^focus-.+/.test(chart.id);
  const [kind, ...units] = focus ? ['ribbon', '%'] : charts.get(chart.id) || [];
  if (kind !== chart.kind || !units.includes(chart.unit) || (chart.unit === '%' && chart.max < 100)) {
    return false;
  }
  const daily = chart.id === 'daily';
  const allowed = kind === 'ribbon' ? (focus ? fields.focus : fields.trend)
    : daily ? fields.daily : kind === 'heat' ? fields.heat : chart.id === 'quota' ? fields.quota : itemFields;
  const cells = new Set();
  const linked = new Set();
  const points = new Set();
  const series = new Set();
  const days = new Map();
  let total = 0;
  for (const item of chart.items) {
    if (!record(item, allowed) || !named(item, ids) || !word(item.text) || !states.has(item.state)
      || (chart.id === 'quota' && (!item.accountId || linked.has(item.accountId)))
      || ('accountId' in item && (typeof item.accountId !== 'string' || !item.accountId || !accounts?.has(item.accountId)))
      || ('cached' in item && (item.cached !== true || item.state !== 'over'))
      || (item.value === null) !== (item.state === 'unavailable')
      || (item.value !== null && (!Number.isFinite(item.value) || item.value < 0 || item.value > chart.max))
      || (item.state === 'projected' && !focus)
      || (item.state === 'over' && (chart.unit !== '%' || item.value <= 100))) {
      return false;
    }
    if (chart.id === 'quota') linked.add(item.accountId);
    if (daily || kind === 'heat') {
      if (!index(item.row, daily ? 3 : 7) || !index(item.col, daily ? 800 : 24)) return false;
      const cell = `${item.row}:${item.col}`;
      if (cells.has(cell) || ('spans' in item && !validSpans(item.spans, item.col))) return false;
      cells.add(cell);
    }
    if (daily || kind === 'ribbon') {
      if (!time(item.at) || !word(item.series) || (!focus && (!time(item.end) || item.end <= item.at))) {
        return false;
      }
      const point = `${item.at}:${item.series}`;
      if (points.has(point)) return false;
      points.add(point);
      series.add(item.series);
      if (series.size > (focus ? 5 : daily ? 3 : chart.id === 'trend' ? 4 : 1)) return false;
    }
    if (daily) {
      if ('stackTotal' in item && (!word(item.stackTotal)
        || !/^\$(?:0|[1-9]\d{0,2}(?:,\d{3})*)\.\d{2}$/.test(item.stackTotal))) return false;
      const day = days.get(item.col) || {
        at: item.at, end: item.end, stackTotal: item.stackTotal, sum: 0, measured: false,
      };
      day.measured ||= item.value !== null;
      day.sum += item.value ?? 0;
      if (day.at !== item.at || day.end !== item.end || day.stackTotal !== item.stackTotal
        || day.sum > chart.max) return false;
      days.set(item.col, day);
    }
    if (kind === 'ring') total += item.value ?? 0;
  }
  for (const day of days.values()) {
    if (day.stackTotal && !day.measured) return false;
  }
  return kind !== 'ring' || Math.abs((total || 1) - chart.max) <= chart.max * 1e-12;
}

export function validSpatial(block, accounts) {
  if (!record(block, blockFields) || block.version !== 1 || typeof block.snapshot !== 'string'
    || !/^[0-9a-f]{64}$/.test(block.snapshot) || !Array.isArray(block.exhibits)
    || block.exhibits.length > 64) return false;
  if ('recentKeys' in block) {
    const keys = block.recentKeys;
    if (!Array.isArray(keys) || keys.length > 25 || new Set(keys).size !== keys.length) return false;
    for (const key of keys) {
      if (typeof key !== 'string' || !/^[a-f0-9]{16}$/.test(key)) return false;
    }
  }
  const ids = new Set();
  let count = 0;
  for (const chart of block.exhibits) {
    if (!validChart(chart, ids, accounts)) return false;
    count += chart.items.length;
    if (count > 12288) return false;
  }
  return new TextEncoder().encode(JSON.stringify(block)).length <= 3 * 1024 * 1024;
}
