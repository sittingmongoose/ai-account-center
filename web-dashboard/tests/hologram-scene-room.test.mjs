import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';
import { exhibit } from './browser/optics/samples.js';
import { layoutBounds } from '../hologram/layout.js';
import { defaults } from '../hologram/projection.js';
import '../../ios-app/Renderer/entry.js';

const { layouts } = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
const demo = readFileSync(new URL('../../KitSource/AccountCenterApp.swift', import.meta.url), 'utf8');
const glass = { width: 669, height: 951 };
const approved = { ...glass, top: 64, bottom: 861 };
const controls = { ...glass, top: 147, bottom: 738 };

function page(controlsFade) {
  const dialog = {
    dataset: { kind: 'beams' },
    querySelector: name => ({
      '.hx-top': { getBoundingClientRect: () => ({ bottom: controls.top }) },
      '.hx-dock': { getBoundingClientRect: () => ({ top: controls.bottom, height: 205 }) },
    })[name] ?? null,
  };
  return layoutBounds({ parentElement: dialog, getBoundingClientRect: () => ({ ...glass, top: 0 }) }, controlsFade);
}

function renderer(t) {
  const saved = { __aacBind: globalThis.__aacBind, __aacCaption: globalThis.__aacCaption };
  t.after(() => Object.assign(globalThis, saved));
  globalThis.__aacBind = () => {};
  globalThis.__aacCaption = key => {
    const { width, height } = JSON.parse(key);
    return new Uint8Array(width * height * 4);
  };
  const world = globalThis.__aacOpen(layouts), chart = exhibit('beams');
  t.after(() => world.dispose());
  const config = { ...defaults, mode: 'duo', auto: true, tabletop: true, angle: 125.4, halfBendMm: 3.1 };
  let id = 0;
  return size => {
    world.configure(JSON.stringify({ size, config }));
    if (!id) world.set(JSON.stringify({ chart, selected: chart.items[0].id, finish: 'cinematic', reason: 'entry', dark: true }));
    world.frame(1338, 1902, 2007, 2853, 1, 0, 0, 1, 12, true, 16, 1000 + 16 * id, false, ++id);
    const { width, height, top, bottom } = JSON.parse(world.capture()).size;
    return { width, height, top, bottom };
  };
}

test('the demo and the app leave the room around the scene to the renderer they share', t => {
  const [, literal] = demo.match(/func makeLayout\(\) -> String \{[\s\S]+?let size: Message = \[(.+)\]\n/);
  assert.deepEqual(literal.match(/"\w+"(?=:)/g), ['"width"', '"height"'], 'the demo names no room of its own');
  assert.deepEqual(page(true), glass, 'controls that fade name no room');
  const shown = renderer(t);
  assert.deepEqual(shown(page(true)), approved);
  assert.deepEqual(shown(page(false)), controls, 'controls that stay keep their room');
  assert.deepEqual(shown(page(true)), approved);
});
