import assert from 'node:assert/strict';
import test from 'node:test';
import { catalogue } from '../hologram/catalog.js';
import { rowsOf, wrapped } from '../hologram/worlds/lettering.js';
import { towerNames } from '../hologram/worlds/skyline.js';
import { crowd, homeOf } from './fixtures/account-crowd.mjs';
import { assertReadable, macWindow, phonePositions, printed, proportionalInk } from './fixtures/hologram-letters.mjs';

const usage = catalogue('home', homeOf(crowd)).filter(chart => chart.kind === 'columns');
const chartOf = id => usage.find(chart => chart.id === id);
const weekly = {
  ...chartOf('home-claude'), id: 'every-weekly', label: 'Weekly usage',
  items: ['home-claude', 'home-codex', 'home-antigravity'].flatMap(id => chartOf(id).items).filter(item => item.series.endsWith('Weekly')),
};
const skyline = chart => ({ ...chart, kind: 'skyline' });

const worlds = {
  'night city': [[skyline(chartOf('home-antigravity')), 0], [skyline(weekly), weekly.items.length - 1], [skyline(chartOf('home-codex')), chartOf('home-codex').items.length - 1]],
};

for (const [world, charts] of Object.entries(worlds)) for (const [position, glass] of Object.entries({ ...phonePositions, ...macWindow })) {
  test(`every name, limit and amount in the ${world} is at least 9 points high on the ${position}`, t => {
    proportionalInk(t);
    for (const [chart, chosen] of charts) {
      const look = printed(t, chart, glass, chosen);
      for (const turn of [0, -60, 60]) assertReadable(look({ turn }), { least: 9, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${chart.id}, turned ${turn}` });
    }
  });
}

test('a sign leaves out what the title of its chart already says, and nothing else', () => {
  const named = ({ items, label }) => towerNames(items, label);
  assert.deepEqual(named(chartOf('home-claude')).slice(0, 3).map(sign => sign.window), ['5-hour', 'Weekly', 'Fable']);
  assert.deepEqual(named(chartOf('home-antigravity')).slice(1, 3).map(sign => sign.window), ['Gemini Models · Weekly', 'Claude and GPT models · 5-hour']);
  assert.ok(named(weekly).some(sign => sign.window === 'Antigravity · Gemini Models'));
  assert.ok(named(weekly).every(sign => !/weekly/iu.test(sign.window)));
  assert.ok(named(chartOf('home-cards')).some(sign => sign.name === 'Cursor' && sign.window === 'Included'));
  const bare = towerNames(chartOf('home-claude').items);
  assert.ok(bare.every((sign, i) => sign.window === 'Claude · ' + chartOf('home-claude').items[i].series));
});

test('long words wrap into the fewest rows, at a separator first, and lose no letter', () => {
  assert.equal(wrapped('Weekly', 17), 'Weekly');
  assert.equal(wrapped('Gemini Models · Weekly', 17), 'Gemini Models\nWeekly');
  assert.equal(wrapped('studio.main.box@example.com', 17), 'studio.main.box\n@example.com');
  assert.equal(wrapped('workspace.owner.12345', 17), 'workspace.\nowner.12345');
  assert.equal(wrapped('unbreakableaccountname', 17), 'unbreakableaccountname');
  assert.equal(wrapped('$1,234,567.89', 12), '$1,234,567.89');
  assert.equal(wrapped('Partial $1,234,567.89', 12), 'Partial\n$1,234,567.89');
  const long = 'Antigravity · Claude and GPT models · 5-hour';
  assert.equal(rowsOf(wrapped(long, 17)), 3);
  assert.equal(wrapped(long, 17).replace(/[\s·]/gu, ''), long.replace(/[\s·]/gu, ''));
});
