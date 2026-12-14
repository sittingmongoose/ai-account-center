import { seating, prepareSpace } from './score-space.js';
import { instrument, sampleNote } from './orchestra.js';
import { sampleRate } from './sound-bank.js';
import { scenes } from './score-scenes.js';

const phrasing = 6;

export function barSeconds(kind) {
  return (Object.hasOwn(scenes, kind) ? scenes[kind] : scenes.skyline).period;
}

const cello = { partials: [1, 0.54, 0.32, -0.14, 0.115, 0.055, -0.036, 0.027] };
const viola = { partials: [1, 0.42, -0.24, 0.16, 0.08, -0.07, 0.038, 0.021], attack: 0.22, vibrato: 5.4 };
const flute = { partials: [1, 0.22, 0.073, -0.021, 0.018], attack: 0.13, vibrato: 4.8, breath: 1 };
const players = {
  cello, viola, flute,
  clarinet: { partials: [1, 0.07, 0.36, -0.05, 0.11, 0.013, -0.044], attack: 0.15, vibrato: 2.6, breath: 1 },
  horn: { partials: [1, 0.61, 0.26, 0.12, -0.062, 0.021], attack: 0.27, vibrato: 2, breath: 1 },
  felt: { partials: [1, 0.4, 0.15, -0.042, 0.052, 0.022], attack: 0.037, decay: 3.55, overtone: 3.012 },
  harp: { partials: [1, 0.32, -0.16, 0.058, 0.017], attack: 0.023, decay: 3.15, overtone: 2.005 },
  zither: { partials: [1, 0.55, 0.08, -0.22, 0.106, 0.045, -0.06], attack: 0.018, decay: 2.55, overtone: 4.026 },
  pizzicato: { partials: [1, 0.57, -0.21, 0.12, 0.054], attack: 0.032, decay: 1.36, overtone: 2.02 },
  marimba: { partials: [1, 0.08, 0, 0.18, 0.025], attack: 0.021, decay: 1.96, overtone: 3.97 },
};

const sections = new Map(Object.entries(players).map(([name, player]) => [player, name]));
const waves = new WeakMap();

function timbre(context, player) {
  if (!waves.has(context)) waves.set(context, new Map());
  const bank = waves.get(context);
  if (!bank.has(player)) {
    bank.set(player, context.createPeriodicWave(
      new Float32Array(player.partials.length + 1), Float32Array.of(0, ...player.partials),
      { disableNormalization: true },
    ));
  }
  return bank.get(player);
}

const sampled = (context, hz) => !!context.createBufferSource && hz < 1150;

const entries = new WeakMap();

function entry(buffer, loopStart) {
  if (entries.has(buffer)) return entries.get(buffer);
  const data = buffer.getChannelData(0), step = sampleRate / 50;
  const bands = Math.floor(data.length / step);
  const energy = new Float64Array(bands + 1);
  for (let i = 0; i < bands; i++) {
    let sum = 0;
    for (let j = i * step; j < (i + 1) * step; j++) sum += data[j] * data[j];
    energy[i+1] = energy[i] + sum;
  }
  const level = (a, b) => Math.sqrt((energy[b] - energy[a]) / (b - a));
  const goal = level(Math.round(loopStart * 50), bands);
  let best = 0, error = Infinity;
  for (let i = 5; i + 20 < bands; i++) {
    const at = level(i, i + 5);
    const cost = Math.abs(at - goal) + Math.abs(level(i + 5, i + 20) - at);
    if (cost < error) {
      best = i / 50;
      error = cost;
    }
  }
  entries.set(buffer, best);
  return best;
}

