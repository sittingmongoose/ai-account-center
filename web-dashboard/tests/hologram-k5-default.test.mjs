import assert from 'node:assert/strict';
import test from 'node:test';

const names = ['PCMREUSE', 'WEBCACHE', 'VISIONCTX', 'COVEBED', 'COVESEA', 'STORMCOLUMNS', 'HANDREGION'];
let instance = 0;

async function freshK5({search, snapshot}) {
  const saved = {location: Object.getOwnPropertyDescriptor(globalThis, 'location'), snapshot: Object.getOwnPropertyDescriptor(globalThis, '__aacK5')};
  delete globalThis.location;
  delete globalThis.__aacK5;
  if (search !== undefined) globalThis.location = {search};
  if (snapshot !== undefined) globalThis.__aacK5 = snapshot;
  try {
    return await import('../hologram/k5.js?k5-default=' + ++instance);
  } finally {
    delete globalThis.location;
    delete globalThis.__aacK5;
    if (saved.location) Object.defineProperty(globalThis, 'location', saved.location);
    if (saved.snapshot) Object.defineProperty(globalThis, '__aacK5', saved.snapshot);
  }
}

const states = k5 => Object.fromEntries(names.map(name => [name, k5.k5Enabled(name)]));
const only = on => Object.fromEntries(names.map(name => [name, on.includes(name)]));

test('K5 switches are off when nothing sets them', async () => {
  assert.deepEqual(states(await freshK5({})), only([]));
  assert.deepEqual(states(await freshK5({search: ''})), only([]));
});

test('K5 web switch is on only for exactly 1 and off for 0', async () => {
  for (const name of names) {
    assert.deepEqual(states(await freshK5({search: '?LANDSCAPE_K5_' + name + '=1'})), only([name]));
    const rest = names.filter(other => other !== name);
    const search = '?' + names.map(other => 'LANDSCAPE_K5_' + other + '=' + (other === name ? '0' : '1')).join('&');
    assert.deepEqual(states(await freshK5({search})), only(rest));
  }
});

test('K5 web switch is off for every value other than 1', async () => {
  for (const value of ['true', 'yes', 'on', '2', '01', ' 1', '1 ', '']) {
    const search = '?' + names.map(name => 'LANDSCAPE_K5_' + name + '=' + encodeURIComponent(value)).join('&');
    assert.deepEqual(states(await freshK5({search})), only([]), 'value ' + JSON.stringify(value));
  }
});

test('K5 native snapshot: explicit true is on, explicit false and a missing name are off', async () => {
  const k5 = await freshK5({snapshot: {COVEBED: true, VISIONCTX: false}});
  assert.deepEqual(states(k5), only(['COVEBED']));
  assert.equal(k5.k5Enabled('BLOOMZERO'), false);
  for (const name of names) {
    assert.deepEqual(states(await freshK5({snapshot: {[name]: true}})), only([name]));
  }
});

test('K5 scoped settings: an empty scope is all off and each explicit true turns one on', async () => {
  const k5 = await freshK5({});
  assert.deepEqual(k5.withK5Settings({}, () => states(k5)), only([]));
  for (const name of names) {
    assert.deepEqual(k5.withK5Settings({[name]: true}, () => states(k5)), only([name]));
    assert.deepEqual(k5.withK5Settings({[name]: false}, () => states(k5)), only([]));
  }
});

test('Unknown names cannot enable a web switch or override the native launch snapshot', async () => {
  const query = await freshK5({search: '?LANDSCAPE_K5_MISSPELLED=1&LANDSCAPE_K5_COVESEA=1'});
  assert.equal(query.k5Enabled('MISSPELLED'), false);
  assert.equal(query.k5Enabled('COVESEA'), true);
  const native = await freshK5({snapshot: {MISSPELLED: true, COVEBED: true}, search: '?LANDSCAPE_K5_COVESEA=1'});
  assert.equal(native.k5Enabled('MISSPELLED'), false);
  assert.deepEqual(states(native), only(['COVEBED']));
});
