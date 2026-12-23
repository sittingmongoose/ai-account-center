import assert from 'node:assert/strict';
import test from 'node:test';
import { Scene, Vector3 } from 'three';
import { beacon } from '../hologram/beacon.js';
import { manipulation } from '../hologram/direct.js';

function controls() {
  const taps = [];
  const aims = [];
  const user = manipulation({
    aim(x, y) { aims.push({ x, y }); },
    hit(x, y) { taps.push({ x, y }); },
    changed() {},
  });
  function at(time, kind, x = 0.5, y = 0.47, span) {
    user.accept(kind, { x, y, time, span });
    return user.sample(time, 55, false);
  }
  return { user, at, taps, aims };
}

test('a resumed scene anchors the flash to the latest hit even if it missed the idle frames', () => {
  const scene = new Scene();
  const update = beacon(scene);
  const cursor = new Vector3(6, 18, 24);
  const projection = { cursor: () => cursor };
  function draw(time, point) {
    const flash = { x: .36, y: .48, time, progress: .28, hit: point && {point} };
    update(projection, {width: 626,height: 890}, 1, new Vector3(0,260,350), {flash}, 0, null, true);
    return scene.children.find(mesh => mesh.visible).position.toArray();
  }
  assert.deepEqual(draw(100, {x: -12,y: 24,z: 18}), [-12,24,18]);
  assert.deepEqual(draw(850, {x: 4,y: 12,z: 20}), [4,12,20]);
  assert.deepEqual(draw(870), cursor.toArray());
  assert.deepEqual(draw(870, {x: 3,y: 11,z: 21}), [3,11,21]);
  for (const node of scene.children) {
    node.geometry.dispose();
    node.material.dispose();
  }
});

test('index tap pulses once on the steady reading and expires', () => {
  const { user, at, taps, aims } = controls();
  at(0, 'point');
  at(220, 'point');
  const tap = at(350, 'tap');
  at(380, 'tap');
  assert.deepEqual(taps, [aims[1]]);
  assert.equal(tap.flash.progress, 0);
  assert.equal(user.sample(900, 16, false).flash, null);
});

test('an isolated pinch dropout cannot trigger selection and a point then pinch can', () => {
  const { at, taps } = controls();
  at(50, 'pinch');
  at(240, 'release');
  assert.equal(taps.length, 0);
  at(320, 'point');
  at(500, 'point');
  at(630, 'pinch', 0.53);
  at(800, 'release');
  assert.deepEqual(taps, [{ x: 0.5, y: 0.46 }]);
  at(1800, 'point');
  at(2000, 'pinch');
  at(2600, 'release');
  assert.equal(taps.length, 1);
});

test('an index flick spins with inertia and settles precisely in either direction', () => {
  for (const direction of [-1, 1]) {
    const { user, at, taps } = controls();
    at(0, 'point');
    at(60, 'point', 0.5 + 0.09 * direction);
    assert.ok(at(120, 'point', 0.5 + 0.17 * direction).spinning);
    at(190, 'release');
    const first = user.sample(200, 10, false);
    const next = user.sample(340, 16, false);
    const almost = user.sample(790, 16, false);
    assert.ok(next.angle * direction > first.angle * direction);
    assert.ok(Math.abs((almost.angle - next.angle) / 450) < Math.abs((next.angle - first.angle) / 140));
    const final = user.sample(2200, 16, false);
    assert.equal(final.angle, 0);
    assert.equal(final.active, false);
    assert.equal(taps.length, 0);
  }
});

test('flicks work after holding aim and reject one-frame jumps and diagonal drift', () => {
  for (const direction of [-1, 1]) {
    const { at, user } = controls();
    for (const time of [0, 50, 100, 150, 200]) at(time, 'point', 0.3);
    at(250, 'point', 0.3 + direction * 0.08);
    assert.ok(at(300, 'point', 0.3 + direction * 0.18).spinning);
    assert.ok(user.sample(350, 50, false).angle * direction > 0);
  }
  for (const [x, y] of [[0.50, 0.47], [0.59, 0.62]]) {
    const { at } = controls();
    at(0, 'point');
    at(50, 'point', x, y);
    assert.equal(at(100, 'point', 0.68, y === 0.47 ? y : 0.72).spinning, false);
  }
});

