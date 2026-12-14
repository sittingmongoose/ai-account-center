import test from 'node:test';
import assert from 'node:assert/strict';
import { playCue } from '../hologram/cues.js';
import { soundscape } from '../hologram/audio.js';
import { manipulation } from '../hologram/direct.js';

const kinds = ['skyline', 'ribbon', 'stack', 'columns', 'deck', 'heat', 'beams', 'ring'];

const lengths = {
  tap: [0.1, 0.23],
  grab: [0.17, 0.35],
  spin: [1.1, 1.2],
  expand: [0.4, 0.8],
  collapse: [0.4, 0.8],
  chart: [0.9, 1.1],
  replay: [1.9, 2.1],
  style: [0.25, 0.5],
  on: [0.4, 0.8],
};

const originalRms = {
  tap: 0.0635,
  grab: 0.0714,
  spin: 0.048,
  expand: 0.0645,
  collapse: 0.0655,
  chart: 0.0642,
  replay: 0.0587,
  style: 0.0666,
  on: 0.0693,
};

const signatures = {
  skyline: ['felt keys and wet glass', 1182],
  ribbon: ['crystalline celesta and frost', 783.99],
  stack: ['wooden flute and sandstone', 349.23],
  columns: ['scraped fiddle and stalks', 146.83],
  deck: ['plucked silk and bamboo', 632],
  heat: ['brass clock and concertina', 865],
  beams: ['steel pan and winch', 659.25],
  ring: ['basalt and ember', 193],
};

function parameter() {
  const events = [];
  return {
    events,
    cancelAndHoldAtTime: time => events.push({ hold: time }),
    cancelScheduledValues: time => events.push({ cancel: time }),
    value: 0.25,
    setTargetAtTime: (value, time) => events.push({ value, time }),
    setValueAtTime: (value, time) => events.push({ value, time }),
    linearRampToValueAtTime: (value, time) => events.push({ value, time }),
    exponentialRampToValueAtTime: (value, time) => events.push({ value, time, exponential: true }),
  };
}

function contextStub(sampleRate = 48000) {
  const sources = [];
  const waves = [];
  const buffers = [];
  function node(fields) {
    return {
      ...fields,
      disconnect() { this.output = undefined; },
      connect(output) {
        assert.equal(this.output, undefined);
        this.output = output;
      },
    };
  }
  function source(fields) {
    const input = node({
      ...fields,
      start(time) { this.startTime = time; },
      stop(time) { this.stopTime = time; },
    });
    sources.push(input);
    return input;
  }
  return {
    sources,
    waves,
    buffers,
    sampleRate,
    get destination() { assert.fail('cue bypassed the supplied bus'); },
    createPeriodicWave(real, imag, options) {
      assert.equal(options?.disableNormalization, true);
      assert.equal(real.length, imag.length);
      const wave = { real: Float32Array.from(real), imag: Float32Array.from(imag) };
      waves.push(wave);
      return wave;
    },
    createOscillator: () => source({
      frequency: parameter(),
      setPeriodicWave(wave) { this.wave = wave; },
    }),
    createBufferSource: () => source({ playbackRate: { value: 1 } }),
    createBiquadFilter: () => node({ frequency: parameter(), Q: {} }),
    createGain() { return node({ gain: parameter(), context: this }); },
    createStereoPanner: () => node({ pan: parameter() }),
    createBuffer(channels, length, rate) {
      assert.equal(channels, 1);
      assert.equal(rate, sampleRate);
      const data = new Float32Array(length);
      const buffer = { duration: length / rate, getChannelData: () => data };
      buffers.push(buffer);
      return buffer;
    },
  };
}

const when = 3.125;

function schedule(name, direction = 1, context = contextStub(), kind = 'skyline') {
  const bus = {};
  const first = context.sources.length;
  playCue(context, bus, name, when, direction, kind);
  return context.sources.slice(first).map(source => {
    const signal = source.buffer ? source.output : source;
    const envelope = signal.output;
    assert.equal(envelope.gain.value, 0, 'silence before the cue starts');
    const stereo = envelope.output;
    assert.equal(stereo.output, bus);
    return {
      start: source.startTime - when,
      end: source.stopTime - when,
      buffer: source.buffer,
      wave: source.wave,
      playbackRate: source.playbackRate?.value ?? 1,
      startTime: source.startTime,
      stopTime: source.stopTime,
      filter: signal.type,
      q: signal.Q?.value,
      frequency: signal.frequency.events,
      volume: envelope.gain.events,
      pan: stereo.pan.events,
    };
  });
}

