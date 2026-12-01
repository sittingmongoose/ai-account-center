// The page tables live in the wasm runtime; install the seam from their canonical files before any call.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import test from 'node:test';
import assert from 'node:assert/strict';

process.env.TZ = 'UTC';
const { quotaView, agendaView, focusChart, quotaAccounts, project, historyOf, sparkRuns } = await import('../public/analytics-quota.mjs');

const now = Date.parse('2026-10-01T12:00:00Z');
const iso = t => new Date(t).toISOString();
const H = 3_600_000;
const point = (t, usedPercent, extra = {}) => ({ sampledAt: iso(t), observedAt: iso(t), usedPercent, remainingPercent: usedPercent === null ? null : 100 - usedPercent, used: null, limit: null, remaining: null, resetAt: iso(now + 48 * H), expiresAt: null, status: 'ok', source: 'Native quota', platform: 'ubuntu', isActive: false, ...extra });
const win = (key, label, usedPercent, extra = {}) => ({ key, label, kind: 'rate_limit', usedPercent, remainingPercent: usedPercent === null ? null : 100 - usedPercent, used: null, limit: null, remaining: null, unit: null, windowMinutes: key === 'five_hour' ? 300 : 10080, resetAt: iso(now + 48 * H), expiresAt: null, ...extra });
const account = (id, provider, email, windows, extra = {}) => ({ id, provider, providerLabel: provider, email, label: email, plan: 'Pro', platform: 'ubuntu', status: 'ok', source: 'Native quota', isActive: false, windows, ...extra });

// history: codex-b climbs 40 -> 60, has a missing sample, then the weekly window resets and starts again at 5
const resetAt = now - 6 * H;
const codexBHistory = [point(now - 10 * H, 40, { resetAt: iso(resetAt) }), point(now - 9 * H, null, { status: 'unavailable', resetAt: iso(resetAt) }), point(now - 8 * H, 60, { resetAt: iso(resetAt), isActive: true }), point(now - 5 * H, 5, { isActive: true }), point(now - 2 * H, 8, { isActive: true })];
const analytics = {
  history: { oldestSampleAt: iso(now - 12 * H) },
  accounts: [
    account('codex:b', 'codex', 'b@example.test', [{ ...win('seven_day', 'Weekly usage', 9), points: codexBHistory }]),
    account('codex:a', 'codex', 'a@example.test', [{ ...win('seven_day', 'Weekly usage', 97), points: [point(now - 6 * H, 96), point(now - 1 * H, 97)] }]),
    account('claude:max', 'claude', 'm@example.test', [{ ...win('seven_day', 'Weekly usage', 20), points: [point(now - 3 * H, 20)] }, { ...win('seven_day_fable', 'Weekly Fable usage', 90), points: [point(now - 3 * H, 90)] }], { plan: 'max' }),
    account('kimi-code:k', 'kimi-code', 'k@example.test', [{ ...win('weekly', 'Weekly', 1), points: [point(now - 3 * H, 1)] }]),
  ],
};
const dashboard = {
  accounts: [
    account('codex:a', 'codex', 'a@example.test', [win('seven_day', 'Weekly usage', 97)]),
    account('codex:b', 'codex', 'b@example.test', [win('seven_day', 'Weekly usage', 9, { resetAt: iso(now + 100 * H) }), win('five_hour', '5-hour', null)], { isActive: true }),
    account('claude:max', 'claude', 'm@example.test', [win('seven_day', 'Weekly usage', 20, { resetAt: iso(now + 30 * H) }), win('seven_day_fable', 'Weekly Fable usage', 90, { resetAt: iso(now + 30 * H) }),
      { key: 'prepaid', label: 'Additional credit pack', kind: 'balance', unit: 'credits', remaining: 20000, limit: 20000, used: 0, expiresAt: iso(now + 26 * H) },
      { key: 'spent', label: 'Additional credit pack 2', kind: 'balance', unit: 'credits', remaining: 0, limit: 100, used: 100, expiresAt: iso(now + 26 * H) }], { plan: 'max' }),
    account('kimi-code:k', 'kimi-code', 'k@example.test', [win('weekly', 'Weekly', null, { resetAt: iso(now + 3 * H) })]),
  ],
};

