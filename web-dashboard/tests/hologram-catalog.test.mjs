import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { catalogue, validSpatial } from '../hologram/catalog.js';

const fixtures = page => JSON.parse(readFileSync(
  new URL(`../../tests/spec/views/${page}/cases.json`, import.meta.url), 'utf8',
)).cases;
const byId = (exhibits, id) => exhibits.find(exhibit => exhibit.id === id);
const items = exhibits => exhibits.flatMap(exhibit => exhibit.items);

test('catalogue only accepts the matching page version', () => {
  assert.deepEqual(catalogue('home', { version: 2, cards: [{}] }), []);
  assert.deepEqual(catalogue('analytics', { version: 8, usage: { kpis: [{}] } }), []);
  assert.deepEqual(catalogue('other', { version: 3, sections: [{}] }), []);
  assert.deepEqual(catalogue('analytics', null), []);
  assert.deepEqual(catalogue('home', { version: 3, sections: null, cards: null }), []);
});

test('Home keeps all provider windows, zero, missing, cached, overage and reset context distinct', () => {
  const row = {
    id: 'work', email: 'Work', subEmail: 'work@example.invalid', status: 'Cached', meta: 'Pro',
    note: 'Refresh delayed', platform: 'Mac', amountsLine: 'Two credits left',
    cells: [
      { key: 'zero', hasValue: true, value: 0, valueText: '0' },
      { key: 'pending', hasValue: false, value: 0, naText: 'Reset', naSub: 'New reading pending' },
      { key: 'over', hasValue: true, value: 125, valueText: '125.0', overText: '25',
        reset: 'in 1h', resetExact: 'Resets May 3', sampled: '1m ago', source: 'Local',
        amount: '25 of 20', left: 'None left' },
      { key: 'unread', hasValue: true, value: null, valueText: '55' },
      { key: '', hasValue: false, value: 0 },
    ],
  };
  const section = {
    id: 'claude', label: 'Claude', metaRuns: [{ text: 'Account group' }],
    foot: { shown: true, runs: [{ text: 'Warning' }], when: 'Today' },
    columns: ['Hourly', 'Weekly', 'Extra', 'Missing', 'Blank'].map(label => ({ key: label, label })),
    rows: [row, { id: 'other', email: 'Other', cells: [{ key: '', naText: 'Not reported' }] }],
  };
  const home = () => catalogue('home', { version: 3, sections: [section] });
  const first = home();
  const exhibit = byId(first, 'home-claude');
  assert.equal(exhibit.kind, 'columns');
  assert.equal(exhibit.max, 125);
  assert.equal(exhibit.unit, '%');
  assert.match(exhibit.note, /Account group.*Warning.*Today/);
  assert.deepEqual(exhibit.items.map(i => [i.accountId, i.value, i.text, i.state]), [
    ['work', 0, '0%', 'cached'], ['work', null, 'Reset', 'unavailable'],
    ['work', 125, '125.0%', 'over'], ['work', null, 'Unavailable', 'unavailable'],
    ['other', null, 'Not reported', 'unavailable'],
  ]);
  assert.match(exhibit.items[1].note, /New reading pending/);
  assert.match(exhibit.items[2].label, /Work.*Extra/);
  assert.equal(exhibit.items[2].cached, true);
  for (const detail of ['25% over', 'in 1h', 'Resets May 3', '1m ago', 'Local', '25 of 20',
    'None left', 'work@example.invalid', 'Pro', 'Refresh delayed', 'Mac', 'Cached', 'Two credits left']) {
    assert.ok(exhibit.items[2].note.includes(detail), detail);
  }
  row.cells[0].value = 37;
  section.rows.reverse();
  assert.deepEqual(items(home()).map(i => i.id).sort(), items(first).map(i => i.id).sort());
});