function automation(events) {
  let next = 1;
  return time => {
    while (events[next]?.time <= time) next++;
    const from = events[next - 1], to = events[next];
    if (!to) return from.value;
    const t = (time - from.time) / (to.time - from.time);
    return to.exponential ? from.value * (to.value / from.value) ** t
      : from.value + (to.value - from.value) * t;
  };
}

function renderStereo(voices, rate) {
  const frames = Math.ceil(Math.max(...voices.map(v => v.end)) * rate);
  const left = new Float32Array(frames);
  const right = new Float32Array(frames);
  for (const voice of voices) {
    const { start, end, buffer, q, wave, playbackRate } = voice;
    const hz = automation(voice.frequency);
    const gain = automation(voice.volume);
    const pan = automation(voice.pan);
    const samples = buffer?.getChannelData(0);
    const imag = wave?.imag;
    const real = wave?.real;
    let phase = 0, last = 0, older = 0, x1 = 0, x2 = 0;
    const first = Math.round(rate * start);
    const stop = Math.min(frames, Math.round(end * rate));
    const nyquist = rate * 0.5;
    for (let i = first; i < stop; i++) {
      const j = i - first;
      const time = voice.startTime + j / rate;
      const f = hz(time);
      const angle = f * 2 * Math.PI / rate;
      let value;
      if (samples) {
        const pos = j * playbackRate;
        const idx = Math.floor(pos);
        const frac = pos - idx;
        const x0 = idx < samples.length
          ? samples[idx] + frac * ((samples[idx + 1] ?? 0) - samples[idx])
          : 0;
        const alpha = Math.sin(angle) / (2 * q);
        value = (alpha * (x0 - x2) + 2 * Math.cos(angle) * last - (1 - alpha) * older) / (1 + alpha);
        x2 = x1;
        x1 = x0;
        older = last;
        last = value;
      } else if (imag) {
        value = 0;
        for (let k = 1; k < imag.length && k * f < nyquist; k++) {
          const r = real[k], m = imag[k];
          if (r) value += r * Math.cos(k * phase);
          if (m) value += m * Math.sin(k * phase);
        }
        phase += angle;
      } else {
        value = Math.sin(phase);
        phase += angle;
      }
      const level = value * gain(time);
      const balance = (pan(time) + 1) * Math.PI / 4;
      left[i] += level * Math.cos(balance);
      right[i] += level * Math.sin(balance);
    }
  }
  let peak = 0, energy = 0;
  for (let i = 0; i < frames; i++) {
    peak = Math.max(peak, Math.abs(left[i]), Math.abs(right[i]));
    energy += left[i] ** 2 + right[i] ** 2;
  }
  return { left, right, frames, peak, rms: Math.sqrt(energy / (2 * frames)) };
}

function amplitude(samples, hz, rate) {
  let real = 0, imaginary = 0;
  for (let i = 0; i < samples.length; i++) {
    const phase = 2 * Math.PI * hz * i / rate;
    real += samples[i] * Math.cos(phase);
    imaginary += samples[i] * Math.sin(phase);
  }
  return 2 * Math.hypot(real, imaginary) / samples.length;
}

function fftMagnitude(signal) {
  let size = 1;
  while (size < signal.length) size <<= 1;
  const re = new Float32Array(size);
  const im = new Float32Array(size);
  for (let i = 0; i < signal.length; i++) {
    const w = 0.5 - 0.5 * Math.cos(2 * Math.PI * i / Math.max(1, signal.length - 1));
    re[i] = signal[i] * w;
  }
  for (let i = 1, j = 0; i < size; i++) {
    let bit = size >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) {
      [re[i], re[j]] = [re[j], re[i]];
      [im[i], im[j]] = [im[j], im[i]];
    }
  }
  for (let len = 2; len <= size; len <<= 1) {
    const step = -2 * Math.PI / len;
    const wr0 = Math.cos(step), wi0 = Math.sin(step);
    for (let i = 0; i < size; i += len) {
      let wr = 1, wi = 0;
      const half = len >> 1;
      for (let k = 0; k < half; k++) {
        const uRe = re[i + k], uIm = im[i + k];
        const vRe = re[i + k + half] * wr - im[i + k + half] * wi;
        const vIm = re[i + k + half] * wi + im[i + k + half] * wr;
        re[i + k] = uRe + vRe;
        im[i + k] = uIm + vIm;
        re[i + k + half] = uRe - vRe;
        im[i + k + half] = uIm - vIm;
        const nextWr = wr * wr0 - wi * wi0;
        wi = wr * wi0 + wi * wr0;
        wr = nextWr;
      }
    }
  }
  const mag = new Float32Array(size >> 1);
  for (let i = 0; i < mag.length; i++) mag[i] = Math.hypot(re[i], im[i]);
  return { mag, size };
}