test('quota history: one row per account by identity, the main window never Fable, missing readings unavailable', () => {
  const view = quotaView(analytics, { now, dashboard });
  assert.deepEqual(view.groups.map(g => g.provider), ['claude', 'codex', 'kimi-code']);
  const codex = view.groups.find(g => g.provider === 'codex');
  // ordered by identity: the live account is not moved first
  assert.deepEqual(codex.rows.map(r => r.id), ['codex:a', 'codex:b']);
  assert.equal('active' in codex.rows[1], false);
  assert.equal(codex.meta, '2 accounts · weekly window');
  const claude = view.groups.find(g => g.provider === 'claude').rows[0];
  assert.equal(claude.valueText, '20');
  const kimi = view.groups.find(g => g.provider === 'kimi-code').rows[0];
  assert.equal(kimi.hasValue, false);
  assert.equal(kimi.valueText, '');
  assert.equal(kimi.next, 'in 3h 0m');
  assert.equal(codex.rows[0].sev, 2);
});

const antigravityId = 'antigravity:profile:fixture';
const appWeekly = win('gemini-weekly', 'Gemini weekly', 12);
const cliWeekly = win('cli-gemini-weekly', 'Gemini weekly', 34);
const agyAccount = windows => account(antigravityId, 'antigravity', 'agy@example.test', windows);

function antigravityQuota(current, history) {
  const payload = {
    range: { from: iso(now - 7 * H), to: iso(now) },
    history: { oldestSampleAt: iso(now - 7 * H) },
    accounts: [agyAccount(history)],
  };
  return quotaView(payload, { now, dashboard: { accounts: [agyAccount(current)] }, open: new Set([antigravityId]) });
}

test('Antigravity charts T3 Gemini weekly first and the app Gemini weekly second', () => {
  const view = antigravityQuota([appWeekly, win('cli-gemini-5h', 'Gemini 5-hour', 50), cliWeekly], [
    { ...appWeekly, points: [point(now - H, 11)] },
    { ...cliWeekly, points: [point(now - H, 0), point(now - H / 2, 31)] },
  ]);
  const row = view.groups[0].rows[0];
  assert.equal(row.valueText, '34');
  assert.equal(row.points, 2);
  const chart = view.focus[0];
  assert.deepEqual(chart.legend.filter(l => l.kind === 'series').slice(0, 2).map(l => l.name), [
    'Gemini weekly, in T3 (Antigravity CLI)',
    'Gemini weekly, in the Antigravity app',
  ]);
  assert.deepEqual(chart.stops.find(s => !s.proj).rows.slice(0, 2).map(r => r.value), ['0%', '11%']);
});

test('Antigravity names missing T3 history even when the app and a live T3 reading are available', () => {
  for (const current of [[appWeekly, cliWeekly], [appWeekly]]) {
    const view = antigravityQuota(current, [
      { ...appWeekly, points: [point(now - H, 11)] },
      { ...cliWeekly, points: [point(now - 8 * H, 23), point(now - H, null, { status: 'unavailable' })] },
    ]);
    const row = view.groups[0].rows[0];
    assert.equal(row.na, 'No T3 Gemini weekly history in this range');
    assert.equal(row.hasValue, current.includes(cliWeekly));
    assert.equal(row.points, 0);
    assert.equal(row.calmLine, '');
    const chart = view.focus[0];
    assert.match(chart.foot, /No T3 Gemini weekly history in this range/);
    const history = chart.stops.find(s => !s.proj);
    assert.deepEqual(history.rows.map(r => r.value), ['no reading', '11%']);
    assert.equal(chart.shapes.find(s => s.stroke === 'series' && s.shade === 0).d, '');
  }
});

