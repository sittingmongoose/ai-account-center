const banks = new WeakMap();
const textureSeconds = 2.1;
const strikeSeconds = 0.34;
const strikeDuration = 0.18;

const clamp = (value, low, high) => Math.min(high, Math.max(low, value));

function prng(seed) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 2147483648 - 1;
  };
}

function sweep(param, start, duration, values, scale = 1) {
  param.setValueAtTime(scale * values[0], start);
  for (let i = 1; i < values.length; i++) {
    param.linearRampToValueAtTime(scale * values[i], start + duration * i / (values.length - 1));
  }
}

function normalize(samples, targetRms, ceiling) {
  let energy = 0;
  for (let i = 0; i < samples.length; i++) energy += samples[i] * samples[i];
  if (energy <= 0) return;
  const gain = targetRms * Math.sqrt(samples.length / energy);
  for (let i = 0; i < samples.length; i++) samples[i] = ceiling * Math.tanh(gain * samples[i] / ceiling);
}

function resonator(samples, rate, ms, hz, decayMs, level, rough, rand, bloomMs = 0) {
  const first = Math.round(rate * ms / 1000);
  const decay = Math.exp(-1000 / (rate * decayMs));
  const phase = 2 * Math.PI * hz / rate;
  const turn = 2 * Math.cos(phase);
  const bloom = bloomMs > 0 ? Math.max(1, Math.round(rate * bloomMs / 1000)) : 0;
  let previous = 0, current = Math.sin(phase);
  for (let i = first; i < samples.length && level > 0.0008; i++) {
    const rise = bloom ? Math.min(1, (i - first + 1) / bloom) : 1;
    samples[i] += level * rise * (current + (rough ? rough * rand() : 0));
    const next = turn * current - previous;
    previous = current;
    current = next;
    level *= decay;
  }
}

function scatter(samples, rate, rand, count, fromMs, toMs, lowHz, highHz, decayMs, level, rough = 0.28) {
  const unit = () => (1 + rand()) * 0.5;
  for (let i = 0; i < count; i++) {
    resonator(samples, rate, fromMs + unit() * (toMs - fromMs), lowHz + unit() * (highHz - lowHz),
      decayMs * (0.6 + unit()), level * (0.3 + 0.7 * unit()), rough, rand);
  }
}

function pluck(samples, rate, rand, ms, hz, durationMs, damp, level) {
  const first = Math.round(rate * ms / 1000);
  const length = Math.min(samples.length - first, Math.round(rate * durationMs / 1000));
  const period = Math.max(4, Math.round(rate / hz));
  const line = new Float32Array(period);
  let smooth = 0;
  for (let i = 0; i < period; i++) {
    smooth = 0.55 * smooth + 0.45 * rand();
    line[i] = smooth + 0.35 * Math.sin(2 * Math.PI * i / period);
  }
  let cursor = 0, last = line[period - 1];
  for (let i = 0; i < length; i++) {
    const value = line[cursor];
    samples[first + i] += level * value;
    line[cursor] = damp * (0.52 * value + 0.48 * last);
    last = value;
    cursor = cursor + 1 === period ? 0 : cursor + 1;
  }
}