function stereoFeatures(render, rate) {
  const { left, right, frames } = render;
  const mono = new Float32Array(frames);
  const side = new Float32Array(frames);
  let midEnergy = 0, sideEnergy = 0;
  for (let i = 0; i < frames; i++) {
    const m = 0.5 * (left[i] + right[i]);
    const s = 0.5 * (left[i] - right[i]);
    mono[i] = m;
    side[i] = s;
    midEnergy += m * m;
    sideEnergy += s * s;
  }
  const { mag, size } = fftMagnitude(mono);
  const edges = [60, 160, 320, 640, 1280, 2560, 5120, 10240];
  const bands = new Float32Array(edges.length - 1);
  let totalMag = 0, weightedHz = 0, logSum = 0, binCount = 0;
  for (let i = 1; i < mag.length; i++) {
    const hz = i * rate / size;
    const p = mag[i] * mag[i];
    if (hz >= 60 && hz < 10240) {
      totalMag += p;
      weightedHz += hz * p;
      logSum += Math.log(p + 1e-18);
      binCount++;
      for (let b = 0; b < bands.length; b++) {
        if (hz >= edges[b] && hz < edges[b + 1]) {
          bands[b] += p;
          break;
        }
      }
    }
  }
  const bandNorm = new Float32Array(bands.length);
  for (let b = 0; b < bands.length; b++) bandNorm[b] = Math.sqrt(bands[b] / Math.max(1e-18, totalMag));
  const centroid = weightedHz / Math.max(1e-18, totalMag);
  const flatness = Math.exp(logSum / Math.max(1, binCount)) / (totalMag / Math.max(1, binCount) + 1e-18);
  const bins = 24;
  const env = new Float32Array(bins);
  let envNorm = 0;
  for (let b = 0; b < bins; b++) {
    const a = Math.floor(b * frames / bins);
    const z = Math.max(a + 1, Math.floor((b + 1) * frames / bins));
    let e = 0;
    for (let i = a; i < z; i++) e += left[i] * left[i] + right[i] * right[i];
    env[b] = Math.sqrt(e / (2 * (z - a)));
    envNorm += env[b] * env[b];
  }
  envNorm = Math.sqrt(Math.max(1e-18, envNorm));
  for (let b = 0; b < bins; b++) env[b] /= envNorm;
  return {
    bands: bandNorm,
    centroid,
    flatness,
    env,
    width: Math.sqrt(sideEnergy / Math.max(1e-18, midEnergy + sideEnergy)),
  };
}

function l2(a, b) {
  let sum = 0;
  for (let i = 0; i < a.length; i++) {
    const d = a[i] - b[i];
    sum += d * d;
  }
  return Math.sqrt(sum);
}

function stereoWaveformDiff(a, b) {
  const frames = Math.max(a.frames, b.frames);
  const scaleA = 1 / Math.max(1e-9, a.rms * Math.sqrt(a.frames / frames));
  const scaleB = 1 / Math.max(1e-9, b.rms * Math.sqrt(b.frames / frames));
  let best = Infinity;
  for (const lag of [-120, -60, 0, 60, 120]) {
    let err = 0;
    for (let i = 0; i < frames; i++) {
      const j = i + lag;
      const al = (i < a.frames ? a.left[i] : 0) * scaleA;
      const ar = (i < a.frames ? a.right[i] : 0) * scaleA;
      const bl = (j >= 0 && j < b.frames ? b.left[j] : 0) * scaleB;
      const br = (j >= 0 && j < b.frames ? b.right[j] : 0) * scaleB;
      err += (al - bl) ** 2 + (ar - br) ** 2;
    }
    best = Math.min(best, Math.sqrt(err / (2 * frames)));
  }
  return best;
}