test('antigravity-plan#3 keeps the single cached window on a live account distinct', () => {
  const view = JSON.parse(fixtures('home').find(c => c.name === 'antigravity-plan#3').expected);
  const row = byId(byId(view.sections, 'antigravity').rows, 'antigravity:profile:cached-windows');
  assert.equal(row.status, 'Live');
  const readings = byId(catalogue('home', view), 'home-antigravity').items
    .filter(i => i.accountId === row.id);
  assert.deepEqual(readings.map(i => i.state),
    ['unavailable', 'cached', 'unavailable', 'unavailable', 'unavailable']);
  assert.equal(readings[1].value, 0);
  assert.equal(readings[1].text, '0%');
  assert.equal(readings[1].series, row.cells[1].label);
  assert.ok(readings[1].note.includes(row.cells[1].source));
});

test('Home provider amounts and account statuses use text decks with Details targets', () => {
  const view = { version: 3, sections: [{ id: 'one', label: 'One', rows: [], empty: 'No accounts' }],
    cards: [
      { id: 'tile', accountId: 'target', label: 'Cursor', identity: 'Office', planNote: 'Shared',
        packsNote: 'Expire tomorrow', meters: [{ key: 'm', label: 'Week', hasValue: true, value: 1 }],
        amounts: [{ key: 'a', label: 'Balance', value: '$5.00', unit: 'left', sub: 'Top-up' }] },
      { id: 'second', label: 'Other', note: 'Sign-in needed' },
    ] };
  const result = catalogue('home', view);
  assert.equal(byId(result, 'home-cards').items[0].accountId, 'target');
  assert.equal(byId(result, 'home-cards').items[0].owner, 'Office');
  const [balance] = byId(result, 'home-amounts').items;
  assert.equal(balance.value, null);
  assert.equal(balance.text, '$5.00 left');
  assert.equal(balance.accountId, 'target');
  assert.match(balance.note, /Top-up.*Office.*Shared.*Expire tomorrow/);
  const [empty, missing] = byId(result, 'home-status').items;
  assert.equal(empty.text, 'No accounts');
  assert.equal(empty.accountId, undefined);
  assert.equal(missing.accountId, 'second');
  assert.equal(missing.text, 'Sign-in needed');
});

test('Home fixture corpus preserves every accepted account and reported meter', () => {
  for (const { name, expected } of fixtures('home')) {
    const view = JSON.parse(expected);
    if (!view) continue;
    const result = catalogue('home', view);
    const all = items(result);
    const accounts = [...view.sections.flatMap(s => s.rows), ...view.cards];
    assert.equal(new Set(all.map(i => i.id)).size, all.length, name);
    for (const account of accounts) {
      const group = all.filter(i => i.accountId === (account.accountId || account.id));
      assert.ok(group.length, name);
      assert.deepEqual(group.filter(i => i.value !== null).map(i => i.value),
        (account.cells || account.meters).filter(m => m.hasValue).map(m => m.value), name);
    }
  }
});

const at = 1780000000000;
const interval = { at, end: at + 3600000, series: 'All' };
const item = (id, fields) => ({ id, label: 'Reading', text: '12', value: 12, state: 'measured', ...fields });
const chart = (id, kind, unit, fields) => ({
  id, label: id, kind, unit, max: unit === '%' ? 100 : 12, items: [item(`${id}-item`, fields)],
});
const spatial = (...exhibits) => ({ version: 1, snapshot: 'ae'.repeat(32), exhibits });
const analytics = new Map(fixtures('analytics').map(c => [c.name, c.views.view]));
const quotaRows = view => view.quota.groups.flatMap(group => group.rows);
const accountsFor = view => new Map(quotaRows(view).map(row => [row.id, row]));
const defaultView = analytics.get('7d-default');
const accounts = accountsFor(defaultView);
const soon = quota => ({ ...quota, items: quota.items.map(i => ({ ...i, brief: 'In 2h 40m' })) });
const quotaChart = fields => chart('quota', 'columns', '%', { accountId: 'claude-1', ...fields });

