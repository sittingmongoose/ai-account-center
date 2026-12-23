import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { constellation } from '../hologram/constellation.js';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

const words = { cached: 'Cached', partial: 'Partial' };
const packed = text => text.replace(/\s/gu, '');
const times = (text, word) => packed(text).split(packed(word)).length - 1;

function sample(name, change = () => ({}), id) {
  const chart = exhibit(name);
  const items = chart.items.map((item, i) => ({ ...item, text: 101 + i + '.7M', ...change(item, i) }));
  return { ...chart, id: id ?? chart.id, items };
}

function print(chart, selected, build) {
  const signs = [];
  build(chart, chart.items[selected].id, (text, width, height, options) => {
    signs.push([text, options?.secondary].filter(Boolean).join(' '));
    return new THREE.Mesh(new THREE.PlaneGeometry(width, height), new THREE.MeshBasicMaterial());
  });
  return signs.join(' ');
}

function landscape(chart, selected, label) {
  assembly(chart, selected, 'cinematic', true, label).dispose();
}

function spread(chart, selected, label) {
  constellation({
    root: new THREE.Group(), selected, exhibit: chart, style: 'cinematic', dark: true, label,
    phase: { time: { value: 0 }, enabled: true }, color: () => '#398aff', pick() {},
  });
}

const amount = (item, word) => `${word} ${item.text}`;
const views = [
  { name: 'the bins', chart: sample('columns'), all: true, told: amount },
  { name: 'the night city', chart: sample('skyline'), all: true, told: amount },
  { name: 'the lanterns', chart: sample('deck'), all: true, told: amount },
  { name: 'the harbor', chart: sample('beams'), all: true, told: amount },
  { name: 'the canyon with a total per day', chart: sample('stack', ({ col }) => ({ stackTotal: `$${col + 61}.25` })),
    all: true, told: (item, word) => `${word} ${item.stackTotal}` },
  { name: 'the canyon without totals', chart: sample('stack', undefined, 'tokens'), all: true, told: (item, word) => `${item.label} ${word}` },
  { name: 'the lagoon with shares', chart: sample('ring'), told: amount },
  { name: 'the lagoon without shares', chart: sample('ring', () => ({ share: undefined }), 'cache'), told: amount },
  { name: 'the summit', chart: sample('ribbon'), told: amount },
  { name: 'the lighthouse clock', chart: sample('heat'), told: amount },
  { name: 'the readings spread out', chart: sample('deck'), build: spread, told: amount },
];

for (const { name, chart, all, told, build = landscape } of views) {
  const chosen = 1;

  test(`a cached or a partial reading says so: ${name}`, () => {
    for (const [state, word] of Object.entries(words)) {
      for (const marked of all ? [chosen, 0] : [chosen]) {
        const items = chart.items.map((item, i) => i === marked ? { ...item, state } : item);
        const text = print({ ...chart, items }, chosen, build);
        assert.equal(times(text, told(items[marked], word)), 1, `${word} is missing on reading ${marked}: ${text}`);
        assert.equal(times(text, word), 1, `${word} is told more than once: ${text}`);
      }
    }
  });

  test(`measured and unavailable readings get no word: ${name}`, () => {
    const gone = { state: 'unavailable', value: null, text: 'Unavailable' };
    const items = chart.items.map((item, i) => i === chosen ? { ...item, ...gone } : item);
    for (const text of [print(chart, chosen, build), print({ ...chart, items }, chosen, build)]) {
      for (const word of Object.values(words)) assert.equal(times(text, word), 0, text);
    }
  });
}

test('a cached reading over its limit says cached on every percent chart', () => {
  const over = { state: 'over', value: 104, text: '104%' };
  for (const [name, build] of [['columns', landscape], ['skyline', landscape], ['deck', spread]]) {
    const chart = sample(name, (item, i) => i === 1 ? { ...over, cached: true } : i === 0 ? over : {});
    const text = print(chart, 1, build);
    assert.equal(times(text, 'Cached 104%'), 1, `${name}: ${text}`);
    assert.equal(times(text, '104%'), 2, `${name}: ${text}`);
    assert.equal(times(text, 'Cached'), 1, `${name}: ${text}`);
  }
});

test('a lantern whose own text names the cached window does not name it twice', () => {
  const history = '5-hour · 40% · Cached · Weekly · 20%';
  const chart = sample('deck', (item, i) => i < 2 ? { state: 'cached', text: i ? 'Weekly · 20%' : history } : {});
  const text = print(chart, 0, landscape), spoken = words => words.replace(/[\s·]+/g, ' ');
  assert.equal(times(spoken(text), 'Reading 1 ' + spoken(history) + ' Reading 2 Cached Weekly 20% Reading 3'), 1, text);
  assert.equal(times(text, 'Cached'), 2, text);
});