function voice(context, destination, player, start, hz, pan, level, envelope, tuning, held, smpScale = 1, skip = 0, tone = 0) {
  const recorded = sampled(context, hz);
  const source = recorded ? instrument(context, sections.get(player), hz, tone) : context.createOscillator();
  const volume = context.createGain();
  const stereo = context.createStereoPanner();
  const end = start + envelope.at(-1)[0];
  if (recorded) {
    const solo = !held;
    const pluck = player === players.pizzicato || player === players.harp || player === players.zither;
    const mult = solo ? (pluck ? 1.3 : player.decay ? 1.62 : 1.28) : (player === cello ? .58 : player === players.horn ? .62 : .76);
    level = Math.min(pluck ? .132 : .172, level * smpScale * mult);
    if (player.decay) {
      const span = envelope.at(-1)[0];
      const hold = span < .75 ? .42 : span < 1.5 ? .62 : .84;
      envelope = [[.008 + .012 * (tone < 0) - .003 * (tone > 0), 1], [.22 * span, hold], [.58 * span, hold * .52], [span, 0]];
    }
  } else {
    level = Math.min(.088, level);
    source.setPeriodicWave(timbre(context, player));
    source.frequency.value = hz;
  }
  if (tuning instanceof Float32Array) {
    source.detune.setValueCurveAtTime(tuning, start, end - start);
  } else {
    source.detune.setValueAtTime(tuning, start);
    source.detune.linearRampToValueAtTime(-0.35 * tuning, player.decay ? start + 0.16 : end);
  }
  stereo.pan.setValueAtTime(pan, start);
  volume.gain.value = 0;
  volume.gain.setValueAtTime(0, start);
  for (const [offset, amplitude] of envelope) {
    volume.gain.linearRampToValueAtTime(level * amplitude, start + offset);
  }
  source.connect(volume).connect(stereo).connect(destination);
  source.onended = () => {
    source.disconnect();
    volume.disconnect();
    stereo.disconnect();
  };
  source.start(start, recorded && skip && source.loop ? entry(source.buffer, source.loopStart) : 0);
  source.stop(end);
  return source;
}

const frequency = midi => 440 * 2 ** ((midi - 69) / 12);
const clamp = (x, lo, hi) => Math.min(hi, Math.max(lo, x));
const cycles = [[1, 1, 1], [.97, .93, 1.22], [1.03, 1.07, .84], [.94, .89, 1.3]];
const worlds = {
  skyline: [.88, 1.1, 1.08, 0, 8, 12, 1.14, 1.08],
  columns: [.6, .72, 1.18, 1, 11, 15, 1.08, 1.2],
  ribbon: [.96, 1.18, 1.06, 0, 9, 12, 1.26, 1.12],
  ring: [.46, .66, 1.22, 1, 6, 13, 1.04, 1.2],
  stack: [.82, 1.16, 1.08, 0, 11, 14, 1.105, 1.16],
  deck: [1.08, .88, 1.1, 0, 9, 11, 1.34, 1.1],
  beams: [.52, .82, 1.12, 1, 11, 14, 1.16, 1.14],
  heat: [.92, 1.1, 1.12, 0, 6, 12, 1.14, 1.14],
};
const padBases = [.07, .056, .048, .036];
const envModes = [
  [.76, [[.4, .94], [.58, 1], [.79, .72]]],
  [.94, [[.3, 1], [.6, .78], [.82, .42]]],
  [.82, [[.3, 1], [.54, .66], [.78, .3]]],
];
const decayPts = [[.09, .76], [.29, .36], [.62, .1]];
const inflections = new Map();
const slurShapes = [[[.4, .9], [.8, 1]], [[.22, 1], [.6, .9]]];

function shapeEnv(t0, v0, dur, pts) {
  const out = [[t0, v0]];
  for (const [f, v] of pts) out.push([t0 = clamp(dur * f, t0 + .015, dur - .01), v]);
  return [...out, [dur, 0]];
}