test('Analytics preserves the full numeric extension and adds the server-formatted details', () => {
  const block = spatial(
    chart('trend', 'ribbon', 'tokens', interval),
    chart('trend-cost', 'ribbon', 'USD', { ...interval, value: null, text: 'Not read', state: 'unavailable' }),
    chart('models', 'stack', 'USD', { state: 'partial' }),
    chart('donut', 'ring', 'tokens'), chart('tokens', 'stack', 'tokens'),
    chart('token-cost', 'stack', 'USD'), chart('cache', 'ring', 'tokens'),
    chart('cache-cost', 'columns', 'USD'), chart('heat', 'heat', 'USD', { row: 6, col: 23 }),
    chart('daily', 'stack', 'USD', { ...interval, row: 2, col: 799 }),
    quotaChart({ state: 'cached' }),
    chart('focus-abc', 'ribbon', '%', { at, series: 'Weekly', state: 'projected' }),
  );
  assert.equal(validSpatial(block, accounts), true);
  const before = structuredClone(block);
  const view = defaultView;
  const result = catalogue('analytics', { ...view, spatial: block });
  assert.deepEqual(result.slice(0, block.exhibits.length), before.exhibits.map(e => e.id === 'quota' ? soon(e) : e));
  assert.deepEqual(block, before);
  const { usage, quota, agenda } = view;
  const deck = key => byId(result, `info-${key}`).items;
  assert.equal(deck('kpis')[0].text, usage.kpis[0].text);
  assert.equal(deck('providers')[0].note, usage.providers.items[0].tip);
  assert.equal(deck('sessions').length, usage.sessions.stats.length + usage.sessions.rows.length);
  assert.equal(deck('recent').length, usage.sessions.recent.length + usage.sessions.recentMore.length);
  assert.equal(deck('included').length, usage.included.rows.flatMap(r => r.cells).length);
  assert.equal(deck('quota').length, quota.groups.flatMap(g => g.rows).length);
  assert.equal(deck('agenda').length, [...agenda.a, ...agenda.b].filter(r => r.kind !== 'day').length);
  assert.ok(deck('agenda')[0].text.includes(agenda.a[0].day));
  assert.ok(deck('agenda').at(-1).note.includes(agenda.b.at(-1).tip));
  assert.deepEqual(deck('quota').map(i => i.accountId), quotaRows(view).map(r => r.id));
  assert.ok(items(result.filter(e => !['quota', 'info-quota'].includes(e.id)))
    .every(i => !('accountId' in i)));
  assert.equal(new Set(items(result).map(i => i.id)).size, items(result).length);
});

test('a coverage lantern shows a short title and keeps its whole sentence for the reading panel', () => {
  for (const view of analytics.values()) {
    const { scope, head } = view.usage, [read, ...cards] = byId(catalogue('analytics', view), 'info-scope').items;
    assert.deepEqual(cards.map(card => card.note), scope.map(line => line.text));
    for (const { label, text } of cards) assert.ok(label !== 'Coverage' && label.length <= 14 && text.length <= 24, `${label}: ${text}`);
    assert.equal(read.text.toLowerCase(), head.read);
    assert.ok(read.note.startsWith(head.scope + head.read) && read.note.includes(head.readTip));
  }
  const [other] = byId(catalogue('analytics', { version: 7, usage: { scope: [{ icon: 'compass', text: 'A line of a newer kind.' }] } }), 'info-scope').items;
  assert.deepEqual([other.label, other.text, other.note], ['Coverage', 'A line of a newer kind.', undefined]);
});