function scrape(samples, rate, rand, ms, hz, durationMs, level, grit) {
  const first = Math.round(rate * ms / 1000);
  const length = Math.min(samples.length - first, Math.round(rate * durationMs / 1000));
  const w1 = 2 * Math.PI * 290 / rate, w2 = 2 * Math.PI * 540 / rate;
  const r1 = Math.exp(-Math.PI * 85 / rate), r2 = Math.exp(-Math.PI * 140 / rate);
  let y1a = 0, y1b = 0, y2a = 0, y2b = 0, phase = 0;
  for (let i = 0; i < length; i++) {
    const t = i / length;
    const env = Math.min(1, t * 7) * Math.exp(-t * 3.1);
    const slip = (2 * phase - 1) + 0.45 * Math.sin(4 * Math.PI * phase);
    const drive = (slip + grit * rand() * (0.5 + 0.5 * Math.abs(slip))) * env;
    const f1 = 2 * r1 * Math.cos(w1) * y1a - r1 * r1 * y1b + 0.28 * drive;
    y1b = y1a;
    y1a = f1;
    const f2 = 2 * r2 * Math.cos(w2) * y2a - r2 * r2 * y2b + 0.24 * drive;
    y2b = y2a;
    y2a = f2;
    samples[first + i] += level * (0.52 * f1 + 0.48 * f2 + 0.18 * drive);
    phase += hz * (1 - 0.012 * Math.exp(-t * 9)) / rate;
    if (phase >= 1) phase -= 1;
  }
}

function chiff(samples, rate, rand, ms, hz, durationMs, level, echoMs) {
  const first = Math.round(rate * ms / 1000);
  const length = Math.min(samples.length - first, Math.round(rate * durationMs / 1000));
  const w = 2 * Math.PI * hz * 2.5 / rate;
  const r = Math.exp(-Math.PI * 340 / rate);
  let a = 0, b = 0, phase = 0;
  for (let i = 0; i < length; i++) {
    const t = i / rate;
    const env = Math.min(1, t / 0.016) * Math.exp(-t / 0.052);
    const puff = Math.min(1, t / 0.005) * Math.exp(-t / 0.022);
    const air = 2 * r * Math.cos(w) * a - r * r * b + 0.36 * rand() * puff;
    b = a;
    a = air;
    samples[first + i] += level * (0.72 * air + 0.52 * env * (Math.sin(phase) + 0.32 * Math.sin(2 * phase)));
    phase += 2 * Math.PI * hz * (1 - 0.014 * Math.exp(-t * 42)) / rate;
  }
  const delay = Math.round(rate * echoMs / 1000);
  let lp = 0;
  for (let i = first; i < samples.length - delay; i++) {
    lp += 0.26 * (samples[i] - lp);
    samples[i + delay] += 0.34 * lp;
  }
}

function fillTexture(samples, rate, kind, world) {
  const rand = prng(world.seed);
  const n = samples.length, dt = 1 / rate;
  let lp = 0, lp2 = 0, prev = 0, bpA = 0, bpB = 0, combIdx = 0, modPhase = 0;
  const combLen = kind === 'beams' ? Math.max(16, Math.round(rate / 659.25)) : 1;
  const comb = kind === 'beams' ? new Float32Array(combLen) : null;
  const wStack = 2 * Math.PI * 1046 / rate, rStack = Math.exp(-Math.PI * 460 / rate);
  const tickStep = Math.round(rate * (kind === 'heat' ? 0.095 : 0.043));
  for (let i = 0; i < n; i++) {
    const raw = rand();
    lp += (dt * 2400) / (1 + dt * 2400) * (raw - lp);
    lp2 += (dt * 420) / (1 + dt * 420) * (raw - lp2);
    const hp = raw - prev;
    prev = raw;
    if (kind === 'skyline') {
      samples[i] = 0.55 * lp + 0.45 * hp + (rand() > 0.9965 ? rand() * 2.4 : 0);
    } else if (kind === 'ribbon') {
      samples[i] = 0.8 * hp + 0.2 * (raw - lp);
    } else if (kind === 'stack') {
      const hollow = 2 * rStack * Math.cos(wStack) * bpA - rStack * rStack * bpB + 0.35 * (raw - lp2);
      bpB = bpA;
      bpA = hollow;
      samples[i] = 0.68 * hollow + 0.32 * lp;
    } else if (kind === 'columns') {
      modPhase += 2 * Math.PI * 19 / rate;
      const stalk = 0.55 + 0.45 * Math.sin(modPhase + 0.8 * Math.sin(modPhase * 0.37));
      samples[i] = (0.54 * (raw - lp2) + 0.46 * lp) * stalk + (rand() > 0.994 ? rand() * 1.9 : 0);
    } else if (kind === 'deck') {
      samples[i] = 0.72 * (lp - lp2) + 0.28 * hp + (rand() > 0.997 ? rand() * 2.1 : 0);
    } else if (kind === 'heat') {
      modPhase += 2 * Math.PI * 7.5 / rate;
      const surge = 0.66 + 0.34 * Math.sin(modPhase);
      samples[i] = (0.64 * lp + 0.36 * raw) * surge + (i % tickStep < 5 ? rand() * 1.7 : 0);
    } else if (kind === 'beams') {
      const wire = comb[combIdx];
      const input = 0.54 * (raw - lp2) + 0.46 * hp;
      comb[combIdx] = input + 0.5 * wire;
      combIdx = combIdx + 1 === combLen ? 0 : combIdx + 1;
      samples[i] = 0.7 * comb[combIdx] + 0.3 * input + (i % tickStep < 4 ? rand() * 2.1 : 0);
    } else {
      samples[i] = 0.8 * lp2 + 0.2 * lp + (rand() > 0.993 ? rand() * 3.2 : 0);
    }
  }
  if (world.grain) scatter(samples, rate, rand, ...world.grain);
  normalize(samples, 0.577, 0.98);
}

