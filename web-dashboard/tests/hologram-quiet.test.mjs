import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { quietControls } from '../hologram/quiet.js';

const demo = readFileSync(new URL('../../KitSource/AccountCenterApp.swift', import.meta.url), 'utf8');
const rest = Number(demo.match(/Task\.sleep\(for:\.milliseconds\((\d+)\)\) \} catch \{ return \}\s+self\?\.restControls\(\)/)[1]);

class Dialog extends EventTarget {
  dataset = {};
  menu = null;
  fades = [];
  querySelector(selector) {
    assert.equal(selector, 'select:focus');
    return this.menu;
  }
  querySelectorAll(selector) {
    assert.equal(selector, '.hx-ui, .hx-grid');
    return this.fades.map(finished => ({ getAnimations: () => [{ finished }] }));
  }
}

function stage(t) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const dialog = new Dialog(), ui = { wake: Object.assign(new EventTarget(), { hidden: true }), notice: { hidden: false } }, page = new AbortController();
  const state = { allowed: true }, front = [];
  const quiet = quietControls({ dialog, ui }, () => state.allowed, () => front.push(quiet.alone ? 'scene' : 'page'), page.signal);
  const send = (type, pointerId = 1, pointerType = 'touch') =>
    dialog.dispatchEvent(Object.assign(new Event(type), { pointerId, pointerType }));
  const wait = ms => t.mock.timers.tick(ms);
  const view = () => ({ hidden: dialog.dataset.quiet === 'true', guarded: !ui.wake.hidden });
  return { dialog, front, page, quiet, send, state, view, wait, wake: ui.wake, notice: ui.notice };
}

const settled = () => new Promise(setImmediate);

const shown = { hidden: false, guarded: false };
const resting = { hidden: true, guarded: true };

test('the controls rest after the same time as in the Landscapes demo', t => {
  const { quiet, view, wait } = stage(t);
  assert.ok(rest > 1000);
  quiet.update();
  wait(rest - 1);
  assert.deepEqual(view(), shown);
  wait(1);
  assert.deepEqual(view(), resting);
});

test('what was said leaves with the controls, not before, and a touch does not repeat it', async t => {
  const { dialog, notice, quiet, send, wait } = stage(t), fade = Promise.withResolvers();
  dialog.fades = [fade.promise];
  quiet.update();
  wait(rest);
  await settled();
  assert.equal(notice.hidden, false);
  fade.resolve();
  await settled();
  assert.equal(notice.hidden, true);
  send('pointerdown');
  send('pointerup');
  assert.equal(notice.hidden, true);
});

test('the touch that wakes the controls cannot reach the scene or a button, and the next one can', t => {
  const { quiet, send, view, wait } = stage(t);
  quiet.update();
  wait(rest);
  send('pointerdown');
  assert.deepEqual(view(), { hidden: false, guarded: true });
  wait(rest * 3);
  assert.deepEqual(view(), { hidden: false, guarded: true });
  send('pointerup');
  assert.deepEqual(view(), shown);
  send('pointerdown');
  assert.deepEqual(view(), shown);
  send('pointerup');
  wait(rest);
  assert.deepEqual(view(), resting);
});

test('the waking touch is not turned into a click on the button that appears under it', t => {
  const { quiet, wait, wake } = stage(t);
  quiet.update();
  wait(rest);
  const lifted = new Event('touchend', { cancelable: true });
  wake.dispatchEvent(lifted);
  assert.equal(lifted.defaultPrevented, true);
});

test('two fingers keep the controls until the last one leaves, also when the system takes it away', t => {
  const { quiet, send, view, wait } = stage(t);
  quiet.update();
  send('pointerdown', 1);
  send('pointerdown', 2);
  send('pointerup', 1);
  wait(rest * 2);
  assert.deepEqual(view(), shown);
  send('pointercancel', 2);
  wait(rest - 1);
  assert.deepEqual(view(), shown);
  wait(1);
  assert.deepEqual(view(), resting);
});