test('sparklines are the window\'s own steps: gaps stay gaps and a reset starts a fresh run', () => {
  const row = quotaView(analytics, { now, dashboard }).groups.find(g => g.provider === 'codex').rows.find(r => r.id === 'codex:b');
  assert.equal(row.points, 4);
  // 40 then a gap: the first run ends at the unavailable sample and the next run starts afresh
  const calmRuns = row.calmLine.match(/M/g).length;
  assert.ok(calmRuns >= 3);
  assert.equal(row.na, '');
  // history is merged by key but never across accounts
  assert.equal(historyOf(analytics.accounts[0], 'seven_day').filter(p => p.v !== null).length, 4);
});

test('hidden providers are left out of the quota history and the agenda', () => {
  const hidden = new Set(['kimi-code']);
  assert.equal(quotaView(analytics, { now, dashboard, hidden }).groups.some(g => g.provider === 'kimi-code'), false);
  const agenda = agendaView(analytics, { now, dashboard, hidden });
  assert.equal([...agenda.a, ...agenda.b].some(r => r.provider === 'kimi-code'), false);
});

test('accounts hidden from the dashboard one by one leave Analytics; the tray switch never does', () => {
  const ids = ctx => quotaAccounts(analytics, { now, ...ctx }).map(a => a.id);
  const all = ids({ dashboard });
  assert.ok(all.includes('codex:a') && all.includes('codex:b'));
  // by the saved list
  const byList = { ...dashboard, settings: { hiddenAccountIds: ['codex:a'] } };
  assert.deepEqual(ids({ dashboard: byList }), all.filter(id => id !== 'codex:a'));
  // by the row's own flag
  const byFlag = { ...dashboard, accounts: dashboard.accounts.map(a => a.id === 'codex:b' ? { ...a, hidden: true } : a) };
  assert.deepEqual(ids({ dashboard: byFlag }), all.filter(id => id !== 'codex:b'));
  // hidden only from the tray: still on Analytics
  const trayOnly = { ...dashboard, settings: { trayHiddenAccountIds: ['codex:a'] }, accounts: dashboard.accounts.map(a => a.id === 'codex:a' ? { ...a, trayHidden: true } : a) };
  assert.deepEqual(ids({ dashboard: trayOnly }), all);
  // the agenda follows the same list
  const agendaWith = ctx => JSON.stringify(agendaView(analytics, { now, ...ctx }));
  assert.ok(agendaWith({ dashboard: byFlag }).includes('a@example.test'));
  assert.equal(agendaWith({ dashboard: byList }).includes('a@example.test'), false);
});

test('focus chart labels never overlap each other and stay inside the chart', () => {
  const accounts = quotaAccounts(analytics, { now, dashboard });
  for (const [id, compare] of [['codex:b', false], ['codex:b', true], ['claude:max', false]]) {
    const f = focusChart(accounts.find(a => a.id === id), analytics, { now, width: 900, height: 270, compare, accounts });
    for (const l of f.labels) {
      assert.ok(l.px >= -0.5 && l.px + l.pw <= f.w + 0.5 && l.py >= -0.5 && l.py + l.ph <= f.h + 0.5, `${l.text} inside`);
    }
    for (let i = 0; i < f.labels.length; i++) for (let j = i + 1; j < f.labels.length; j++) {
      const a = f.labels[i], b = f.labels[j];
      const overlap = a.px < b.px + b.pw && a.px + a.pw > b.px && a.py < b.py + b.ph && a.py + a.ph > b.py;
      assert.equal(overlap, false, `${a.text} / ${b.text}`);
    }
    assert.ok(f.lut.every(i => i >= 0 && i < f.stops.length));
  }
});

