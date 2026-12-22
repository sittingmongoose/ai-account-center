import assert from 'node:assert/strict';
import test from 'node:test';
import { withK5Settings } from '../hologram/k5.js';
import { squallField } from '../hologram/worlds/squall-field.js';

for (const enabled of [false, true]) {
  test(`the storm factory ignores extra arguments with STORMCOLUMNS=${enabled}`, t => {
    function create(...args) {
      const storm = withK5Settings({ STORMCOLUMNS: enabled }, () => squallField(...args));
      t.after(() => {
        storm.profile.dispose();
        storm.field.dispose();
        storm.shadow.dispose();
      });
      return storm;
    }

    const reference = create();
    const integer = new Int16Array([200, -300]);
    const floats = new Float32Array([1.25, -7.5]);
    const untouched = () => {
      assert.deepEqual(integer, new Int16Array([200, -300]));
      assert.deepEqual(floats, new Float32Array([1.25, -7.5]));
    };
    const fields = [create(integer), create(floats)];
    untouched();
    fields.push(create(null), create(undefined), create(Object.freeze([])));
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
}
