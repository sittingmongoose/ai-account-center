import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { sceneOf, validSpatial } from '../hologram/catalog.js';
import { readingText } from '../hologram/guides.js';
import { createReadings } from '../hologram/readings.js';
import { crowd, homeOf } from './fixtures/account-crowd.mjs';
import { Part, pageStandIn } from './fixtures/page-parts.mjs';

const recorded = JSON.parse(readFileSync(
  new URL('../../tests/spec/views/analytics/cases.json', import.meta.url), 'utf8',
)).cases;
const view = name => recorded.find(c => c.name === name).views.view;
const initial = view('7d-default');
const opened = view('7d-open-compare');
const account = 'codex-1';
const comparison = opened.quota.focus.find(focus => focus.id === account);
const rows = data => data.quota.groups.flatMap(group => group.rows);
const key = id => createHash('sha256').update(id).digest('hex').slice(0, 24);
const at = Date.UTC(2026, 10, 24);

function numeric(data, ...exhibits) {
  const spatial = { version: 1, snapshot: 'ae'.repeat(32), exhibits };
  assert.equal(validSpatial(spatial, new Map(rows(data).map(row => [row.id, row]))), true);
  return { ...data, spatial };
}

function meterChart(data) {
  return {
    id: 'quota', kind: 'columns', label: 'Quota', unit: '%', max: 100,
    items: rows(data).map(row => ({
      id: 'quota-' + key(row.id), accountId: row.id, label: row.label,
      text: row.valueText + '%', value: row.value, state: 'measured',
    })),
  };
}

function historyChart(focus) {
  const id = 'focus-' + key(focus.id) + '-0';
  const stop = focus.stops[0];
  return {
    id, kind: 'ribbon', label: focus.compare ? 'Compare quota' : 'Quota history', unit: '%', max: 100,
    items: stop.rows.map(({ name, value }, i) => ({
      id: id + '-' + i, at, series: name, label: stop.time, text: value,
      value: [43.7, 30.5][i], state: 'measured',
    })),
  };
}

function panel(t, { page = 'analytics', ...options } = {}) {
  pageStandIn(t);
  const fields = [
    'fresh', 'stale', 'range', 'provider', 'measure', 'split', 'cache', 'focus', 'compare', 'before', 'after',
    'chartOpen', 'chartName', 'chartCount', 'readingOpen', 'replay', 'empty', 'name', 'origin', 'state', 'dot', 'value',
    'fullLabel', 'fullValue', 'fullNote', 'exhibitNote', 'note', 'account', 'inspect', 'list', 'facets', 'about',
    'chartList', 'looks', 'look', 'spokenChart', 'spokenReading', 'filtersOpen',
  ];
  const ui = Object.fromEntries(fields.map(name => [name, new Part()]));
  for (const name of ['range', 'provider', 'measure']) new Part('label').append(ui[name]);
  function choose(control, value, options) {
    if (options) control.options = options;
    control.value = value;
  }
  const actions = [], pages = [];
  let current;
  const chart = createReadings(page, {
    ui, choose, amount: text => { ui.value.textContent = text; }, word: (control, caption) => { control.caption = caption; },
  }, {
    render(exhibit, id, reason, direction) {
      current = { exhibit, id, reason, direction };
    },
    action: (...args) => actions.push(args),
    inspect: (...args) => pages.push(args),
    dark: () => false,
    ...options,
  });
  return {
    ui, chart, actions, pages, current: () => current,
    update: (...[data, ...source]) => chart.update(JSON.stringify(data), ...source),
    change(control, value) {
      if (control.options) assert.ok(control.options.some(([id]) => id === value), value);
      control.value = value;
      control.onchange();
    },
    pick(list, name) {
      const row = rowsOf(list).find(row => row.name === name);
      assert.ok(row, name + ' is in the list');
      row.button.click();
      assert.equal(rowsOf(list).find(row => row.name === name).chosen, true, name + ' is marked');
    },
  };
}

const rowsOf = list => list.children.filter(part => part.className === 'hx-row').map(button => ({
  button, name: button.children[1].nodes.filter(node => typeof node === 'string').join(''), value: button.children[2].textContent, chosen: button.getAttribute('aria-current') === 'true',
}));
const pressed = box => box.children.map(button => [button.textContent, button.getAttribute('aria-pressed') === 'true']);