test('a sheet, a check or assistance brings the controls back, and its end lets them rest', t => {
  const { quiet, state, view, wait } = stage(t);
  quiet.update();
  wait(rest);
  state.allowed = false;
  quiet.check();
  wait(rest * 4);
  assert.deepEqual(view(), shown);
  state.allowed = true;
  quiet.check();
  wait(rest);
  assert.deepEqual(view(), resting);
});

test('frames, data refreshes and fold movements neither wake the controls nor delay their rest', t => {
  const { quiet, view, wait } = stage(t);
  quiet.update();
  for (let time = 0; time < rest; time += rest / 9) {
    assert.deepEqual(view(), shown);
    quiet.check();
    wait(rest / 9);
  }
  assert.deepEqual(view(), resting);
  quiet.check();
  assert.deepEqual(view(), resting);
});

test('an open menu keeps the controls until it closes', t => {
  const { dialog, quiet, send, view, wait } = stage(t);
  quiet.update();
  dialog.menu = {};
  send('focusin');
  wait(rest * 2);
  assert.deepEqual(view(), shown);
  dialog.menu = null;
  send('focusout');
  wait(rest);
  assert.deepEqual(view(), resting);
});

test('a key or a moving mouse wakes the controls without holding back the next click', t => {
  const { quiet, send, view, wait } = stage(t);
  quiet.update();
  for (const [type, pointer] of [['keydown'], ['wheel'], ['pointermove', 'mouse']]) {
    wait(rest);
    assert.deepEqual(view(), resting);
    send(type, 1, pointer);
    assert.deepEqual(view(), shown, type);
  }
  wait(rest);
  send('pointermove', 1, 'touch');
  assert.deepEqual(view(), resting);
});

test('a finger lost while the app was away does not hold the controls forever', t => {
  const { quiet, send, view, wait } = stage(t);
  quiet.update();
  send('pointerdown');
  quiet.release();
  wait(rest);
  assert.deepEqual(view(), resting);
});

test('the scene comes to the front once everything of the page has faded, and goes back at the first touch', async t => {
  const { dialog, front, quiet, send, wait } = stage(t);
  const controls = Promise.withResolvers(), grid = Promise.withResolvers();
  dialog.fades = [controls.promise, grid.promise];
  quiet.update();
  wait(rest);
  controls.resolve();
  await settled();
  assert.deepEqual(front, []);
  grid.resolve();
  await settled();
  assert.deepEqual(front, ['scene']);
  quiet.check();
  assert.deepEqual(front, ['scene']);
  send('pointerdown');
  assert.deepEqual(front, ['scene', 'page']);
  send('pointerup');
  assert.deepEqual(front, ['scene', 'page']);
});

for (const end of ['resolve', 'reject']) {
  test(`a touch during the fade keeps the page in front when the fade ends with ${end}`, async t => {
    const { dialog, front, quiet, send, wait } = stage(t);
    const fade = Promise.withResolvers();
    dialog.fades = [fade.promise];
    quiet.update();
    wait(rest);
    send('pointerdown');
    fade[end](new Error('the fade was interrupted'));
    await settled();
    assert.deepEqual(front, []);
  });
}

test('the scene comes to the front at once where nothing is animated', async t => {
  const { front, quiet, wait } = stage(t);
  quiet.update();
  await settled();
  assert.deepEqual(front, []);
  wait(rest);
  await settled();
  assert.deepEqual(front, ['scene']);
});

test('assistance puts the page back in front', async t => {
  const { front, quiet, state, wait } = stage(t);
  quiet.update();
  wait(rest);
  await settled();
  state.allowed = false;
  quiet.check();
  wait(rest * 2);
  await settled();
  assert.deepEqual(front, ['scene', 'page']);
});

test('a closed scene never hides controls afterwards', t => {
  const { page, quiet, view, wait } = stage(t);
  quiet.update();
  page.abort();
  wait(rest * 2);
  quiet.update();
  wait(rest * 2);
  assert.deepEqual(view(), shown);
});