test('Kyoto keeps the selected session when matching rows move between recent lists', () => {
  const sessions = Array.from({ length: 7 }, (_, i) => ({
    tool: 'Claude', models: 'Same model', tokens: String(10 + i), cost: '$1.00', when: 'Now',
  }));
  const keys = sessions.map((_, i) => i.toString(16).padStart(16, '0'));
  const lanterns = start => {
    const rows = sessions.slice(start);
    const view = {
      version: 7, spatial: { ...spatial(), recentKeys: keys.slice(start) },
      usage: { sessions: { recent: rows.slice(0, 5), recentMore: rows.slice(5) } },
    };
    return byId(catalogue('analytics', view), 'info-recent').items;
  };
  const before = lanterns(1);
  Object.assign(sessions[5], { tokens: '400', models: 'Updated model', when: '1m ago' });
  const after = lanterns(0);
  assert.deepEqual(after.slice(1).map(i => i.id), before.map(i => i.id));
  assert.equal(new Set(after.map(i => i.id)).size, 7);
  assert.equal(after.find(i => i.id === before[4].id).text, '400 tokens · $1.00');
  assert.equal(after[5].label, 'Claude · Updated model');
  assert.equal(after[5].note, '1m ago');
});

test('legacy recent sessions survive insertions, list splits and a relative time update', () => {
  const row = n => ({ tool: 'Codex', models: 'Model', tokens: String(n), cost: '$0.01', when: 'Now' });
  const entries = Array.from({length:7}, (_, i) => row(i+1));
  const legacy = rows => byId(catalogue('analytics', { version: 7, usage: { sessions: {
    recent: rows.slice(0, 5), recentMore: rows.slice(5),
  } } }), 'info-recent').items;
  const id = legacy(entries)[4].id;
  entries[4].when = '2m ago';
  const next = legacy([row(12), ...entries]);
  assert.equal(next.find(item => item.id === id).text, '5 tokens · $0.01');
});

test('Kyoto accepts only bounded opaque keys aligned with the ordinary rows', () => {
  const row = { tool: 'Claude', models: 'Model', tokens: '7', key: 'private', sessionId: 'private' };
  const usage = { sessions: { recent: [row], recentMore: [row] } };
  const lanterns = block => byId(catalogue('analytics', { version: 7, usage, spatial: block }), 'info-recent').items;
  const plain = lanterns();
  assert.equal(new Set(plain.map(i => i.id)).size, 2);
  assert.ok(!JSON.stringify(plain).includes('private'));
  assert.deepEqual(lanterns(spatial()), plain);
  const key = '0123456789abcdef';
  assert.deepEqual(lanterns({ ...spatial(), recentKeys: [key] }), plain);
  const keys = Array.from({ length: 26 }, (_, i) => i.toString(16).padStart(16, '0'));
  assert.equal(validSpatial({ ...spatial(), recentKeys: keys.slice(0, 25) }), true);
  for (const recentKeys of [keys, null, key, [key, key], [key, 'private'], [key, key.toUpperCase()],
    [key, { key }], [key, null], [key, 1234567890123456]]) {
    const block = { ...spatial(), recentKeys };
    assert.equal(validSpatial(block), false);
    assert.deepEqual(lanterns(block), plain);
  }
});

test('7d-open-compare keeps every account link and both 200-stop histories without spatial data', () => {
  const view = analytics.get('7d-open-compare');
  const result = catalogue('analytics', view);
  const cards = byId(result, 'info-quota').items;
  assert.deepEqual(cards.map(i => i.accountId), quotaRows(view).map(r => r.id));
  const histories = result.filter(e => e.id.startsWith('info-focus-'));
  assert.deepEqual(histories.map(e => [e.id, e.items.length]), [
    ['info-focus-claude-1', 200], ['info-focus-codex-1', 200],
  ]);
  for (const focus of view.quota.focus) {
    const row = byId(quotaRows(view), focus.id);
    const history = byId(histories, 'info-focus-' + row.id);
    assert.equal(history.kind, 'deck');
    assert.ok(history.label.includes(row.label));
    assert.ok(history.label.startsWith(focus.compare ? 'Compare quota' : 'Quota history'));
    assert.equal(history.items.length, focus.stops.length);
    for (const [index, stop] of focus.stops.entries()) {
      const reading = history.items[index];
      assert.equal(reading.value, null);
      assert.equal(reading.label, stop.time);
      assert.equal(reading.state, stop.proj ? 'projected' : undefined);
      assert.equal(reading.note, focus.foot);
      for (const { name, value } of stop.rows) assert.ok(reading.text.includes(name + ' · ' + value));
    }
  }
  assert.equal(new Set(items(result).map(i => i.id)).size, items(result).length);
});

