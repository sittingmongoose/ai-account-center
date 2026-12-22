import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { defaults } from '../hologram/projection.js';
import { granary } from '../hologram/worlds/granary.js';
import { contact, lampChain, overlap, shifted, steelParts } from './fixtures/hologram-steel-parts.mjs';

const mastHalf = .045*1.72, braceHalf = { x: .06*1.72, z: .075*1.72 };
const items = [43, 78, 56, 91, 22].map((value, i) => ({ id: 'farm-'+i, label: 'Account '+i, value, state: 'measured' }));

const within = (a, b, lo, hi, span) => {
  if (Math.abs(b) < 1e-15) return a > lo && a < hi ? span : null;
  let s = (lo-a)/b, e = (hi-a)/b;
  if (s > e) [s, e] = [e, s];
  return [Math.max(span[0], s), Math.min(span[1], e)];
};
const open = (...spans) => {
  let s = -Infinity, e = Infinity;
  for (const p of spans) { if (!p) return false; s = Math.max(s, p[0]); e = Math.min(e, p[1]); }
  return e > s+1e-12;
};
const line = (from, to) => {
  const k = to.y-from.y, dx = (to.x-from.x)/k, dz = (to.z-from.z)/k;
  return { lo: from.y, hi: to.y, x: [from.x-dx*from.y, dx], z: [from.z-dz*from.y, dz] };
};
export function prismsOverlap(a, b, width) {
  const span = [Math.max(a.lo, b.lo), Math.min(a.hi, b.hi)];
  return span[1] > span[0] && open(span,
    within(a.x[0]-b.x[0], a.x[1]-b.x[1], -width, width, span),
    within(a.z[0]-b.z[0], a.z[1]-b.z[1], -width, width, span));
}
export function prismHitsBox(a, hx, hz, box) {
  const span = [Math.max(a.lo, box.y[0]), Math.min(a.hi, box.y[1])];
  return span[1] > span[0] && open(span,
    within(a.x[0], a.x[1], box.x[0]-hx, box.x[1]+hx, span),
    within(a.z[0], a.z[1], box.z[0]-hz, box.z[1]+hz, span));
}

function members(body) {
  const { mast, rail } = body.material.uniforms;
  return [-1, 1].map(side => {
    const foot = new THREE.Vector3(side*2.1*.78, 27.47, 0), head = mast.value.clone().addScaledVector(rail.value, side);
    return { foot, head, mast: line(foot, head), brace: line(foot.clone().setX(foot.x+side*1.83), foot.clone().lerp(head, .3333)) };
  });
}

function* views(stage, scene) {
  for (const [y, z] of [[330, 440], [400, 450], [420, 560]]) for (const angle of [125, 132.292, 133]) for (const x of [-90, 0, 90])
    for (let yaw = 0; yaw < 360; yaw += 15) for (let f = 0; f <= 28; f++) {
      const config = { ...defaults, seat: { x: 0, y, z }, mode: 'duo', auto: true, tabletop: true, angle, bendRadius: 3.1/((180-angle)*Math.PI/360) };
      stage.frame(config, { x, y, z }, 1, 7.61+f*.1, true, f ? 100 : 500, { angle: yaw*Math.PI/180, inspect: f > 0 && f <= 15 });
      scene.updateMatrixWorld(true);
      yield [angle, x, y, z, yaw, f].join('/');
    }
}

test('the overlap check sees finite mast width: coincident heads overlap, heads one width apart do not', () => {
  const foot = [new THREE.Vector3(-1.638, 27.47, 0), new THREE.Vector3(1.638, 27.47, 0)];
  const head = new THREE.Vector3(-.174, 32.167, -.166);
  assert.equal(prismsOverlap(line(foot[0], head), line(foot[1], head.clone().setZ(-.075)), 2*mastHalf), true);
  assert.equal(prismsOverlap(line(foot[0], head), line(foot[1], head.clone().setX(head.x+2*mastHalf+1e-6)), 2*mastHalf), false);
  assert.equal(prismHitsBox(line(new THREE.Vector3(-3.468, 27.47, 0), new THREE.Vector3(-3.4, 29, 0)), braceHalf.x, braceHalf.z,
    { x: [-3.685, -3.555], y: [27.57, 29.565], z: [-.065, .065] }), true);
  assert.equal(prismHitsBox(line(new THREE.Vector3(-3.2, 27.47, 0), new THREE.Vector3(-3.1, 29, 0)), braceHalf.x, braceHalf.z,
    { x: [-3.685, -3.555], y: [27.57, 29.565], z: [-.065, .065] }), false);
});

