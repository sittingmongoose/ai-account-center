import assert from 'node:assert/strict';
import test from 'node:test';
import { spline } from '../hologram/optics.js';
import { functionSource, program } from './glsl-float.mjs';

const { call } = program([functionSource(spline, 'bell'), functionSource(spline, 'pair')]);
const middle = [[357, 179], [254, 127], [640, 320], [16, 8]].map(level => [...level, 2]);
const wide = [[179, 60], [127, 43], [320, 107], [8, 3]].map(level => [...level, 1]);

function shares(input, output, reach) {
  const scale = input / output, breadth = Math.ceil(scale);
  return Array.from({ length: output }, (_, target) => {
    const given = new Float64Array(input), centre = (target + .5) * scale;
    for (let k = 0; k < reach * breadth; k++) {
      const [at, , share] = call('pair', [[centre, centre], [breadth, breadth], reach, k]);
      const low = Math.floor(at - .5), part = at - .5 - low;
      for (const [texel, weight] of [[low, 1 - part], [low + 1, part]]) {
        given[Math.min(input - 1, Math.max(0, texel))] += share * weight;
      }
    }
    return given;
  });
}

function reduction([input, output, reach]) {
  const scale = input / output, margin = Math.ceil(reach * Math.ceil(scale) + scale / 2) + 1;
  return {
    rows: shares(input, output, reach), scale,
    inner: Array.from({ length: Math.max(0, input - 2 * margin) }, (_, i) => margin + i),
  };
}

test('A small light hands the same amount of glow to every level wherever it stands', () => {
  for (const level of [...middle, ...wide]) {
    const { rows, scale, inner } = reduction(level);
    for (const texel of inner) {
      const total = rows.reduce((sum, row) => sum + row[texel], 0) * scale;
      assert.ok(Math.abs(total - 1) < (level[2] === 2 ? .004 : .02), `${level}: texel ${texel} keeps ${total} of its light`);
    }
  }
});

test('The glow stays centred on its light instead of jumping between pixels', () => {
  for (const level of [...middle, ...wide]) {
    const { rows, scale, inner } = reduction(level);
    for (const texel of inner) {
      let mass = 0, moment = 0;
      rows.forEach((row, target) => { mass += row[texel]; moment += row[texel] * (target + .5) * scale; });
      const drift = moment / mass - texel - .5;
      assert.ok(Math.abs(drift) < .05, `${level}: the glow of texel ${texel} sits ${drift} texels away`);
    }
  }
});

test('An even field keeps its level through every reduction and on the way back up', () => {
  for (const [input, output, reach] of [...middle, ...wide, ...wide.map(([fine, coarse]) => [coarse, fine, 2])]) {
    for (const row of shares(input, output, reach)) {
      const shown = row.reduce((sum, share) => sum + share, 0);
      assert.ok(Math.abs(shown - 1) < 1e-5, `${input} to ${output}: an even field reads ${shown}`);
    }
  }
});

test('The widest glow fades into the black border without a step', () => {
  const shown = light => light ** (1 / 2.2);
  const steepening = (fine, coarse, down, up) => {
    const small = shares(fine, coarse, down), large = shares(coarse, fine, up);
    let worst = 0;
    for (let edge = (fine >> 1) - 6; edge < (fine >> 1) + 6; edge++) {
      const held = small.map(row => row.subarray(0, edge).reduce((sum, share) => sum + share, 0));
      const seen = large.slice(edge).map(row => shown(row.reduce((sum, share, texel) => sum + share * held[texel], 0)));
      const falls = seen.slice(1).map((value, i) => seen[i] - value);
      worst = Math.max(worst, ...falls.slice(1).map((fall, i) => fall - falls[i]));
    }
    return worst;
  };
  for (const [fine, coarse] of wide.slice(0, 3)) {
    assert.ok(steepening(fine, coarse, 1, 2) < .03, `${fine} from ${coarse}: the glow steepens by ${steepening(fine, coarse, 1, 2)}`);
    assert.ok(steepening(fine, coarse, 2, 1) > .03, 'a coarse layer stretched straight onto the screen must show its step');
  }
});