test('focus charts: no switch threshold, compare overlays without adding, Fable stays its own series', () => {
  const accounts = quotaAccounts(analytics, { now, dashboard });
  const codexB = accounts.find(a => a.id === 'codex:b');
  const one = focusChart(codexB, analytics, { now, width: 900, height: 270, compare: false, accounts });
  // Account switching was removed: no chart marks an auto-switch point.
  assert.equal(one.labels.some(l => l.text.startsWith('AUTO-SWITCH')), false);
  assert.equal(one.labels.some(l => l.text.startsWith('ACTIVE')), false);
  assert.equal(one.legend.some(l => l.kind === 'thr'), false);
  assert.equal(one.legend.some(l => l.kind === 'active'), false);
  const cmp = focusChart(codexB, analytics, { now, width: 900, height: 270, compare: true, accounts });
  assert.equal(cmp.legend.filter(l => l.kind === 'series').length, 2);
  assert.match(cmp.foot, /never added together/);
  const claude = focusChart(accounts.find(a => a.id === 'claude:max'), analytics, { now, width: 900, height: 270, accounts });
  assert.deepEqual(claude.legend.filter(l => l.kind === 'series').map(l => l.name), ['Fable weekly', 'Weekly usage']);
});

// Deep review 2026-11-26 (Astra, Medium): with the "(active)" suffix gone, two quota histories with the same name before
// the @ read "sam" twice in Compare. Colliding names keep their full addresses in the legend, the line labels and
// the hover rows; distinct ones stay short.
test('Compare tells two accounts with the same name before the @ apart', () => {
  const twins = {
    history: analytics.history,
    accounts: [
      account('codex:alpha', 'codex', 'sam@alpha.example', [{ ...win('seven_day', 'Weekly usage', 44), points: [point(now - 6 * H, 40), point(now - 1 * H, 44)] }]),
      account('codex:beta', 'codex', 'sam@beta.example', [{ ...win('seven_day', 'Weekly usage', 31), points: [point(now - 6 * H, 30), point(now - 1 * H, 31)] }]),
      account('codex:c', 'codex', 'c@example.test', [{ ...win('seven_day', 'Weekly usage', 12), points: [point(now - 6 * H, 10), point(now - 1 * H, 12)] }]),
    ],
  };
  const board = { accounts: twins.accounts.map(({ id, provider, email, windows }) => account(id, provider, email, windows.map(({ points, ...w }) => w))) };
  board.accounts[0].isActive = true;
  const accounts = quotaAccounts(twins, { now, dashboard: board });
  const f = focusChart(accounts.find(a => a.id === 'codex:alpha'), twins, { now, width: 900, height: 270, compare: true, accounts });
  const names = f.legend.filter(l => l.kind === 'series').map(l => l.name);
  assert.deepEqual([...names].sort(), ['c', 'sam@alpha.example', 'sam@beta.example']);
  const last = f.stops.filter(x => !x.proj).at(-1).rows.map(r => `${r.name} ${r.value}`);
  assert.ok(last.includes('sam@alpha.example 44%') && last.includes('sam@beta.example 31%'), last.join(' | '));
  assert.equal(f.labels.some(l => /^sam \d/.test(l.text)), false);
});

test('projections come only from readings of the current reset period', () => {
  const accounts = quotaAccounts(analytics, { now, dashboard });
  const b = accounts.find(a => a.id === 'codex:b');
  const p = project(b, b.windows.find(w => w.key === 'seven_day'), now);
  // only two post-reset readings in the same reset period: too little data
  assert.equal(p.kind, 'thin');
  assert.equal(project(b, b.windows.find(w => w.key === 'five_hour'), now).kind, 'na');
});

test('the agenda merges same-minute resets, names expiries with what is left and drops spent packs', () => {
  const agenda = agendaView(analytics, { now, dashboard });
  const rows = [...agenda.a, ...agenda.b];
  const lines = rows.filter(r => r.kind === 'line');
  const merged = lines.find(r => r.who === 'm@example.test' && /limits reset/.test(r.what));
  assert.equal(merged.what, 'Weekly and Fable limits reset');
  assert.equal(merged.now.map(r => r.text).join(''), 'now 20% and 90% used');
  const pack = lines.find(r => r.what === 'Credit pack expires');
  assert.equal(pack.now.map(r => r.text).join(''), '20,000 credits left');
  assert.equal(lines.filter(r => r.what === 'Credit pack expires').length, 1);
  assert.deepEqual(rows.filter(r => r.kind === 'day').map(r => r.day), ['Today', 'Tomorrow', 'Sat, Oct 3', 'Mon, Oct 5']);
  const kimi = lines.find(r => r.who === 'k@example.test');
  assert.equal(kimi.rel, 'in 3h 0m');
  assert.deepEqual(kimi.now, []);
});

