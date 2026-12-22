import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { defaults } from '../hologram/projection.js';
import { catwalkLamp, granary } from '../hologram/worlds/granary.js';
import { contact, lampChain, overlap, steelParts } from './fixtures/hologram-steel-parts.mjs';

function bin(style) {
  const root = new THREE.Group();
  granary({
    root, style, exhibit: { items: [{ id: 'oats', label: 'Oats', state: 'measured', value: 56 }], max: 100, unit: '%' },
    phase: { time: { value: 0 } }, color: () => 0xffe0ab, label: () => new THREE.Group(),
    pick() {}, prepareView() {}, animate() {},
  }, [0], { value: null });
  return root.getObjectByName('Galvanized bin').geometry;
}

const near = (a, b) => Math.abs(a-b) < 1e-5;

for (const style of ['sculpted', 'mechanical', 'holographic', 'cinematic', 'plain']) {
  test(`the catwalk lamp rides an outboard stanchion bolted to the deck stringer (${style})`, () => {
    const geometry = bin(style);
    const parts = steelParts(geometry);
    geometry.dispose();
    const { lamp, chain, deck } = lampChain(parts);
    const [, post, arm] = chain;
    assert.equal(chain.length, 3);
    assert.ok([lamp, post, arm].every(p => p.count === 24));
    const { x, z, width, height, base, stanchion } = catwalkLamp;
    assert.ok(near(lamp.x[1]-lamp.x[0], width) && near(lamp.z[1]-lamp.z[0], width) && near(lamp.y[1]-lamp.y[0], height));
    assert.ok(near(width, .24) && near(height, .28), 'signal head keeps its size');
    assert.ok(near((lamp.x[0]+lamp.x[1])/2, x) && near((lamp.z[0]+lamp.z[1])/2, z) && near(lamp.y[0], base));
    assert.ok(post.x[0] >= lamp.x[0] && post.x[1] <= lamp.x[1] && post.z[0] >= lamp.z[0] && post.z[1] <= lamp.z[1], 'stanchion under the lamp');
    assert.ok(post.y[1] > lamp.y[0] && post.y[1] < lamp.y[1], 'stanchion seats inside the lamp base');
    assert.ok(near(post.x[1]-post.x[0], stanchion) && near(post.z[1]-post.z[0], stanchion));
    assert.ok(near(arm.y[0], post.y[0]) && arm.y[1] < post.y[1] && arm.z[0] > post.z[0] && arm.z[0] < post.z[1], 'arm is let into the stanchion foot');
    const stringer = deck.find(d => overlap(arm, d, contact));
    assert.ok(stringer && arm.z[1] > stringer.z[0] && arm.y[0] >= stringer.y[0] && arm.y[1] <= stringer.y[1], 'arm is let into the stringer');
    const handrail = Math.max(...parts.filter(p => p.surface === 4 && p.x[1]-p.x[0] > 10).map(p => p.y[1]));
    assert.ok(Number.isFinite(handrail));
    assert.ok(Math.abs(lamp.y[1]-handrail) < height, `lamp top ${lamp.y[1]} near handrail ${handrail}`);
    const end = Math.min(...deck.map(d => d.x[0]));
    assert.ok(lamp.x[0]-end < 2*width && lamp.x[0] > end, 'lamp at the deck end');
    assert.ok(lamp.z[1] < stringer.z[0], 'lamp outboard of the rail');
  });
}

const items = [43, 78, 56, 91, 22].map((value, i) => ({
  id: 'farm-'+i, label: 'Account '+i, provider: 'Provider', owner: 'Account '+i, series: 'Weekly', value, state: 'measured',
}));

function masts(body) {
  const { mast, rail } = body.material.uniforms;
  return [-1, 1].map(side => ({
    foot: new THREE.Vector3(side*2.1*.78, 27.47, 0),
    head: mast.value.clone().addScaledVector(rail.value, side),
  }));
}

