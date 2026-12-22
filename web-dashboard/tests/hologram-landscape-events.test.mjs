import test from 'node:test';
import assert from 'node:assert/strict';
import { worlds } from '../hologram/landscape-worlds.js';
import { reels } from '../hologram/recordings.js';
import { HERO_LEAVES } from '../hologram/worlds/kyoto-maples.js';
import { servicePeriod, brakingAt, openingAt, closingAt, departingAt } from '../hologram/worlds/metro-clock.js';
import { hornAt, hornPeriod } from '../hologram/worlds/tug-clock.js';
import { sheetTear, railHit, fenceHit, roofHit, gustCycle } from '../hologram/worlds/farm-clock.js';
import { bursts, cycle, strikes } from '../hologram/worlds/eruption-clock.js';
import { tramCycle, tramTrip, tramOffset } from '../hologram/worlds/lift-clock.js';

const manifest = { music: reels.music, samples: {} };
for (const [kind, bank] of Object.entries(reels.ambience)) {
  for (const [name, [, frames, loop]] of Object.entries(bank.clips)) {
    assert.ok(!Object.hasOwn(manifest.samples, name));
    manifest.samples[name] = { kind, frames, loop, rate: 44100 };
  }
}

function trace(kind, seconds, pan = null, levels = null) {
  const layers = [];
  const events = [];
  let t = 0;
  function layer(name, pan, speed = 1, spatial = false) {
    const voice = { name, speed, spatial, data: [] };
    layers.push(voice);
    return (level, place = pan) => voice.data.push([t, level, place]);
  }
  function call(name, gain, pan, speed = 1, anchor, offset = 0) {
    events.push({ t, name, gain, pan, speed, anchor, offset });
  }
  const update = worlds[kind](layer, call, x => Math.max(-1, Math.min(1, x)),
    (name, pan, speed) => layer(name, pan, speed, true));
  for (let i = 0; i < seconds * 36; ++i) {
    const from = t;
    t = i / 36;
    update(t, 1, 0, from, pan?.(t), levels?.(t));
  }
  return { layers, events };
}

const projection = [-.79, .64, .35, -.53];
const light = t => [Math.max(0, Math.min(1, (t - 2) / 3)), 1];
const kinds = Object.keys(worlds);
const timeline = kind => trace(kind, 90, () => projection, light);
const strong = row => Math.max(...row.data.map(d => d[1])) > .024;
const bounded = (v, lo, hi) => Number.isFinite(v) && v >= lo && v <= hi;
const layer = (data, name, at = 0) => data.layers.filter(row => row.name === name)[at];
const calls = (data, name) => data.events.filter(e => e.name === name);

function aligned(data, name, times, anchor) {
  const found = calls(data, name);
  assert.ok(found.length >= times.length, name);
  times.forEach((at, i) => {
    const e = found[i];
    assert.ok(bounded(e.t - at, -1e-9, 1/36 + 1e-9), name + ' ' + at + ' -> ' + e.t);
    if (anchor !== undefined) {
      assert.equal(e.anchor, anchor);
      assert.equal(e.pan, projection[anchor]);
    }
  });
}

test('all banks are reachable and remain in bounds with live, absent and bad projection data', () => {
  assert.deepEqual(kinds.slice().sort(), Object.keys(manifest.music).sort());
  const reached = new Set();
  for (const kind of kinds) {
    for (const pan of [() => projection, undefined, () => [NaN, Infinity, -Infinity, NaN]]) {
      const data = trace(kind, 91, pan, light);
      for (const row of [...data.layers, ...data.events]) {
        const sample = manifest.samples[row.name];
        assert.equal(sample.kind, kind);
        assert.equal(sample.loop, !!row.data);
        assert.ok(bounded(row.speed, .4, 2));
        reached.add(row.name);
        if (row.data) {
          assert.ok(strong(row), kind + ' ' + row.name);
          for (const [, gain, pan] of row.data) {
            assert.ok(bounded(gain, 0, 1) && bounded(pan, -1, 1), kind + ' ' + row.name);
          }
        } else {
          assert.ok(bounded(row.gain, .01, .7));
          assert.ok(bounded(row.pan, -1, 1));
          assert.ok(bounded(row.offset, 0, sample.frames / sample.rate));
        }
      }
    }
  }
  assert.deepEqual([...reached].sort(), Object.keys(manifest.samples).sort());
});

test('station events follow every train, including a seek into an audible departure', () => {
  const data = timeline('skyline');
  for (const [name, start] of [['brakes',brakingAt],['doors',openingAt],['platform',closingAt-.58],['traction',departingAt]]) {
    aligned(data, name, [start, start + servicePeriod, start + 2 * servicePeriod], 0);
  }
  const at = departingAt + .53;
  const events = [];
  const quiet = () => () => {};
  const update = worlds.skyline(quiet, (...args) => events.push(args), x => x, quiet);
  update(at, 1, 0, at, projection);
  assert.equal(events.length, 1);
  assert.equal(events[0][0], 'traction');
  assert.ok(Math.abs(events[0][5] - .53) < .0001);
  const jet = layer(data, 'fountain');
  assert.ok(Math.max(...jet.data.map(d => d[1])) - Math.min(...jet.data.map(d => d[1])) > .022);
});