test('F6: a current reading from before a passed reset is no current reading in the quota history', () => {
  const stale = account('codex:stale', 'codex', 'stale@example.test', [win('seven_day', 'Weekly usage', 97, { resetAt: iso(now - H) })], { sampledAt: iso(now - 2 * H) });
  const fresh = account('codex:fresh', 'codex', 'fresh@example.test', [win('seven_day', 'Weekly usage', 4, { resetAt: iso(now - H) })], { sampledAt: iso(now - 0.5 * H) });
  const [a, b] = quotaAccounts({ accounts: [] }, { now, dashboard: { accounts: [stale, fresh] } });
  assert.equal(a.windows[0].used, null);
  assert.equal(b.windows[0].used, 4);
  assert.equal(project(a, a.windows[0], now).kind, 'na');
});

test('phone focus charts (350x180, 600x220): labels never overlap and the lookup stays valid', () => {
  const accounts = quotaAccounts(analytics, { now, dashboard });
  for (const [width, height] of [[350, 180], [600, 220]]) {
    const f = focusChart(accounts.find(a => a.id === 'codex:b'), analytics, { now, width, height, accounts });
    assert.equal(f.w >= 320 && f.h >= 160, true);
    assert.ok(f.plot.w > 0 && f.plot.h > 0);
    for (const l of f.labels) {
      assert.ok(l.px >= -0.5 && l.px + l.pw <= f.w + 0.5 && l.py >= -0.5 && l.py + l.ph <= f.h + 0.5, `${l.text} inside ${width}x${height}`);
    }
    for (let i = 0; i < f.labels.length; i++) for (let j = i + 1; j < f.labels.length; j++) {
      const a = f.labels[i], b = f.labels[j];
      const overlap = a.px < b.px + b.pw && a.px + a.pw > b.px && a.py < b.py + b.ph && a.py + a.ph > b.py;
      assert.equal(overlap, false, `${width}x${height}: ${a.text} / ${b.text}`);
    }
    assert.ok(f.stops.length > 0 && f.lut.every(i => i >= 0 && i < f.stops.length));
  }
});

