import test from 'node:test';
import assert from 'node:assert/strict';
import { cameraDistance, createMotion } from '../hologram/pose.js';
import { calibratedBounds, sameScreen } from '../hologram/calibration.js';
import { defaults, defaultEye } from '../hologram/projection.js';

function bridge(t) {
  const messages = [], statuses = [], gestures = [];
  const originals = new Map();
  let clock = 2000;
  const replace = (name, value) => {
    originals.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
    Object.defineProperty(globalThis, name, { value, configurable: true });
  };
  replace('Date', class extends Date {
    static now() { return 100000 + clock; }
  });
  replace('window', new EventTarget());
  replace('webkit', { messageHandlers: { aacHologram: { postMessage: data => messages.push(data) } } });
  replace('performance', { now: () => clock });
  const motion = createMotion(() => {}, message => statuses.push(message), (name, error, data) => gestures.push({ name, error, data }));
  const config = { ...defaults, mode: 'duo', camera: 'top', auto: true, cameraMm: 70 };
  t.after(() => {
    motion.stop();
    for (const [name, d] of originals) {
      if (d) Object.defineProperty(globalThis, name, d);
      else delete globalThis[name];
    }
  });
  motion.start(config);
  function emit(fields) {
    const detail = { ...messages.at(-1), x: 40, y: 10, z: 20, valid: true, ageMs: 0, sentAt: Date.now(), ...fields };
    window.dispatchEvent(Object.assign(new Event('aac-native-pose'), { detail }));
  }
  const sample = (delta = 60) => motion.sample(clock, delta, config);
  return { emit, sample, motion, messages, config, statuses, gestures, advance(ms) { clock += ms; } };
}

test('hand control requires an opted-in recent face and current session, and transports a cancelled grip', t => {
  const r = bridge(t);
  const aim = { gesture: 'point', x: 0.42, y: 0.63 };
  r.emit({});
  r.emit(aim);
  assert.equal(r.gestures.length, 0);
  r.config.gestures = true;
  r.motion.recenter();
  r.emit(aim);
  r.emit({ gesture: 'next' });
  r.emit({});
  r.emit({ ...aim, ageMs: 290 });
  r.emit({ ...aim, x: 1.2 });
  r.emit({ ...aim, gesture: 'pair', span: 3.5 });
  r.emit({ ...aim, gesture: 'quit' });
  r.emit({ ...aim, revision: 0 });
  assert.equal(r.gestures.length, 0);
  r.emit(aim);
  r.advance(50);
  r.emit({ ...aim, gesture: 'pinch' });
  r.advance(480);
  r.emit({ gesture: 'replay' });
  r.emit(aim);
  r.emit({ gesture: 'cancel' });
  r.motion.stop();
  r.emit({ gesture: 'release' });
  assert.deepEqual(r.gestures.map(event => event.name), ['point', 'pinch', 'cancel']);
  assert.equal(r.gestures[0].data.x, aim.x);
});

test('native screen geometry locates the physical crease within the visible canvas', () => {
  const full = { angleDegrees: 105, heightFraction: 800 / 950, crease: (475 - 45) / 800, aspect: 669 / 800 };
  const size = { width: 669, height: 800, angle: 0 };
  const { hinge, heightMm } = calibratedBounds(full, size);
  assert.equal(hinge * 800, 430);
  assert.equal(heightMm, defaults.heightMm * full.heightFraction);
  assert.deepEqual(calibratedBounds(full, { width: 800, height: 669 }), {});
  assert.deepEqual(calibratedBounds({ ...full, crease: 0.7 }, size), {});
  assert.ok(!sameScreen(size, { ...size, angle: 180 }));
  assert.ok(!sameScreen(size, { ...size, height: 812 }));
});

test('camera-axis distance depends on the mounted panel', () => {
  assert.equal(cameraDistance(defaults), 350);
  assert.equal(cameraDistance({ ...defaults, mode: 'duo', angle: 90 }), 350);
  assert.equal(cameraDistance({ ...defaults, mode: 'duo', camera: 'floor' }), 260);
  assert.ok(cameraDistance({ ...defaults, mode: 'duo', angle: 110 }) > 400);
});