const curves = {
  tap: [0.92, 0.22],
  grab: [0.24, 0.84, 0.12],
  spin: [0.28, 0.96, 0.24, 0.76, 0.19, 0.54, 0.12, 0.34, 0.06],
  spread: [0.16, 0.88],
  replay: [0.12, 0.48, 0.3, 0.72, 1, 0.24],
  style: [0.78, 0.18, 0.96],
  on: [0.28, 0.76, 0.38],
};

function mapBands(low, high, curve, warp, shimmer) {
  const ratio = high / low;
  return curve.map(u => clamp(low * ratio ** clamp(u ** warp, 0, 1) * shimmer, 85, 3880));
}

const worlds = {
  skyline: {
    seed: 731,
    notes: [110, 220, 293.66, 369.99, 440, 587, 277.18, 146.83],
    onPair: [1, 4, 7, 5],
    tapPair: [2, 3],
    partials: [1, 0.48, 0.12, 0.19, -0.06, -0.11, 0.22, -0.08, 0.12],
    shape: [0.0045, 0.46, 0.62, 0.14, 5, 0.016, 1],
    air: [520, 2680, 1.18, 1580, 0.46, 0.92],
    chartAir: [460, 930, 1760, 1350, 720],
    gain: [0.92, 0.88, 0.84],
    grain: [28, 12, 2040, 1600, 3900, 9, 0.22, 0.14],
    modes: [
      [0, 146.83, 24, 0.55, 0.08],
      [0, 293.66, 36, 0.46, 0.05],
      [0, 1182, 48, 0.62, 0.04],
      [0, 2738, 22, 0.3, 0.04],
      [4, 4120, 14, 0.14, 0.02],
    ],
    dust: [10, 5, 118, 1520, 3680, 5.5, 0.48, 0.24],
  },
  ribbon: {
    seed: 1907,
    notes: [146.83, 293.66, 392, 493.88, 587.33, 783.99, 739.99, 196],
    partials: [1, 0.09, 0.28, 0.04, -0.07, 0.21, 0.03, 0.14, -0.06, 0.09],
    shape: [0.0014, 0.27, 0.74, 0.19, 0, 0.01, 1.1],
    air: [1120, 3580, 2.35, 2240, 0.56, 0.76],
    chartAir: [920, 1620, 2680, 2180, 1340],
    gain: [1.04, 0.98, 0.92],
    grain: [38, 15, 2020, 2350, 5600, 14, 0.28, 0.05],
    modes: [
      [0, 783.99, 58, 0.62, 0.02],
      [0, 2161, 40, 0.52, 0.02],
      [0, 4237, 19, 0.22, 0.02],
      [12, 1567.98, 44, 0.34, 0.01],
    ],
    dust: [18, 2, 128, 2050, 5200, 4, 0.42, 0.08],
  },
  stack: {
    seed: 2843,
    notes: [87.31, 261.63, 349.23, 440, 523.25, 698.46, 587.33, 174.61],
    partials: [1, 0.12, -0.34, 0.04, 0.14, -0.03],
    shape: [0.023, 0.64, 0.48, 0.16, -26, 0.048, 1.05],
    air: [480, 1780, 1.95, 1020, 0.54, 1.08],
    chartAir: [690, 1230, 830, 1730, 950],
    gain: [0.32, 0.72, 0.76],
    body: [chiff, 0, 349.23, 125, 0.68, 76],
    modes: [
      [6, 349.23, 46, 0.42, 0.06, 10],
      [0, 540, 15, 0.56, 0.65],
      [76, 515, 19, 0.28, 0.52],
    ],
    dust: [16, 2, 62, 680, 1860, 3.5, 0.36, 0.36],
  },
  columns: {
    seed: 3571,
    notes: [73.42, 110, 146.83, 174.61, 220, 293.66, 233.08, 261.63],
    tapPair: [2, 3],
    partials: [1, 0.72, -0.56, 0.45, -0.34, 0.29, -0.22, 0.18, -0.13, 0.09, -0.06, 0.04],
    shape: [0.015, 0.56, 0.44, 0.11, -18, 0.028, 0.96],
    air: [260, 1280, 1.38, 490, 0.48, 1.24],
    chartAir: [340, 760, 1160, 550, 340],
    gain: [1.08, 0.78, 1.1],
    body: [scrape, 0, 146.83, 135, 0.85, 0.42],
    modes: [
      [2, 124, 42, 0.48, 0.65],
      [14, 293.66, 26, 0.34, 0.48],
    ],
    dust: [14, 4, 92, 1420, 3650, 3.2, 0.34, 0.52],
  },
  deck: {
    seed: 4409,
    notes: [146.83, 220, 293.66, 329.63, 440, 587.33, 523.25, 261.63],
    onPair: [1, 3, 2, 4],
    partials: [1, 0.74, 0.12, -0.38, 0.26, 0.06, -0.19, 0.14, -0.05, 0.08],
    shape: [0.0012, 0.21, 0.72, 0.12, 30, 0.048, 0.91],
    air: [420, 1420, 1.85, 920, 0.54, 1.22],
    chartAir: [400, 920, 1380, 700, 460],
    gain: [1.44, 1.01, 0.98],
    grain: [24, 20, 2010, 760, 1780, 7, 0.26, 0.1],
    body: [pluck, 0, 293.66, 220, 0.991, 0.86],
    modes: [
      [0, 632, 19, 0.78, 0.05],
      [0, 1556, 9, 0.48, 0.04],
      [34, 478, 22, 0.42, 0.04],
      [34, 1214, 10, 0.22, 0.03],
    ],
  },
  heat: {
    seed: 5281,
    notes: [98, 146.83, 196, 246.94, 293.66, 392, 349.23, 329.63],
    partials: [1, 0.54, 0.66, 0.36, 0.46, 0.24, 0.31, 0.16, 0.2, 0.1],
    shape: [0.0085, 0.72, 0.34, 0.08, 8, 0.024, 0.98],
    air: [320, 1420, 0.85, 1240, 0.46, 0.86],
    chartAir: [290, 520, 840, 1380, 560],
    gain: [0.95, 0.72, 0.71],
    modes: [
      [0, 865, 22, 0.62, 0.14],
      [0, 2410, 12, 0.42, 0.18],
      [24, 784, 48, 0.56, 0.06],
      [24, 1568, 28, 0.36, 0.06],
      [24, 2960, 14, 0.22, 0.12],
    ],
    dust: [12, 14, 118, 1080, 2860, 6, 0.26, 0.38],
  },
  beams: {
    seed: 6151,
    notes: [82.41, 246.94, 329.63, 415.3, 493.88, 659.25, 311.13, 164.81],
    tapPair: [2, 3],
    partials: [1, 0.92, 0.48, 0.16, 0.08, -0.04, 0.07],
    shape: [0.0032, 0.48, 0.6, 0.16, 12, 0.038, 1.07],
    air: [980, 3160, 2.15, 1180, 0.52, 0.82],
    chartAir: [660, 1740, 2560, 1420, 980],
    gain: [1.04, 0.9, 0.7],
    modes: [
      [0, 164.81, 16, 0.42, 0.14],
      [4, 329.63, 62, 0.56, 0.06, 8],
      [4, 659.25, 54, 0.54, 0.04, 14],
      [5, 988.88, 42, 0.36, 0.05, 16],
      [5, 1661.2, 28, 0.24, 0.06, 12],
      [24, 1004, 34, 0.36, 0.14],
      [58, 2390, 20, 0.28, 0.18],
    ],
  },
  ring: {
    seed: 7027,
    notes: [55, 82.41, 110, 130.81, 164.81, 220, 196, 261.63],
    partials: [1, 0.26, -0.22, 0.05, -0.11, 0.04, -0.05],
    shape: [0.0016, 0.19, 0.56, 0.11, 22, 0.014, 0.89],
    air: [180, 960, 0.74, 620, 0.42, 1.32],
    chartAir: [630, 1080, 630, 460, 220],
    gain: [1.16, 0.96, 1.03],
    grain: [36, 10, 2050, 1900, 5400, 3.2, 0.4, 0.45],
    modes: [
      [0, 193, 34, 0.86, 0.48],
      [0, 324, 20, 0.52, 0.36],
      [12, 528, 13, 0.42, 0.32],
      [38, 890, 9, 0.26, 0.42],
    ],
    dust: [18, 6, 148, 1680, 5200, 2.8, 0.46, 0.55],
  },
};