function inflection(player, duration, style, depth) {
  const qd = Math.round(duration * 10), v = player.vibrato, key = v + '/' + qd + '/' + style + '/' + depth;
  if (inflections.has(key)) return inflections.get(key);
  const span = qd / 10, count = Math.round(span * 40), rate = (10 + 4.2 * v) * (.93 + .045 * depth), delay = .7 - .08 * v;
  const scoop = [-2, -8.8, -5.8, 2.8, -14, 11][style], amp = [.65, 1.18, 1.32, .85, .8, .8][style] * (.42 + .34 * depth) * v;
  const curve = Float32Array.from({ length: count + 1 }, (_, i) => {
    const t = span * i / count;
    const breath = clamp((t - delay * .42) / delay, 0, 1) * clamp((span - t) * 2.8, 0, 1);
    return scoop * Math.exp(-t * (style > 3 ? 16 : 9.5)) + breath * amp * Math.sin(rate * t * (.9 + .1 * Math.min(1, t)) + .45 * Math.sin(4.5 * t));
  });
  inflections.set(key, curve);
  return curve;
}

function fitEnv(pts, remaining, endA, rel) {
  const out = [];
  let prev = 0;
  const limit = remaining - .03;
  for (let i = 0; i < pts.length; i++) {
    const roomLeft = (pts.length - 1 - i) * .016;
    const t = clamp(pts[i][0], prev + .016, Math.max(prev + .016, limit - roomLeft));
    if (t < remaining - .008) {
      out.push([t, pts[i][1]]);
      prev = t;
    }
  }
  if (!out.some(([, v]) => v === 1)) {
    const mid = clamp(remaining * .5, .02, remaining - .02);
    out.length = 0;
    out.push([Math.max(.015, mid * .5), .55], [mid, 1]);
  }
  out.push([remaining, endA], [remaining + .44 * rel, endA * .56], [remaining + rel, 0]);
  return out;
}

