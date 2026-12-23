import assert from 'node:assert/strict';
import test from 'node:test';
import { aged, catalogue } from '../hologram/catalog.js';
import { compareWindows } from '../hologram/guides.js';
import { inkCount, pigment } from '../hologram/layout.js';
import { chartList, inked, listing, plate, readingList } from '../hologram/listing.js';
import { crowd, homeOf, quotaOf, twice } from './fixtures/account-crowd.mjs';
import { Part, pageStandIn } from './fixtures/page-parts.mjs';

const charts = accounts => compareWindows([...catalogue('home', homeOf(accounts)), quotaOf(accounts)]);
const crowds = { 'a crowd of accounts': crowd, 'twice the crowd': twice(crowd) };
const labelled = (list, label) => list.find(chart => chart.label === label);
const itemsOf = ({ groups }) => groups.flatMap(group => group.rows.map(row => row.item));

for (const [size, accounts] of Object.entries(crowds)) {
  test(`with ${size} every chart lists each reading once, under its own provider, and no two rows read alike`, () => {
    for (const chart of charts(accounts)) {
      const model = listing(chart), items = itemsOf(model);
      assert.equal(items.length, chart.items.length, chart.label);
      assert.equal(new Set(items).size, chart.items.length, chart.label);
      const rows = model.groups.flatMap(({ title, rows }) => rows.map(({ name, detail }) => [title, name, detail].join('|')));
      assert.equal(new Set(rows).size, rows.length, chart.label);
      if (new Set(chart.items.map(item => item.provider)).size < 2) continue;
      for (const { title, place, rows } of model.groups) for (const { item } of rows) {
        assert.ok(title.startsWith(item.provider), `${chart.label}: ${title}`);
        assert.equal(place, item.provider);
      }
    }
  });

  test(`with ${size} the overviews hold every account with that window, whatever its provider calls it`, () => {
    for (const [label, name] of [['5-hour usage', '5-hour'], ['Weekly usage', 'Weekly']]) {
      const { items } = labelled(charts(accounts), label);
      const wanted = accounts.flatMap(({ provider, owner, meters }) => meters
        .filter(meter => meter.label === name || meter.label.endsWith(' · ' + name)).map(meter => [provider, owner, meter.label].join('|')));
      assert.deepEqual(items.filter(item => item.value !== null).map(item => [item.provider, item.owner, item.series].join('|')).sort(), wanted.sort());
      for (const provider of ['Claude', 'Codex', 'Antigravity', 'Muse Code', 'Z.ai coding plan', 'OpenCode Go']) {
        assert.ok(items.some(item => item.provider === provider), `${label}: ${provider}`);
      }
    }
  });

  test(`with ${size} a colour returns after three places at the earliest, in the scene and in the list`, () => {
    for (const chart of charts(accounts)) {
      const painted = inked(chart), { facet, groups } = listing(painted);
      const orders = [painted.items, ...facet ? groups.map(group => group.rows.map(row => row.item)) : [itemsOf({ groups })]];
      for (const order of orders) {
        const colors = order.map(item => ['unavailable', 'over'].includes(item.state) ? null : pigment(item, painted.items.indexOf(item), true, painted.kind));
        colors.forEach((color, i) => {
          if (color) for (const before of [1, 2]) assert.notEqual(color, colors[i - before], `${chart.label}: ${order[i].label} and ${before} before it`);
        });
      }
    }
  });
}

test('a chart whose list follows the scene keeps the colours it had', () => {
  const chart = { id: 'models', label: 'Cost by model', kind: 'stack', unit: 'USD', max: 30,
    items: Array.from({ length: 30 }, (_, i) => ({ id: 'model-' + i, label: 'model number ' + i, value: 30 - i, text: '$' + (30 - i) })) };
  assert.deepEqual(inked(chart).items.map(item => item.ink), chart.items.map((_, i) => i % inkCount));
  for (const kind of ['heat', 'ribbon']) assert.equal(inked({ ...chart, kind }).items[9].ink, undefined);
  assert.equal(inked({ ...chart, id: 'daily' }).items[9].ink, undefined);
});