test('native eyes are already in lower-panel coordinates and age includes the bridge', t => {
  const r = bridge(t);
  assert.equal(r.messages[0].cameraMm, 70);
  r.emit({ status: 'tracking', valid: undefined });
  assert.doesNotMatch(r.statuses.at(-1), /tracking/i);
  r.emit({ ageMs: 270, sentAt: Date.now() - 220 });
  assert.ok(!r.sample().valid);
  r.emit({ ageMs: 210, sentAt: Date.now() - 90 });
  const pose = r.sample();
  assert.match(r.statuses.at(-1), /tracking/i);
  assert.ok(pose.valid && pose.age >= 300);
  assert.equal(pose.inferenceMs, undefined);
  assert.ok(Math.abs((pose.eye.y - 260) * 2 - (pose.eye.z - 350)) < 1e-5);
  r.advance(120);
  assert.equal(r.sample().valid, false);
});

test('late poses cannot undo native recentering or restart a stopped session', t => {
  const r = bridge(t);
  const original = r.messages[0];
  r.emit({});
  assert.ok(r.sample().eye.x > 0);
  r.motion.recenter();
  assert.match(r.statuses.at(-1), /centering/);
  assert.equal(r.messages.at(-1).revision, original.revision + 1);
  r.emit({ ...original, x: 70 });
  assert.deepEqual(r.sample().eye, defaultEye(r.config));
  r.emit({ x: -25 });
  assert.ok(r.sample().eye.x < 0);
  r.motion.stop();
  r.emit({});
  assert.deepEqual(r.sample().eye, defaultEye(r.config));
  r.motion.start(r.config);
  r.emit(original);
  assert.equal(r.sample().valid, false);
  r.emit({ status: 'suspended' });
  assert.equal(r.motion.running, false);
});

function replay(r, trace, ageMs, interval) {
  r.motion.recenter();
  let baseline = 0, squared = 0;
  const gain = 1 - Math.exp(-interval / 42);
  const frames = trace.map(({ x, truth }) => {
    r.advance(interval);
    r.emit({ x, y: 0, z: 0, ageMs });
    baseline += (x - baseline) * gain;
    const actual = r.sample(interval).eye.x;
    squared += (actual - truth) ** 2;
    return { actual, baseline, truth };
  });
  const base = frames.reduce((sum, frame) => sum + (frame.baseline - frame.truth) ** 2, 0);
  return { rms: Math.sqrt(squared / frames.length), base: Math.sqrt(base / frames.length), frames };
}

test('fresh motion beats both the 42 ms filter and unpredicted adaptive smoothing through turns', t => {
  const r = bridge(t);
  for (const hz of [30, 60, 120]) {
    const interval = 1000 / hz;
    const position = time => 42 * Math.sin(time * Math.PI / 400);
    const trace = Array.from({ length: hz * 4 }, (_, i) => ({
      x: position(i * interval), truth: position(i * interval + 16),
    }));
    const smooth = replay(r, trace, 0, interval);
    const predicted = replay(r, trace, 16, interval);
    t.diagnostic(`${hz} Hz RMS mm: fixed ${predicted.base}, adaptive ${smooth.rms}, predicted ${predicted.rms}`);
    assert.ok(predicted.rms < predicted.base * 0.5);
    assert.ok(predicted.rms < smooth.rms * 0.75);
    assert.ok(predicted.frames.every(({ actual }) => Math.abs(actual) < 43));
  }
});

test('stationary noise is attenuated and a held measurement converges without drift', t => {
  const r = bridge(t);
  let seed = 42;
  const trace = Array.from({ length: 600 }, () => {
    seed = (1664525 * seed + 1013904223) >>> 0;
    return { x: 3 * (seed / 2 ** 32 - 0.5), truth: 0 };
  });
  for (const hz of [30, 60, 120]) {
    const result = replay(r, trace, 16, 1000 / hz);
    t.diagnostic(`${hz} Hz stationary RMS mm: fixed ${result.base}, adaptive ${result.rms}`);
    assert.ok(result.rms < result.base * 0.9);
  }
  for (let i = 0; i < 120; i++) {
    r.advance(16);
    r.emit({ x: 12, ageMs: 16 });
    const x = r.sample(16).eye.x;
    assert.ok(x <= 12);
    if (i > 100) assert.ok(Math.abs(x - 12) < 1e-8);
  }
});

