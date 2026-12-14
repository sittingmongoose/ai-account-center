import assert from 'node:assert/strict';
import test from 'node:test';
import { barSeconds, scoreBar } from '../hologram/score.js';

const kinds = ['skyline', 'columns', 'ribbon', 'ring', 'stack', 'deck', 'beams', 'heat'];

function orchestra() {
  const sources = [];
  const param = () => ({
    events: [],
    setValueCurveAtTime(values, time, duration) {
      assert.ok(values instanceof Float32Array && values.length >= 2 && duration > 0);
      for (const [i, value] of values.entries()) this.events.push([value, time + duration * i / (values.length - 1)]);
    },
    setValueAtTime(value, time) { this.events.push([value, time]); },
    linearRampToValueAtTime(value, time) { this.events.push([value, time]); },
  });
  const node = () => ({
    connect(output) {
      assert.equal(this.output, undefined);
      this.output = output;
      return output;
    },
    disconnect() { this.output = null; },
  });
  const context = {
    get destination() { assert.fail('score bypassed the supplied bus'); },
    createPeriodicWave(real, imaginary, options) {
      assert.equal(options.disableNormalization, true);
      assert.equal(real.length, imaginary.length);
      assert.ok(real.every(value => value === 0));
      assert.equal(imaginary[0], 0);
      assert.ok(imaginary.every(Number.isFinite));
      return { real, imaginary };
    },
    createGain: () => ({ ...node(), gain: param() }),
    createStereoPanner: () => ({ ...node(), pan: param() }),
    createOscillator() {
      const source = {
        ...node(), frequency: {}, detune: param(),
        setPeriodicWave(wave) { this.wave = wave; },
        start(time) { this.startTime = time; },
        stop(time) { this.stopTime = time; },
      };
      sources.push(source);
      return source;
    },
  };
  return { context, sources };
}

function schedule(kind) {
  const { context, sources } = orchestra();
  const bus = {};
  const bars = Array.from({ length: 17 }, (_, index) => {
    const when = 3.125 + index * barSeconds(kind);
    const first = sources.length;
    scoreBar(context, bus, when, index, kind);
    return { when, voices: sources.slice(first) };
  });
  return { bars, sources, bus };
}

for (const kind of kinds) {
  test(kind + ' each voice fades to silence on the supplied bus and releases its nodes', () => {
    assert.equal(barSeconds(kind), {skyline:6,heat:5.6,columns:14/3,stack:5,beams:5.8,ribbon:7,deck:8.6,ring:6.6}[kind]);
    const { bars, bus } = schedule(kind);
    for (const { when, voices } of bars) {
      for (const source of voices) {
        const volume = source.output;
        const stereo = volume.output;
        assert.equal(stereo.output, bus);
        assert.ok(source.startTime >= when && source.startTime < when + barSeconds(kind));
        assert.ok(source.stopTime <= when + barSeconds(kind) + 2);
        assert.ok(source.frequency.value > 0 && Number.isFinite(source.frequency.value));
        for (const [param, limit] of [[source.detune, 25], [stereo.pan, 1]]) {
          assert.equal(param.events[0][1], source.startTime);
          for (const [i, [value, time]] of param.events.entries()) {
            assert.ok(Math.abs(value) <= limit && time <= source.stopTime + 1e-9);
            if (i > 0) assert.ok(time > param.events[i - 1][1]);
          }
        }
        const events = volume.gain.events;
        assert.ok(events[1][1] - source.startTime >= 0.01);
        assert.deepEqual(events[0], [0, source.startTime]);
        assert.deepEqual(events.at(-1), [0, source.stopTime]);
        assert.ok(events.some(([gain]) => gain > 0));
        for (const [i, [gain, time]] of events.entries()) {
          assert.ok(Number.isFinite(gain) && gain >= 0 && gain <= 0.09);
          if (i > 0) assert.ok(time > events[i - 1][1]);
        }
        source.onended();
        for (const node of [source, volume, stereo]) assert.equal(node.output, null);
      }
    }
  });

  test(kind + ' pads overlap across a long harmonic arc with space between phrases and bounded polyphony', () => {
    const { bars, sources } = schedule(kind);
    assert.ok(bars.slice(0, 16).reduce((sum, bar) => sum + bar.voices.length, 0) <= 144);
    assert.ok(bars.every(bar => bar.voices.length <= 12));
    assert.ok(new Set(sources.map(source => source.wave)).size <= 5);
    const chords = bars.map(({ voices, when }) => {
      const pads = voices.filter(v => v.startTime === when && v.stopTime > when + barSeconds(kind));
      assert.ok(pads.length >= 4);
      const pans = pads.map(v => v.output.output.pan.events[0][0]);
      assert.ok(Math.min(...pans) < 0 && Math.max(...pans) > 0);
      return pads.map(v => v.frequency.value).join(',');
    });
    assert.ok(new Set(chords).size >= 12);
    assert.equal(chords[0], chords.at(-1));
    assert.ok(bars.some(({ when, voices }) => voices.every(v => v.startTime === when)));
    assert.ok(bars[0].voices.some(v => v.startTime > bars[0].when));
    for (const { startTime } of sources) {
      const active = sources.filter(v => v.startTime <= startTime && v.stopTime > startTime);
      assert.ok(active.length <= 16);
    }
  });
}