test('fallback history retains the status of each account in a comparison', () => {
  const view = structuredClone(defaultView);
  const id = quotaRows(view)[0].id;
  const rows = [{name:'West', value:'no reading'}, {name:'East',value:'40%',cached:true}];
  view.quota.focus = [{id, compare:true, stops:[{time:'Now',rows}, {time:'Later',rows,proj:true}]}];
  const result = catalogue('analytics', {...view,spatial:undefined});
  const [now,later] = byId(result, 'info-focus-' + id).items;
  assert.equal(now.text,'West · no reading · East · 40% · Cached');
  assert.equal(now.state,'cached');
  assert.equal(later.state,'projected');
  assert.equal(later.text,now.text);
});

test('quota details use the accepted account measurement and its freshness, even with a retained percent', () => {
  const view = structuredClone(defaultView);
  const row = byId(quotaRows(view), 'claude-1');
  Object.assign(row, { hasValue: true, valueText: '75' });
  for (const reading of [
    { state: 'unavailable', value: null, text: 'No reading' },
    { state: 'cached', value: 75, text: '75%', note: 'Sampled 4:20 PM' },
    { state: 'over', value: 125, text: '125%', cached: true },
    { state: 'measured', value: 0, text: '0%' },
  ]) {
    const quota = quotaChart(reading);
    quota.max = Math.max(100, reading.value);
    const block = spatial(quota);
    assert.equal(validSpatial(block, accountsFor(view)), true);
    const result = catalogue('analytics', { ...view, spatial: block });
    const card = byId(result, 'info-quota').items.find(i => i.accountId === row.id);
    assert.equal(card.text, reading.text);
    assert.equal(card.state, reading.state);
    assert.equal(card.cached, reading.cached);
    if (reading.note) assert.ok(card.note.includes(reading.note));
  }
  row.cached = true;
  const fallback = byId(catalogue('analytics', view), 'info-quota').items.find(i => i.accountId === row.id);
  assert.equal(fallback.state, 'cached');
  assert.equal(fallback.text, '75%');
});

test('an older unavailable activity payload cannot turn retained cache fields into measured dollars', () => {
  const view = structuredClone(defaultView);
  view.usage.available = false;
  const cards = byId(catalogue('analytics', view), 'info-cache').items;
  assert.equal(cards.length, 5);
  for (const card of cards) {
    assert.equal(card.text, 'Unavailable');
    assert.equal(card.state, 'unavailable');
    assert.doesNotMatch(card.note || '', /[$%]/);
  }
});

test('partial cache savings carry their coverage note into the matching detail only', () => {
  const { cache } = defaultView.usage;
  const note = 'Partial savings estimate. Some cache reads lack model rates.';
  const costs = chart('cache-cost', 'columns', 'USD', {
    id: 'cache-cost-ccost', value: cache.ccost, text: cache.ccostText,
  });
  costs.items.push(item('cache-cost-save', {
    value: cache.save, text: cache.saveText, state: 'partial', note,
  }));
  costs.max = cache.save;
  const block = spatial(costs);
  assert.equal(validSpatial(block, accounts), true);
  const result = catalogue('analytics', { ...defaultView, spatial: block });
  const details = byId(result, 'info-cache').items;
  const savings = details.find(i => i.label === 'Estimated savings');
  assert.equal(savings.text, cache.saveText);
  assert.equal(savings.note, note);
  assert.deepEqual(details.filter(i => i.state === 'partial'), [savings]);
});