// AAC-FOLLOWUPS compare-chart-label-overlap (hotfix 28 device check, iPhone portrait): Compare weekly across four
// Claude accounts, three of them at the same 20% and one with a long address at 93%. The three end labels sat on a
// 14 px pitch, under 1 px apart at Martian Mono's real extent (ascent 11 px, descent 2.2 px at 11 px), and the long
// address's label did not fit the observed half of a phone chart and was dropped, leaving its line unnamed.
test('Compare end labels on a phone: one per account, clear of every other label, long names shortened', () => {
  const ASC = 11, DESC = 2.2, GAP = 2;
  const climb = (from, to) => [point(now - 30 * H, from), point(now - 12 * H, (from + to) / 2), point(now - 1 * H, to)];
  const weekly = (used, from) => [{ ...win('seven_day', 'Weekly usage', used, { resetAt: iso(now + 50 * H) }), points: climb(from, used) }];
  const four = {
    history: { oldestSampleAt: iso(now - 40 * H) },
    accounts: [
      account('claude:one', 'claude', 'one.claude@example.invalid', weekly(20, 12)),
      account('claude:twin-alpha', 'claude', 'sam@alpha.example', weekly(20, 12)),
      account('claude:twin-beta', 'claude', 'sam@beta.example', weekly(20, 12)),
      account('claude:two', 'claude', 'a.very.long.example.name@example.invalid', weekly(93, 60)),
    ],
  };
  const board = { accounts: four.accounts.map(({ id, provider, email, windows }) => account(id, provider, email, windows.map(({ points, ...w }) => w))) };
  const accounts = quotaAccounts(four, { now, dashboard: board });
  const text = l => ({ x0: l.x, x1: l.x + l.w, y0: l.y - ASC, y1: l.y + DESC });
  const apart = (a, b) => a.x1 + GAP <= b.x0 || b.x1 + GAP <= a.x0 || a.y1 + GAP <= b.y0 || b.y1 + GAP <= a.y0;
  for (const [width, height] of [[340, 180], [358, 180], [442, 220], [466, 220]]) {
    const f = focusChart(accounts.find(a => a.id === 'claude:one'), four, { now, width, height, compare: true, accounts });
    const names = f.legend.filter(l => l.kind === 'series').map(l => l.name);
    assert.equal(names.length, 4);
    const ends = f.labels.filter(l => l.color === 'series-ink');
    // every line is named at its end: the full name, or its start ending in an ellipsis, then the value
    for (const name of names) {
      const own = ends.filter(l => { const m = l.text.match(/^(.*) (\d+)%$/); return m && (m[1] === name || (m[1].endsWith('…') && m[1].length > 4 && name.startsWith(m[1].slice(0, -1)))); });
      assert.equal(own.length, 1, `${width}x${height}: one end label for ${name}: ${ends.map(l => l.text).join(' | ')}`);
    }
    assert.ok(ends.some(l => l.text.endsWith(' 93%')), `${width}x${height}: the 93% line is named`);
    // an end label's drawn text stays clear of every other label's drawn text
    for (const e of ends) for (const o of f.labels) {
      if (o === e) continue;
      assert.ok(apart(text(e), text(o)), `${width}x${height}: "${e.text}" at ${e.y} is too close to "${o.text}" at ${o.y}`);
    }
    for (const l of ends) assert.ok(l.px >= -0.5 && l.px + l.pw <= f.w + 0.5 && l.py >= -0.5 && l.py + l.ph <= f.h + 0.5, `${l.text} inside ${width}x${height}`);
  }
});

test('Compare end labels: two lines at nearly the same value stay apart', () => {
  const ASC = 11, DESC = 2.2, GAP = 2;
  const close = (used) => [{ ...win('seven_day', 'Weekly usage', used, { resetAt: iso(now + 50 * H) }), points: [point(now - 12 * H, used - 2), point(now - H, used)] }];
  const pair = {
    history: { oldestSampleAt: iso(now - 40 * H) },
    accounts: [
      account('claude:close-one', 'claude', 'close.one@example.invalid', close(20)),
      account('claude:close-two', 'claude', 'close.two@example.invalid', close(20.1)),
    ],
  };
  const board = { accounts: pair.accounts.map(({ id, provider, email, windows }) => account(id, provider, email, windows.map(({ points, ...w }) => w))) };
  const accounts = quotaAccounts(pair, { now, dashboard: board });
  const f = focusChart(accounts[0], pair, { now, width: 375, height: 180, compare: true, accounts });
  const ends = f.labels.filter(l => l.color === 'series-ink');
  assert.equal(ends.length, 2, `both end labels: ${ends.map(l => l.text).join(' | ')}`);
  const box = l => ({ x0: l.x, x1: l.x + l.w, y0: l.y - ASC, y1: l.y + DESC });
  const apart = (a, b) => a.x1 + GAP <= b.x0 || b.x1 + GAP <= a.x0 || a.y1 + GAP <= b.y0 || b.y1 + GAP <= a.y0;
  assert.ok(apart(box(ends[0]), box(ends[1])), `${ends[0].text} at ${ends[0].y} is too close to ${ends[1].text} at ${ends[1].y}`);
});