function solos({ when, voices }) {
  return voices.filter(source => source.startTime > when &&
    source.output.gain.events.some(([gain]) => gain > 0.015));
}

const pan = source => source.output.output.pan.events[0][0];
const midi = source => Math.round(69 + 12 * Math.log2(source.frequency.value / 440));

test('the opening fourth and falling answer survive eight different orchestrations and rhythms', () => {
  const rhythms = new Set();
  const duets = new Set();
  const harmonies = new Set();
  for (const kind of kinds) {
    const { bars } = schedule(kind);
    const opening = solos(bars[0]);
    const melody = opening.filter(source => pan(source) < 0);
    const reply = opening.filter(source => pan(source) > 0);
    const notes = melody.map(midi);
    assert.equal(notes.length, 4, kind);
    assert.equal(notes[1] - notes[0], 5, kind);
    assert.ok(notes[1] > notes[2] && notes[2] > notes[3], kind);
    assert.ok(reply.length >= 2 && reply[0].startTime < melody[2].startTime, kind);
    assert.notEqual(melody[0].wave, reply[0].wave);
    const attacks = melody.map(source => source.startTime - bars[0].when);
    assert.ok(attacks[0] <= 0.5 && attacks.at(-1) <= 5);
    rhythms.add(attacks.join());
    duets.add([melody[0], reply[0]].map(source => source.wave.imaginary.join()).join('/'));
    harmonies.add(bars[0].voices.filter(source => source.startTime === bars[0].when).map(midi).join());
    const secondPhrase = solos(bars[4]);
    const peak = source => Math.max(...source.output.gain.events.map(([gain]) => gain));
    const loudest = secondPhrase.reduce((a, b) => peak(a) > peak(b) ? a : b);
    assert.equal(loudest.wave, reply[0].wave, kind);
    assert.deepEqual(solos(bars[16]).map(midi), opening.map(midi), kind);
  }
  assert.equal(rhythms.size, kinds.length);
  assert.equal(duets.size, kinds.length);
  assert.equal(harmonies.size, kinds.length);
});

test('four-argument callers and unrecognized scenes retain the rain city score', () => {
  const signature = kind => schedule(kind).sources.map(source => [
    source.frequency.value, source.startTime, source.stopTime, source.wave, source.output.gain.events,
  ]);
  const city = signature('skyline');
  assert.deepEqual(signature(), city);
  assert.deepEqual(signature('constructor'), city);
});

test('scene changes share waveforms only within a context and leave each mixer bus independent', () => {
  const { context, sources } = orchestra();
  const waves = new Set();
  const tracks = [...kinds, ...kinds].map((kind, index) => {
    const bus = {};
    const start = sources.length;
    scoreBar(context, bus, 10 + index * 5.9, 0, kind);
    const voices = sources.slice(start);
    for (const { wave } of voices) {
      if (index >= kinds.length) assert.ok(waves.has(wave));
      waves.add(wave);
    }
    return { bus, voices };
  });
  assert.ok(waves.size <= 10);
  for (const { bus, voices } of tracks) {
    for (const source of voices) {
      assert.equal(source.output.output.output, bus);
      source.onended();
    }
  }
  const restarted = schedule('skyline');
  assert.ok(restarted.sources.every(source => !waves.has(source.wave)));
});

function meanSquare(source, start, end) {
  const events = source.output.gain.events;
  let energy = 0;
  for (let i = 1; i < events.length; i++) {
    const [low, a] = events[i - 1];
    const [high, b] = events[i];
    const from = Math.max(a, start);
    const to = Math.min(b, end);
    if (to <= from) continue;
    const slope = (high - low) / (b - a);
    const x = low + (from - a) * slope;
    const y = low + (to - a) * slope;
    energy += (to - from) * (x * x + x * y + y * y) / 3;
  }
  const harmonics = source.wave.imaginary.reduce((sum, x) => sum + x * x, 0);
  return energy * harmonics / (4 * (end - start));
}

test('estimated channel RMS stays within one dB of the original score across a tour and a long listen', () => {
  const withinDb = (power, baseline) => Math.abs(10 * Math.log10(power / baseline ** 2)) < 1;
  for (const kind of kinds) {
    const { bars, sources } = schedule(kind);
    const powers = bars.slice(0, 16).map(({ when }) => sources.reduce((sum, source) =>
      sum + meanSquare(source, when, when + barSeconds(kind)), 0));
    assert.ok(withinDb(powers[0], 0.05705), kind);
    assert.ok(withinDb(powers.reduce((sum, value) => sum + value, 0) / 16, 0.0607), kind);
    assert.ok(powers.every(power => power > 0.05 ** 2 && power < 0.07 ** 2), kind);
  }
});