function lanes(id) {
  const daily = id === 'daily';
  return {
    id, label: id, kind: daily ? 'stack' : 'ribbon', unit: daily ? 'USD' : 'tokens', max: 3,
    items: ['Claude', 'Codex'].map((series, i) => ({
      id: id + '-' + i, series, label: 'Nov 24', at, end: at + 86400000,
      state: 'measured', value: i + 1, text: String(i + 1), ...(daily && { row: i, col: 0 }),
    })),
  };
}

test('preparing live values keeps the old readout intact and accepts only the latest response',async t=>{
  const waiting=[];
  const abort=new AbortController();
  const {chart,ui,update,current}=panel(t,{signal:abort.signal,prepare:()=>new Promise(resolve=>waiting.push(resolve))});
  const snapshot=n=>{
    const series=lanes('daily');
    for (const row of series.items) {
      row.text=String(row.value+=n);
      row.stackTotal='$'+(n*2+3).toFixed(2);
    }
    series.max=n*2+3;
    return numeric(initial,series);
  };
  update(snapshot(0));
  assert.equal(waiting.length,0);
  update(snapshot(10));
  update(snapshot(20));
  assert.equal(waiting.length,2);
  assert.equal(ui.fullValue.textContent,'1');
  waiting[0]();
  await Promise.resolve();
  assert.equal(ui.fullValue.textContent,'1');
  chart.step(1);
  assert.equal(ui.fullValue.textContent,'2');
  waiting[1]();
  await Promise.resolve();
  assert.equal(ui.fullValue.textContent,'22');
  assert.equal(current().id,'daily-1');
  assert.equal(current().reason,'refresh');
  update(snapshot(30));
  const filtered=snapshot(40);
  filtered.state={...filtered.state,range:'30d'};
  update(filtered);
  assert.equal(current().reason,'filter');
  assert.equal(ui.fullValue.textContent,'42');
  waiting[2]();
  await Promise.resolve();
  assert.equal(ui.fullValue.textContent,'42');
  const final=snapshot(50);
  final.state=filtered.state;
  update(final);
  abort.abort();
  waiting[3]();
  await Promise.resolve();
  assert.equal(ui.fullValue.textContent,'42');
});

test('daily and ribbon readings distinguish series with identical times in the list and in the title', t => {
  const { ui, chart, current, update } = panel(t);
  update(numeric(initial, lanes('daily'), lanes('trend')));
  for (const id of ['daily', 'trend']) {
    assert.equal(current().exhibit.id, id);
    assert.deepEqual(pressed(ui.facets), [['Claude', true], ['Codex', false]]);
    assert.deepEqual(rowsOf(ui.list).map(({ name, value, chosen }) => [name, value, chosen]), [['Nov 24', '1', true]]);
    assert.equal(ui.fullLabel.textContent, 'Claude · Nov 24');
    ui.facets.children[1].click();
    assert.equal(current().id, id + '-1');
    assert.deepEqual(pressed(ui.facets), [['Claude', false], ['Codex', true]]);
    assert.deepEqual(rowsOf(ui.list).map(({ name, value, chosen }) => [name, value, chosen]), [['Nov 24', '2', true]]);
    assert.equal(ui.fullLabel.textContent, 'Codex · Nov 24');
    chart.step(1);
    assert.equal(ui.fullLabel.textContent, 'Claude · Nov 24');
    chart.step(1);
    chart.travel(1);
  }
});

test('step wraps and travel remembers stable reading IDs through reordered refreshes', t => {
  const { chart, current, ui, update } = panel(t);
  const marked = () => rowsOf(ui.list).filter(row => row.chosen).map(row => row.value);
  const quota = meterChart(initial);
  const daily = lanes('daily');
  update(numeric(initial, quota, daily));
  assert.equal(current().reason, 'entry');
  assert.equal(current().id, quota.items[0].id);
  chart.step(-1);
  assert.equal(current().direction, -1);
  assert.equal(current().id, quota.items.at(-1).id);
  assert.equal(current().reason, 'selection');
  chart.step(1);
  assert.equal(current().id, quota.items[0].id);
  const chosen = quota.items[3];
  chart.select(chosen.id);
  assert.deepEqual(marked(), [chosen.text]);
  chart.travel(1);
  assert.equal(current().exhibit.id, 'quota-skyline');
  assert.equal(current().id, chosen.id);
  chart.travel(1);
  assert.equal(current().exhibit.id, 'daily');
  assert.equal(current().direction, 1);
  chart.step(1);
  chart.travel(-1);
  assert.equal(current().exhibit.id, 'quota-skyline');
  assert.equal(current().id, chosen.id);
  chart.travel(-1);
  assert.equal(current().direction, -1);
  assert.equal(current().id, chosen.id);
  quota.items.reverse();
  daily.items.reverse();
  Object.assign(chosen, { value: 0, text: '0%' });
  update(numeric(initial, daily, quota));
  assert.equal(current().reason, 'refresh');
  assert.equal(current().exhibit.id, 'quota');
  assert.equal(current().id, chosen.id);
  assert.equal(ui.value.textContent, '0%');
  assert.deepEqual(marked(), ['0%']);
  chart.travel(1);
  assert.equal(current().id, 'daily-1');
  chart.travel(-1);
  assert.equal(current().id, chosen.id);
  chart.travel(-1);
  const [, place, total] = ui.chartCount.textContent.match(/^(\d+) of (\d+)$/);
  assert.equal(place, total);
  assert.equal(rowsOf(ui.chartList).at(-1).chosen, true);
  chart.travel(1);
  assert.equal(current().id, chosen.id);
});