test('missing or invalid spatial data falls back to text without parsing chart geometry or labels', () => {
  const view = analytics.get('7d-open-compare');
  const plain = catalogue('analytics', view);
  assert.ok(plain.every(e => e.kind === 'deck'));
  assert.ok(items(plain).every(i => i.value === null));
  assert.equal(byId(plain, 'info-trend').items.length, view.usage.trend.buckets.length);
  assert.equal(byId(plain, 'info-heat').items.length, view.usage.heat.cells.length);
  const block = spatial(chart('cache', 'ring', 'tokens'), quotaChart({ value: 52 }));
  assert.equal(validSpatial(block, accountsFor(view)), true);
  assert.ok(byId(catalogue('analytics', { ...view, spatial: block }), 'cache'));
  block.exhibits[1].items[0].value = '52';
  assert.equal(validSpatial(block, accountsFor(view)), false);
  assert.deepEqual(catalogue('analytics', { ...view, spatial: block }), plain);
});

test('each quota meter requires its own account in the supplied map', () => {
  const quota = quotaChart();
  const block = spatial(quota);
  assert.equal(validSpatial(block, accounts), true);
  assert.equal(validSpatial(block), false);
  assert.equal(validSpatial(block, new Map()), false);
  quota.items.push(item('second', { accountId: 'codex-1' }));
  assert.equal(validSpatial(block, accounts), true);
  for (const accountId of ['claude-1', 'unknown', '', null, 1]) {
    quota.items[1].accountId = accountId;
    assert.equal(validSpatial(block, accounts), false, String(accountId));
  }
  delete quota.items[1].accountId;
  assert.equal(validSpatial(block, accounts), false);
  quota.items[1].accountId = 'codex-1';
  assert.equal(validSpatial(block, accounts), true);
  const tokens = chart('tokens', 'stack', 'tokens');
  assert.equal(validSpatial(spatial(tokens), accounts), true);
  tokens.items[0].accountId = 'claude-1';
  assert.equal(validSpatial(spatial(tokens), accounts), false);
});

test('cached overage retains both flags only on over-limit readings', () => {
  const quota = quotaChart({ value: 125, text: '125%', state: 'over', cached: true });
  quota.max = 125;
  const block = spatial(quota);
  assert.equal(validSpatial(block, accounts), true);
  assert.deepEqual(byId(catalogue('analytics', { ...defaultView, spatial: block }), 'quota'), soon(quota));
  quota.items[0].cached = false;
  assert.equal(validSpatial(block, accounts), false);
  const measured = quotaChart();
  assert.equal(validSpatial(spatial(measured), accounts), true);
  measured.items[0].cached = true;
  assert.equal(validSpatial(spatial(measured), accounts), false);
});

test('an answer kept from before marks its readings as cached, never a forecast, a gap, a reset date or an explanation', () => {
  const measured = quotaChart(), over = quotaChart({ value: 125, text: '125%', state: 'over' }), partial = chart('models', 'stack', 'USD', { state: 'partial' });
  over.max = 125;
  for (const [spot, state, cached] of [[measured, 'cached'], [over, 'over', true], [partial, 'partial']]) {
    const view = { ...defaultView, spatial: spatial(spot) }, id = spot.id;
    const [now] = byId(catalogue('analytics', view), id).items, [then] = byId(catalogue('analytics', view, true), id).items;
    assert.deepEqual(then, { ...now, state, ...cached && { cached } });
  }
  const view = structuredClone(analytics.get('7d-open-compare'));
  view.usage.cache.hasHit = false;
  const now = catalogue('analytics', view), then = catalogue('analytics', view, true);
  const same = ['info-agenda', 'info-included'], seen = new Set();
  const told = ({ id, label, text, value, state, cached }) => ({ id, label, text, value, state, cached });
  for (const [i, { id, items }] of now.entries()) for (const [j, item] of items.entries()) {
    const reading = !same.includes(id) && (id !== 'info-scope' || item.label === 'Logs last read') && !['unavailable', 'projected'].includes(item.state);
    assert.deepEqual(told(then[i].items[j]), told(reading ? { ...item, state: 'cached' } : item), `${id}: ${item.label}`);
    seen.add(reading ? 'cached' : item.state ?? id);
  }
  assert.deepEqual([...seen].sort(), ['cached', 'info-agenda', 'info-included', 'info-scope', 'projected', 'unavailable']);
});