function padPoints(shape, part, elapsed, prior, common, clear, climax, cad, isSparse, index, swell, remaining, recorded, pos) {
  const [style, dip, dipC, crestF, stag, cutD, cutS, cutDir] = shape;
  const order = cutDir < 0 ? 3 - part : cutDir === 0 ? Math.abs(part - 1.5) : part;
  const dipLvl = recorded ? dip : Math.max(.68, dip * 2.1);
  const sparseDip = isSparse ? (recorded ? .58 : .94) : 1;
  const d = clamp(dipLvl * sparseDip, .07, .82);

  if (clear) {
    const atk = clamp(.45 + .2 * swell + part * .18, .36, 2.4);
    const crest = clamp(3.05 + part * .22 - elapsed, Math.min(atk, remaining * .4) + .1, remaining - .08);
    const a = elapsed ? Math.min(atk, remaining * .35, .4) : atk;
    return fitEnv([[a * .45, .52], [a, .88], [crest, 1]], remaining, .62, 1.15);
  }

  let pts;
  if (prior && !elapsed) {
    const baseDelay = common ? cutD : cutD + cutS * (.45 + order * .55);
    const a0 = clamp(baseDelay, .05, 1.65);
    const crest = clamp(crestF * phrasing + order * stag * .5, a0 + .22, phrasing - .55);
    if (style === 1) {
      pts = [[a0, .78], [clamp(a0 + .32, a0 + .12, .65), 1], [1.45, d], [4.55, .58]];
    } else if (style === 2) {
      pts = [[a0, common ? .28 : d], [1.55 + order * .2, d * 1.25], [clamp(4.1 + order * .18, 2.5, 5.1), 1], [5.55, .44]];
    } else if (style === 3) {
      pts = [[a0, part < 2 ? .92 : d], [1.25, d], [clamp(4.45 + order * .15, 2.6, 5.2), 1], [5.65, .26]];
    } else if (style === 4) {
      pts = [[a0, common ? .32 : .16], [1.95 + order * .2, .48], [clamp(3.65 + order * .16, 2.2, 4.9), 1], [5.45, .42]];
    } else if (style === 5) {
      pts = [[a0, d * .8], [1.65 + order * .12, d * .9], [2.85 + order * .12, 1], [4.25, d], [5.5, d]];
    } else if (style === 6) {
      pts = [[a0, .9], [clamp(a0 + .22, a0 + .1, .48), 1], [1.15, d], [4.85, .36]];
    } else if (style === 7) {
      pts = [[a0, common ? .3 : d], [1.45 + order * .16, d * 1.2], [3.25 + order * .15, 1], [5.05, d]];
    } else {
      pts = [[a0, .26], [1.45 + order * .18, .72], [crest, 1], [4.95, d]];
    }
  } else {
    const shift = order * stag;
    const raw = [];
    if (pos === 1 && style !== 5) {
      raw.push([.22 + shift * .5, d * 1.1], [1.65 + shift * .4, d], [4.55 + shift * .2, 1], [5.65, recorded ? .78 : .86]);
    } else if (pos === 2 && style !== 5) {
      raw.push([.16 + shift * .4, .76], [1.05 + shift * .4, 1], [3.25 + shift * .2, d], [5.35, recorded ? .42 : .76]);
    } else {
      const pShift = pos === 3 ? -.75 : 0;
      const pLift = pos === 3 ? .78 : 1;
      if (style === 0) {
        raw.push([.3 + shift, .44 * pLift], [clamp(1.4 + shift + pShift * .4, .75, 2.2), .84], [clamp(2.7 + shift * .45 + pShift, 1.5, 3.8), 1], [pos === 3 ? 4.15 : 5.05, d]);
      } else if (style === 1) {
        raw.push([.16 + shift * .5, .42 * pLift], [clamp(1.25 + shift + pShift * .4, .6, 2.2), .66], [clamp(2.85 + shift * .35 + pShift, 1.5, 3.9), 1], [pos === 3 ? 4.1 : 4.9, d]);
      } else if (style === 2) {
        raw.push([.22 + shift, d], [clamp(1.55 + shift + pShift * .4, .8, 2.4), .48], [clamp(3.65 + shift * .25 + pShift * .7, 2.1, 4.4), 1], [5.35, recorded ? .42 : .78]);
      } else if (style === 3) {
        raw.push([.14 + shift * .4, part < 2 ? .84 : (recorded ? .24 : .64)], [clamp(1.95 + shift * .3, 1.1, 2.7), d], [clamp(4.15 + shift * .2 + pShift * .5, 2.7, 4.6), 1], [5.45, recorded ? .24 : .74]);
      } else if (style === 4) {
        raw.push([.24 + shift, recorded ? d : .58], [clamp(1.7 + shift * .5 + pShift * .4, .85, 2.5), recorded ? .44 : .68], [clamp(3.45 + shift * .3 + pShift * .6, 2.0, 4.3), 1], [pos === 3 ? 4.45 : 5.3, recorded ? .3 : .8]);
      } else if (style === 5) {
        const kShift = [0, .9, -.65, -.85][pos];
        raw.push([.3 + shift, d], [clamp(1.15 + shift * .45 + kShift * .3, .65, 2.1), recorded ? .36 : .72], [clamp(2.4 + shift * .3 + kShift, 1.3, 4.1), 1], [clamp(4.0 + kShift * .5, 2.9, 5.1), d], [5.5, d * 1.1]);
      } else if (style === 6) {
        raw.push([.14 + shift * .4, .78], [clamp(1.15 + shift * .45 + pShift * .35, .55, 2.0), 1], [3.55, d], [5.3, recorded ? .4 : .76]);
      } else {
        raw.push([.3 + shift, d], [clamp(1.5 + shift * .45 + pShift * .4, .8, 2.3), recorded ? .44 : .72], [clamp(3.1 + shift * .3 + pShift * .65, 1.75, 4.2), 1], [pos === 3 ? 4.3 : 5.0, d]);
      }
    }
    if (!index && !elapsed) raw[0][0] = Math.max(.08, raw[0][0] * .75);
    if (!recorded) {
      for (const p of raw) if (p[1] < 1) p[1] = Math.max(.72, p[1]);
    } else if (climax) {
      for (const p of raw) if (p[1] < 1) p[1] = Math.min(.92, p[1] + .08);
    } else if (cad) {
      for (const p of raw) if (p[1] < 1) p[1] *= .86;
    }
    pts = [];
    let hasPeak = false;
    for (const [t, v] of raw) {
      const nt = t - elapsed;
      if (nt >= .025 && nt <= remaining - .06) {
        pts.push([nt, v]);
        if (v === 1) hasPeak = true;
      }
    }
    if (!hasPeak) {
      const crest = clamp(crestF * phrasing - elapsed, Math.min(.18, remaining * .35), remaining - .06);
      pts.push([crest, 1]);
      pts.sort((a, b) => a[0] - b[0]);
    }
    if (pts.length === 1) pts.unshift([Math.max(.015, pts[0][0] * .45), .52]);
  }

  const endA = recorded ? clamp((pts.at(-1)[1] + .16) * .64, .12, .86) : .84;
  return { pts, endA };
}