test('short drag, lost camera and post-replay release cannot tap the prior aim', () => {
  for (const reason of ['drag', 'lost', 'replay']) {
    const { at, user, taps } = controls();
    at(0, 'point', 0.56);
    at(200, 'point', 0.56);
    at(240, 'pinch', 0.56);
    if (reason === 'drag') {
      at(290, 'pinch', 0.575);
      assert.ok(at(340, 'pinch', 0.6).angle > 0.04);
      at(390, 'release');
    } else if (reason === 'lost') {
      at(390, 'cancel');
    } else {
      user.cancel(true);
      at(840, 'pinch', 0.56);
      at(990, 'pinch', 0.56);
      at(1140, 'release');
    }
    assert.equal(taps.length, 0);
  }
});

test('a pinch lifts and turns, and interrupted input releases the model', () => {
  const { user, at, taps } = controls();
  at(0, 'pinch');
  at(55, 'pinch', 0.54, 0.36);
  const moved = at(115, 'pinch', 0.64, 0.24);
  assert.ok(moved.angle > 0 && moved.lift > 0 && moved.lift <= 1);
  for (let time = 120; time < 3000; time += 25) user.sample(time, 25, false);
  const end = user.sample(3010, 25, false);
  assert.equal(end.active, false);
  assert.equal(end.angle, 0);
  assert.equal(end.lift, 0);
  assert.equal(taps.length, 0);
});

test('two-hand spread and bring together are relative to the initial hand separation', () => {
  const { user, at } = controls();
  at(70, 'pair', 0.5, 0.47, 0.25);
  assert.equal(at(120, 'pair', 0.5, 0.47, 0.26).spread, 0);
  at(220, 'pair', 0.5, 0.47, 0.61);
  at(380, 'release');
  assert.equal(user.sample(390, 10, true).spread, 1);
  at(560, 'pair', 0.5, 0.47, 0.7);
  at(670, 'pair', 0.5, 0.47, 0.4);
  at(710, 'release');
  assert.equal(user.sample(720, 10, true).spread, 0);
  user.expand(true);
  user.cancel(true);
  assert.equal(user.sample(820, 16, false).spread, 0);
});

test('reduced motion suppresses flick inertia and contact animation', () => {
  const { user, at } = controls();
  at(0, 'point', 0.32);
  at(60, 'point', 0.47);
  at(120, 'point', 0.62);
  user.tap({ x: 0.7, y: 0.2 }, 140);
  const state = user.sample(150, 16, true);
  assert.equal(state.angle, 0);
  assert.equal(state.flash, null);
  assert.equal(state.spinning, false);
});

test('a late native hit cannot escape cancellation, even if the sheet has closed',async()=>{
  const replies = [], picked = [];
  let cancelled = 0;
  const controls = manipulation({
    hit: () => new Promise(resolve=>replies.push(resolve)),
    picked(value,x) { picked.push([value.id,x]); },
    cancelPick() { cancelled++; },
    changed() {},
  });
  controls.tap({x:.09,y:.5},1000);
  controls.cancel();
  replies[0]({id:'late'});
  await Promise.resolve();
  assert.equal(cancelled,1);
  assert.deepEqual(picked,[]);
  controls.tap({x:.21,y:.5},2000);
  controls.tap({x:.54,y:.5},3000);
  replies[1]({id:'older'});
  replies[2]({id:'current'});
  await Promise.resolve();
  assert.deepEqual(picked,[['current',.54]]);
});

function finger({ stays = true } = {}) {
  const taps = [];
  const user = manipulation({ stays, hit(x, y) { taps.push([x, y]); }, changed() {} });
  let clock = 1000;
  const run = (ms, reduced = false) => {
    let state;
    for (let left = ms; left > 0; left -= 16) state = user.sample(clock += 16, 16, reduced);
    return state;
  };
  function drag(to, { ms = 600, from = 0.5, touch = true, moving = 9 } = {}) {
    const begin = clock;
    for (let step = 0; step <= 12; step++) {
      const time = clock = begin + ms * step / 12;
      user.accept('pinch', { x: from + (to - from) * Math.min(1, step / moving), y: 0.5, time }, touch);
      user.sample(time, ms / 12, false);
    }
    user.release(clock += 4);
  }
  return { user, taps, run, drag, tap: (wait = 0) => user.tap({ x: 0.4, y: 0.6 }, clock += wait) };
}