function interactive(t, unlock) {
  const prior = globalThis.AudioContext;
  t.after(() => {
    if (prior === undefined) delete globalThis.AudioContext;
    else globalThis.AudioContext = prior;
  });
  const context = contextStub();
  Object.defineProperty(context, 'destination', { value: {} });
  Object.assign(context, {
    state: unlock ? 'suspended' : 'running',
    resume: () => unlock,
    currentTime: 0,
    createDynamicsCompressor: () => ({ threshold: {}, ratio: {}, knee: {}, connect() {} }),
    close: async () => { context.state = 'closed'; },
  });
  globalThis.AudioContext = class { constructor() { return context; } };
  const ui = { sound: {}, music: {}, ambience: {}, sounds: {}, audioError: {}, audioStatus: {} };
  const mixer = soundscape({ ui, toggle() {} }, () => true);
  mixer.place('skyline');
  ui.sounds.checked = true;
  ui.sounds.onchange();
  t.after(mixer.stop);
  return { mixer, context, ui };
}

test('each accepted chart and replay cancels the active swell and every delayed strike', t => {
  const { mixer, context } = interactive(t);
  let previous = [];
  for (const [time, name] of [[1, 'chart'], [1.12, 'chart'], [1.24, 'replay'], [1.32, 'replay'], [1.68, 'replay'], [2.2, 'chart']]) {
    context.currentTime = time;
    const first = context.sources.length;
    mixer.cue(name);
    assert.ok(context.sources.length > first, name + ' at ' + time);
    for (const old of previous) assert.ok(old.stopTime <= time + 0.008, String(old.stopTime));
    previous = context.sources.slice(first);
    assert.ok(previous.some(node => node.stopTime > time + 0.5));
  }
  const latest = context.sources.length;
  mixer.cue('tap');
  const tapped = context.sources.length;
  mixer.cue('tap');
  assert.ok(tapped > latest);
  assert.equal(context.sources.length, tapped);
  assert.ok(previous.some(node => node.stopTime > 2.7));
});

test('a Page Down, new grab or motion stop cancels the flick without shortening a new entrance', t => {
  const { mixer, context } = interactive(t);
  for (const interrupt of ['page', 'grab', 'reduce', 'replay', 'place']) {
    const direct = manipulation({ ...mixer, changed() {} });
    context.currentTime += 2;
    const first = context.sources.length;
    direct.accept('point', { time: 0, x: .5, y: .47 });
    direct.accept('point', { time: 60, x: .59, y: .47 });
    direct.accept('point', { time: 120, x: .67, y: .47 });
    assert.ok(direct.sample(120, 16, false).spinning);
    const spin = context.sources.slice(first);
    assert.ok(spin.some(src => src.startTime > context.currentTime + .6));
    context.currentTime += .1;
    if (interrupt === 'page') {
      direct.cancel(true);
      mixer.place('beams');
      mixer.cue('chart');
    } else if (interrupt === 'grab') direct.accept('pinch', { time: 220, x: .68, y: .47 });
    else if (interrupt === 'reduce') direct.sample(220, 16, true);
    else if (interrupt === 'place') mixer.place('stack');
    else {
      mixer.cue('replay');
      direct.cancel(true);
    }
    for (const voice of spin) assert.ok(voice.stopTime <= context.currentTime + .008, interrupt);
    if (interrupt === 'page' || interrupt === 'replay') assert.ok(context.sources.slice(first+spin.length).some(v => v.stopTime > context.currentTime + .8));
  }
});

test('a refresh replacing the exhibit cancels Replay even without another entrance sound', t => {
  const { mixer, context } = interactive(t);
  context.currentTime = 1;
  const start = context.sources.length;
  mixer.cue('replay');
  const replay = context.sources.slice(start);
  assert.ok(replay.some(v => v.startTime > 2.2));
  context.currentTime = 1.1;
  mixer.place('skyline');
  assert.ok(replay.some(v => v.stopTime > 2.2));
  mixer.place(undefined);
  assert.ok(replay.every(v => v.stopTime <= 1.108));
  mixer.place('columns');
  mixer.cue('replay');
  const second = context.sources.slice(start + replay.length);
  assert.ok(second.some(v => v.startTime > 2.3));
  context.currentTime = 1.2;
  mixer.place('heat');
  assert.ok(second.every(v => v.stopTime <= 1.208));
});

