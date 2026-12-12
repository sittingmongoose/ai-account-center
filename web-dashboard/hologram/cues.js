const banks = new WeakMap();
const accentSeconds = 0.18;

function bank(context) {
  if (banks.has(context)) return banks.get(context);
  const air = context.createBuffer(1, context.sampleRate * 2, context.sampleRate);
  const samples = air.getChannelData(0);
  let seed = 731;
  for (let i = 0; i < samples.length; i++) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    samples[i] = seed / 2147483648 - 1;
  }
  const sounds = { air, accents: new Map() };
  banks.set(context, sounds);
  return sounds;
}

const materials = {
  skyline: {
    center: 1690, brightness: 1.22,
    strike: function rainGlass(hit, scatter) {
      hit(0, 1182, 47, 0.58);
      hit(0, 2738, 19, 0.23);
      scatter(6, 4, 107, 1450, 3480, 5, 0.62);
    },
  },
  ring: {
    center: 560, brightness: 0.89,
    strike: function lavaSplash(hit, scatter) {
      hit(0, 193, 36, 0.85, 0.85);
      hit(16, 490, 13, 0.62);
      hit(48, 683, 9, 0.45);
      scatter(34, 8, 100, 920, 3100, 3, 0.39);
    },
  },
  columns: {
    center: 249, brightness: 0.58,
    strike: function thunder(hit) {
      hit(0, 186, 31, 0.72, 1.2);
      hit(11, 338, 19, 0.39, 1.4);
      hit(38, 124, 47, 0.65, 1.4);
      hit(78, 99, 36, 0.48, 1.6);
    },
  },
  heat: {
    center: 815, brightness: 1.05,
    strike: function breaker(hit, scatter) {
      hit(0, 320, 38, 0.4, 1.8);
      hit(11, 865, 43, 0.36, 2);
      hit(35, 1520, 39, 0.29, 2.1);
      scatter(24, 22, 133, 1230, 2960, 6, 0.25);
    },
  },
  deck: {
    center: 780, brightness: 0.78,
    strike: function bamboo(hit) {
      hit(0, 632, 18, 1);
      hit(0, 1556, 8, 0.62);
      hit(33, 478, 23, 0.56);
      hit(33, 1214, 9, 0.26);
    },
  },
  beams: {
    center: 968, brightness: 0.73,
    strike: function dockChain(hit) {
      hit(0, 362, 44, 0.74);
      hit(0, 991, 39, 0.5);
      hit(2, 1641, 32, 0.29);
      hit(21, 1004, 42, 0.43);
      hit(23, 2390, 18, 0.32);
      hit(64, 986, 24, 0.26);
    },
  },
  stack: {
    center: 1120, brightness: 0.96,
    strike: function sandstone(hit, scatter) {
      hit(0, 540, 14, 0.8, 0.95);
      scatter(26, 1, 64, 670, 1840, 3, 0.56);
      hit(73, 515, 18, 0.31, 0.9);
    },
  },
  ribbon: {
    center: 2150, brightness: 1.32,
    strike: function frost(hit, scatter) {
      scatter(21, 0, 18, 1710, 3750, 2, 0.7);
      scatter(15, 39, 72, 1180, 3150, 3, 0.51);
      hit(16, 2097, 38, 0.24);
    },
  },
};

function accent(context, material) {
  const { air, accents } = bank(context);
  if (accents.has(material)) return accents.get(material);
  const rate = context.sampleRate;
  const buffer = context.createBuffer(1, Math.ceil(rate * accentSeconds) + 1, rate);
  const samples = buffer.getChannelData(0);
  const noise = air.getChannelData(0);
  let cursor = 731;
  const random = () => (1 + noise[cursor++]) / 2;

  function hit(ms, hz, decayMs, level, roughness = 0) {
    const first = Math.round(rate * ms / 1000);
    const decay = Math.exp(-1000 / (rate * decayMs));
    const phase = 2 * Math.PI * hz / rate;
    const turn = 2 * Math.cos(phase);
    let previous = 0;
    let current = Math.sin(phase);
    for (let i = first; i < samples.length && level > 0.001; i++) {
      samples[i] += level * (current + roughness * noise[i + first]);
      const next = turn * current - previous;
      previous = current;
      current = next;
      level *= decay;
    }
  }

  function scatter(count, from, to, low, high, decay, level) {
    for (let i = 0; i < count; i++) {
      hit(from + random() * (to - from), low + random() * (high - low),
        decay * (0.6 + random()), level * (0.3 + 0.7 * random()), 0.32);
    }
  }

  material.strike(hit, scatter);
  let energy = 0;
  for (const sample of samples) energy += sample * sample;
  const scale = 0.15 * Math.sqrt(samples.length / energy);
  for (let i = 0; i < samples.length; i++) samples[i] = 0.56 * Math.tanh(scale * samples[i] / 0.56);
  accents.set(material, buffer);
  return buffer;
}