test('spatial rejects unknown properties, invalid measurements, dimensions and conflicting IDs', () => {
  const quota = quotaChart();
  const block = spatial(quota);
  assert.equal(validSpatial(block, accounts), true);
  for (const bad of [null, [], {}, { ...block, version: 2 }, { ...block, private: true },
    { ...block, snapshot: 'a'.repeat(63) }, { ...block, snapshot: 'X'.repeat(64) },
    { ...block, exhibits: {} }, spatial(null), spatial(quota, quota),
    spatial(quota, quotaChart({ id: 'second', accountId: 'codex-1' }))]) {
    assert.equal(validSpatial(bad, accounts), false);
  }
  for (const fields of [{ id: 'bad' }, { unit: 'USD' }, { kind: 'stack' }, { max: 99 },
    { max: Infinity }, { note: null }, { items: null }, { extra: true }]) {
    assert.equal(validSpatial(spatial({ ...quota, ...fields }), accounts), false, JSON.stringify(fields));
  }
  for (const fields of [{ id: 'quota' }, { id: 'A' }, { id: 'a'.repeat(97) }, { label: ' ' },
    { text: 42 }, { state: 'none' }, { state: 'unavailable' }, { state: 'over' },
    { state: 'projected' }, { value: null },
    { value: '12' }, { value: -1 }, { value: Infinity }, { value: NaN }, { value: 101 },
    { accountId: 'untrusted' }, { note: '😀'.repeat(129) }, { at }, { row: 0 }, { series: 'x' }]) {
    assert.equal(validSpatial(spatial(quotaChart(fields)), accounts), false,
      JSON.stringify(fields));
  }
  const duplicate = chart('models', 'stack', 'USD');
  assert.equal(validSpatial(spatial(quota, duplicate), accounts), true);
  duplicate.items[0].id = quota.items[0].id;
  assert.equal(validSpatial(spatial(quota, duplicate), accounts), false);
  assert.equal(validSpatial(spatial({ ...quota, items: [] }), accounts), true);
});

test('daily stack totals stay optional, formatted and consistent for every provider in a bucket', () => {
  const stackTotal = '$1,234.56';
  const daily = chart('daily', 'stack', 'USD', {
    ...interval, row: 0, col: 0, series: 'Claude', value: 1234.56, text: stackTotal,
    state: 'partial', stackTotal,
  });
  daily.max = 1234.56;
  daily.items.push(item('daily-other', {
    ...interval, row: 1, col: 0, series: 'Other', value: null, text: 'Not logged',
    state: 'unavailable', stackTotal,
  }));
  const block = spatial(daily);
  assert.equal(validSpatial(block), true);
  assert.deepEqual(byId(catalogue('analytics', { version: 7, spatial: block }), 'daily'), daily);
  for (const invalid of ['$2.00', '1234.56', '', null, 1234.56, 'Not read', 'x'.repeat(257)]) {
    daily.items[1].stackTotal = invalid;
    assert.equal(validSpatial(block), false);
  }
  delete daily.items[1].stackTotal;
  assert.equal(validSpatial(block), false);
  delete daily.items[0].stackTotal;
  assert.equal(validSpatial(block), true);
  daily.items.pop();
  daily.items[0].stackTotal = 'Unavailable';
  assert.equal(validSpatial(block), false);
  Object.assign(daily.items[0], { stackTotal: '$0.00', value: 0, text: '$0.00' });
  assert.equal(validSpatial(block), true);
  Object.assign(daily.items[0], { value: null, state: 'unavailable', text: 'Not read' });
  assert.equal(validSpatial(block), false);
  assert.equal(validSpatial(spatial(chart('models', 'stack', 'USD', { stackTotal }))), false);
});

