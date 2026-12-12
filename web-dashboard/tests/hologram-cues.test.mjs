import test from 'node:test';
import assert from 'node:assert/strict';
import { playCue } from '../hologram/cues.js';
import { soundscape } from '../hologram/audio.js';

function parameter() {
  const events = [];
  return {
    events,
    cancelAndHoldAtTime: time => events.push({ hold: time }),
    setTargetAtTime: (value, time) => events.push({ value, time }),
    setValueAtTime: (value, time) => events.push({ value, time }),
    linearRampToValueAtTime: (value, time) => events.push({ value, time }),
    exponentialRampToValueAtTime: (value, time) => events.push({ value, time, exponential: true }),
  };
}

function contextStub(sampleRate = 48000) {
  const sources = [];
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
    sources, sampleRate,
    get destination() { assert.fail('cue bypassed the supplied bus'); },
    createOscillator: () => source({ frequency: parameter() }),
    createBufferSource: () => source({}),
    createBiquadFilter: () => node({ frequency: parameter(), Q: {} }),
    createGain() { return node({ gain: parameter(), context: this }); },
    createStereoPanner: () => node({ pan: parameter() }),
    createBuffer(channels, length, rate) {
      assert.equal(channels, 1);
      assert.equal(rate, sampleRate);
      const data = new Float32Array(length);
      return { duration: length / rate, getChannelData: () => data };
    },
  };
}

test('each accepted chart and replay cancels the active swell and every delayed strike', t => {
  const prior = globalThis.AudioContext;
  t.after(() => {
    if (prior === undefined) delete globalThis.AudioContext;
    else globalThis.AudioContext = prior;
  });
  const context = contextStub();
  Object.defineProperty(context, 'destination', { value: {} });
  Object.assign(context, {
    state: 'running', currentTime: 0,
    createDynamicsCompressor: () => ({ threshold:{}, ratio:{}, knee:{}, connect() {} }),
    close: async () => { context.state = 'closed'; },
  });
  globalThis.AudioContext = class { constructor() { return context; } };
  const ui = {sound:{}, music:{}, ambience:{}, sounds:{}, audioError:{}, audioStatus:{}};
  const mixer = soundscape({ui,toggle() {}}, () => true);
  ui.sounds.checked = true;
  ui.sounds.onchange();
  t.after(mixer.stop);
  let previous = [];
  for (const [time, name] of [[1,'chart'],[1.12,'chart'],[1.24,'replay'],[1.32,'replay'],[1.68,'replay'],[2.2,'chart']]) {
    context.currentTime = time;
    const first = context.sources.length;
    mixer.cue(name);
    assert.ok(context.sources.length > first, name + ' at ' + time);
    for (const old of previous) assert.ok(old.stopTime <= time + .008, old.stopTime);
    previous = context.sources.slice(first);
    assert.ok(previous.some(node => node.stopTime > time + .5));
  }
  const latest = context.sources.length;
  mixer.cue('tap');
  const tapped = context.sources.length;
  mixer.cue('tap');
  assert.ok(tapped > latest);
  assert.equal(context.sources.length, tapped);
  assert.ok(previous.some(node => node.stopTime > 2.7));
});

const when = 3.125;

function schedule(name, direction, context = contextStub(), kind) {
  const bus = {};
  const first = context.sources.length;
  playCue(context, bus, name, when, direction, kind);
  return context.sources.slice(first).map(source => {
    const signal = source.buffer ? source.output : source;
    const envelope = signal.output;
    const stereo = envelope.output;
    assert.equal(stereo.output, bus);
    return {
      start: source.startTime - when, end: source.stopTime - when, buffer: source.buffer,
      startTime: source.startTime, stopTime: source.stopTime,
      filter: signal.type, q: signal.Q?.value, frequency: signal.frequency.events,
      volume: envelope.gain.events, pan: stereo.pan.events,
    };
  });
}

const lengths = {
  tap: [0.1, 0.23], grab: [0.17, 0.35], spin: [1.1, 1.2], expand: [0.4, 0.8],
  collapse: [0.4, 0.8], chart: [0.9, 1.1], replay: [1.9, 2.1], style: [0.25, 0.5], on: [0.4, 0.8],
};