test('folded sign masts keep their feet in order and never cross through a full turn, close-up included', t => {
  const { scene, stage, display } = foldedWorld(t, { id: 'quota', kind: 'columns', max: 100, unit: '%', items }, 2);
  const bins = scene.getObjectsByProperty('name', 'Galvanized bin');
  const boards = scene.getObjectsByProperty('name', 'Enamel nameplate').map(plate => plate.parent);
  assert.equal(bins.length, 5);
  const right = new THREE.Vector3(), up = new THREE.Vector3(), normal = new THREE.Vector3(), local = new THREE.Vector3();
  let frames = 0, picks = 0, mirrored = 0, worstStep = 0, least = Infinity;
  for (const [y, z] of [[330, 440], [400, 450], [420, 560]]) for (const angle of [125, 132.292, 133]) {
    const config = { ...defaults, seat: { x: 0, y, z }, mode: 'duo', auto: true, tabletop: true, angle, bendRadius: 3.1/((180-angle)*Math.PI/360) };
    for (const x of [-90, 90]) {
      const previous = bins.map(() => null);
      for (let yaw = 0; yaw <= 360; yaw++) {
        stage.frame(config, { x, y, z }, 1, 7.61, true, 500, { angle: yaw*Math.PI/180 });
        scene.updateMatrixWorld(true);
        for (const [i, body] of bins.entries()) {
          const turn = body.material.uniforms.rail.value.clone().divideScalar(2.22*boards[i].scale.x);
          if (previous[i]) worstStep = Math.max(worstStep, turn.distanceTo(previous[i]));
          previous[i] = turn;
        }
      }
      for (let yaw = 0; yaw <= 360; yaw += 15) for (let f = 0; f <= 28; f++) {
        const close = f > 0 && f <= 15;
        stage.frame(config, { x, y, z }, 1, 7.61+f*.1, true, f ? 100 : 500, { angle: yaw*Math.PI/180, inspect: close });
        scene.updateMatrixWorld(true);
        for (const [i, body] of bins.entries()) {
          const hint = [angle, x, y, z, yaw, f, i].join('/');
          const [left, rightMast] = masts(body);
          assert.ok(rightMast.head.x-left.head.x >= -1e-9, `crossed masts ${hint}`);
          const board = boards[i];
          board.matrix.extractBasis(right, up, normal);
          const { rail, mast } = body.material.uniforms;
          if (rail.value.dot(right) < 0) mirrored++;
          for (const { head } of [left, rightMast]) {
            local.copy(head).sub(board.position);
            local.y *= body.scale.y;
            const across = local.dot(right.clone().normalize())/board.scale.x;
            assert.ok(Math.abs(across) <= 2.22+1e-6, `mast head off the board ${across} ${hint}`);
          }
          least = Math.min(least, mast.value.y);
          frames++;
        }
        if (f === 28 && yaw%45 === 0) for (const [i, plate] of boards.entries()) {
          const q = display(plate.getWorldPosition(local));
          assert.equal(stage.point(...q)?.item, items[i], [angle, x, y, z, yaw, i].join('/'));
          picks++;
        }
      }
    }
  }
  assert.ok(mirrored > 0 && least > 27.47);
  assert.ok(worstStep < .2, `rail jumped ${worstStep}`);
  t.diagnostic(JSON.stringify({ frames, picks, mirrored, worstStep: +worstStep.toFixed(4) }));
});

test('front-facing folded masts keep the bare board rail at the measured neighbours', t => {
  const { scene, stage } = foldedWorld(t, { id: 'quota', kind: 'columns', max: 100, unit: '%', items }, 2);
  const bins = scene.getObjectsByProperty('name', 'Galvanized bin');
  const boards = scene.getObjectsByProperty('name', 'Enamel nameplate').map(plate => plate.parent);
  const right = new THREE.Vector3(), up = new THREE.Vector3(), normal = new THREE.Vector3();
  let checks = 0;
  for (const [y, z] of [[330, 440], [400, 450], [420, 560]]) for (const angle of [125, 132.292, 133]) {
    const config = { ...defaults, seat: { x: 0, y, z }, mode: 'duo', auto: true, tabletop: true, angle, bendRadius: 3.1/((180-angle)*Math.PI/360) };
    for (const yaw of [-28, 0, 28]) for (const x of [-90, 0, 90]) for (const f of [0, 15, 28]) {
      stage.frame(config, { x, y, z }, 1, 7.61+f*.1, true, f ? 100 : 500, { angle: yaw*Math.PI/180, inspect: f > 0 && f <= 15 });
      scene.updateMatrixWorld(true);
      for (const [i, body] of bins.entries()) {
        boards[i].matrix.extractBasis(right, up, normal);
        const bare = right.normalize().multiplyScalar(2.22*boards[i].scale.x);
        assert.ok(body.material.uniforms.rail.value.distanceTo(bare) < 1e-9, [angle, x, y, z, yaw, f, i].join('/'));
        checks++;
      }
    }
  }
  t.diagnostic(JSON.stringify({ checks }));
});