test('the windpump turns independently of both fence blows and the roof sheet', () => {
  const data = timeline('columns');
  aligned(data, 'tear', [sheetTear, sheetTear + gustCycle], 3);
  aligned(data, 'rail', [fenceHit, railHit, fenceHit + gustCycle, railHit + gustCycle], 2);
  aligned(data, 'tin', [roofHit, roofHit + gustCycle], 3);
  aligned(data, 'pump', [5.03, 8.80, 13.27]);
  assert.ok(calls(data, 'pump').length > 19);
  assert.ok(layer(data, 'twisterFoot').data.every(d => d[2] === projection[0]));
});

test('tram arrival, halted rope, approaching and departing helicopter', () => {
  const data = trace('ribbon', 90, () => projection);
  const at = tramTrip - tramOffset;
  aligned(data, 'arrival', Array.from({ length: 5 }, (_, i) => at + i * tramCycle / 2), 1);
  assert.equal(layer(data, 'sheaves').data[36 * (at + .5)][1], 0);
  const rotor = layer(data, 'rotor').data;
  assert.ok(rotor.every(d => d[2] === projection[2]));
  assert.ok(rotor[7 * 36][1] > 5 * rotor[25 * 36][1]);
  const reported = layer(trace('ribbon', 90, () => projection, t => [t < 20 ? 0 : 1]), 'rotor').data;
  assert.ok(reported[25 * 36][1] > 5 * reported[7 * 36][1]);
});

test('eruption cadence and three delayed thunder strikes', () => {
  const data = timeline('ring');
  aligned(data, 'ventBurst', [...bursts.slice(1), ...bursts.map(t => t + cycle)], 0);
  aligned(data, 'thunderhead', strikes.map(t => t + .228), 1);
  assert.equal(calls(data, 'thunderhead').length, 3);
});

test('hawk passes, burners and timed flock', () => {
  const data = timeline('stack');
  aligned(data, 'raptor', [66 * .088, 66 * .631, 66 * 1.088], 2);
  assert.ok(calls(data, 'swifts').length >= 4);
  assert.ok(layer(data, 'burnerJet').data.every(d => d[2] === projection[0]));
  assert.ok(layer(data, 'burnerJet',2).data.every(d => d[2] === projection[1]));
  assert.ok(layer(data, 'feathers').data.every(d => d[2] === projection[2]));
});

test('six named leaves land on the rendered ripple clocks while the chain stays by its downspout', () => {
  const data = timeline('deck');
  const drops = calls(data, 'mapleDrop');
  for (const [,,, x,, , period, phase, contact] of HERO_LEAVES) {
    const when = ((contact - phase + 1) % 1) * period;
    assert.ok(drops.some(e => Math.abs(e.pan - x / 33) < .001 && Math.abs(e.t - when) < 1/36));
  }
  assert.ok(layer(data, 'rainChain').data.every(d => d[2] === projection[1]));
  aligned(data, 'bell', [4.8,5.53,21.93], 0);
});

test('the tug and both independent crane landings each follow their own anchor', () => {
  const data = timeline('beams');
  aligned(data, 'horn', [hornAt, hornAt + hornPeriod], 0);
  assert.ok(layer(data, 'tugWake').data.every(d => d[2] === projection[1]));
  for (const [period, phase, anchor] of [[17.9,.02,2],[19.7,.39,3]]) {
    const events = data.events.filter(e => e.anchor === anchor);
    aligned({ events }, 'container', [.4,.86,1.4,1.86].map(at => (at - phase) * period), anchor);
    assert.ok(layer(data,'winch',anchor - 2).data.every(d => d[2] === projection[anchor]));
  }
});

test('escapement responds only to daylight changes, and the cutter moves separately from both breakers', () => {
  const data = timeline('heat');
  aligned(data, 'escapement', [2.225,3.5,4.775]);
  assert.equal(calls(data, 'escapement').length, 3);
  assert.equal(calls(trace('heat', 11), 'escapement').length, 0);
  assert.equal(calls(trace('heat', 11, undefined, t => [1-light(t)[0],-1]), 'escapement').length, 3);
  for (const [name, anchor] of [['breakerCrash',0],['brineFoam',1],['pilotHull',2]]) {
    assert.ok(layer(data, name).data.every(d => d[2] === projection[anchor]));
  }
});

test('stopped and discontinuous clocks do not play historical impacts', () => {
  for (const kind of kinds) {
    const quiet = () => () => {};
    const calls = [];
    const update = worlds[kind](quiet, name => calls.push(name), x => x, quiet);
    for (let i = 0; i < 1000; i++) {
      const t = i / 10;
      update(t, 0, .1, t, projection, light(t));
    }
    assert.deepEqual(calls, []);
    for (const t of [55.69,3.9,18.58,23.6,11.97,7.1]) update(t, 1, .8, t, projection, light(t));
    if (kind !== 'skyline') assert.deepEqual(calls, []);
    else assert.ok(calls.every(name => name === 'brakes' || name === 'traction'));
  }
});
