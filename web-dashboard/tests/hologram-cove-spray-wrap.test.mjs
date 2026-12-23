import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { volcanoPalms } from '../hologram/worlds/volcano-palms.js';
import { program } from './glsl-float.mjs';

const f = Math.fround, speed = f(.29);
const nudge = (x, steps) => {
  const bits = new Int32Array(new Float32Array([x]).buffer);
  bits[0] += steps;
  return new Float32Array(bits.buffer)[0];
};

function sprayDrops(t, count) {
  const root = new THREE.Group();
  const light = { eye: { value: new THREE.Vector3(0, 22, 75) } };
  for (const key of ['seconds', 'reveal', 'flare', 'flash']) light[key] = { value: 0 };
  volcanoPalms({ root }, light);
  const mesh = root.getObjectByName('Volcano shore break');
  t.after(() => root.traverse(node => { node.geometry?.dispose(); node.material?.dispose(); }));
  const part = (source, start, end) => {
    const from = source.indexOf(start), to = source.indexOf(end, from);
    assert.ok(from >= 0 && to > from, `the shore break shader still has ${start}`);
    return source.slice(from, to);
  };
  const motion = part(mesh.material.vertexShader, 'mark=traits;', 'gl_Position');
  const shade = part(mesh.material.fragmentShader, 'vec3 fire=', '#include');
  const surf = program([
    'vec4 texture2D(float image,vec2 uv){ return vec4(.5,.5,.5,1.); }',
    `vec4 carried(vec3 position,vec4 traits,float seconds){ p=position; ${motion} return mark; }`,
    `vec4 shaded(vec3 at,vec4 varied,float seconds){ p=at; mark=varied; ${shade} return gl_FragColor; }`,
    'float settled(vec4 varied){ return (1.-smoothstep(1.5,2.,varied.w))*(1.-abs(varied.x)); }',
  ], { flare: 0, flash: 0, reveal: 1, foam: 0, p: [0, 0, 0], mark: [0, 0, 0, 0], gl_FragColor: [0, 0, 0, 0] });
  const { position, traits } = mesh.geometry.attributes;
  const drops = [];
  for (let i = 0; i < position.count && drops.length < count; i++) {
    if (traits.getW(i) <= 0 || traits.getX(i) !== 0) continue;
    drops.push({ position: [position.getX(i), position.getY(i), position.getZ(i)], traits: [traits.getX(i), traits.getY(i), traits.getZ(i), traits.getW(i)] });
  }
  assert.ok(drops.length >= Math.min(count, 400), `${drops.length} spray drops`);
  const alpha = (drop, seconds, mark) => surf.call('shaded', [drop.position, mark, seconds])[3];
  const carried = (drop, seconds) => surf.call('carried', [drop.position, drop.traits, seconds]);
  const settled = mark => surf.call('settled', [mark]);
  return { drops, alpha, carried, settled };
}

function straddles(z) {
  const found = [];
  for (let cycle = Math.floor(z) + 1; cycle <= Math.floor(z) + 8; cycle++) {
    const nearest = f((cycle - z) / speed);
    for (let steps = -64; steps <= 64; steps++) {
      const seconds = nudge(nearest, steps);
      if (f(f(seconds * speed) + z) === cycle && f(f(seconds * speed) + nudge(z, -1)) < cycle) {
        found.push(seconds);
        break;
      }
    }
  }
  return found;
}

test('a spray drop at the exact wrap of its cycle stays hidden when the fragment phase rounds one step low', t => {
  const { drops, alpha, carried } = sprayDrops(t, Infinity);
  let wraps = 0;
  for (const drop of drops) {
    const z = f(drop.traits[2]);
    for (const seconds of straddles(z)) {
      wraps++;
      const mark = carried(drop, seconds);
      assert.equal(mark[3], 1, `the vertex starts drop ${z} at the beginning of its rise at ${seconds}s`);
      const rounded = [mark[0], mark[1], nudge(mark[2], -1), mark[3]];
      const shown = alpha(drop, seconds, rounded);
      assert.ok(shown <= 1e-6, `drop at phase ${z}: alpha ${shown} at ${seconds}s`);
    }
  }
  assert.ok(wraps >= 100, `${wraps} wraps where the fragment phase rounds below the cycle`);
});

test('spray alpha still follows the rise envelope and is unchanged once risen', t => {
  const { drops, alpha, carried, settled } = sprayDrops(t, 12);
  for (const drop of drops) {
    const z = f(drop.traits[2]);
    for (let n = 1; n < 96; n++) {
      const age = n / 96 * .3;
      const seconds = f((Math.ceil(z + 1) + age - z) / speed);
      const mark = carried(drop, seconds);
      const phase = f(f(seconds * speed) + z), cycleAge = phase - Math.floor(phase);
      const rise = Math.min(1, Math.max(0, cycleAge / .06)), envelope = rise * rise * (3 - 2 * rise);
      const fade = Math.min(1, Math.max(0, (mark[3] - 1.5) / .5));
      const expected = envelope * (1 - fade * fade * (3 - 2 * fade)) * (1 - Math.abs(mark[0]));
      const shown = alpha(drop, seconds, mark);
      assert.ok(Math.abs(shown - expected) <= 2e-6, `drop ${drop.traits[2]} age ${cycleAge.toFixed(4)}: alpha ${shown} vs ${expected}`);
      if (cycleAge >= .0601) assert.equal(shown, settled(mark), `drop ${drop.traits[2]} age ${cycleAge.toFixed(4)} risen`);
    }
  }
});
