import { orchestra, sampleRate } from './sound-bank.js';

const steps = [
  7,8,9,10,11,12,13,14,16,17,19,21,23,25,28,31,34,37,41,45,50,55,60,66,73,80,
  88,97,107,118,130,143,157,173,190,209,230,253,279,307,337,371,408,449,494,
  544,598,658,724,796,876,963,1060,1166,1282,1411,1552,1707,1878,2066,2272,
  2499,2749,3024,3327,3660,4026,4428,4871,5358,5894,6484,7132,7845,8630,9493,
  10442,11487,12635,13899,15289,16818,18500,20350,22385,24623,27086,29794,32767,
];
const jump = [-1,-1,-1,-1,2,4,6,8];
const buffers = new WeakMap();
const difference = new Int32Array(steps.length * 16);
const following = new Uint16Array(steps.length * 16);
for (let address = 0; address < difference.length; address++) {
  const index = address >> 4, step = steps[index];
  const amount = (step >> 3) + (address & 4 ? step : 0) + (address & 2 ? step >> 1 : 0) + (address & 1 ? step >> 2 : 0);
  difference[address] = address & 8 ? -amount : amount;
  following[address] = Math.min(88, Math.max(0, index + jump[address & 7])) << 4;
}

const resonances = {
  felt: [[1.002, .39, .31, .011], [2.006, .28, .14, .006], [7.04, .24, .052, .002], [12.31, .12, .015, .001]],
  horn: [[1.997, .29, .36, .054], [3, .23, .35, .086], [4.013, .21, .28, .047], [5.02, .14, .17, .038], [7, .13, .13, .035]],
  flute: [[1, .41, .46, .003], [2.754, .21, .16, .002], [5.401, .17, .083, .003], [8.93, .05, .032, .001]],
  viola: [[.5007, .29, .41, .049], [1, .24, .28, .013], [1.683, .14, .18, .005], [2.735, .13, .15, .003], [4.61, .1, .067, .002]],
  harp: [[1, .27, .36, .066], [2.002, .13, .33, .082], [3, .25, .22, .048], [4.997, .09, .12, .018]],
  zither: [[1.0007, .59, .22, .004], [2.008, .33, .19, .002], [3.013, .33, .17, .008], [5.029, .15, .044, .004], [7.086, .13, .042, .004]],
  marimba: [[1.003, .36, .29, .009], [2, .4, .25, .021], [3.005, .25, .19, .034], [4.731, .19, .084, .005]],
  clarinet: [[.991, .24, .36, .058], [1.006, .18, .42, .044], [2, .26, .33, .092], [3.013, .21, .29, .028], [5, .14, .26, .044]],
};

function soundboard(signal, name, midi) {
  const modes = resonances[name];
  if (!modes) return;
  const hz = 440 * 2 ** ((midi - 69) / 12);
  const end = Math.round(.78 * sampleRate);
  for (const [ratio, level, decay, attack] of modes) {
    const phase = 2 * Math.PI * ratio * hz / sampleRate;
    if (phase >= 2.5) continue;
    const r = Math.exp(-1 / (decay * sampleRate));
    const b = 2 * r * Math.cos(phase), c = r * r;
    const rise = Math.exp(-1 / (attack * sampleRate));
    let x = 0, y = -Math.sin(phase) * level / r, fade = 1;
    for (let i = 0; i < end; i++) {
      signal[i] += x * (1 - fade) * Math.min(1, (end-i) / 4200);
      const next = b*x - c*y;
      y = x;
      x = next;
      fade *= rise;
    }
  }
}

function recording(context, take, name) {
  let cache = buffers.get(context);
  if (!cache) buffers.set(context, cache = new Map());
  if (cache.has(take)) return cache.get(take);
  const [,, level, encoded] = take;
  const stream = Uint8Array.fromBase64 ? Uint8Array.fromBase64(encoded) : Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
  const buffer = context.createBuffer(1, stream.length * 2, sampleRate);
  const signal = buffer.getChannelData(0);
  const weight = level / 32768;
  let state = 0, value = 0;
  for (let i = 0; i < stream.length; i++) {
    const pair = stream[i];
    const first = state | (pair & 15);
    value = Math.max(-32768, Math.min(32767, value + difference[first]));
    signal[i*2] = value * weight;
    const second = following[first] | (pair >> 4);
    value = Math.max(-32768, Math.min(32767, value + difference[second]));
    signal[i*2+1] = value * weight;
    state = following[second];
  }
  soundboard(signal, name, take[0]);
  cache.set(take, buffer);
  return buffer;
}

function nearest(name, pitch) {
  return orchestra[name].reduce((a,b) => Math.abs(pitch - a[0]) < Math.abs(pitch - b[0]) ? a : b);
}

export function sampleNote(context, name, hz, tone = 0) {
  const pitch = 69 + 12 * Math.log2(hz / 440);
  const shade = nearest(name, pitch - tone * 3.5);
  const take = tone && Math.abs(shade[0] - pitch) >= 5 ? nearest(name,pitch) : shade;
  return { buffer: recording(context, take, name), take, pitch };
}

export function instrument(context, name, hz, tone = 0) {
  const { buffer, take, pitch } = sampleNote(context, name, hz, tone);
  const voice = context.createBufferSource();
  voice.buffer = buffer;
  voice.playbackRate.value = 2 ** ((pitch - take[0]) / 12);
  if (take[1]) {
    voice.loop = true;
    voice.loopStart = take[1] / sampleRate;
    voice.loopEnd = voice.buffer.duration;
  }
  return voice;
}
