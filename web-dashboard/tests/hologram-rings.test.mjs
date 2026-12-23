import assert from 'node:assert/strict';
import test from 'node:test';
import { measures, upright } from './fixtures/calibration-page.mjs';
import { ringsModel } from './fixtures/rings-on-glass.mjs';

const size = { ...upright, bufferWidth: 3 * upright.width, bufferHeight: 3 * upright.height };
const start = styles => parseFloat(styles['--hx-rings']) / 100 * upright.height;

function ends(model, config) {
  return model.glass(size, { ...config, instrument: true }, { x: config.eyeX, y: config.eyeY, z: config.eyeZ }).bottom;
}

test('the bar of the calibration rings begins where their base ends, at every angle and every measured fold', t => {
  const model = ringsModel();
  t.after(model.dispose);
  for (const options of [{}, { crease: 0.47 }, { crease: 0.52 }, { heightFraction: 0.96 }]) {
    const { config, styles, bend } = measures(t, { hinge: 90, ...options });
    for (const angle of [90, 126, 150]) {
      bend(angle);
      const gap = start(styles) - ends(model, config);
      assert.ok(gap > -0.5 && gap < 1.5, `${JSON.stringify(options)} at ${angle} degrees: ${gap.toFixed(2)}`);
    }
  }
});

test('sizes set by hand never move the bar onto the base', t => {
  const model = ringsModel();
  t.after(model.dispose);
  const { config, styles, fold, slide } = measures(t, { hinge: 126 });
  fold('duo');
  for (const [key, values] of [['heightMm', [130, 145, 190, 220]], ['hinge', [45, 48, 55]], ['widthMm', [80, 95, 150]], ['angle', [90, 150]]]) {
    const usual = key === 'hinge' ? config.hinge * 100 : config[key];
    for (const value of values) {
      slide(key, value);
      const gap = start(styles) - ends(model, config);
      assert.ok(gap > -0.5, `${key} ${value}: ${gap.toFixed(2)}`);
    }
    slide(key, usual);
  }
});
