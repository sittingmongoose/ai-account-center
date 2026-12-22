import assert from 'node:assert/strict';
import test from 'node:test';
import { k5Enabled, withK5Settings } from '../hologram/k5.js';
import { funnelPath, funnelProfileBounds, squallField } from '../hologram/worlds/squall-field.js';
import { surveySwitches } from '../../scripts/hologram/metal/variants.mjs';

function mount(t, enabled) {
  const storm = withK5Settings({ STORMCOLUMNS: enabled }, squallField);
  t.after(() => {
    storm.profile.dispose();
    storm.field.dispose();
    storm.shadow.dispose();
  });
  return storm;
}

function profile(storm, seconds) {
  storm.update(seconds);
  return storm.profile.image.data;
}

test('Prairie reuses the height terms only for fields mounted with the CPU trial enabled', t => {
  const ordinary = mount(t, false);
  const cached = mount(t, true);
  const sin = Math.sin;
  let calls = 0;
  try {
    Math.sin = angle => { calls++; return sin(angle); };
    const original = profile(ordinary, 1);
    const count = calls;
    calls = 0;
    const result = profile(cached, 1);
    const saved = count - calls;
    assert.deepEqual(result, original);
    assert.equal(saved, cached.profile.image.width);
    const version = cached.profile.version;
    calls = 0;
    profile(cached, 1);
    assert.equal(calls, 0);
    assert.equal(cached.profile.version, version);
  } finally {
    Math.sin = sin;
  }
});

test('the shader survey varies program switches independently and excludes CPU updates', () => {
  const states = new Set();
  surveySwitches(() => [k5Enabled('COVEBED'), k5Enabled('COVESEA'), k5Enabled('STORMCOLUMNS')],
    (flags, values) => {
      assert.equal(flags[2], false);
      assert.ok(!('STORMCOLUMNS' in values));
      states.add(flags.slice(0, 2).join('/'));
    });
  assert.deepEqual([...states].sort(), ['false/false', 'false/true', 'true/false', 'true/true']);
});

test('both live fields retain all 512 profile bytes through 60 seconds at 120 Hz, jumps and path edits', t => {
  const ordinary = mount(t, false);
  const cached = mount(t, true);
  assert.equal(cached.profile.image.data.length, 512);
  function compare(seconds) {
    assert.deepEqual(profile(cached, seconds), profile(ordinary, seconds), String(seconds));
  }
  let seed = 7;
  for (const time of [1e-10, 1.81607917, 0, -0, 5e-324, -5e-324, 1e-300, -1e-300, 1/120, 2.5,
    7.25, -42.5, 1e6, 1e15, -1e15, NaN, Infinity, -Infinity, 0, NaN, -0]) compare(time);
  for (let i = 1; i <= 7200; i++) compare(i / 120);
  for (let i = 0; i < 4000; i++) {
    seed = Math.imul(seed ^ (seed >>> 15), 2246822507) + 0x9e3779b9 | 0;
    compare(((seed >>> 0) / 4294967296 - .5) * 2e4);
  }
  let time = 0;
  for (const config of [funnelPath, funnelProfileBounds]) {
    for (const key of Object.keys(config)) {
      const old = config[key];
      try {
        config[key] += .37;
        compare(time += .125);
      } finally {
        config[key] = old;
      }
      compare(time += .125);
    }
  }
});