test('only the newest fresh navigation cue survives delayed audio unlock', async t => {
  let now = 100;
  t.mock.method(performance, 'now', () => now);
  for (const [delay, expected] of [[63, 'replay'], [400, 'on']]) {
    let resume;
    const ready = new Promise(resolve => { resume = resolve; });
    const { mixer, context } = interactive(t, ready);
    mixer.cue('chart');
    mixer.place('beams');
    mixer.cue('replay');
    mixer.cue('spin');
    assert.equal(context.sources.length, 0);
    now += delay;
    context.state = 'running';
    resume();
    await ready;
    const ref = contextStub();
    playCue(ref, {}, expected, .008, 1, 'beams');
    const times = ctx => ctx.sources.map(src => [src.startTime, src.stopTime]);
    assert.deepEqual(times(context), times(ref));
    mixer.stop();
  }
});

for (const [name, [min, max]] of Object.entries(lengths)) {
  test(`${name} starts promptly, fades to silence and stops every source on the supplied bus across all worlds`, () => {
    for (const kind of kinds) {
      const voices = schedule(name, 1, contextStub(), kind);
      assert.ok(voices.length <= 7, `${kind} ${name} voices ${voices.length}`);
      assert.equal(Math.min(...voices.map(v => v.start)), 0);
      assert.ok(Math.max(...voices.map(v => v.end)) >= min, `${kind} ${name} too short`);
      assert.ok(voices.some(v => v.volume[1].time < when + 0.035), `${kind} ${name} slow onset`);
      assert.ok(voices.some(v => v.buffer && v.filter === 'bandpass'));
      assert.ok(voices.filter(v => !v.buffer).length >= 2);
      for (const { start, end, startTime, stopTime, frequency, volume, pan, buffer, playbackRate } of voices) {
        assert.ok(start < end && end <= max, `${kind} ${name} end ${end} > ${max}`);
        if (buffer) assert.ok(buffer.duration >= (end - start) * playbackRate, `${kind} ${name} buffer overrun`);
        assert.equal(volume[0].value, 0);
        assert.equal(volume.at(-1).value, 0);
        assert.equal(volume.at(-1).time, stopTime);
        assert.ok(volume[1].value > 0);
        assert.ok(pan.every(p => Math.abs(p.value) <= 1));
        assert.ok(frequency.every(p => p.value > 0 && p.value < 4000));
        for (const events of [frequency, volume, pan]) {
          assert.equal(events[0].time, startTime);
          assert.ok(events.every((p, i) => i === 0 || p.time > events[i - 1].time));
        }
      }
    }
  });
}

test('previous charts, reverse spins and every directional cue mirror pan without changing timing or pitch', () => {
  for (const kind of kinds) {
    for (const name of Object.keys(lengths)) {
      const context = contextStub();
      const forward = schedule(name, 1, context, kind);
      const backward = schedule(name, -1, context, kind);
      if (name === 'chart' || name === 'spin') {
        const path = forward.find(v => v.buffer).pan.map(p => p.value);
        assert.ok(Math.min(...path) < -0.6 && Math.max(...path) > 0.6, `${kind} ${name} narrow pan`);
        if (name === 'spin') assert.ok(path.filter((p, i) => p * path[i - 1] < 0).length >= 3);
      }
      forward.forEach(({ pan, frequency, start, end, volume }, i) => {
        assert.equal(backward[i].start, start);
        assert.equal(backward[i].end, end);
        assert.deepEqual(backward[i].frequency, frequency);
        assert.deepEqual(backward[i].volume, volume);
        assert.deepEqual(backward[i].pan, pan.map(({ time, value }) => ({ time, value: -value })));
      });
    }
  }
});

test('cancelling mid-cue fades active voices cleanly with or without cancelAndHoldAtTime', () => {
  for (const hasHold of [true, false]) {
    const context = contextStub();
    context.currentTime = when + 0.12;
    if (!hasHold) {
      const makeGain = context.createGain.bind(context);
      context.createGain = () => {
        const node = makeGain();
        delete node.gain.cancelAndHoldAtTime;
        return node;
      };
    }
    const cancel = playCue(context, {}, 'chart', when, 1, 'beams');
    cancel();
    for (const source of context.sources) {
      assert.ok(source.stopTime <= context.currentTime + 0.0081, String(source.stopTime));
    }
    cancel();
  }
});