test('a provider with several accounts names each of them where it has no reading, a single account stays short', () => {
  const [kimi] = crowd.filter(account => account.provider === 'Kimi Code');
  const status = accounts => labelled(charts(accounts), 'Account status').items.filter(item => item.accountId).map(item => item.label);
  assert.deepEqual(status([kimi]), ['Kimi Code']);
  assert.deepEqual(status([kimi, { ...kimi, id: 'other', owner: 'old.mill' }]), ['Kimi Code', 'Kimi Code · old.mill']);
});

test('the card names the account first and says which provider and window it shows', () => {
  const all = charts(crowd);
  const gemini = labelled(all, '5-hour usage').items.find(item => item.series === 'Gemini Models · 5-hour');
  assert.deepEqual(plate(labelled(all, '5-hour usage'), gemini), { name: 'lighthouse.keeper@example.com', about: 'Antigravity · Gemini Models · 5-hour' });
  const cursor = labelled(all, 'Provider meters').items.find(item => item.provider === 'Cursor');
  assert.deepEqual(plate(labelled(all, 'Provider meters'), cursor), { name: 'Cursor', about: 'Included' });
  const quota = labelled(all, 'Quota');
  assert.deepEqual(plate(quota, quota.items[0]), { name: 'harbor.light.room', about: 'Claude' });
});

test('a reading says when it is cached, old or no longer refreshed, and stays quiet while it is fresh', () => {
  for (const age of ['', 'just now', '3m ago', '29m ago']) assert.equal(aged(age), false, age);
  for (const age of ['30m ago', '59m ago', '2h ago', '3d ago']) assert.equal(aged(age), true, age);
  const lapse = (status, age, source = 'Live') => {
    const view = homeOf([{ ...crowd[1], status }]);
    for (const cell of view.sections[0].rows[0].cells) Object.assign(cell, { sampled: 'Mar 4, 9:15 AM · ' + age, source: 'Verified quota · Linux · ' + source });
    const [{ items: [item] }] = catalogue('home', view);
    return [item.lapse, item.overdue];
  };
  for (const status of ['Live', 'Selected', 'Saved login', 'Selected · Live']) assert.deepEqual(lapse(status, '3m ago'), [undefined, undefined], status);
  assert.deepEqual(lapse('Live', '2h ago'), ['Old reading, 2h ago', true]);
  assert.deepEqual(lapse('Cached', '12m ago'), ['Cached, 12m ago', false]);
  assert.deepEqual(lapse('Cached', '2h ago'), ['Cached, 2h ago', true]);
  assert.deepEqual(lapse('Live', '12m ago', 'Cached'), ['Cached, 12m ago', false]);
  for (const status of ['Sign-in needed', 'Refresh failed', 'Unavailable']) assert.deepEqual(lapse(status, '3m ago'), [status + ', 3m ago', true]);
});

function shelf(chart, item) {
  const ui = { list: new Part('div'), facets: new Part('div'), about: new Part('div', 60) }, chosen = [], details = new Part('button');
  ui.list.clientHeight = 300;
  ui.about.append(details);
  const readings = readingList(ui, { tint: () => '#000', select: id => chosen.push(id) });
  readings.show(chart, item);
  readings.open();
  const seen = part => part.offsetTop >= ui.list.scrollTop && part.offsetTop + part.offsetHeight <= ui.list.scrollTop + ui.list.clientHeight;
  return {
    ...ui, chosen, details, readings, seen,
    rows: () => ui.list.querySelectorAll('.hx-row'),
    current: () => ui.list.querySelectorAll('[aria-current=true]'),
    heading: provider => ui.list.children.find(part => part.tag === 'h3' && part.textContent === provider),
    pressed: () => ui.facets.querySelectorAll('[aria-pressed=true]').map(button => button.textContent),
  };
}

test('a long list opens at the chosen reading wherever it stands, and marks only that one', t => {
  pageStandIn(t);
  const chart = labelled(charts(twice(crowd)), 'Weekly usage');
  for (const item of chart.items) {
    const { current, seen, about, pressed } = shelf(chart, item);
    assert.equal(current().length, 1);
    assert.ok(seen(current()[0]), item.label);
    assert.equal(current()[0].nextElementSibling, about);
    assert.deepEqual(pressed(), [item.provider]);
  }
});

