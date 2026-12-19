import { sectors } from '../../web-dashboard/hologram/worlds/basalt.js';
import { pigment } from '../../web-dashboard/hologram/layout.js';
import { alpineLabel } from '../../web-dashboard/hologram/worlds/alpine-trace.js';
import { berthSigns } from '../../web-dashboard/hologram/worlds/cargo.js';
import { centralSigns, otherSectors, outerSigns, singleSign } from '../../web-dashboard/hologram/worlds/lagoon-signs.js';
import { dialLabel } from '../../web-dashboard/hologram/worlds/mariner.js';
import { captionKey, requestCaptions } from './labels.js';

const lanes = new WeakMap();

function alpineInks(items, dark) {
  if (!lanes.has(items)) {
    const first = new Map();
    for (const item of items) {
      const previous = first.get(item.series);
      if (!previous || item.at < previous.at) first.set(item.series, item);
    }
    const inks = new Map();
    for (const [series, item] of first) {
      inks.set(series, pigment({ ...item, state: 'measured' }, inks.size, dark, 'ribbon'));
    }
    lanes.set(items, inks);
  }
  return lanes.get(items);
}

function likelyKeys(chart, selected, dark, direction) {
  if (!chart) return [];
  const { items, kind } = chart;
  const port = kind === 'stack' && chart.id === 'models';
  const dial = kind === 'heat' && chart.heatView === 'dial';
  if (!port && !dial && kind !== 'ribbon' && kind !== 'ring') return [];
  const index = items.findIndex(item => item.id === selected);
  if (index < 0 || items.length < 2) return [];
  const keys = new Set();
  function collect(...args) {
    keys.add(captionKey(...args));
  }
  function print(text, width, height, y, options) {
    collect(text, width, height, {color:'#ffffff', fit:true, ...options});
  }
  const current = items[index];
  const inks = kind === 'ribbon' && alpineInks(items, dark);
  const stride = direction < 0 ? -1 : 1;
  let arcs;
  for (const delta of [1,-1,2,-2]) {
    if (Math.abs(delta) >= items.length || keys.size >= 12) break;
    const item = items[(index + items.length + delta * stride) % items.length];
    if (port) berthSigns(collect, item, true);
    if (dial && typeof item.text === 'string' && item.text) collect(...dialLabel(chart, item));
    if (inks) collect(...alpineLabel(chart, item, inks.get(item.series)));
    if (port && delta === 1) berthSigns(collect, current, false);
    if (kind === 'ring') {
      if (!item.share) {
        collect(...singleSign(item));
      } else {
        centralSigns(item, chart.unit, print);
        arcs ??= sectors({exhibit:chart, color:(row, i) => pigment(row, i, dark, kind)});
        for (const arc of otherSectors(arcs, item)) outerSigns(arc.item, arc.color, print);
      }
    }
  }
  return [...keys].slice(0, 12);
}

export function readAhead(chart, selected, dark, direction) {
  if (typeof globalThis.__aacWarmCaptions !== 'function') return;
  requestCaptions(likelyKeys(chart, selected, dark, direction));
}