test('synthesis is deterministic across fresh contexts', () => {
  for (const kind of kinds) {
    const a = schedule('tap', 1, contextStub(48000), kind);
    const b = schedule('tap', 1, contextStub(48000), kind);
    const [airA, hitA] = a.filter(v => v.buffer).map(v => v.buffer.getChannelData(0));
    const [airB, hitB] = b.filter(v => v.buffer).map(v => v.buffer.getChannelData(0));
    assert.deepEqual(airA, airB);
    assert.deepEqual(hitA, hitB);
  }
});

test('readings separate to both sides and converge on collapse in every world', () => {
  for (const kind of kinds) {
    const opening = schedule('expand', 1, contextStub(), kind);
    const closing = schedule('collapse', 1, contextStub(), kind);
    for (const side of [-1, 1]) {
      assert.ok(opening.some(v => v.pan[0].value === 0 && v.pan.at(-1).value * side > 0.7), `${kind} expand ${side}`);
      assert.ok(closing.some(v => v.pan[0].value * side > 0.7 && v.pan.at(-1).value === 0), `${kind} collapse ${side}`);
    }
  }
});

test('replay swells through the entrance and enabling sound resolves by an ascending fourth in every world', () => {
  for (const kind of kinds) {
    const replay = schedule('replay', 1, contextStub(), kind);
    const swells = replay.filter(v => v.start < 0.5 && v.volume[1].time - when > 1);
    assert.ok(swells.some(v => v.buffer), `${kind} replay brush swell`);
    assert.ok(swells.filter(v => !v.buffer).length >= 2, `${kind} replay tonal swell`);
    const notes = schedule('on', 1, contextStub(), kind).filter(v => !v.buffer);
    const opening = notes.filter(v => v.start === 0).map(v => v.frequency.at(-1).value);
    const landing = notes.filter(v => v.start > 0.1 && v.start < 0.2).map(v => v.frequency.at(-1).value);
    const fourth = landing.some(hi => opening.some(lo => Math.abs(hi / lo - 4 / 3) < 0.015));
    assert.ok(fourth, `${kind} on ascending fourth ${opening} -> ${landing}`);
  }
  const skylineNotes = schedule('on').filter(v => !v.buffer);
  assert.ok(skylineNotes.some(v => v.start === 0 && v.frequency.at(-1).value === 440));
  assert.ok(skylineNotes.some(v => v.start > 0.1 && v.start < 0.2 && v.frequency.at(-1).value === 587));
});

test('textures, strikes and waves are cached once per world per context and unknown cues are silent', () => {
  const context = contextStub(44100);
  const firstTexture = (name, kind) => schedule(name, 1, context, kind).find(v => v.buffer).buffer;
  const buffer = firstTexture('tap', 'skyline');
  assert.ok(buffer.getChannelData(0).some(sample => sample !== 0));
  assert.equal(firstTexture('replay', 'skyline'), buffer);
  assert.notEqual(schedule('tap', 1, contextStub(44100), 'skyline').find(v => v.buffer).buffer, buffer);
  assert.deepEqual(schedule('unknown'), []);
  const textures = new Set();
  const strikes = new Set();
  const waves = new Set();
  for (const kind of kinds) {
    for (const name of Object.keys(lengths)) {
      const voices = schedule(name, 1, context, kind);
      const [brush, ...hits] = voices.filter(v => v.buffer);
      textures.add(brush.buffer);
      for (const hit of hits) strikes.add(hit.buffer);
      for (const tonal of voices.filter(v => !v.buffer)) waves.add(tonal.wave);
    }
  }
  assert.equal(textures.size, 8);
  assert.equal(strikes.size, 8);
  assert.equal(waves.size, 8);
  assert.equal(context.buffers.length, 16);
  assert.equal(context.waves.length, 8);
  const skyline = schedule('tap', 1, context, 'skyline');
  assert.deepEqual(schedule('tap', 1, context), skyline);
  assert.deepEqual(schedule('tap', 1, context, 'unknown'), skyline);
  for (const source of context.sources) {
    const chain = [];
    for (let node = source; node.output; node = node.output) chain.push(node);
    source.onended();
    for (const node of chain) assert.equal(node.output, undefined);
  }
});