test('quota detail selection follows the account when its position, label and reading change', t => {
  const { update, current, pick, ui, actions } = panel(t);
  update(initial);
  pick(ui.chartList, 'Quota and next reset');
  const reading = current().exhibit.items.find(item => item.accountId === account);
  pick(ui.list, reading.label.split(' · ').slice(1).join(' · '));
  assert.equal(current().id, reading.id);
  const quota = structuredClone(initial.quota);
  quota.groups.reverse();
  const row = rows({ quota }).find(row => row.id === account);
  Object.assign(row, { label: 'Renamed', value: 0, valueText: '0' });
  update({ ...initial, quota });
  assert.equal(current().id, reading.id);
  assert.match(ui.fullLabel.textContent, /Renamed/);
  assert.equal(ui.value.textContent, '0%');
  ui.focus.onclick();
  assert.deepEqual(actions, [['analytics-focus', account]]);
});

test('a new reading is spoken once, unchanged numbers and freshness stay silent', t => {
  const { ui, chart, update } = panel(t);
  const spoken = ['spokenChart', 'spokenReading', 'fresh'];
  const listen = act => {
    const before = spoken.map(key => ui[key].nodes);
    act();
    return spoken.filter((key, i) => ui[key].nodes !== before[i]).map(key => ui[key].textContent);
  };
  const daily = lanes('daily'), data = numeric(initial, daily, lanes('trend'));
  assert.deepEqual(listen(() => update(data)).slice(0, 2), ['daily', 'Claude · Nov 24, 1']);
  assert.deepEqual(listen(() => chart.step(1)), ['Codex · Nov 24, 2']);
  assert.deepEqual(listen(() => update(data)), []);
  assert.deepEqual(listen(() => chart.health('{}', '{}', '{}')), []);
  Object.assign(daily, { max: 4 });
  Object.assign(daily.items[1], { value: 3, text: '3' });
  assert.deepEqual(listen(() => update(numeric(initial, daily, lanes('trend')))), ['Codex · Nov 24, 3']);
  assert.deepEqual(listen(() => chart.travel(1)), ['trend', 'Claude · Nov 24, 1']);
});

const offline = {
  analytics: { stale: true, note: 'Offline · data from 1m ago' },
  home: { statusLead: 'Offline', statusStrong: '1m ago', statusMore: 'cached readings' },
};
const asking = {
  analytics: { stale: true, updating: true, note: 'Updating · data from 1m ago' },
  home: { statusLead: 'Refreshing', statusStrong: '5 accounts' },
};
const told = ({ ui, chart, current }, ids) => ids.map(id => {
  chart.select(id);
  const item = current().exhibit.items.find(item => item.id === id);
  const [, name] = ui.list.querySelector('[aria-current=true]').children;
  return [readingText(item.text, item), ui.state.textContent, name.children.at(-1)?.textContent ?? '', ui.spokenReading.textContent.split(', ').at(-1)];
});

