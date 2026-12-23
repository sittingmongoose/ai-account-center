import assert from 'node:assert/strict';
import test from 'node:test';
import { exhibit } from './browser/optics/samples.js';
import { controlsHidden, laptop, phone } from './fixtures/hologram-flights.mjs';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const displays = { 'a computer window': [laptop, controlsHidden], 'the folded phone': [phone, {}] };
const effectsOff = 6, lastClock = 120;

function drawnBy({ root, expanded }) {
  const resources = new Map();
  const add = (resource, name) => {
    if (resource?.isBufferGeometry || resource?.isMaterial || resource?.isTexture) resources.set(resource, name);
  };
  for (const part of [root, expanded]) part.traverseVisible(node => {
    add(node.geometry, node.name);
    for (const material of [node.material].flat()) {
      add(material, node.name);
      add(material?.map, node.name);
      for (const { value } of Object.values(material?.uniforms ?? {})) for (const entry of [value].flat()) add(entry, node.name);
    }
  });
  return resources;
}

for (const kind of ['skyline', 'columns', 'ribbon', 'ring', 'stack', 'beams', 'deck', 'heat']) {
  for (const [display, [config, pane]] of Object.entries(displays)) {
    test(`${kind} releases everything it has drawn on ${display}`, t => {
      const { stage, rig, size } = foldedWorld(t, exhibit(kind));
      stage.resize(Object.assign(size, pane));
      const open = new Map();
      const draw = (clock, effects, look) => {
        stage.frame(config, config.seat, 1, clock, effects, 16, look);
        for (const [resource, name] of drawnBy(rig())) {
          if (open.has(resource)) continue;
          open.set(resource, name);
          resource.addEventListener('dispose', () => open.set(resource, null));
        }
      };
      for (let clock = 0; clock <= effectsOff; clock += effectsOff) draw(clock, false);
      for (let clock = 0; clock <= lastClock; clock += 4) {
        draw(clock, true, { inspect: clock % 12 === 0, angle: clock % 20 ? 0 : 2.5, spread: clock % 28 ? 0 : 1 });
      }
      rig().dispose();
      assert.ok(open.size > 40);
      assert.deepEqual([...open].filter(([, name]) => name !== null).map(([{ type, attributes }, name]) =>
        `${name}: ${attributes ? attributes.position.count + ' points' : type}`), []);
    });
  }
}