for (const [kind, [material, hz]] of Object.entries(signatures)) {
  test(`${kind} carries ${material} through all gestures within 1 dB of original levels`, () => {
    for (const rate of [44100, 48000]) {
      const context = contextStub(rate);
      const tap = schedule('tap', 1, context, kind);
      const [air, accent] = tap.filter(v => v.buffer);
      const samples = accent.buffer.getChannelData(0);
      assert.ok(amplitude(samples, hz, rate) > 0.015, `${kind} missing ${hz} Hz signature`);
      assert.ok(renderStereo([accent], rate).rms > 0.015);
      assert.ok(samples.every(value => Math.abs(value) <= 1));
      assert.ok(air.buffer.getChannelData(0).every(value => Math.abs(value) <= 1));
      for (const [name, baseline] of Object.entries(originalRms)) {
        const voices = schedule(name, 1, context, kind);
        assert.ok(voices.length <= 7);
        assert.ok(voices.some(v => v.buffer === air.buffer));
        assert.ok(voices.some(v => v.buffer === accent.buffer && v.volume[1].value > 0.22));
        const { peak, rms } = renderStereo(voices, rate);
        const db = 20 * Math.log10(rms / baseline);
        assert.ok(Math.abs(db) < 1, `${kind} ${name} at ${rate} Hz changed by ${db.toFixed(2)} dB`);
        assert.ok(peak < 0.63, `${kind} ${name} at ${rate} Hz peaked at ${peak.toFixed(3)}`);
      }
    }
  });
}

function cosine(a, b) {
  let dot = 0, na = 0, nb = 0;
  const n = Math.max(a.length, b.length);
  for (let i = 0; i < n; i++) {
    const x = a[i] ?? 0, y = b[i] ?? 0;
    dot += x * y;
    na += x * x;
    nb += y * y;
  }
  return dot / Math.sqrt(Math.max(1e-18, na * nb));
}

test('all eight worlds use distinct harmonic waves, strike bodies, textures and achieve stereo discrimination per gesture', () => {
  const rate = 48000;
  const context = contextStub(rate);
  const meta = Object.fromEntries(kinds.map(kind => {
    const tap = schedule('tap', 1, context, kind);
    const [air, hit] = tap.filter(v => v.buffer);
    const tonal = tap.find(v => !v.buffer);
    return [kind, {
      wave: tonal.wave.imag,
      air: air.buffer.getChannelData(0),
      hit: hit.buffer.getChannelData(0),
    }];
  }));
  for (let i = 0; i < kinds.length; i++) {
    for (let j = i + 1; j < kinds.length; j++) {
      const a = kinds[i], b = kinds[j];
      const waveCos = cosine(meta[a].wave, meta[b].wave);
      assert.ok(waveCos < 0.96, `${a}/${b} harmonic cosine ${waveCos.toFixed(3)}`);
      const hitCos = Math.abs(cosine(meta[a].hit, meta[b].hit));
      assert.ok(hitCos < 0.35, `${a}/${b} strike correlation ${hitCos.toFixed(3)}`);
      const airCos = Math.abs(cosine(meta[a].air, meta[b].air));
      assert.ok(airCos < 0.15, `${a}/${b} texture correlation ${airCos.toFixed(3)}`);
    }
  }
  for (const name of Object.keys(lengths)) {
    const rendered = Object.fromEntries(kinds.map(kind => {
      const stereo = renderStereo(schedule(name, 1, context, kind), rate);
      return [kind, { stereo, feat: stereoFeatures(stereo, rate) }];
    }));
    let minWave = Infinity;
    let worstPair = '';
    for (let i = 0; i < kinds.length; i++) {
      for (let j = i + 1; j < kinds.length; j++) {
        const a = kinds[i], b = kinds[j];
        const wave = stereoWaveformDiff(rendered[a].stereo, rendered[b].stereo);
        const spec = l2(rendered[a].feat.bands, rendered[b].feat.bands);
        const env = l2(rendered[a].feat.env, rendered[b].feat.env);
        if (wave < minWave) { minWave = wave; worstPair = `${a}/${b}`; }
        assert.ok(wave > 0.85, `${name} ${a}/${b} stereo waveform diff ${wave.toFixed(3)}`);
        assert.ok(spec > 0.14 || env > 0.1, `${name} ${a}/${b} spec ${spec.toFixed(3)} env ${env.toFixed(3)}`);
      }
    }
    const centroids = kinds.map(k => rendered[k].feat.centroid);
    assert.ok(Math.max(...centroids) / Math.min(...centroids) > 2.2, `${name} centroid spread too narrow`);
    assert.ok(minWave > 0.85, `${name} worst pair ${worstPair}`);
  }
});
