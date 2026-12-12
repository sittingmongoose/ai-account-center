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

function recording(context, take) {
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
  cache.set(take, buffer);
  return buffer;
}

export function instrument(context, name, hz) {
  const pitch = 69 + 12 * Math.log2(hz / 440);
  const take = orchestra[name].reduce((a,b) => Math.abs(pitch - a[0]) < Math.abs(pitch - b[0]) ? a : b);
  const voice = context.createBufferSource();
  voice.buffer = recording(context, take);
  voice.playbackRate.value = 2 ** ((pitch - take[0]) / 12);
  if (take[1]) {
    voice.loop = true;
    voice.loopStart = take[1] / sampleRate;
    voice.loopEnd = voice.buffer.duration;
  }
  return voice;
}