test('offline and while a kept answer is renewed, every reading says Cached on its sign, on the card, in the list and aloud, and stays what else it is', t => {
  const stage = panel(t), { chart, update, current } = stage;
  const quota = meterChart(initial), ids = quota.items.slice(0, 5).map(item => item.id);
  quota.max = 123;
  [{}, { state: 'partial' }, { state: 'over', value: 123, text: '123%' }, { state: 'unavailable', value: null, text: 'No reading' }, { state: 'cached' }]
    .forEach((change, i) => Object.assign(quota.items[i], change));
  update(numeric(initial, quota));
  const online = told(stage, ids);
  assert.deepEqual(online, [
    ['93%', '', '', '93%'], ['Partial 21%', 'Partial', 'Partial', 'Partial 21%'], ['123%', 'Over limit', 'Over limit', '123%'],
    ['No reading', '', '', 'No reading'], ['Cached 31%', 'Cached', 'Cached', 'Cached 31%'],
  ]);
  const saved = [
    ['Cached 93%', 'Cached', 'Cached', 'Cached 93%'], online[1], ['Cached 123%', 'Cached · Over limit', 'Cached · Over limit', 'Cached 123%'],
    online[3], online[4],
  ];
  const reading = { updating: true, note: 'Updating · 2 of 5 tools' }, failed = { stale: true, failed: true, note: "Couldn't update · data from 1m ago" };
  for (const [fresh, words] of [[reading, online], [asking.analytics, saved], [reading, online], [offline.analytics, saved], [asking.analytics, saved], [failed, saved], [{}, online]]) {
    chart.health(JSON.stringify(fresh), '{}', '{}');
    assert.deepEqual(told(stage, ids), words, fresh.note ?? 'online');
  }
  chart.select(ids[0]);
  chart.health(JSON.stringify(offline.analytics), '{}', '{}');
  assert.deepEqual([current().id, current().reason], [ids[0], 'refresh']);
});

test('offline, the meters and balances of Home say Cached, a gap and an account in trouble stay as they are', t => {
  const { chart, update, current } = panel(t, { page: 'home' });
  const shown = () => Object.fromEntries(['home-codex', 'home-cards', 'home-amounts', 'home-status'].map(id => {
    chart.turnTo(id);
    return [id, current().exhibit.items.map(item => [readingText(item.text, item), item.lapse ?? ''].join('|'))];
  }));
  update(homeOf([crowd[6], { ...crowd[7], status: 'Sign-in needed' }, crowd[12], crowd[13], crowd[15]]));
  const online = {
    'home-codex': ['Not reported|', '64%|', '31%|Sign-in needed, 3m ago', '100%|Sign-in needed, 3m ago'],
    'home-cards': ['Cached 22%|Cached, 3m ago', 'Cached 68.5%|Cached, 3m ago', '0%|', '4.2%|'],
    'home-amounts': ['12 credits · 3 banked|', '12 credits · 3 banked|'],
    'home-status': ['Unavailable|', 'Unavailable|', 'Usage unavailable|'],
  };
  const saved = {
    ...online,
    'home-codex': ['Not reported|', 'Cached 64%|', 'Cached 31%|Sign-in needed, 3m ago', 'Cached 100%|Sign-in needed, 3m ago'],
    'home-cards': [...online['home-cards'].slice(0, 2), 'Cached 0%|', 'Cached 4.2%|'],
    'home-amounts': ['Cached 12 credits · 3 banked|', 'Cached 12 credits · 3 banked|'],
  };
  const updated = { statusLead: 'Updated', statusStrong: 'just now', statusMore: 'live' };
  for (const [fresh, words] of [[updated, online], [asking.home, online], [offline.home, saved], [asking.home, saved], [offline.home, saved], [updated, online]]) {
    chart.health(JSON.stringify(fresh), '', '');
    assert.deepEqual(shown(), words, fresh.statusLead);
  }
});

test('newer numbers on their way in survive going offline', async t => {
  const waiting = [];
  const { chart, ui, update } = panel(t, { prepare: () => new Promise(resolve => waiting.push(resolve)) });
  const daily = lanes('daily');
  update(numeric(initial, daily));
  Object.assign(daily, { max: 5 });
  Object.assign(daily.items[0], { value: 3, text: '3' });
  update(numeric(initial, daily));
  chart.health(JSON.stringify(offline.analytics), '{}', '{}');
  for (const ready of waiting) ready();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual([ui.value.textContent, ui.state.textContent], ['3', 'Cached']);
});

test('cached overage displays both states in the short and expanded reading', t => {
  const { ui, update } = panel(t);
  const quota = meterChart(initial);
  quota.max = 123;
  Object.assign(quota.items[0], { state: 'over', cached: true, value: 123, text: '123%' });
  update(numeric(initial, quota));
  assert.equal(ui.value.textContent, '123%');
  assert.equal(ui.state.textContent, 'Cached · Over limit');
  assert.equal(ui.fullNote.textContent, 'Cached · Over limit');
});

