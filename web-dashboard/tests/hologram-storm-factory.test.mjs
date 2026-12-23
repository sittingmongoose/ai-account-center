import assert from 'node:assert/strict';
import test from 'node:test';
import { squallField } from '../hologram/worlds/squall-field.js';

function mount(t, ...args) {
  const storm = squallField(...args);
  t.after(() => {
    storm.profile.dispose();
    storm.field.dispose();
    storm.shadow.dispose();
  });
  return storm;
}

test('the storm factory ignores extra arguments', t => {
  const reference = mount(t);
  const integer = new Int16Array([200, -300]);
  const floats = new Float32Array([1.25, -7.5]);
  const untouched = () => {
    assert.deepEqual(integer, new Int16Array([200, -300]));
    assert.deepEqual(floats, new Float32Array([1.25, -7.5]));
  };
  const fields = [mount(t, integer), mount(t, floats)];
  untouched();
  fields.push(mount(t, null), mount(t, undefined), mount(t, Object.freeze([])));
  for (const seconds of [0, -.375, 2.375, 2.375, 1.81607917, 11.125, 0]) {
    reference.update(seconds);
    for (const field of fields) {
      field.update(seconds);
      assert.deepEqual(field.profile.image.data, reference.profile.image.data, String(seconds));
      assert.equal(field.profile.version, reference.profile.version);
    }
    untouched();
  }
});

test('a storm works out its funnel once per moment and leaves the texture alone until time moves on', t => {
  const storm = mount(t);
  const sin = Math.sin;
  let calls = 0;
  try {
    Math.sin = angle => { calls++; return sin(angle); };
    storm.update(1);
    assert.ok(calls >= storm.profile.image.width);
    const { version } = storm.profile;
    calls = 0;
    storm.update(1);
    assert.equal(calls, 0);
    assert.equal(storm.profile.version, version);
    storm.update(1.25);
    assert.ok(calls >= storm.profile.image.width);
    assert.equal(storm.profile.version, version + 1);
  } finally {
    Math.sin = sin;
  }
});