test('Compare end labels use the free vertical space before dropping one', () => {
  const ASC = 11, DESC = 2.2, GAP = 2;
  const spread = [5, 23, 41, 59, 77, 95];
  const six = {
    history: { oldestSampleAt: iso(now - 40 * H) },
    accounts: spread.map((used, i) => account(`claude:spread-${i}`, 'claude', `spread${i}@example.invalid`, [
      { ...win('seven_day', 'Weekly usage', used, { resetAt: iso(now + 50 * H) }), points: [point(now - 30 * H, Math.max(0, used - 8)), point(now - 12 * H, Math.max(0, used - 3)), point(now - H, used)] },
    ])),
  };
  const board = { accounts: six.accounts.map(({ id, provider, email, windows }) => account(id, provider, email, windows.map(({ points, ...w }) => w))) };
  const accounts = quotaAccounts(six, { now, dashboard: board });
  const f = focusChart(accounts[0], six, { now, width: 600, height: 220, compare: true, accounts });
  const ends = f.labels.filter(l => l.color === 'series-ink');
  assert.equal(ends.length, spread.length, `one end label per account: ${ends.map(l => l.text).join(' | ')}`);
  const box = l => ({ x0: l.x, x1: l.x + l.w, y0: l.y - ASC, y1: l.y + DESC });
  const apart = (a, b) => a.x1 + GAP <= b.x0 || b.x1 + GAP <= a.x0 || a.y1 + GAP <= b.y0 || b.y1 + GAP <= a.y0;
  for (const e of ends) for (const o of f.labels) {
    if (o === e) continue;
    assert.ok(apart(box(e), box(o)), `"${e.text}" at ${e.y} is too close to "${o.text}" at ${o.y}`);
  }
});

test('Compare end labels keep the line order when close values crowd the bottom', () => {
  const close = [20, 20.1, 20.2, 20.3, 20.4, 20.5];
  const six = {
    history: { oldestSampleAt: iso(now - 40 * H) },
    accounts: close.map((used, i) => account(`claude:close-${i}`, 'claude', `close${i}@example.invalid`, [
      { ...win('seven_day', 'Weekly usage', used, { resetAt: iso(now + 50 * H) }), points: [point(now - 12 * H, used - 2), point(now - H, used)] },
    ])),
  };
  const board = { accounts: six.accounts.map(({ id, provider, email, windows }) => account(id, provider, email, windows.map(({ points, ...w }) => w))) };
  const accounts = quotaAccounts(six, { now, dashboard: board });
  const f = focusChart(accounts[0], six, { now, width: 600, height: 220, compare: true, accounts });
  const ends = f.labels.filter(l => l.color === 'series-ink');
  assert.equal(ends.length, close.length, `one end label per account: ${ends.map(l => `${l.text}@${l.y}`).join(' | ')}`);
  for (let n = 1; n < ends.length; n++) assert.ok(ends[n].y > ends[n - 1].y, `${ends[n - 1].text} at ${ends[n - 1].y} stays above ${ends[n].text} at ${ends[n].y}`);
});