test('filters show the accepted scope through a failed request and an old response', t => {
  const { ui, chart, actions, current, update, change } = panel(t);
  const data = numeric(initial, { id: 'models', label: 'Models', unit: 'USD', kind: 'stack',
    max: 1, items: [{ id: 'model', label: 'Model', value: 1, text: '$1', state: 'measured' }] });
  update(data);
  const controls = () => [ui.range.value, ui.provider.value, ui.measure.value];
  const accepted = ['7d', 'all', 'cost'];
  assert.deepEqual(controls(), accepted);
  assert.equal(ui.measure.parentElement.hidden, false);
  for (const [control, action, value] of [
    [ui.range, 'range', '24h'], [ui.provider, 'provider', 'claude'], [ui.measure, 'cbm-sort', 'tokens'],
  ]) {
    change(control, value);
    assert.deepEqual(actions.at(-1), ['analytics-' + action, value]);
    assert.deepEqual(controls(), accepted);
    chart.health('', '{"loading":true}', '');
    update(data);
    assert.equal(current().reason, 'refresh');
    assert.deepEqual(controls(), accepted);
    chart.health('', '{"error":"Range unavailable"}', '');
    assert.match(ui.fresh.textContent, /Range unavailable/);
    assert.equal(ui.fresh.classList['hx-warn'], true);
    assert.equal(ui.stale.textContent, 'Range unavailable');
    assert.deepEqual(controls(), accepted);
  }
  change(ui.range, '24h');
  chart.health('', '{"loading":true}', '');
  update(data);
  assert.deepEqual(controls(), accepted);
  update(numeric(view('24h-provider'), ...data.spatial.exhibits));
  chart.health('', '{}', '');
  assert.equal(current().reason, 'filter');
  assert.deepEqual(controls(), ['24h', 'claude', 'cost']);
  assert.equal(ui.fresh.classList['hx-warn'], false);
  assert.equal(ui.stale.textContent, '');
});

function quotaView(open) {
  const quota = structuredClone(opened.quota);
  const target = quota.focus.find(focus => focus.id === account);
  if (!open) {
    quota.focus = quota.focus.filter(focus => focus.id !== account);
    rows({ quota }).find(row => row.id === account).open = false;
  } else {
    target.compare = false;
    for (const stop of target.stops) stop.rows = stop.rows.slice(0, 1);
  }
  return { ...opened, quota };
}

const closed = quotaView(false);
const focused = quotaView(true);

const listed = { quota: 'Quota', 'info-quota': 'Quota and next reset' };

function requestHistory(controls, data, chartId, action) {
  const { update, pick, ui, chart, current, actions } = controls;
  update(data);
  pick(ui.chartList, listed[chartId]);
  assert.equal(current().exhibit.id, chartId);
  const reading = current().exhibit.items.find(item => item.accountId === account);
  chart.select(reading.id);
  assert.equal(ui.focus.hidden, false);
  assert.equal(ui.compare.hidden, action === 'focus');
  assert.equal(ui[action].caption, action === 'focus' ? 'Account history' : 'Compare');
  ui[action].onclick();
  assert.deepEqual(actions, [['analytics-' + action, account]]);
  return reading.id;
}

for (const action of ['focus', 'compare']) {
  for (const [source, destination] of [
    ['text', 'numeric'], ['numeric', 'text'], ['text', 'text'], ['numeric', 'numeric'],
  ]) {
    test(`${action} follows the requested account after an unrelated refresh (${source} to ${destination})`, t => {
      const controls = panel(t);
      const { current, update, ui } = controls;
      const pending = action === 'focus' ? closed : focused;
      const chartId = source === 'numeric' ? 'quota' : 'info-quota';
      const data = source === 'numeric' ? numeric(pending, meterChart(pending)) : pending;
      const selected = requestHistory(controls, data, chartId, action);
      update({ ...data, usage: { ...data.usage, statusNote: 'Updated other accounts' } });
      assert.equal(current().reason, 'refresh');
      assert.equal(current().exhibit.id, chartId);
      assert.equal(current().id, selected);
      const accepted = action === 'focus' ? focused : opened;
      const focus = accepted.quota.focus.find(focus => focus.id === account);
      const history = historyChart(focus);
      update(destination === 'numeric' ? numeric(accepted, meterChart(accepted), history) : accepted);
      assert.equal(current().reason, 'exhibit');
      assert.equal(current().exhibit.id, destination === 'numeric' ? history.id : 'info-focus-' + account);
      assert.equal(current().exhibit.kind, destination === 'numeric' ? 'ribbon' : 'deck');
      assert.match(current().exhibit.label, action === 'focus' ? /Quota history/ : /Compare quota/);
      assert.ok(ui.fullLabel.textContent.includes(focus.stops[0].time));
      assert.ok(ui.value.textContent.includes(focus.stops[0].rows[0].value));
    });
  }
}

