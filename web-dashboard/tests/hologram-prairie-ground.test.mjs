import assert from 'node:assert/strict';
import test from 'node:test';
import { Group } from 'three';
import { wheat } from '../hologram/worlds/wheat.js';

function field(t, span) {
  const root = new Group(), cleanup = [];
  wheat({ root, phase: { enabled: true }, release(fn) { cleanup.push(fn); }, tick() {} }, span);
  t.after(() => cleanup.forEach(fn => fn()));
  return root.getObjectByName('Prairie and wagon road');
}

function mainBody(source) {
  const start = source.lastIndexOf('void main(){');
  assert.ok(start >= 0);
  let depth = 0, i = source.indexOf('{', start);
  const open = i;
  for (; i < source.length; i++) {
    if (source[i] === '{') depth++;
    else if (source[i] === '}' && --depth === 0) break;
  }
  return source.slice(open + 1, i);
}

function depthAt(body, index) {
  let depth = 0;
  for (let i = 0; i < index; i++) {
    if (body[i] === '{') depth++;
    else if (body[i] === '}') depth--;
  }
  return depth;
}

const smoothstep = (a, b, x) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};
const scalar = code => code.replace(/\bfloat\s+/g, 'let ').replace(/(\d)\.(?!\d)/g, '$1.0');

function topSplit(args) {
  let depth = 0;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '(') depth++;
    else if (args[i] === ')') depth--;
    else if (args[i] === ',' && depth === 0) return [args.slice(0, i), args.slice(i + 1)];
  }
  assert.fail('two lane tests expected');
}

function laneSkip(body) {
  const lane = body.match(/if \(([^{}]*)\) \{\s*(float lane=[\s\S]*?float axis=p\.x-lane;)\s*if \(any\(bvec2\((.*)\)\)\) \{/);
  assert.ok(lane, 'lane block sits behind its own guard');
  const [, guard, block, tests] = lane;
  const [nearAxis, inBand] = topSplit(tests);
  const near = new Function('p', 'abs', `return ${scalar(guard)};`);
  const axis = new Function('p', 'sin', 'max', 'abs', 'smoothstep', `${scalar(block)} return [axis, (${scalar(nearAxis)}) || (${scalar(inBand)})];`);
  return { near: p => near(p, Math.abs), axis: p => axis(p, Math.sin, Math.max, Math.abs, smoothstep) };
}

test('the wagon-lane block is skipped only where the original lane test already fails', t => {
  {
    const body = mainBody(field(t, 20.8).material.fragmentShader);
    const { near, axis } = laneSkip(body);
    let worst = Infinity, checked = 0;
    const rows = [];
    for (let y = -60; y <= 60; y += .02) rows.push(y);
    for (let y = -400; y <= 400; y += 1) rows.push(y);
    for (const y of rows) {
      const c = 24 + .38 * y;
      for (let dx = -16; dx <= 16; dx += .02) {
        const p = { x: c + dx, y };
        if (near(p)) continue;
        const [a, entered] = axis(p);
        assert.equal(entered, false, `skipped lane block at ${p.x},${p.y}`);
        worst = Math.min(worst, Math.abs(a) - 3.63);
        checked++;
      }
    }
    assert.ok(checked > 1e6);
    assert.ok(worst >= .25, `lane skip keeps a float-safe margin, got ${worst}`);
  }
});

test('the wagon-lane guard skips most of the real Prairie terrain', t => {
  const land = field(t, 20.8);
  const body = mainBody(land.material.fragmentShader);
  const { near } = laneSkip(body);
  const pos = land.geometry.attributes.position;
  let skipped = 0;
  for (let i = 0; i < pos.count; i++) if (!near({ x: pos.getX(i), y: pos.getZ(i) })) skipped++;
  assert.ok(skipped / pos.count > .7, `lane guard skipped ${skipped}/${pos.count}`);
});

const lerp = {
  spec: (x, y, a) => Math.fround(Math.fround(x * Math.fround(1 - a)) + Math.fround(y * a)),
  fused: (x, y, a) => Math.fround(x + Math.fround(a * Math.fround(y - x))),
};

test('crop shading is skipped only where packed soil covers it completely', t => {
  const body = mainBody(field(t, 20.8).material.fragmentShader);
  const start = body.match(/M float cover=([^;]+);/);
  assert.ok(start);
  const gate = body.match(/if \(([^{}]*)\) \{\s*M float rows=/);
  assert.ok(gate, 'crop shading sits behind the soil cover gate');
  const pick = body.match(/rgb=([^;]*\bmix\(soil,crop,cover\)[^;]*);\s*\}/);
  assert.ok(pick);
  const set = body.match(/cover=(smoothstep\(-\.55,\.65,m\(outside\+streak-\.45\)\));\s*bare=true;/);
  assert.ok(set, 'soil sets its own coverage and marks the pixel bare');
  const crop = body.indexOf('M vec3 crop=');
  assert.ok(crop > body.indexOf(gate[0]) && depthAt(body, crop) === depthAt(body, body.indexOf(gate[0])) + 1);
  for (const [name, mix] of Object.entries(lerp)) {
    const open = new Function('cover', `return ${scalar(gate[1])};`);
    const choose = new Function('bare', 'soil', 'crop', 'cover', 'mix', `return ${scalar(pick[1])};`);
    const initial = new Function(`return ${scalar(start[1])};`)();
    for (const bare of [false, true]) {
      for (const level of bare ? [0, 1e-7, 1e-3, .25, .5, .999, 1] : [initial]) {
        for (const [soil, crop] of [[.1, .3], [.197, .58], [.0312, .7461], [.45, .45], [.3333, .1]]) {
          const s = Math.fround(soil), c = Math.fround(crop);
          const original = bare ? mix(s, c, level) : c;
          const kept = open(level) ? choose(bare, s, c, level, mix) : s;
          assert.ok(Object.is(kept, original), `${name} bare=${bare} cover=${level} soil=${s} crop=${c}`);
        }
      }
    }
  }
});

test('every implicit derivative and implicit-LOD fetch in the ground shader stays in uniform control flow', t => {
  for (const span of [0, 20.8]) {
    const body = mainBody(field(t, span).material.fragmentShader);
    const uses = [...body.matchAll(/\b(dFdx|dFdy|fwidth|noise|texture2D|texture)\(/g)];
    assert.ok(uses.filter(m => m[1] === 'noise').length >= 3);
    assert.equal([...body.matchAll(/\bcombed\(/g)].length, 4);
    for (const m of uses) assert.equal(depthAt(body, m.index), 0, `${m[1]} at ${body.slice(m.index, m.index + 40)}`);
  }
});