function ramp(r) {
  for (const x of [0, 8, 16]) {
    r.advance(16);
    r.emit({ x, ageMs: 16 });
    r.sample(16);
  }
  return r.sample(0).eye.x;
}

test('prediction caps at five mm, reverses immediately and expires before the pose does', t => {
  const r = bridge(t);
  const projected = ramp(r);
  assert.ok(projected > 16 && projected <= 21);
  r.advance(16);
  r.emit({ x: 8, ageMs: 16 });
  const reversal = r.sample(16).eye.x;
  assert.ok(reversal > 8 && reversal < 11);
  r.advance(16);
  r.emit({ x: 0, ageMs: 16 });
  assert.ok(r.sample(16).eye.x < 0);

  r.motion.recenter();
  const fresh = ramp(r);
  r.advance(44);
  const held = r.sample(0);
  assert.equal(held.age, 60);
  assert.ok(Math.abs(fresh - held.eye.x - 5) < 1e-9);
  r.advance(359);
  assert.equal(r.sample(0).eye.x, held.eye.x);
  r.advance(1);
  const stale = r.sample(16);
  assert.equal(stale.valid, false);
  assert.equal(stale.age, 420);
  assert.ok(Math.abs(stale.eye.x - held.eye.x * Math.exp(-16 / 170)) < 1e-9);
});

test('capture timestamps govern queued frames and old or duplicate samples cannot manufacture speed', t => {
  const r = bridge(t);
  for (const x of [0, 8, 16]) {
    r.emit({ x, ageMs: 16, sentAt: Date.now() - (16 - x) * 2 });
  }
  const projected = r.sample(16);
  assert.ok(projected.eye.x > 16);
  r.emit({ x: -45, ageMs: 20 });
  assert.deepEqual(r.sample(0), projected);
  r.emit({ x: 16, ageMs: 16 });
  assert.ok(r.sample(16).eye.x <= 16);
  r.motion.recenter();
  for (const x of [0, 8, 16]) {
    r.advance(16);
    r.emit({ x, ageMs: 100 });
  }
  assert.ok(r.sample(60).eye.x <= 16);
});

test('loss and hinge recalibration discard velocity and ignore old revisions', t => {
  const r = bridge(t);
  assert.ok(ramp(r) > 16);
  r.emit({ valid: false });
  assert.equal(r.sample(16).valid, false);
  assert.match(r.statuses.at(-1), /Looking/);
  r.advance(16);
  r.emit({ x: 24, ageMs: 16 });
  assert.ok(r.sample(16).eye.x <= 24);
  const old = r.messages.at(-1);
  r.config.angle = 133;
  r.motion.recenter();
  assert.equal(r.messages.at(-1).angle, 133);
  r.emit({ ...old, x: 32, ageMs: 16 });
  assert.equal(r.sample().age, null);
  assert.match(r.statuses.at(-1), /centering/);
  r.emit({ x: 0, y: 0, z: 0, ageMs: 16 });
  assert.deepEqual(r.sample().eye, defaultEye(r.config));
  assert.match(r.statuses.at(-1), /tracking/);
});

test('a large first movement acquires promptly without amplifying noise on the other axes', t => {
  const r = bridge(t);
  r.emit({ x: 30, y: 1, z: -1, ageMs: 16 });
  const eye = r.sample(16).eye;
  assert.ok(eye.x > 25 && eye.x < 30);
  assert.ok(eye.y > 260 && eye.y < 260.25);
  assert.ok(eye.z < 350 && eye.z > 349.75);
  r.advance(16);
  r.emit({ x: 30, y: 0, z: 0, ageMs: 16 });
  assert.ok(r.sample(16).eye.x > 27);
});