test('quota details reach numeric history and fall back to stops when its ribbon is absent', t => {
  for (const withRibbon of [true, false]) {
    const controls = panel(t);
    requestHistory(controls, numeric(focused, meterChart(focused)), 'info-quota', 'compare');
    const history = historyChart(comparison);
    const charts = withRibbon ? [meterChart(opened), history] : [meterChart(opened)];
    controls.update(numeric(opened, ...charts));
    const { exhibit } = controls.current();
    assert.equal(exhibit.id, history.id);
    assert.equal(exhibit.kind, withRibbon ? 'ribbon' : 'deck');
    assert.equal(exhibit.items.length, withRibbon ? history.items.length : 200);
  }
});

test('stop comparison waits for the account history without the comparison overlay', t => {
  const { update, pick, current, ui, actions, chart } = panel(t);
  update(opened);
  pick(ui.chartList, 'Quota and next reset');
  chart.select(current().exhibit.items.find(item => item.accountId === account).id);
  assert.equal(ui.compare.hidden, false);
  assert.equal(ui.compare.caption, 'Stop comparing');
  ui.compare.onclick();
  assert.deepEqual(actions, [['analytics-compare', account]]);
  update(opened);
  assert.equal(current().exhibit.id, 'info-quota');
  update(focused);
  assert.equal(current().exhibit.id, 'info-focus-' + account);
  assert.match(current().exhibit.label, /Quota history/);
  assert.ok(!ui.value.textContent.includes(comparison.stops[0].rows[1].name));
});

test('a failed history request or manual chart change cancels a late jump', t => {
  for (const cancel of ['error', 'travel', 'list']) {
    const controls = panel(t);
    const { chart, current, update } = controls;
    requestHistory(controls, closed, 'info-quota', 'focus');
    if (cancel === 'error') chart.health('', '{"error":"History failed"}', '');
    else if (cancel === 'travel') chart.travel(1);
    else controls.pick(controls.ui.chartList, 'Usage totals');
    const chosen = current().exhibit.id;
    update(opened);
    assert.equal(current().exhibit.id, chosen);
    assert.equal(current().reason, 'refresh');
  }
});

for (const action of ['focus', 'compare']) {
  test(action + ' preserves the selected account and open history through changes in spatial availability', t => {
    const controls = panel(t);
    const { current, update } = controls;
    const pending = action === 'focus' ? closed : focused;
    requestHistory(controls, numeric(pending, meterChart(pending)), 'quota', action);
    update(pending);
    assert.equal(current().exhibit.id, 'info-quota');
    assert.equal(current().exhibit.items.find(i => i.id === current().id).accountId, account);
    const response = action === 'focus' ? focused : opened;
    const history = historyChart(response.quota.focus.find(f => f.id === account));
    const full = numeric(response, meterChart(response), history);
    update(full);
    assert.equal(current().exhibit.id, history.id);
    update(response);
    assert.equal(current().exhibit.id, 'info-focus-' + account);
    update(full);
    assert.equal(current().exhibit.id, history.id);
  });
}

const everyScene = ['beams', 'columns', 'deck', 'heat', 'ribbon', 'ring', 'skyline', 'stack'];
const chartOf = (id, kind, unit, ...items) => ({
  id, label: id, kind, unit, max: unit === '%' ? 100 : 12 * items.length,
  items: items.map((fields, i) => ({ id: id + '-' + i, label: 'Reading ' + i, text: '12', value: 12, state: 'measured', ...fields })),
});
const span = { at, end: at + 3600000, series: 'All' };
const usageCharts = [
  chartOf('trend', 'ribbon', 'tokens', span), chartOf('trend-cost', 'ribbon', 'USD', span), chartOf('models', 'stack', 'USD', {}),
  chartOf('donut', 'ring', 'tokens', {}), chartOf('tokens', 'stack', 'tokens', {}), chartOf('token-cost', 'stack', 'USD', {}),
  chartOf('cache', 'ring', 'tokens', {}), chartOf('cache-cost', 'columns', 'USD', {}),
  chartOf('heat', 'heat', 'tokens', { row: 1, col: 9 }), chartOf('daily', 'stack', 'USD', { ...span, row: 0, col: 0 }),
];
const usageView = numeric(initial, ...usageCharts, meterChart(initial));