test('the provider buttons lead to their provider and choose nothing, and scrolling by hand moves their mark', t => {
  pageStandIn(t);
  const chart = labelled(charts(twice(crowd)), 'Weekly usage');
  const { list, facets, chosen, heading, pressed } = shelf(chart, chart.items[0]);
  const providers = [...new Set(itemsOf(listing(chart)).map(item => item.provider))];
  assert.deepEqual(facets.children.map(button => button.textContent), providers);
  const reach = part => Math.min(part.offsetTop, list.scrollHeight - list.clientHeight);
  for (const button of facets.children) {
    button.click();
    list.onscroll();
    assert.equal(list.scrollTop, reach(heading(button.textContent)));
    assert.deepEqual(pressed(), [button.textContent]);
  }
  for (const provider of ['Claude', 'Codex', 'Antigravity']) {
    list.scrollTop = heading(provider).offsetTop + 40;
    list.onscroll();
    assert.deepEqual(pressed(), [provider]);
  }
  assert.deepEqual(chosen, []);
});

test('short lists and lists with their own switch have no provider buttons', t => {
  pageStandIn(t);
  const all = charts(crowd);
  const deck = labelled(all, 'Balances, credits and spend');
  assert.equal(shelf(deck, deck.items[0]).facets.hidden, true);
  const claude = labelled(all, 'Claude');
  const { facets, rows, chosen, pressed } = shelf(claude, claude.items[0]);
  assert.deepEqual(facets.children.map(button => button.textContent), ['5-hour', 'Weekly', 'Fable']);
  assert.deepEqual(pressed(), ['5-hour']);
  assert.equal(rows().length, crowd.filter(account => account.provider === 'Claude').length);
  facets.children[1].click();
  assert.deepEqual(chosen, [claude.items.find(item => item.series === 'Weekly' && item.owner === claude.items[0].owner).id]);
});

test('a list with a single group needs no heading of its own', t => {
  pageStandIn(t);
  const chart = { id: 'trend', label: 'Tokens over time', kind: 'ribbon', unit: 'tokens', max: 9, items: Array.from({ length: 9 }, (_, i) => (
    { id: 'hour-' + i, series: 'Tokens over time', label: 'Wed ' + i + ':00', value: i, text: i + 'M', at: 1780000000000 + i * 3600000 })) };
  const { list, rows, current, seen } = shelf(chart, chart.items[0]);
  assert.deepEqual(list.children.filter(part => part.tag === 'h3'), []);
  assert.equal(rows().length, 9);
  assert.ok(seen(current()[0]));
});

test('new numbers keep the place, the keyboard and the row in the list', t => {
  pageStandIn(t);
  const chart = labelled(charts(twice(crowd)), 'Weekly usage');
  const at = chart.items.indexOf(itemsOf(listing(chart)).at(-3));
  const { list, readings, current, seen } = shelf(chart, chart.items[at]);
  const renewed = text => ({ ...chart, items: chart.items.map(item => ({ ...item, text })) });
  const [old] = current(), top = list.scrollTop;
  assert.ok(top > 0);
  old.focus();
  const newer = renewed('99%');
  readings.show(newer, newer.items[at]);
  const [now] = current();
  assert.notEqual(now, old);
  assert.equal(now.textContent, old.textContent.replace(chart.items[at].text, '99%'));
  assert.equal(document.activeElement, now);
  assert.equal(list.scrollTop, top);
  list.scrollTop = 0;
  const latest = renewed('98%');
  readings.show(latest, latest.items[at]);
  assert.equal(list.scrollTop, 0);
  assert.equal(seen(current()[0]), false);
});

const keyboardOn = part => assert.ok(part === document.activeElement, 'The keyboard is on ' + (document.activeElement?.textContent ?? 'nothing'));
const without = (chart, provider) => ({ ...chart, items: chart.items.filter(item => item.provider !== provider) });
const chosenIn = chart => chart.items.find(item => item.provider === 'Antigravity');