export function* prepareOpening(context, kind, index = 0) {
  if (!Object.hasOwn(scenes, kind)) return;
  yield* prepareSpace(context, kind);
  const notes = [];
  arrange(context, null, 0, index, kind, (...a) => {
    if (sampled(context, a[4])) notes.push([sections.get(a[2]), a[4], a[11], a[12]]);
  });
  for (const [part, hz, connected, tone] of notes) {
    yield;
    const {buffer, take} = sampleNote(context, part, hz, tone);
    if (connected && take[1]) entry(buffer, take[1] / sampleRate);
  }
}

export function scorePosition(origin, ready, kind) {
  const duration = barSeconds(kind);
  const index = Math.max(0, Math.floor((ready - origin + .36) / duration));
  const beat = origin + index * duration;
  return { index, when: Math.max(beat, ready), elapsed: Math.max(0, ready - beat) };
}

export function scoreClock(previous, kind, ready) {
  if (!previous) return { origin: ready, kind };
  if (previous.kind === kind) return previous;
  const { index, when, elapsed } = scorePosition(previous.origin, ready, previous.kind);
  const phase = index + elapsed / barSeconds(previous.kind);
  return { origin: when - phase * barSeconds(kind), kind };
}

export function scoreBar(context, destination, when, index, kind = 'skyline', elapsed = 0, from) {
  const queued = [];
  arrange(context, destination, when, index, kind, (...args) => {
    queued.push([args[3], voice(...args)]);
  }, elapsed, from);
  return now => {
    for (const [start, source] of queued) if (start > now) source.stop(now);
  };
}