function lap({ chart, current }, direction = 1) {
  const seen = [];
  do {
    seen.push(current().exhibit);
    chart.travel(direction);
  } while (current().exhibit.id !== seen[0].id);
  return seen;
}

test('eight swipes on Home or Analytics show all eight scenes, and a whole lap shows every chart once', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  const alone = lap(home);
  assert.ok(new Set(alone.map(sceneOf)).size < everyScene.length);
  home.update(usageView, 'analytics');
  const analytics = panel(t);
  analytics.update(usageView);
  for (const view of [home, analytics]) {
    const whole = lap(view);
    assert.deepEqual(whole.slice(0, 8).map(sceneOf).sort(), everyScene);
    assert.equal(new Set(whole.map(e => e.id)).size, whole.length);
    assert.deepEqual(lap(view, -1).map(e => e.id), [whole[0], ...whole.slice(1).reverse()].map(e => e.id));
  }
  const together = lap(home).map(e => e.id);
  for (const { id } of [...alone, ...usageCharts]) assert.ok(together.includes(id), id);
  assert.ok(together.includes('info-agenda'));
  assert.ok(!together.includes('quota') && !together.includes('info-kpis'));
});

test('charts of the same scene are spread over the lap, so the last swipes and the way back stay varied', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  home.update(usageView, 'analytics');
  const scenes = lap(home).map(sceneOf);
  const round = [...scenes, ...scenes];
  for (let i = 0; i < scenes.length; i++) {
    assert.ok(new Set(round.slice(i, i + 6)).size > 2, round.slice(i, i + 6).join(' '));
  }
});

test('usage numbers that arrive while a Home chart is shown leave it in place without an opening', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  home.chart.travel(1);
  const { exhibit, id } = home.current();
  for (const view of [usageView, { ...usageView, state: { ...usageView.state, range: '30d' } }]) {
    home.update(view, 'analytics');
    assert.equal(home.current().exhibit.id, exhibit.id);
    assert.equal(home.current().id, id);
    assert.equal(home.current().reason, 'refresh');
  }
});

test('a usage chart on Home has its range and filters, and a Home chart its account', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  home.update(usageView, 'analytics');
  assert.equal(home.ui.filtersOpen.hidden, true);
  assert.equal(home.ui.account.hidden, false);
  const { exhibit, id } = home.current();
  home.ui.inspect.onclick();
  home.ui.account.onclick();
  assert.deepEqual(home.pages.splice(0), [['inspect', 'home'], ['details', exhibit.items.find(i => i.id === id).accountId]]);
  home.pick(home.ui.chartList, 'trend');
  home.ui.inspect.onclick();
  assert.deepEqual(home.pages, [['inspect', 'analytics']]);
  assert.equal(home.ui.filtersOpen.hidden, false);
  assert.equal(home.ui.account.hidden, true);
  assert.equal(home.ui.range.value, usageView.state.range);
  assert.ok(home.ui.fresh.textContent.startsWith(usageView.usage.head.date));
  home.change(home.ui.range, '30d');
  assert.deepEqual(home.actions, [['analytics-range', '30d']]);
  home.update({ ...usageView, state: { ...usageView.state, range: '30d' } }, 'analytics');
  assert.equal(home.current().exhibit.id, 'trend');
  assert.equal(home.current().reason, 'filter');
});

test('old usage numbers say so on their own charts and leave the Home readings as they are', t => {
  const home = panel(t, { page: 'home' });
  const states = () => new Map(lap(home).map(e => [e.id, e.items.map(i => i.state)]));
  home.chart.health(JSON.stringify({ statusLead: 'Updated', statusStrong: 'just now' }), '', '');
  home.update(homeOf(crowd));
  home.update(usageView, 'analytics');
  const before = states();
  home.chart.health(JSON.stringify({ stale: true, note: 'From 2h ago' }), '', '', 'analytics');
  const after = states();
  assert.deepEqual(after.get('trend'), ['cached']);
  for (const [id, was] of before) if (id.startsWith('home-')) assert.deepEqual(after.get(id), was, id);
  assert.equal(home.ui.stale.textContent.includes('From 2h ago'), false);
  home.pick(home.ui.chartList, 'trend');
  assert.equal(home.ui.stale.textContent, 'From 2h ago');
});

test('the chart list on Home keeps the services together, ahead of the usage charts', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  const services = rowsOf(home.ui.chartList).map(row => row.name);
  home.update(usageView, 'analytics');
  const names = rowsOf(home.ui.chartList).map(row => row.name);
  const charts = services.filter(name => names.indexOf(name) < names.indexOf('trend'));
  assert.ok(charts.length > 2);
  assert.deepEqual(names.slice(0, charts.length), charts);
  assert.deepEqual(names.slice(charts.length, charts.length + usageCharts.length), usageCharts.map(e => e.label));
});

