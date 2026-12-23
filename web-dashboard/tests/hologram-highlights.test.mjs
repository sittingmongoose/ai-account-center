import assert from 'node:assert/strict';
import test from 'node:test';
import { displayRate } from '../hologram/cadence.js';
import { highlightAdaptation, highlightLimit } from '../hologram/highlights.js';

function display(maximumFramesPerSecond = 120) {
  const target = new EventTarget();
  target.aacNativeHinge = { maximumFramesPerSecond, currentEDRHeadroom: 6, potentialEDRHeadroom: 8 };
  const messages = [], changes = [];
  const controller = new AbortController();
  const rate = displayRate({ postMessage: message => messages.push(message) },
    target, controller.signal, ratio => changes.push(ratio));
  function sample(currentEDRHeadroom, potentialEDRHeadroom, hz, generation = target.aacHologramDisplay) {
    const detail = { generation, hz, currentEDRHeadroom, potentialEDRHeadroom };
    target.dispatchEvent(Object.assign(new Event('aac-native-display'), { detail }));
  }
  return { rate, messages, changes, controller, sample, target };
}

test('HDR monitoring follows motion without repeated requests or changes from clock ticks', () => {
  const { rate, messages, changes, controller, sample, target } = display();
  assert.equal(rate.headroom, 1);
  for (let i = 0; i < 100; i++) rate.preferFast(false, true);
  const idle = target.aacHologramDisplay;
  assert.deepEqual(messages, [{ action: 'display', active: true, generation: idle, fast: false }]);
  sample(4, 3);
  assert.equal(rate.headroom, 3);
  for (let i = 0; i < 100; i++) {
    rate.preferFast(true, true);
    sample(3, 5, 119.8);
  }
  const moving = target.aacHologramDisplay;
  assert.ok(moving > idle);
  assert.equal(messages.length, 2);
  assert.equal(messages[1].fast ?? true, true);
  sample(1, 1, 60, idle);
  assert.equal(rate.nativeHz, 119.8);
  assert.deepEqual(changes, [3]);
  rate.preferFast(false, true);
  const slow = target.aacHologramDisplay;
  assert.ok(slow > moving);
  assert.equal(messages[2].fast, false);
  sample(7, 8, 120, moving);
  assert.equal(rate.nativeHz, undefined);
  assert.equal(rate.headroom, 3);
  sample(2, 5);
  controller.abort();
  sample(4, 6, 90, slow);
  rate.preferFast(true, true);
  assert.equal(messages.length, 4);
  assert.deepEqual(messages[3], { action: 'display', active: false, generation: slow });
  assert.equal(target.aacHologramDisplay, undefined);
  assert.deepEqual(changes, [3, 2, 1]);
});

test('60 Hz displays keep a single slow request until monitoring stops', () => {
  const { rate, messages, sample, target } = display(60);
  for (let i = 0; i < 100; i++) rate.preferFast(i % 2, true);
  assert.equal(messages.length, 1);
  assert.equal(messages[0].fast, false);
  sample(2, 3);
  assert.equal(rate.headroom, 2);
  rate.preferFast(true);
  rate.release();
  assert.equal(messages.length, 2);
  assert.equal(messages[1].active, false);
  assert.equal(rate.headroom, 1);
  assert.equal(target.aacHologramDisplay, undefined);
});

test('only fresh valid samples lift the native ceiling', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { rate, changes, sample } = display();
  rate.preferFast(false, true);
  sample(3, 4);
  t.mock.timers.tick(2000);
  sample(3, 4);
  t.mock.timers.tick(2000);
  assert.equal(rate.headroom, 3);
  t.mock.timers.tick(1000);
  assert.equal(rate.headroom, 1);
  assert.deepEqual(changes, [3, 1]);
  for (const bad of [undefined, NaN, Infinity, 0.5, '4', null]) {
    sample(3, 4);
    sample(bad, 4);
    assert.equal(rate.headroom, 1);
    sample(3, 4);
    sample(3, bad);
    assert.equal(rate.headroom, 1);
  }
  rate.release();
});

test('web defaults and failed native requests have distinct safe ceilings', () => {
  const target = new EventTarget();
  const { signal } = new AbortController();
  const web = displayRate(undefined, target, signal);
  web.preferFast(true, true);
  assert.equal(highlightLimit(1600, web.headroom), 2.2);
  const broken = displayRate({ postMessage() { throw new Error('offline'); } }, target, signal);
  broken.preferFast(false, true);
  assert.equal(target.aacHologramDisplay, undefined);
  assert.equal(highlightLimit(1600, broken.headroom), 1);
  assert.equal(highlightLimit(2000, 12), 1600 / 203);
  assert.equal(highlightLimit(500, 12), 600 / 203);
  assert.equal(highlightLimit(900, 8), 900 / 203);
  assert.equal(highlightLimit(900, 2), 2);
  for (const bad of [NaN, Infinity, null, 0, -5]) assert.equal(highlightLimit(900, bad), 1);
});

test('highlights rise over 600 ms, clamp immediately on loss and reset to white', () => {
  const ramp = highlightAdaptation();
  assert.equal(ramp.step(5, 0), 1);
  assert.equal(ramp.changing, true);
  assert.equal(ramp.step(5, 300), 3);
  assert.equal(ramp.step(5, 300), 5);
  assert.equal(ramp.changing, false);
  assert.equal(ramp.step(2, 0), 2);
  assert.equal(ramp.step(6, 150), 3);
  assert.equal(ramp.step(1, NaN), 1);
  assert.equal(ramp.changing, false);
  ramp.step(4, 300);
  ramp.reset();
  assert.equal(ramp.changing, false);
  assert.equal(ramp.step(4, 0), 1);
});