function bank(context) {
  if (banks.has(context)) return banks.get(context);
  const store = { waves: new Map(), textures: new Map(), strikes: new Map() };
  banks.set(context, store);
  return store;
}

function periodicWave(context, kind, world) {
  if (!context.createPeriodicWave) return null;
  const { waves } = bank(context);
  if (waves.has(kind)) return waves.get(kind);
  const norm = Math.hypot(...world.partials);
  const imag = new Float32Array(world.partials.length + 1);
  for (let i = 0; i < world.partials.length; i++) imag[i + 1] = world.partials[i] / norm;
  const wave = context.createPeriodicWave(new Float32Array(imag.length), imag, { disableNormalization: true });
  waves.set(kind, wave);
  return wave;
}

function textureFor(context, kind, world) {
  const { textures } = bank(context);
  if (textures.has(kind)) return textures.get(kind);
  const rate = context.sampleRate;
  const buffer = context.createBuffer(1, Math.ceil(rate * textureSeconds), rate);
  fillTexture(buffer.getChannelData(0), rate, kind, world);
  textures.set(kind, buffer);
  return buffer;
}

function strikeFor(context, kind, world) {
  const { strikes } = bank(context);
  if (strikes.has(kind)) return strikes.get(kind);
  const rate = context.sampleRate;
  const buffer = context.createBuffer(1, Math.ceil(rate * strikeSeconds) + 1, rate);
  const samples = buffer.getChannelData(0);
  const rand = prng(world.seed * 13 + 97);
  if (world.body) {
    const [fn, ...args] = world.body;
    fn(samples, rate, rand, ...args);
  }
  for (const [ms, hz, decayMs, level, rough = 0, bloomMs = 0] of world.modes) {
    resonator(samples, rate, ms, hz, decayMs, level, rough, rand, bloomMs);
  }
  if (world.dust) scatter(samples, rate, rand, ...world.dust);
  normalize(samples, 0.16, 0.58);
  strikes.set(kind, buffer);
  return buffer;
}