test('folded sign masts keep their full width apart and land on the swivel bar in every view', t => {
  const { scene, stage } = foldedWorld(t, { id: 'quota', kind: 'columns', max: 100, unit: '%', items }, 2);
  const bins = scene.getObjectsByProperty('name', 'Galvanized bin');
  const boards = scene.getObjectsByProperty('name', 'Enamel nameplate').map(plate => plate.parent);
  const right = new THREE.Vector3(), up = new THREE.Vector3(), normal = new THREE.Vector3(), local = new THREE.Vector3();
  let checked = 0, swivelled = 0, leastHeadGap = Infinity;
  for (const hint of views(stage, scene)) for (const [i, body] of bins.entries()) {
    const [left, rightMast] = members(body);
    assert.equal(prismsOverlap(left.mast, rightMast.mast, 2*mastHalf), false, `masts overlap ${hint}/${i}`);
    leastHeadGap = Math.min(leastHeadGap, Math.max(Math.abs(rightMast.head.x-left.head.x), Math.abs(rightMast.head.z-left.head.z))-2*mastHalf);
    boards[i].matrix.extractBasis(right, up, normal);
    for (const { head } of [left, rightMast]) {
      local.copy(head).sub(boards[i].position);
      local.y *= body.scale.y;
      assert.ok(local.dot(normal.clone().normalize()) < 0, `head in front of the board ${hint}/${i}`);
    }
    if (Math.abs(body.material.uniforms.rail.value.clone().normalize().dot(right.normalize())) < .999) swivelled++;
    checked++;
  }
  assert.ok(leastHeadGap > 0 && swivelled > 0);
  t.diagnostic(JSON.stringify({ checked, swivelled, leastHeadGap: +leastHeadGap.toFixed(4) }));
});

test('the catwalk lamp, its stanchion and arm stay clear of every finite brace and mast, own and neighbouring, in every view', t => {
  const root = new THREE.Group();
  granary({ root, style: 'cinematic', exhibit: { items: [items[0]], max: 100, unit: '%' }, phase: { time: { value: 0 } },
    color: () => 0xffffff, label: () => new THREE.Group(), pick() {}, prepareView() {}, animate() {} }, [0], { value: null });
  const parts = steelParts(root.getObjectByName('Galvanized bin').geometry);
  const { chain } = lampChain(parts);
  assert.equal(chain.length, 3);
  const { scene, stage } = foldedWorld(t, { id: 'quota', kind: 'columns', max: 100, unit: '%', items }, 2);
  const bins = scene.getObjectsByProperty('name', 'Galvanized bin');
  const silos = bins.map(body => body.parent.position.x);
  const struck = [];
  let checked = 0, pairs = 0;
  for (const hint of views(stage, scene)) for (const [i, body] of bins.entries()) {
    const nearby = silos.flatMap((x, j) => Math.abs(j-i) <= 1 ? chain.map(part => shifted(part, x-silos[i])) : []);
    for (const member of members(body)) for (const part of nearby) {
      pairs++;
      if (prismHitsBox(member.brace, braceHalf.x, braceHalf.z, part) || prismHitsBox(member.mast, mastHalf, mastHalf, part)) struck.push(hint+'/'+i);
    }
    checked++;
  }
  t.diagnostic(JSON.stringify({ checked, pairs, struck: new Set(struck).size, first: struck[0] }));
  assert.equal(checked, 93960);
  assert.equal(struck.length, 0);
});

test('the lamp support touches only its own chain and stringer, never rails, stanchions, deck or a neighbouring bin', () => {
  const root = new THREE.Group();
  granary({ root, style: 'cinematic', exhibit: { items: items.slice(0, 2), max: 100, unit: '%' }, phase: { time: { value: 0 } },
    color: () => 0xffffff, label: () => new THREE.Group(), pick() {}, prepareView() {}, animate() {} }, [0, 10.4], { value: null });
  const parts = steelParts(root.getObjectByName('Galvanized bin').geometry);
  const { chain, deck } = lampChain(parts);
  const others = parts.filter(p => !chain.includes(p));
  const neighbours = [10.4, -10.4].flatMap(dx => parts.map(p => shifted(p, dx)));
  const clash = [];
  for (const [k, part] of chain.entries()) {
    const allowed = new Set([chain[k-1], chain[k+1], ...(k === chain.length-1 ? deck.filter(d => overlap(part, d, contact)) : [])]);
    for (const other of others) if (!allowed.has(other) && overlap(part, other)) clash.push([k, other.surface, other.x, other.y, other.z]);
    for (const other of neighbours) if (overlap(part, other, contact)) clash.push([k, 'neighbour', other.surface, other.x]);
  }
  assert.ok(others.length > 100);
  assert.deepEqual(clash, []);
});