function arrange(context, destination, when, index, kind, play, elapsed = 0, from) {
  const key = Object.hasOwn(scenes, kind) ? kind : 'skyline';
  const duration = barSeconds(key), scale = duration / phrasing;
  const scene = scenes[key], [rub0, leg, ctr, drive, hiBar, loBar, oscNorm, repBoost] = worlds[key];
  const len = scene.bars.length, bar = index % len, cIdx = Math.floor(index / len) % 4;
  const [chord, melody, reply] = scene.bars[bar], [nextChord] = scene.bars[(bar + 1) % len];
  const mark = bar === hiBar ? .14 : bar === loBar ? -.14 : 0;
  const clear = bar === 7, climax = bar >= 8 && bar <= 11, isSparse = scene.sparse.includes(bar);
  const cad = bar === 3 || bar === 11 || bar === 15 || bar === loBar;
  const variation = (bar % 2 === 1 || bar === 6) !== (cIdx % 2 === 1 && bar !== 0);
  const exchange = cIdx === 2 ? (bar === 10 || bar === 11) : cIdx === 3 ? (bar === 4 || bar === 5) : (bar >= 4 && bar < 7);
  const [cPad, cSolo, cRub] = cycles[cIdx];
  const arcVal = scene.arc[bar];
  const recorded = !!context?.createBufferSource;
  const padBase = recorded
    ? (.96 + (arcVal - 1) * .36 + (clear ? .08 : mark * .16)) * (index ? cPad : 1)
    : (.98 + (arcVal - 1) * .16 + (clear ? .06 : mark * .06)) * (index ? cPad : 1);
  const soloLvl = (arcVal + mark) * (index ? cSolo : 1);
  const chamb = (cIdx === 1 && (bar === 2 || bar === 3 || bar === 12 || bar === 13)) || (cIdx === 2 && bar >= 4 && bar < 7);
  const seats = seating(key);
  const prior = Object.hasOwn(scenes, from) && scenes[from].bars[(bar + len - (elapsed < .025 ? 1 : 0)) % len][0];
  const [w0, w1, w2, w3, smpPad, smpSolo] = scene.mix;
  const weights = [w0, w1, w2, w3];
  const detunes = [.8, -2.6, 3.0, -1.9];
  const canShimmer = melody.length + reply.length < 8;

  function sustain(part, player, base, pan, cents, inner) {
    const diff = Math.abs(nextChord[part] - chord[part]);
    const rel = clear ? 1.15 : bar === 15 ? 1.9 : !diff ? 1.88 : diff === 1 ? 1.24 : 1.68;
    const remaining = (duration - elapsed) / scale;
    const common = prior && prior.some(note => (note - chord[part]) % 12 === 0);
    let env;
    if (clear) {
      env = padPoints(scene.padShape, part, elapsed / scale, prior, common, true, climax, cad, isSparse, index, scene.swell, remaining, recorded, bar & 3);
    } else {
      const shaped = padPoints(scene.padShape, part, elapsed / scale, prior, common, false, climax, cad, isSparse, index, scene.swell, remaining, recorded, bar & 3);
      const endA = clamp(bar === 15 ? Math.max(.7, shaped.endA) : !diff ? Math.min(.88, shaped.endA + .1) : diff === 1 ? shaped.endA * .88 : shaped.endA, .12, .88);
      env = fitEnv(shaped.pts, remaining, endA, rel);
    }
    for (const point of env) point[0] += Math.min(remaining, point[0]) * (scale - 1);
    const wt = inner ? 1.15
      : (isSparse && recorded && (part === 2 || part === 3) ? .46 : 1)
      * (part === 3 && (isSparse || cIdx === 3) ? .84 : part === 3 && cIdx === 2 ? 1.08 : 1)
      * (!part && (climax || cIdx === 3) ? 1.08 : 1);
    const partW = inner ? (recorded ? .82 : oscNorm) : (recorded ? weights[part] : (.64 + .36 * weights[part]) * oscNorm);
    const lvl = clamp(base * padBase * wt * partW, .014, recorded ? .098 : .086);
    play(context, destination, player, when, frequency(chord[part]), pan, lvl, env, cents + .9 * Math.sin(index + part), true, smpPad, (prior || scene.bars[(bar + len - 1) % len][0])[part] === chord[part] && (index || prior));
  }

  for (let p = 0; p < 4; p++) {
    sustain(p, players[scene.choir[p]], padBases[p], seats[p], detunes[p]);
  }
  if (clear) sustain(2, players[scene.choir[1]], .031, seats[1] * .57, -5.8, 1);

  const rub = rub0 * cRub, unit = duration / 24;
  function beats(notes, player, mel, leadT) {
    const n = notes.length;
    const a = mel ? scene.beats : scene.replies, b = mel ? scene.variation : scene.response;
    const pri = variation ? b : a, alt = variation ? a : b, hi = Math.max(...notes);
    const arp = player.decay && n >= 3 && notes[0] < notes[1] && notes[1] < notes[2];
    const times = [];
    for (let i = 0; i < n; i++) {
      let s = pri[i] ?? (pri.at(-1) + (i - pri.length + 1) * 2.5);
      if (bar && cIdx >= 2) {
        const as = alt[i] ?? s;
        s += (as - s) * (cIdx === 2 ? .42 : .24);
      }
      const step = i ? notes[i] - notes[i - 1] : 0, last = i === n - 1;
      let dt = (step >= 4 ? (drive && climax || cIdx === 2 ? .018 : .044) : 0)
        + (notes[i] === hi && i ? .026 : 0) + (arp ? (i - 1) * .036 - (i === 1 ? .028 : 0) : 0)
        + (last && (cad || step < 0) ? (cad ? .085 : .045) : step < 0 && i > 1 ? .02 : 0) + (climax && !i && mel ? -.028 : 0);
      if (!bar && !i) dt = mel ? (cIdx === 2 ? -.022 : !cIdx ? -.016 : .016) / rub : cIdx ? (cIdx === 2 ? -.022 : .036) : 0;
      let t = s * unit + dt * rub;
      if (bar === 15 && key === 'ring' && !mel) t = (i ? 4.21 : 3.02) * scale + dt * rub;
      if (!mel && leadT) for (const m of leadT) if (Math.abs(t - m) < .085) t = m + .095 <= duration - .55 ? m + .095 : Math.max(.06, m - .095);
      const mn = i ? times[i - 1] + .16 : .06, cap = duration - .36 - (n - 1 - i) * .16;
      const mx = !bar && mel ? (!i ? .495 : Math.min(4.98, cap)) : cap;
      if (!bar && !mel && !i && leadT?.length >= 3) t = Math.min(t, leadT[2] - .18);
      times.push(clamp(t, mn, Math.max(mn, mx)));
    }
    return times;
  }

  function line(notes, player, mel, base, basePan, times, other) {
    const n = notes.length, lo = Math.min(...notes), hi = Math.max(...notes), sp = Math.max(1, hi - lo);
    const gaps = times.map((t, i) => i && t - times[i - 1]), widest = gaps.indexOf(Math.max(...gaps));
    const breath = i => player.breath && i === widest && gaps[i] > 1.1 && times[n - 1] - times[0] > 3;
    const slur = notes.map((note, i) => recorded && i && !player.decay && !breath(i) && Math.abs(note - notes[i - 1]) <= 3 && note !== notes[i - 1]
      && gaps[i] < 2 && !(climax && note === hi));
    const joined = notes.map((note, i) => recorded && i && note - notes[i - 1] < 4 && !breath(i));

    const role = mel ? (exchange ? 1.16 : chamb ? .92 : 1) : (exchange ? .8 : chamb ? 1.2 : 1) * (mel ? 1 : (recorded ? repBoost : 1));
    const sgn = Math.sign(basePan);
    for (let i = 0; i < n; i++) {
      const offset = times[i];
      if (offset < elapsed) continue;
      const note = notes[i], start = when + (offset - elapsed), hz = frequency(note);
      const room = duration + 1.85 - offset;
      const step = i ? note - notes[i - 1] : 0, nxt = i + 1 < n ? notes[i + 1] - note : 0;
      const pos = (note - lo) / sp, apex = note === hi && n > 1, last = i === n - 1;
      let c = n === 1 ? 1.06 + (climax ? .1 : 0)
        : .76 + .28 * pos + (step >= 4 && nxt <= 0 ? .16 : step > 0 ? .08 : 0) + (apex ? (climax ? .16 : .09) : 0) + (last && step < 0 ? -.15 : 0);
      if (!i && n === 4 && nxt >= 5) c = Math.min(c, .86);
      const tone = recorded && (apex && (climax || step >= 4) ? 1 : c < .84 || last && cad ? -1 : 0);
      const heard = climax ? 1 + .07 * (recorded && !player.decay) : other.some(m => offset - m > -.05 && offset - m < .35) ? .9 : 1;
      const gain = clamp(base * role * (1 + (c - 1) * ctr) * soloLvl * heard * (player.decay ? .88 : 1), player.decay ? .017 : .019, player.decay ? .066 : .082);
      const pan = sgn * clamp(Math.abs(basePan) + sgn * (pos - .5) * (player.decay ? .13 : .03), .05, .96);

      if (player.decay) {
        const gap = last ? 3.2 : times[i + 1] - offset, ring = last || apex || n === 1;
        const crisp = key === 'beams' || key === 'columns' || key === 'ring';
        const duration = Math.min(room, ring ? player.decay * (.98 + .08 * leg) : clamp(gap * (crisp ? .72 + .3 * leg : .98 + .44 * leg), crisp ? .38 : .58, player.decay));
        const cents = player === players.zither ? (apex || step >= 4 ? 17.5 : 9.5) : (apex ? 5.8 : 2.8);
        play(context, destination, player, start, hz, pan, gain * 1.32, shapeEnv(player.attack, 1, duration, decayPts), cents, false, smpSolo, 0, tone);
        if (i === 1 && canShimmer && (!bar || bar === 8)) {
          play(context, destination, flute, start, hz * player.overtone, pan * .52,
            Math.min(.013, gain * .21), [[.014, 1], [.12, .45], [.33, .13], [bar ? .84 : .72, 0]], 3, false, 1);
        }
      } else {
        const gap = last ? (cad ? 3.1 : 2.65) : times[i + 1] - offset, carry = slur[i + 1];
        const duration = clamp(carry ? gap + .11 : !last && nxt >= 4 ? gap - .05 * rub0 : !last && breath(i + 1) ? gap - .12 : gap + (last ? .18 : .1 + .2 * leg), .42, room);
        const mode = drive && (step >= 4 || climax) ? 1 : last && (step < 0 || cad) ? 2 : 0;
        const atk = slur[i] ? .04 : joined[i] ? .09 : clamp(player.attack * (mode === 1 ? .76 : mode === 2 ? 1.12 : 1), .018, duration * .28);
        const [a0, pts] = carry ? [.9, [...slurShapes[+(nxt < 0)], [1 - .09 / duration, .96]]] : envModes[mode];
        const style = slur[i] ? 4 + (step < 0) : duration < .75 ? 0 : step >= 4 ? 1 : (apex || climax) ? 2 : step < 0 ? 3 : 0;
        const env = shapeEnv(atk, slur[i] ? .9 : joined[i] ? .72 : a0, duration, pts), crest = env.find(p => p[1] === 1)?.[0] ?? 0;
        if (!climax) for (const m of other) {
          const r = m - offset;
          if ((r > crest + .05 || r < crest - .75) && r > atk + .3 && r < duration - .85) {
            const at = x => { const k = env.findIndex(p => p[0] > x); return env[k - 1][1] + (env[k][1] - env[k - 1][1]) * (x - env[k - 1][0]) / (env[k][0] - env[k - 1][0]); };
            const dip = [[r, at(r)], [r + .25, at(r + .25) * .74], [r + .7, at(r + .7)]];
            for (const p of env) if (p[0] > r && p[0] < r + .7) p[1] *= p[0] < r + .25 ? 1 - 1.04 * (p[0] - r) : .74 + .26 * (p[0] - r - .25) / .45;
            env.push(...dip.filter(([t]) => !env.some(p => Math.abs(p[0] - t) < .01)));
            env.sort((a, b) => a[0] - b[0]);
          }
        }
        play(context, destination, player, start, hz, pan, gain, env, inflection(player, duration, style, clamp(Math.round((c - .72) * 6), 0, 3)), false, smpSolo, joined[i], tone);
      }
    }
  }

  const lead = players[exchange ? scene.answer : scene.lead], answer = players[exchange ? scene.lead : scene.answer];
  const called = beats(melody, lead, 1), answered = beats(reply, answer, 0, called);
  line(melody, lead, 1, .047, seats[exchange ? 5 : 4], called, answered);
  line(reply, answer, 0, .032, seats[exchange ? 4 : 5], answered, called);
}