export function playCue(context, destination, name, when, direction = 1, kind = 'skyline', finished) {
  const voices = new Map();
  const key = Object.hasOwn(worlds, kind) ? kind : 'skyline';
  const world = worlds[key];
  const [bass, dom, tonic, third, lead, hi, answer, color] = world.notes;
  const [wAttack, wSustain, wMid, wEnd, glideCents, glideSec, ts] = world.shape;
  const [airLow, airHigh, airQ, strikeCenter, strikeQ, warp] = world.air;
  const [airGain, toneGain, strikeGain] = world.gain;
  const span = (base, lo, hi) => clamp(base * ts, lo, hi);
  const atk = min => Math.max(wAttack, min);
  const [tapA, tapB] = world.tapPair ?? [2, 4];
  const [on0, on1, on2, on3] = world.onPair ?? [1, 4, 2, 5];

  function voice(source, output, offset, duration, attack, peak, pan, sustain, midKnee = wMid, endKnee = wEnd) {
    const start = when + offset;
    const end = start + duration;
    const rise = Math.min(attack, duration * 0.62);
    const release = duration - rise;
    const t1 = start + rise;
    const t2 = clamp(end - release * midKnee, t1 + 0.002, end - 0.004);
    const t3 = clamp(end - release * endKnee, t2 + 0.002, end - 0.002);
    const envelope = context.createGain();
    const stereo = context.createStereoPanner();
    sweep(stereo.pan, start, duration, pan, direction);
    const volume = envelope.gain;
    volume.value = 0;
    volume.setValueAtTime(0, start);
    volume.linearRampToValueAtTime(peak, t1);
    volume.exponentialRampToValueAtTime(Math.max(0.0005, peak * sustain), t2);
    volume.exponentialRampToValueAtTime(Math.max(0.0002, peak * 0.042), t3);
    volume.linearRampToValueAtTime(0, end);
    output.connect(envelope);
    envelope.connect(stereo);
    stereo.connect(destination);
    voices.set(source, { start, end, volume });
    source.onended = () => {
      if (voices.delete(source) && !voices.size) finished?.(cancel);
      source.disconnect();
      if (source !== output) output.disconnect();
      envelope.disconnect();
      stereo.disconnect();
    };
    source.start(start);
    source.stop(end);
  }

  function tone(at, duration, hz, peak, pan, attack = wAttack, sustain = wSustain, glide = 1) {
    const osc = context.createOscillator();
    const wave = periodicWave(context, key, world);
    if (wave && osc.setPeriodicWave) osc.setPeriodicWave(wave);
    const start = when + at;
    const cents = glide ? glideCents * glide : 0;
    if (cents && duration > 0.03) {
      osc.frequency.setValueAtTime(clamp(hz * 2 ** (cents / 1200), 25, 3950), start);
      osc.frequency.linearRampToValueAtTime(hz, start + Math.min(glideSec, duration * 0.45));
    } else {
      osc.frequency.setValueAtTime(hz, start);
    }
    const midWeight = attack > 0.5 ? 0.58 : wMid;
    const envNorm = 0.72 / Math.sqrt(0.14 + 0.56 * sustain + 0.3 * (1 - midWeight));
    voice(osc, osc, at, duration, attack, peak * toneGain * envNorm, pan, sustain);
  }

  function filtered(buffer, at, duration, bands, q, peak, pan, attack, sustain, rate = 1) {
    const source = context.createBufferSource();
    source.buffer = buffer;
    if (source.playbackRate && rate !== 1) source.playbackRate.value = rate;
    const filter = context.createBiquadFilter();
    filter.type = 'bandpass';
    filter.Q.value = q;
    sweep(filter.frequency, when + at, duration, bands.map(hz => clamp(hz, 60, 3920)));
    source.connect(filter);
    voice(source, filter, at, duration, attack, peak, pan, sustain, 0.65, 0.13);
  }

  function brush(at, duration, bands, peak, pan, attack) {
    const shimmer = 1 + 0.04 * Math.sin(when * 31);
    const freqBands = typeof bands === 'string'
      ? mapBands(airLow, airHigh, curves[bands], warp, shimmer)
      : bands.map(hz => hz * shimmer);
    const qComp = Math.sqrt((context.sampleRate / 48000) * (airQ / 0.69));
    filtered(textureFor(context, key, world), at, duration, freqBands, airQ, peak * airGain * qComp, pan, attack, 0.74);
  }

  function strike(at, peak, pan, rate = 1) {
    filtered(strikeFor(context, key, world), at, strikeDuration, [strikeCenter * rate], strikeQ,
      peak * 0.88 * strikeGain, pan, 0.001, 0.92, rate);
  }

  switch (name) {
    case 'tap':
      brush(0, span(0.06, 0.048, 0.075), 'tap', 0.34, [0.12, -0.2], 0.002);
      tone(0, span(0.142, 0.115, 0.178), world.notes[tapA], 0.28, [0]);
      tone(0.002, span(0.092, 0.072, 0.12), world.notes[tapB], 0.145, [-0.09, 0.23], Math.min(wAttack, 0.012));
      strike(0, 0.47, [0.24, -0.28], 1);
      break;
    case 'grab':
      brush(0, 0.176, 'grab', 0.48, [-0.52, 0, 0], 0.044);
      tone(0, span(0.118, 0.095, 0.145), lead, 0.13, [0.5, 0], atk(0.014));
      tone(0.06, span(0.215, 0.175, 0.255), tonic, 0.32, [0], atk(0.004));
      tone(0.064, span(0.11, 0.088, 0.138), answer, 0.165, [-0.08, 0.1]);
      strike(0.059, 0.53, [0.22, 0], 0.92);
      break;
    case 'spin': {
      const orbit = [-0.8, 0.9, -0.77, 0.58, 0, -0.39, -0.23, 0.12, 0];
      brush(0, 1.15, 'spin', 0.45, orbit, 0.075);
      tone(0, span(0.41, 0.34, 0.48), bass, 0.27, [-0.28, 0.32, -0.1], atk(0.014));
      tone(0.013, span(0.65, 0.56, 0.74), dom, 0.145, [0.41, -0.52, 0], atk(0.036), Math.min(0.72, wSustain + 0.16));
      strike(0, 0.45, [-0.8, 0.9], 1.14);
      strike(0.28, 0.35, [-0.77, 0.58], 1);
      strike(0.713, 0.24, [-0.39, 0.12], 0.88);
      break;
    }
    case 'expand':
    case 'collapse': {
      const opening = name === 'expand';
      const travel = (from, to) => opening ? [from, to, to] : [to, from, from];
      const sp = mapBands(airLow, airHigh, curves.spread, warp, 1);
      const wingLo = key === 'deck' ? bass : dom;
      const wingHi = key === 'deck' ? lead : hi;
      brush(0, 0.56, travel(sp[0], sp[1]), opening ? 0.44 : 0.43, travel(0, 0.65), 0.112);
      tone(opening ? 0 : 0.26, span(0.29, 0.25, 0.34), tonic, opening ? 0.3 : 0.29, [0]);
      tone(0, 0.57, opening ? wingLo : wingHi, 0.16, travel(0, -0.78), opening ? atk(0.018) : 0.22, Math.min(0.75, wSustain + 0.18));
      tone(0.062, 0.54, opening ? wingHi : wingLo, 0.1, travel(0, 0.78), opening ? 0.106 : 0.15, Math.min(0.66, wSustain + 0.1));
      strike(0, 0.46, travel(0, -0.46), opening ? 0.94 : 1.12);
      strike(opening ? 0.23 : 0.26, opening ? 0.32 : 0.47, travel(0, 0.56), opening ? 1.18 : 0.9);
      break;
    }
    case 'chart':
      brush(0, 0.86, world.chartAir, 0.3, [-0.85, -0.55, 0.6, 0.78, 0], 0.28);
      tone(0, 0.49, bass, 0.27, [-0.48, 0.18, 0.45], atk(0.015));
      tone(0.13, 0.61, dom, 0.155, [-0.65, 0.55, 0.26], 0.155, Math.min(0.72, wSustain + 0.14));
      tone(0.51, span(0.49, 0.42, 0.56), tonic, 0.27, [0.18, 0]);
      tone(0.516, span(0.36, 0.3, 0.43), third, 0.13, [0.72, 0, -0.16]);
      strike(0, 0.42, [-0.85, -0.55], 0.9);
      strike(0.51, 0.52, [0.72, 0.1], 1.24);
      break;
    case 'replay':
      brush(0, 1.94, 'replay', 0.33, [-0.4, 0.63, -0.73, 0.4, 0], 1.17);
      tone(0, 0.48, bass, 0.22, [0], atk(0.014));
      tone(0, 1.98, dom, 0.142, [0.16, -0.16, 0], 1.12, clamp(0.45 + wSustain * 0.45, 0.5, 0.78), 0);
      tone(0.18, 1.82, lead, 0.104, [-0.72, 0.34, 0], 0.94, clamp(0.35 + wSustain * 0.42, 0.4, 0.66), 0);
      tone(1.22, span(0.76, 0.65, 0.85), tonic, 0.215, [0.1, -0.36], atk(0.008));
      strike(0, 0.39, [-0.25, 0.53], 0.88);
      strike(1.22, 0.56, [0.5, -0.19], 1.2);
      break;
    case 'style':
      brush(0, 0.355, 'style', 0.45, [0.65, -0.48, 0.1], 0.024);
      tone(0, span(0.24, 0.2, 0.28), answer, 0.25, [-0.48, 0.4]);
      tone(0.093, span(0.3, 0.25, 0.36), color, 0.255, [0.56, -0.25]);
      strike(0, 0.46, [0.65, -0.48], 1.14);
      strike(0.093, 0.43, [-0.48, 0.1], 0.94);
      break;
    case 'on':
      brush(0, 0.42, 'on', 0.29, [-0.46, 0.46], 0.105);
      tone(0, span(0.42, 0.36, 0.48), world.notes[on0], 0.23, [-0.16, 0], atk(0.006));
      tone(0, span(0.32, 0.27, 0.37), world.notes[on1], 0.108, [-0.38, 0.16], Math.min(wAttack, 0.01));
      tone(0.146, span(0.49, 0.42, 0.56), world.notes[on2], 0.26, [0.12, 0], atk(0.007));
      tone(0.15, span(0.47, 0.4, 0.54), world.notes[on3], 0.112, [0.35, 0], Math.min(wAttack, 0.012));
      strike(0, 0.41, [-0.22, 0.12], 0.94);
      strike(0.146, 0.48, [0.47, -0.22], 1.25);
      break;
  }

  function cancel() {
    const now = context.currentTime;
    for (const [source, { start, end, volume }] of voices) {
      if (end <= now) continue;
      if (start > now) {
        source.stop(now);
      } else {
        const cutoff = Math.min(end, now + 0.008);
        if (volume.cancelAndHoldAtTime) volume.cancelAndHoldAtTime(now);
        else {
          const held = volume.value;
          volume.cancelScheduledValues(now);
          volume.setValueAtTime(held, now);
        }
        volume.linearRampToValueAtTime(0, cutoff);
        source.stop(cutoff);
      }
    }
    if (voices.size) {
      voices.clear();
      finished?.(cancel);
    }
  }
  return cancel;
}