function sweep(param, start, duration, values, scale = 1) {
  param.setValueAtTime(scale * values[0], start);
  for (let i = 1; i < values.length; i++) {
    param.linearRampToValueAtTime(scale * values[i], start + duration * i / (values.length - 1));
  }
}

const arrivals = {
  skyline: [110, 220, 146.83, 369.99, [460, 930, 1760, 1350, 720]],
  heat: [98, 146.83, 196, 293.66, [245, 405, 620, 1220, 510]],
  columns: [73.42, 146.83, 110, 174.61, [340, 760, 1160, 550, 340]],
  stack: [87.31, 130.81, 174.61, 440, [690, 1230, 830, 1730, 950]],
  beams: [82.41, 164.81, 123.47, 311.13, [480, 1470, 1820, 930, 810]],
  ribbon: [146.83, 246.94, 196, 493.88, [690, 1270, 2050, 1660, 1030]],
  deck: [146.83, 220, 293.66, 440, [370, 950, 1610, 740, 490]],
  ring: [82.41, 164.81, 110, 261.63, [630, 1080, 630, 460, 220]],
};

export function playCue(context, destination, name, when, direction = 1, kind = 'skyline') {
  const voices = new Map();
  const material = Object.hasOwn(materials, kind) ? materials[kind] : materials.skyline;

  function voice(source, output, offset, duration, attack, peak, pan, sustain) {
    const start = when + offset;
    const end = start + duration;
    const release = duration - attack;
    const envelope = context.createGain();
    const stereo = context.createStereoPanner();
    sweep(stereo.pan, start, duration, pan, direction);
    const volume = envelope.gain;
    volume.setValueAtTime(0, start);
    volume.linearRampToValueAtTime(peak, start + attack);
    volume.exponentialRampToValueAtTime(peak * sustain, end - release * 0.65);
    volume.exponentialRampToValueAtTime(peak * 0.045, end - release * 0.13);
    volume.linearRampToValueAtTime(0, end);
    output.connect(envelope);
    envelope.connect(stereo);
    stereo.connect(destination);
    voices.set(source, { start, end, volume });
    source.onended = () => {
      voices.delete(source);
      source.disconnect();
      if (source !== output) output.disconnect();
      envelope.disconnect();
      stereo.disconnect();
    };
    source.start(start);
    source.stop(end);
  }

  function resonance(at, duration, hz, peak, pan, attack = 0.003, sustain = 0.31) {
    const body = context.createOscillator();
    body.frequency.setValueAtTime(hz, when + at);
    voice(body, body, at, duration, attack, peak, pan, sustain);
  }

  function texture(buffer, at, duration, bands, q, peak, pan, attack, sustain) {
    const source = context.createBufferSource();
    source.buffer = buffer;
    const filter = context.createBiquadFilter();
    filter.type = 'bandpass';
    filter.Q.value = q;
    sweep(filter.frequency, when + at, duration, bands);
    source.connect(filter);
    voice(source, filter, at, duration, attack, peak, pan, sustain);
  }

  function brush(at, duration, bands, peak, pan, attack) {
    const color = material.brightness * (1 + 0.055 * Math.sin(when * 31));
    texture(bank(context).air, at, duration, bands.map(hz => hz * color), 0.69,
      peak * Math.sqrt(context.sampleRate / (48000 * color)), pan, attack, 0.75);
  }

  function strike(at, peak, pan) {
    texture(accent(context, material), at, accentSeconds, [material.center], 0.42, peak * 0.85, pan, 0.001, 0.93);
  }

  switch (name) {
    case 'tap':
      brush(0, 0.058, [2050, 840], 0.34, [0.12, -0.2], 0.002);
      resonance(0, 0.139, 207, 0.29, [0]);
      resonance(0.002, 0.085, 532, 0.14, [-0.09, 0.23], 0.001);
      strike(0, 0.47, [0.24, -0.28]);
      break;
    case 'grab':
      brush(0, 0.176, [730, 1630, 510], 0.44, [-0.52, 0, 0], 0.046);
      resonance(0, 0.117, 317, 0.12, [0.5, 0], 0.018);
      resonance(0.06, 0.215, 132, 0.32, [0], 0.004);
      resonance(0.064, 0.103, 284, 0.17, [-0.08, 0.1]);
      strike(0.059, 0.53, [0.22, 0]);
      break;
    case 'spin': {
      const orbit = [-0.8, 0.9, -0.77, 0.58, 0, -0.39, -0.23, 0.12, 0];
      brush(0, 1.15, [790, 2130, 720, 1680, 620, 1240, 490, 870, 410], 0.40, orbit, 0.075);
      resonance(0, 0.38, 110, 0.26, [-0.28, 0.32, -0.1], 0.015);
      resonance(0.013, 0.64, 226, 0.128, [0.41, -0.52, 0], 0.042, 0.55);
      strike(0, 0.43, [-0.8, 0.9]);
      strike(0.28, 0.33, [-0.77, 0.58]);
      strike(0.713, 0.22, [-0.39, 0.12]);
      break;
    }
    case 'expand':
    case 'collapse': {
      const opening = name === 'expand';
      const travel = (from, to) => opening ? [from, to, to] : [to, from, from];
      brush(0, 0.56, travel(640, 1840), 0.39, travel(0, 0.65), 0.117);
      resonance(opening ? 0 : 0.26, 0.29, 147, 0.29, [0]);
      resonance(0, 0.57, 221, 0.15, travel(0, -0.78), opening ? 0.02 : 0.22, 0.6);
      resonance(0.062, 0.54, 441, 0.087, travel(0, 0.78), opening ? 0.106 : 0.15, 0.44);
      strike(0, 0.44, travel(0, -0.46));
      strike(opening ? 0.23 : 0.26, opening ? 0.29 : 0.5, travel(0, 0.56));
      break;
    }
    case 'chart': {
      const [root, fifth, landing, color, air] = Object.hasOwn(arrivals, kind) ? arrivals[kind] : arrivals.skyline;
      brush(0, 0.86, air, 0.28, [-0.85, -0.55, 0.6, 0.78, 0], 0.29);
      resonance(0, 0.49, root, 0.275, [-0.48, 0.18, 0.45], 0.016);
      resonance(0.13, 0.61, fifth, 0.153, [-0.65, 0.55, 0.26], 0.155, 0.55);
      resonance(0.51, 0.49, landing, 0.27, [0.18, 0]);
      resonance(0.516, 0.34, color, 0.123, [0.72, 0, -0.16]);
      strike(0, 0.42, [-0.85, -0.55]);
      strike(0.51, 0.52, [0.72, 0.1]);
      break;
    }
    case 'replay':
      brush(0, 1.94, [470, 1040, 750, 1560, 2250, 650], 0.30, [-0.4, 0.63, -0.73, 0.4, 0], 1.17);
      resonance(0, 0.48, 87, 0.22, [0], 0.015);
      resonance(0, 1.98, 110, 0.13, [0.16, -0.16, 0], 1.12, 0.73);
      resonance(0.18, 1.82, 219, 0.094, [-0.72, 0.34, 0], 0.94, 0.58);
      resonance(1.22, 0.78, 147, 0.205, [0.1, -0.36], 0.009, 0.44);
      strike(0, 0.39, [-0.25, 0.53]);
      strike(1.22, 0.56, [0.5, -0.19]);
      break;
    case 'style':
      brush(0, 0.355, [1710, 680, 2030], 0.43, [0.65, -0.48, 0.1], 0.025);
      resonance(0, 0.24, 253, 0.24, [-0.48, 0.4]);
      resonance(0.093, 0.31, 186, 0.246, [0.56, -0.25]);
      strike(0, 0.45, [0.65, -0.48]);
      strike(0.093, 0.42, [-0.48, 0.1]);
      break;
    case 'on':
      brush(0, 0.42, [720, 1580, 880], 0.28, [-0.46, 0.46], 0.11);
      resonance(0, 0.42, 220, 0.23, [-0.16, 0], 0.008);
      resonance(0, 0.32, 440, 0.103, [-0.38, 0.16], 0.004);
      resonance(0.146, 0.49, 147, 0.26, [0.12, 0], 0.009, 0.43);
      resonance(0.15, 0.47, 587, 0.106, [0.35, 0], 0.006);
      strike(0, 0.41, [-0.22, 0.12]);
      strike(0.146, 0.48, [0.47, -0.22]);
      break;
  }
  return () => {
    const now = context.currentTime;
    for (const [source, { start, end, volume }] of voices) {
      if (end <= now) continue;
      if (start > now) {
        source.stop(now);
      } else {
        const cutoff = Math.min(end, now + .008);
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
    voices.clear();
  };
}