test('scoped weeklies: model names in rows and agenda, binding considers aggregate plus scoped', async () => {
  const { bindingWeekly } = await import('../public/analytics-quota.mjs');
  const scopedDash = { accounts: [account('claude:scoped', 'claude', 's@example.test', [
    win('seven_day', 'Weekly usage', 20, { resetAt: iso(now + 10 * H) }),
    win('seven_day_opus', 'Weekly Opus usage', 90, { resetAt: iso(now + 10 * H) }),
    win('seven_day_sonnet', 'Weekly Sonnet usage', 40, { resetAt: iso(now + 30 * H) }),
  ]) ] };
  const emptyAnalytics = { history: { oldestSampleAt: iso(now - 24 * H) }, accounts: [] };
  const accounts = quotaAccounts(emptyAnalytics, { now, dashboard: scopedDash });
  const opusShort = accounts[0].windows.find(w => w.key === 'seven_day_opus').short;
  assert.equal(opusShort, 'Opus');
  // the binding weekly is the tightest of aggregate + scoped, not only Fable
  const raw = scopedDash.accounts[0];
  assert.equal(bindingWeekly(raw)?.key, 'seven_day_opus');
  const agenda = agendaView(emptyAnalytics, { now, dashboard: scopedDash });
  const lines = [...agenda.a, ...agenda.b].filter(r => r.kind === 'line');
  // same-minute aggregate + opus reset is named from the window labels
  assert.equal(lines.some(r => r.what === 'Weekly and Opus limits reset'), true);
  assert.equal(lines.some(r => /Opus/.test(r.what)), true);
  // a separate sonnet reset stands on its own with its own name
  assert.equal(lines.some(r => r.what === 'Weekly Sonnet limit resets'), true);
  // windowMinutes null: key-declared cadence stays honest, label-only claims do not invent one
  const nullDash = { accounts: [account('claude:null', 'claude', 'n@example.test', [
    win('seven_day_opus', 'Weekly Opus usage', 50, { windowMinutes: null, resetAt: iso(now + 10 * H) }),
    win('custom', 'Weekly Custom usage', 10, { windowMinutes: null, resetAt: iso(now + 10 * H) }),
  ]) ] };
  const nullAccounts = quotaAccounts(emptyAnalytics, { now, dashboard: nullDash });
  assert.equal(nullAccounts[0].windows.find(w => w.key === 'seven_day_opus').period, 'week');
  assert.equal(nullAccounts[0].windows.find(w => w.key === 'seven_day_opus').short, 'Opus');
  assert.equal(nullAccounts[0].windows.find(w => w.key === 'custom').period, 'other');
  // main window never mistakes a scoped weekly for the account weekly, Fable included
  const scopedOnly = { provider: 'claude', windows: [win('seven_day_opus', 'Weekly Opus usage', 90)] };
  const { mainWindow } = await import('../public/analytics-quota.mjs');
  assert.equal(mainWindow(scopedOnly), null);
});

test('Antigravity charts its history within its own range offsets, not the shared axis', () => {
  // Antigravity's clock is its own range: readings before `from` or after `to` stay out of its
  // charts even when they sit inside the shared 7-day axis; other providers keep them.
  const range = { from: iso(now - 48 * H), to: iso(now - 6 * H) };
  const before = point(now - 72 * H, 10);
  const inside = point(now - 24 * H, 30);
  const after = point(now - 2 * H, 60);
  const history = [{ ...cliWeekly, points: [before, inside, after] }];
  const payload = { range, history: { oldestSampleAt: iso(now - 7 * 24 * H) }, accounts: [agyAccount(history)] };
  const acc = quotaAccounts(payload, { now, dashboard: { accounts: [agyAccount([cliWeekly])] } })[0];
  const w = acc.windows.find(x => x.key === 'cli-gemini-weekly');
  const spark = sparkRuns(acc, w, now - 7 * 24 * H, now, range);
  assert.equal(spark.points, 1);
  const chart = focusChart(acc, payload, { now, accounts: [acc] });
  const observed = chart.stops.filter(s => !s.proj);
  assert.equal(observed.length, 2);
  assert.equal(observed[0].rows[0].value, '30%');
  // The same timestamps on a Codex weekly keep every reading: the offsets are Antigravity's own.
  const codexRaw = account('codex:offsets', 'codex', 'offsets@example.test', [
    { ...win('seven_day', 'Weekly usage', 34), points: [before, inside, after] },
  ]);
  const codexAcc = quotaAccounts({ accounts: [codexRaw] }, { now, dashboard: { accounts: [codexRaw] } })[0];
  const codexSpark = sparkRuns(codexAcc, codexAcc.windows[0], now - 7 * 24 * H, now, range);
  assert.equal(codexSpark.points, 3);
});

// Port question answer (2026-12-01): the quota chart's label boxes are measured at this exact
// advance. A font or size change must move this test with the measurement, not drift silently.
test('MONO_ADVANCE stays the measured Martian Mono 0.65 em at 11 px', async () => {
  const { MONO_ADVANCE } = await import('../public/analytics-quota.mjs');
  assert.equal(MONO_ADVANCE, 7.15);
});