test('fingers that rest during a drag or a spread keep their grip, however long', () => {
  const held = (kind, stays, rest) => {
    const { user, run } = finger({ stays });
    let clock = 1000, state;
    const at = part => {
      user.accept(kind, { x: kind === 'pinch' ? 0.5 + part : 0.5, y: 0.5, span: 0.25 + part / 2, time: clock }, true);
      state = user.sample(clock, 16, false);
    };
    const wait = ms => { for (const end = clock + ms; clock < end;) state = user.sample(clock += 16, 16, false); };
    for (let step = 0; step <= 15; step++, clock += 16) at(step / 100);
    wait(rest);
    for (let step = 16; step <= 30; step++, clock += 16) at(step / 100);
    wait(320);
    at(0.3);
    wait(320);
    return { angle: state.angle, spread: state.spread, grabbing: state.grabbing };
  };
  for (const stays of [true, false]) for (const kind of ['pinch', 'pair']) {
    const without = held(kind, stays, 0);
    assert.ok(kind === 'pinch' ? without.angle > 1.7 && without.grabbing : without.spread > 0.4 && without.spread < 0.6);
    for (const rest of [300, 400, 500, 5000]) assert.deepEqual(held(kind, stays, rest), without, kind + ' after ' + rest + ' ms');
  }
});

test('a camera hand that is lost for longer than 365 ms lets go, even when no picture was drawn meanwhile', () => {
  for (const [gap, turned] of [[360, true], [370, false]]) {
    const { user, at } = controls();
    at(0, 'pinch', 0.4);
    user.accept('pinch', { x: 0.6, y: 0.47, time: gap });
    let state;
    for (let time = gap; time < gap + 320; time += 16) state = user.sample(time, 16, false);
    assert.equal(state.angle > 1, turned);
  }
});

test('a scene turned with a finger stays where it was left on the native display and swings back in a browser', () => {
  for (const direction of [-1, 1]) {
    const native = finger(), browser = finger({ stays: false });
    for (const display of [native, browser]) display.drag(0.5 + direction * 0.2);
    const left = native.run(400).angle;
    assert.ok(left * direction > 1);
    const later = native.run(8000);
    assert.ok(Math.abs(later.angle - left) < 0.01 && !later.active);
    const back = browser.run(3000);
    assert.equal(back.angle, 0);
    assert.equal(back.active, false);
    native.drag(0.5 - direction * 0.1);
    assert.ok(native.run(3000).angle * direction < left * direction - 0.4);
  }
});

test('a turned scene keeps its place through sheets, replays and camera hands, then returns to it', () => {
  const { user, drag, run } = finger();
  drag(0.7);
  const { angle } = run(500);
  user.cancel();
  assert.ok(Math.abs(run(1000).angle - angle) < 0.01);
  user.cancel(true);
  assert.ok(Math.abs(run(16).angle - angle) < 0.01);
  drag(0.75, { touch: false });
  assert.ok(run(100).angle > angle + 0.4);
  const settled = run(3000);
  assert.ok(Math.abs(settled.angle - angle) < 0.01 && !settled.active);
  assert.ok(Math.abs(run(16, true).angle - angle) < 0.01);
});

test('a double tap glides a turned scene straight again without a second pick', () => {
  const { user, drag, run, tap, taps } = finger();
  drag(0.7);
  const { angle } = run(500);
  tap();
  assert.ok(Math.abs(run(1500).angle - angle) < 0.01);
  tap();
  tap(320);
  assert.equal(taps.length, 2);
  const passing = run(260).angle;
  assert.ok(passing > 0 && passing < angle);
  const straight = run(1200);
  assert.equal(straight.angle, 0);
  assert.equal(straight.active, false);
  tap(1000);
  tap(320);
  assert.equal(taps.length, 4);
  drag(0.3);
  assert.ok(run(500).angle < -1);
  tap(1000);
  tap(120);
  assert.equal(run(16, true).angle, 0);
});

test('a flick spins a turned scene and lands where it was left', () => {
  const { drag, run } = finger();
  drag(0.7);
  const { angle } = run(500);
  drag(0.85, { ms: 170, from: 0.45, moving: 12 });
  const spinning = run(300);
  assert.ok(spinning.spinning && spinning.angle > angle + 1);
  const landed = run(3000);
  assert.ok(Math.abs(landed.angle - angle) < 0.01 && !landed.active);
});

test('a new exhibit starts straight at once', () => {
  const { user, drag, run } = finger();
  drag(0.7);
  run(500);
  user.straighten();
  const state = run(16);
  assert.equal(state.angle, 0);
  assert.equal(state.active, false);
});