test('spatial bounds timestamps, series, duplicate samples, heat cells and daily stacks', () => {
  const heat = fields => chart('heat', 'heat', 'tokens', { row: 0, col: 0, ...fields });
  const daily = fields => chart('daily', 'stack', 'USD', { ...interval, row: 0, col: 0, ...fields });
  const trend = fields => chart('trend', 'ribbon', 'tokens', { ...interval, ...fields });
  const focus = chart('focus-a', 'ribbon', '%', { at, series: 'First' });
  assert.equal(validSpatial(spatial(heat(), daily(), trend(), focus, chart('models', 'stack', 'USD'))), true);
  for (const invalid of [
    heat({ row: 7 }), heat({ col: 24 }), heat({ row: -1 }), heat({ col: 1.1 }), heat({ at }),
    heat({ row: { toString: null } }), daily({ row: 3 }), daily({ col: 800 }), daily({ end: at }),
    trend({ at: 0.5 }), trend({ at: -8640000000000001 }), trend({ end: at - 1 }),
    trend({ series: '' }), trend({ end: null }), chart('focus-a', 'ribbon', '%', interval),
    chart('models', 'stack', 'USD', { row: 1, col: 2 }),
  ]) assert.equal(validSpatial(spatial(invalid)), false, JSON.stringify(invalid));
  for (const c of [heat(), daily(), trend()]) {
    c.items.push({ ...c.items[0], id: 'another' });
    assert.equal(validSpatial(spatial(c)), false);
  }
  const d = daily();
  d.items.push(item('second', { ...interval, row: 1, col: 0, series: 'Second' }));
  d.max = 24;
  assert.equal(validSpatial(spatial(d)), true);
  assert.equal(validSpatial(spatial({ ...d, max: 12 })), false);
  d.items[1].row = 0;
  assert.equal(validSpatial(spatial(d)), false);
  d.items[1].row = 1;
  d.items[1].at++;
  assert.equal(validSpatial(spatial(d)), false);
  for (let n = 2; n <= 6; n++) {
    focus.items.push(item(String(n), { at, series: String(n) }));
    assert.equal(validSpatial(spatial(focus)), n <= 5);
  }
});

test('ring dimensions must match the supplied total, including empty and zero rings', () => {
  const ring = chart('donut', 'ring', 'USD', { value: 0.1 });
  ring.items.push(item('second', { value: 0.2 }));
  ring.max = 0.3;
  assert.equal(validSpatial(spatial(ring)), true);
  ring.max = 1;
  assert.equal(validSpatial(spatial(ring)), false);
  ring.items = [item('zero', { value: 0 }), item('missing', { value: null, state: 'unavailable' })];
  assert.equal(validSpatial(spatial(ring)), true);
});

test('spatial limits exhibit, per-chart, total and encoded byte counts', () => {
  const groups = Array.from({ length: 65 }, (_, n) =>
    chart(`focus-${n}`, 'ribbon', '%', { at, series: 'Usage' }));
  assert.equal(validSpatial(spatial(...groups.slice(0, 64))), true);
  assert.equal(validSpatial(spatial(...groups)), false);
  const three = groups.slice(0, 3);
  for (const c of three) {
    c.items = Array.from({ length: 4096 }, (_, n) =>
      item(`${c.id}-${n}`, { at: at + n, series: 'A' }));
  }
  assert.equal(validSpatial(spatial(...three)), true);
  assert.equal(validSpatial(spatial(...three, groups[3])), false);
  three[0].items.push(item('extra', { at: at - 1, series: 'A' }));
  assert.equal(validSpatial(spatial(three[0])), false);
  three[0].items.pop();
  for (const entry of three[0].items) entry.note = '漢'.repeat(256);
  assert.equal(validSpatial(spatial(three[0])), false);
});

test('text-only savings explain incomplete rates without guessing coverage of older versions', () => {
  const view = structuredClone(defaultView);
  const savings = () => byId(catalogue('analytics', view), 'info-cache').items.find(i => i.label === 'Estimated savings');
  assert.match(savings().note, /no record of price coverage/);
  view.usage.cache.savePartial = true;
  assert.equal(savings().state, 'partial');
  assert.match(savings().note, /lack model rates/);
  view.usage.cache.savePartial = false;
  assert.ok(!savings().note);
});
