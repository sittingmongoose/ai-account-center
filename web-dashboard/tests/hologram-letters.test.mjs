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

const nearby = [
  [chartOf('home-antigravity'), 0], [weekly, weekly.items.length - 1], [chartOf('home-claude'), 4],
  [{ ...weekly, id: 'two-accounts', items: weekly.items.slice(0, 2) }, 1],
];

const wide = { ...weekly, id: 'wide-letters', items: weekly.items.slice(0, 3).map((item, i) => ({ ...item, text: ['18,204 of 20,000 credits', '$1,245,310.88', '97%'][i], owner: ['WAREHOUSE.WORKSHOP', 'studio.main.box', 'MMWMMWMMW'][i] })) };

const worlds = {
  'night city': [[skyline(chartOf('home-antigravity')), 0], [skyline(weekly), weekly.items.length - 1], [skyline(chartOf('home-codex')), chartOf('home-codex').items.length - 1], [skyline(wide), 1]],
  farm: nearby,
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

for (const [world, charts] of Object.entries({ farm: nearby })) {
  test(`every line in the ${world} is at least 11 points high when the viewer steps closer on the half folded Duo`, t => {
    proportionalInk(t);
    const glass = phonePositions['half folded Duo'];
    for (const [chart, chosen] of charts) {
      const look = printed(t, chart, glass, chosen);
      for (const turn of [0, -60, 60]) assertReadable(look({ turn, closeup: 1 }), { least: 11, size: glass[1], where: `${chart.id}, close, turned ${turn}` });
    }
  });
}

test('the farm paints names on the light half of a board and amounts on the dark half, however many rows they take', t => {
  proportionalInk(t);
  const rows = new Set();
  for (const [chart, chosen] of nearby) for (const { sign, lines } of printed(t, chart, phonePositions.iPhone, chosen)()) {
    const { position, enamel } = sign.getObjectByName('Enamel nameplate').geometry.attributes;
    const heights = [...Array(position.count).keys()].map(i => [enamel.getY(i), position.getY(i)]).sort((a, b) => a[0] - b[0]);
    const above = heights.findIndex(([painted]) => painted > -.27), [[, dark], [, light]] = [heights[above - 1], heights[above]];
    const words = sign.children.find(node => node.material.map?.image.lines[0].text === lines[0].text);
    const top = words.position.y + words.geometry.parameters.height / 2, bottom = words.position.y - words.geometry.parameters.height / 2;
    const middle = (dark + light) / 2, name = words === sign.children[1];
    assert.ok(name ? bottom > middle && top < heights.at(-1)[1] : top < middle && bottom > heights[0][1], `"${lines[0].text}" leaves its half`);
    rows.add(lines.length);
  }
  assert.ok(rows.has(1) && Math.max(...rows) >= 3);
});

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
  assert.equal(wrapped('Account 4 · 5-hour limit resets', 14), 'Account 4\n5-hour limit\nresets');
  assert.equal(wrapped('Today · Tue, Dec 22 · 10:41 PM', 17), 'Today · Tue,\nDec 22 · 10:41 PM');
  const long = 'Antigravity · Claude and GPT models · 5-hour';
  assert.equal(rowsOf(wrapped(long, 17)), 3);
  assert.equal(wrapped(long, 17).replace(/[\s·]/gu, ''), long.replace(/[\s·]/gu, ''));
});