test('Details keeps the keyboard through the same numbers and through new ones', t => {
  pageStandIn(t);
  const chart = labelled(charts(crowd), 'Weekly usage'), { details, readings } = shelf(chart, chosenIn(chart));
  const newer = { ...chart, items: chart.items.map(item => ({ ...item, text: '99%' })) };
  for (const next of [chart, newer, without(newer, 'Codex')]) {
    details.focus();
    readings.show(next, chosenIn(next));
    keyboardOn(details);
  }
});

test('the keyboard goes to the chosen reading when its own row has left, and stays outside when it was outside', t => {
  pageStandIn(t);
  const chart = labelled(charts(crowd), 'Weekly usage'), { heading, readings, current } = shelf(chart, chosenIn(chart));
  heading('Codex').nextElementSibling.focus();
  const fewer = without(chart, 'Codex');
  readings.show(fewer, chosenIn(fewer));
  keyboardOn(current()[0]);
  const outside = new Part('button');
  outside.focus();
  readings.show(chart, chosenIn(chart));
  keyboardOn(outside);
});

test('a provider button and a chart keep the keyboard by name when their row is made anew', t => {
  pageStandIn(t);
  const chart = labelled(charts(twice(crowd)), 'Weekly usage'), { facets, readings } = shelf(chart, chosenIn(chart));
  const button = name => facets.children.find(part => part.textContent === name);
  button('Muse Code').focus();
  const fewer = without(chart, 'Codex');
  readings.show(fewer, chosenIn(fewer));
  keyboardOn(button('Muse Code'));
  const ui = { chartList: new Part(), looks: new Part(), look: new Part() }, list = chartList(ui, () => {});
  const all = charts(crowd), row = name => ui.chartList.children.find(part => part.textContent.startsWith(name));
  list.show(all, all[0]);
  row('Weekly usage').focus();
  const less = all.map(chart => without(chart, 'Codex'));
  list.show(less, less[0]);
  keyboardOn(row('Weekly usage'));
});

test('another chart in an open list starts at its chosen reading', t => {
  pageStandIn(t);
  const all = charts(twice(crowd)), from = labelled(all, 'Weekly usage'), to = labelled(all, '5-hour usage');
  const { list, readings, current, seen } = shelf(from, from.items[0]);
  list.scrollTop = list.scrollHeight;
  readings.show(to, to.items[0]);
  assert.ok(seen(current()[0]));
});

test('the chart list reaches every chart, keeps the look in use and marks the chart on show', t => {
  pageStandIn(t);
  const all = charts(crowd);
  const look = (id, name) => ({ ...all[0], id, look: name, label: 'Usage as ' + name, ...(id !== 'base' && { sourceId: 'base' }) });
  const shown = [look('base', 'Towers'), look('base-ring', 'Ring'), ...all.slice(1)], picked = [];
  const ui = { chartList: new Part(), looks: new Part(), look: new Part() };
  const list = chartList(ui, id => picked.push(id));
  list.show(shown, shown[1]);
  const rows = ui.chartList.querySelectorAll('.hx-row');
  assert.equal(rows.length, shown.length - 1);
  assert.deepEqual(rows.filter(row => row.getAttribute('aria-current') === 'true'), [rows[0]]);
  for (const row of rows) row.click();
  const worded = chart => chart.kind === 'deck';
  assert.deepEqual(picked, ['base-ring', ...all.slice(1).filter(chart => !worded(chart)).map(chart => chart.id), ...all.filter(worded).map(chart => chart.id)]);
  assert.deepEqual(ui.chartList.children.filter(part => part.tag === 'h3').map(part => part.textContent), ['Charts', 'Other numbers']);
  assert.equal(ui.looks.hidden, false);
  assert.deepEqual(ui.look.children.map(button => [button.textContent, button.getAttribute('aria-pressed')]), [['Towers', 'false'], ['Ring', 'true']]);
  ui.look.children[0].click();
  assert.equal(picked.at(-1), 'base');
  list.show(shown, shown[2]);
  assert.equal(ui.looks.hidden, true);
});
