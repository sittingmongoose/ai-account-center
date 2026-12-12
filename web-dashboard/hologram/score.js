import { instrument } from './orchestra.js';
import { scenes } from './score-scenes.js';

export const barSeconds = 6;

const cello = { partials: [1, 0.54, 0.32, -0.14, 0.115, 0.055, -0.036, 0.027] };
const viola = { partials: [1, 0.42, -0.24, 0.16, 0.08, -0.07, 0.038, 0.021], attack: 0.22, vibrato: 5.4 };
const flute = { partials: [1, 0.22, 0.073, -0.021, 0.018], attack: 0.13, vibrato: 4.8 };
const players = {
  viola, flute,
  clarinet: { partials: [1, 0.07, 0.36, -0.05, 0.11, 0.013, -0.044], attack: 0.15, vibrato: 2.6 },
  horn: { partials: [1, 0.61, 0.26, 0.12, -0.062, 0.021], attack: 0.27, vibrato: 2 },
  felt: { partials: [1, 0.4, 0.15, -0.042, 0.052, 0.022], attack: 0.037, decay: 3.55, overtone: 3.012 },
  harp: { partials: [1, 0.32, -0.16, 0.058, 0.017], attack: 0.023, decay: 3.15, overtone: 2.005 },
  zither: { partials: [1, 0.55, 0.08, -0.22, 0.106, 0.045, -0.06], attack: 0.018, decay: 2.55, overtone: 4.026 },
  pizzicato: { partials: [1, 0.57, -0.21, 0.12, 0.054], attack: 0.032, decay: 1.36, overtone: 2.02 },
  marimba: { partials: [1, 0.08, 0, 0.18, 0.025], attack: 0.021, decay: 1.96, overtone: 3.97 },
};

const sections = new Map(Object.entries({ cello, ...players }).map(([name, player]) => [player, name]));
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

function voice(context, destination, player, start, hz, pan, level, envelope, tuning) {
  const recorded = !!context.createBufferSource && hz < 1150;
  const source = recorded ? instrument(context, sections.get(player), hz) : context.createOscillator();
  const volume = context.createGain();
  const stereo = context.createStereoPanner();
  const end = start + envelope.at(-1)[0];
  if (recorded) {
    const solo = envelope.at(-1)[0] <= barSeconds;
    level *= solo ? (player.decay ? 1.64 : 1.31) : (player === cello ? .61 : .79);
    if (player.decay) {
      const span = envelope.at(-1)[0];
      envelope = [[.008, 1], [.28 * span, .89], [.62 * span, .56], [span, 0]];
    }
  } else {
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
  source.start(start);
  source.stop(end);
}

const frequency = midi => 440 * 2 ** ((midi - 69) / 12);
const dynamics = [0.96, 0.94, 0.9, 0.93, 0.99, 1, 1.04, 0.95, 1.03, 1.08, 1.06, 1.02, 0.94, 0.97, 0.95, 0.91];
const accents = [0.87, 1, 0.81, 0.72];
const inflections = new Map();

function inflection(player, duration) {
  const count = Math.round(duration * 40);
  const key = player.vibrato + '/' + duration;
  if (inflections.has(key)) return inflections.get(key);
  const curve = Float32Array.from({ length: count + 1 }, (_, i) => {
    const t = duration * i / count;
    const breath = Math.min(1, t * 1.8, (duration - t) * 3);
    return -9 * Math.exp(-t * 12) + breath * player.vibrato * Math.sin(31 * t + 0.5 * Math.sin(5 * t));
  });
  inflections.set(key, curve);
  return curve;
}

export function scoreBar(context, destination, when, index, kind = 'skyline') {
  const scene = Object.hasOwn(scenes, kind) ? scenes[kind] : scenes.skyline;
  const bar = index % scene.bars.length;
  const [chord, melody, reply] = scene.bars[bar];
  const [nextChord] = scene.bars[(bar + 1) % scene.bars.length];
  const expression = dynamics[bar];
  const balance = index === 0 ? 1 : 1 + (scene.swell - 1.6) * 0.078;
  const variation = bar % 2 === 1 || bar === 6;
  const exchange = bar >= 4 && bar < 7;
  const lead = players[exchange ? scene.answer : scene.lead];
  const answer = players[exchange ? scene.lead : scene.answer];

  function sustain(part, player, level, pan, cents) {
    const attack = (index === 0 ? 0.59 : scene.swell) + part * 0.115;
    const peak = 3.85 + 0.63 * Math.sin(index + part * 1.7);
    const release = Math.abs(nextChord[part] - chord[part]) === 1 ? 1.36 : 1.94;
    voice(context, destination, player, when, frequency(chord[part]), pan, level * expression * balance, [
      [attack * 0.5, 0.58], [attack, 0.9], [peak, 1],
      [barSeconds, 0.86], [barSeconds + 0.44 * release, 0.56], [barSeconds + release, 0],
    ], cents + 0.9 * Math.sin(index + part));
  }

  sustain(0, cello, 0.074, 0.03, 0.7);
  sustain(1, viola, 0.058, -0.33, -2.7);
  sustain(2, players[scene.harmony], 0.048, 0.42, 3.1);
  sustain(3, flute, 0.034, -0.51, -1.8);
  if (melody.length + reply.length < 4) sustain(2, viola, 0.029, -0.21, -5.8);

  function line(notes, beats, player, level, pan) {
    for (let i = 0; i < notes.length; i++) {
      const offset = beats[i] * barSeconds / 24;
      const start = when + offset;
      const hz = frequency(notes[i]);
      const room = barSeconds + 1.85 - offset;
      const gain = level * accents[i] * expression;
      if (player.decay) {
        const duration = Math.min(room, player.decay);
        voice(context, destination, player, start, hz, pan, gain * 1.32, [
          [player.attack, 1], [duration * 0.084, 0.78], [duration * 0.29, 0.38],
          [duration * 0.61, 0.11], [duration, 0],
        ], player === players.zither ? 14 : 4);
        if (i === 1 && (bar === 0 || bar === 8)) {
          voice(context, destination, flute, start, hz * player.overtone, pan * 0.52, gain * 0.21,
            [[0.014, 1], [0.12, 0.45], [0.33, 0.13], [0.72, 0]], 3);
        }
      } else {
        const length = i + 1 < notes.length ? (beats[i + 1] - beats[i]) * barSeconds / 24 : 2.8;
        const duration = Math.min(room, length + 0.28);
        voice(context, destination, player, start, hz, pan, gain, [
          [player.attack, 0.85], [duration * 0.47, 1], [duration * 0.74, 0.77], [duration, 0],
        ], inflection(player, duration));
      }
    }
  }

  line(melody, variation ? scene.variation : scene.beats, lead, 0.046, exchange ? 0.29 : -0.12);
  line(reply, variation ? scene.response : scene.replies, answer, 0.031, exchange ? -0.12 : 0.29);
}