const changed = (fields, ...ids) => ({
  ...usageView, spatial: {
    ...usageView.spatial, exhibits: usageView.spatial.exhibits.map(e => ids.includes(e.id) ? { ...e, ...fields(e) } : e),
  },
});
const without = (...ids) => changed(() => ({ max: 1, items: [] }), ...ids);
const place = ({ ui }) => [ui.chartName.textContent, ui.chartCount.textContent];
const swipeTo = (shown, id) => {
  for (const { id: passed } of lap(shown)) {
    if (passed === id) return;
    shown.chart.travel(1);
  }
  assert.fail(id + ' never came round');
};

test('a usage chart whose readings run out keeps its place, its filters and its neighbours', t => {
  for (const page of ['home', 'analytics']) {
    for (const id of ['models', 'donut']) {
      const shown = panel(t, { page });
      if (page === 'home') shown.update(homeOf(crowd));
      shown.update(usageView, 'analytics');
      const order = lap(shown).map(e => e.id);
      swipeTo(shown, id);
      const before = place(shown);
      shown.update({ ...without(id), state: { ...usageView.state, range: '24h' } }, 'analytics');
      if (page === 'home') assert.deepEqual(place(shown), before);
      assert.equal(shown.ui.chartName.textContent, id);
      shown.ui.inspect.onclick();
      shown.change(shown.ui.range, 'custom');
      assert.deepEqual(shown.pages.splice(0), [['inspect', 'analytics'], ['inspect', 'analytics']]);
      assert.equal(shown.ui.empty.textContent, 'No readings in this view');
      assert.equal(shown.ui.filtersOpen.hidden, false);
      shown.update(usageView, 'analytics');
      assert.equal(shown.current().exhibit.id, id);
      assert.deepEqual(place(shown), before);
      swipeTo(shown, order[0]);
      assert.deepEqual(lap(shown).map(e => e.id), order);
    }
  }
});

test('the way back leads to the chart left behind although another one has run out of readings', t => {
  const home = panel(t, { page: 'home' });
  home.update(homeOf(crowd));
  home.update(usageView, 'analytics');
  for (const { id } of lap(home)) {
    home.update(usageView, 'analytics');
    swipeTo(home, id);
    const left = home.ui.chartName.textContent;
    home.chart.travel(1);
    home.update(without('donut'), 'analytics');
    home.chart.travel(-1);
    assert.equal(home.ui.chartName.textContent, left);
  }
});

test('a usage chart comes to Home with its first readings', t => {
  const home = panel(t, { page: 'home' });
  const listed = () => rowsOf(home.ui.chartList).map(row => row.name);
  home.update(homeOf(crowd));
  home.update(without('models'), 'analytics');
  assert.equal(listed().includes('models'), false);
  assert.equal(listed().includes('donut'), true);
  home.update(usageView, 'analytics');
  assert.equal(listed().includes('models'), true);
});

test('eight turns show all eight scenes from the chart the view opens on', t => {
  const zero = e => ({ max: 1, items: e.items.map(i => ({ ...i, text: '0', value: 0 })) });
  for (const [quiet, first] of [[[], 'trend'], [['trend'], 'trend-cost'], [['trend', 'trend-cost'], 'models']]) {
    const analytics = panel(t);
    analytics.update(changed(zero, ...quiet));
    const whole = lap(analytics);
    assert.equal(whole[0].id, first);
    assert.deepEqual(whole.slice(0, 8).map(sceneOf).sort(), everyScene);
    analytics.update(usageView);
    assert.deepEqual(lap(analytics).map(e => e.id), whole.map(e => e.id));
  }
});

test('Home offers filters and names a range on the charts they change, Analytics on every chart', t => {
  for (const page of ['home', 'analytics']) {
    const shown = panel(t, { page });
    if (page === 'home') shown.update(homeOf(crowd));
    shown.update(usageView, 'analytics');
    for (const [id, follows] of [['info-agenda', page === 'analytics'], ['trend', true]]) {
      swipeTo(shown, id);
      assert.equal(shown.ui.filtersOpen.hidden, !follows, page + ' ' + id);
      assert.equal(shown.ui.fresh.textContent.startsWith(usageView.usage.head.date), follows, page + ' ' + id);
    }
  }
});