for (const [name, [min, max]] of Object.entries(lengths)) {
  test(`${name} starts promptly, fades to silence and stops every source on the supplied bus`, () => {
    const voices = schedule(name);
    assert.ok(voices.length <= 7);
    assert.equal(Math.min(...voices.map(v => v.start)), 0);
    assert.ok(Math.max(...voices.map(v => v.end)) >= min);
    assert.ok(voices.some(v => v.volume[1].time < when + 0.035));
    assert.ok(voices.some(v => v.buffer && v.filter === 'bandpass'));
    assert.ok(voices.filter(v => !v.buffer).length >= 2);
    for (const { start, end, startTime, stopTime, frequency, volume, pan, buffer } of voices) {
      assert.ok(start < end && end <= max);
      if (buffer) assert.ok(buffer.duration >= end - start);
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
  });
}

test('previous charts and reverse spins mirror every pan without changing timing or pitch', () => {
  for (const name of ['chart', 'spin']) {
    const forward = schedule(name);
    const backward = schedule(name, -1);
    const path = forward.find(v => v.buffer).pan.map(p => p.value);
    assert.ok(Math.min(...path) < -0.6 && Math.max(...path) > 0.6);
    if (name === 'spin') assert.ok(path.filter((p, i) => p * path[i - 1] < 0).length >= 3);
    forward.forEach(({ pan, frequency }, i) => {
      assert.deepEqual(backward[i].frequency, frequency);
      assert.deepEqual(backward[i].pan, pan.map(({ time, value }) => ({ time, value: -value })));
    });
  }
});

test('readings separate to both sides and converge on collapse', () => {
  const opening = schedule('expand');
  const closing = schedule('collapse');
  for (const side of [-1, 1]) {
    assert.ok(opening.some(v => v.pan[0].value === 0 && v.pan.at(-1).value * side > 0.7));
    assert.ok(closing.some(v => v.pan[0].value * side > 0.7 && v.pan.at(-1).value === 0));
  }
});

test('replay swells through the entrance and enabling sound resolves from A to D', () => {
  const replay = schedule('replay');
  const swells = replay.filter(v => v.start < 0.5 && v.volume[1].time - when > 1);
  assert.ok(swells.some(v => v.buffer));
  assert.ok(swells.filter(v => !v.buffer).length >= 2);
  const notes = schedule('on').filter(v => !v.buffer);
  assert.ok(notes.some(v => v.start === 0 && v.frequency.at(-1).value === 440));
  assert.ok(notes.some(v => v.start > 0.1 && v.start < 0.2 && v.frequency.at(-1).value === 587));
});

test('noise is synthesized once per context and unknown cues are silent', () => {
  const context = contextStub(44100);
  const air = name => schedule(name, 1, context).find(v => v.buffer).buffer;
  const buffer = air('tap');
  assert.ok(buffer.getChannelData(0).some(sample => sample !== 0));
  assert.equal(air('replay'), buffer);
  assert.notEqual(schedule('tap').find(v => v.buffer).buffer, buffer);
  assert.deepEqual(schedule('unknown'), []);
});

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

function simulateStereoLevels(voices, rate) {
  const frames = Math.ceil(Math.max(...voices.map(v => v.end)) * rate);
  const left = new Float32Array(frames), right = new Float32Array(frames);
  for (const voice of voices) {
    const { start, end, buffer, q } = voice;
    const hz = automation(voice.frequency), gain = automation(voice.volume), pan = automation(voice.pan);
    const samples = buffer?.getChannelData(0);
    let phase = 0, last = 0, older = 0;
    const first = Math.round(rate * start);
    for (let i = first; i < Math.round(end * rate); i++) {
      const j = i - first;
      const time = voice.startTime + j / rate;
      const angle = hz(time) * 2 * Math.PI / rate;
      let value;
      if (samples) {
        const alpha = Math.sin(angle) / (2 * q);
        value = (alpha * (samples[j] - (samples[j - 2] ?? 0))
          + 2 * Math.cos(angle) * last - (1 - alpha) * older) / (1 + alpha);
        older = last;
        last = value;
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
  return { peak, rms: Math.sqrt(energy / (2 * frames)) };
}

const originalRms = {
  tap: 0.0635, grab: 0.0714, spin: 0.048, expand: 0.0645, collapse: 0.0655,
  chart: 0.0642, replay: 0.0587, style: 0.0666, on: 0.0693,
};

const signatures = {
  skyline: ['rain on glass', 1182],
  ring: ['lava splash', 193],
  columns: ['rolling thunder', 124],
  heat: ['surf', 865],
  deck: ['bamboo', 632],
  beams: ['dock chain', 362],
  stack: ['sandstone', 540],
  ribbon: ['ice crystals', 2097],
};

function amplitude(samples, hz, rate) {
  let real = 0, imaginary = 0;
  for (let i = 0; i < samples.length; i++) {
    const phase = 2 * Math.PI * hz * i / rate;
    real += samples[i] * Math.cos(phase);
    imaginary += samples[i] * Math.sin(phase);
  }
  return 2 * Math.hypot(real, imaginary) / samples.length;
}

for (const [kind, [material, hz]] of Object.entries(signatures)) {
  test(`${kind} carries ${material} through all gestures within 1 dB of their original levels`, () => {
    for (const rate of [44100, 48000]) {
      const context = contextStub(rate);
      const tap = schedule('tap', 1, context, kind);
      const [air, accent] = tap.filter(v => v.buffer);
      const samples = accent.buffer.getChannelData(0);
      assert.ok(amplitude(samples, hz, rate) > 0.025);
      assert.ok(simulateStereoLevels([accent], rate).rms > 0.015);
      assert.ok(samples.every(value => Math.abs(value) <= 1));
      for (const [name, baseline] of Object.entries(originalRms)) {
        const voices = schedule(name, 1, context, kind);
        assert.ok(voices.length <= 7);
        assert.ok(voices.some(v => v.buffer === air.buffer));
        assert.ok(voices.some(v => v.buffer === accent.buffer && v.volume[1].value > 0.25));
        assert.ok(voices.filter(v => !v.buffer).every(v => v.frequency.length === 1));
        const { peak, rms } = simulateStereoLevels(voices, rate);
        const db = 20 * Math.log10(rms / baseline);
        assert.ok(Math.abs(db) < 1, `${name} at ${rate} Hz changed by ${db} dB`);
        assert.ok(peak < 0.63, `${name} at ${rate} Hz peaked at ${peak}`);
      }
    }
  });
}

test('locations retain the gesture timing and pan, with one shared brush and one cached accent each', () => {
  const context = contextStub();
  const accents = new Set();
  const path = voices => voices.map(({ start, end, pan, volume }) => [start, end, pan, volume.map(v => v.time)]);
  for (const name of Object.keys(lengths)) {
    const base = schedule(name, 1, context);
    for (const kind of Object.keys(signatures)) {
      const voices = schedule(name, 1, context, kind);
      assert.deepEqual(path(voices), path(base));
      const [brush, ...hits] = voices.filter(v => v.buffer);
      assert.equal(brush.buffer, base.find(v => v.buffer).buffer);
      for (const hit of hits) accents.add(hit.buffer);
    }
  }
  assert.equal(accents.size, 8);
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
