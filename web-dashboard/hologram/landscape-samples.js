const cache = new WeakMap();
const tau = Math.PI * 2;
const { sin, exp } = Math;

function randomStream(seed) {
  return () => (seed = Math.imul(seed, 1664525) + 1013904223 | 0) / 4294967296 + .5;
}

function resonance(samples, rate, random, hz, bandwidth) {
  const radius = exp(-Math.PI * bandwidth / rate);
  const feedback = 2 * radius * Math.cos(tau * hz / rate);
  let prior = 0, older = 0, last = 0;
  const seam = Math.round(rate * .09);
  for (let i = -seam; i < samples.length; i++) {
    const input = random() - .5;
    const next = input - last + feedback * prior - radius * radius * older;
    last = input;
    older = prior;
    prior = next;
    if (i < 0) samples[samples.length + i] = next * (1 + i / seam);
    else samples[i] += next * Math.min(1, (samples.length - i) / seam);
  }
}

function grains(samples, rate, random, density, hz, decay, ring) {
  for (let start = 0; start < samples.length; start += Math.ceil(rate * (.12 + 1.76 * random()) / density)) {
    const pitch = tau * hz * (.57 + random() * .94) / rate;
    const life = rate * decay * (.45 + random());
    const fall = exp(-1 / life);
    const end = Math.min(samples.length - start, Math.ceil(4 * life));
    const size = random();
    let level = .15 + size * size * size, prior = 0;
    let wave = 0, last = -sin(pitch);
    const startPitch = 2 * Math.cos(pitch);
    const rise = (2 * Math.cos(1.32 * pitch) - startPitch) / (4 * life);
    for (let j = 0; j < end; j++) {
      const next = wave * (startPitch + rise * j) - last;
      last = wave;
      wave = next;
      const noise = random() - .5;
      const impact = (noise + prior) + ring * wave;
      samples[start + j] += level * Math.min(1, j / 7, (end - j) / 14) * impact;
      level *= fall;
      prior = noise;
    }
  }
}

function raptor(t) {
  const sweep = 1540 * t - 405 * t * t - 20 * (1 - exp(-23 * t));
  const voice = tau * sweep + .22 * sin(192 * t) + .42 * sin(69 * t);
  const rasp = .8 + .13 * sin(136 * t) + .07 * sin(313 * t);
  return (sin(voice) + .24 * sin(2 * voice) + .085 * sin(3 * voice))
    * rasp * Math.min(1, 9 * t) * Math.max(0, 1 - t ** 2) ** 2;
}

function windBell(t) {
  const rim = (sin(tau * 1214 * t) + .61 * sin(tau * 1217.3 * t)) * exp(-1.96 * t);
  const lip = .54 * sin(tau * 3187 * t) * exp(-4.2 * t) + .26 * sin(tau * 5702 * t) * exp(-13 * t);
  return (rim + lip) * Math.min(1, t * 640);
}

function horn(t, random) {
  const pressure = Math.min(1, t * 6.5) * Math.min(1, Math.max(0, (1.51 - t) * 3.3));
  const bore = tau * (142 * t - 1.65 * (1 - exp(-7 * t)) - 9 * Math.max(0, t - 1.19) ** 2)
    + .17 * sin(t * 8) + .04 * sin(t * 54);
  const reed = sin(bore) + .64 * sin(2 * bore) + .31 * sin(3 * bore) + .17 * sin(5 * bore);
  return pressure * (reed + .31 * sin(1.494 * bore) + .08 * (random() - .5));
}

function call(samples, rate, random, voice) {
  const early = Math.round(rate * .196), late = Math.round(rate * .437);
  for (let i = 0; i < samples.length - late; i++) {
    const value = voice(i / rate, random) * Math.min(1, (samples.length - late - i) / 120);
    samples[i] += value;
    samples[i + early] += .28 * value;
    samples[i + late] += .13 * value;
  }
}

const sounds = {
  earth: [8000, 5.71, resonance, 57, 47],
  wind: [8000, 5.39, resonance, 151, 142],
  hollow: [8000, 4.93, resonance, 428, 83],
  wash: [12000, 4.17, resonance, 605, 728],
  veil: [16000, 3.83, resonance, 2410, 2670],
  drops: [16000, 6.31, grains, 37, 1720, .0065, .74],
  stone: [16000, 6.43, grains, 16, 950, .012, 1.04],
  seeds: [16000, 4.67, grains, 135, 3380, .0032, .24],
  bubbles: [12000, 4.29, grains, 77, 643, .009, .69],
  raptor: [12000, 1.48, call, raptor],
  bell: [16000, 2.99, call, windBell],
  horn: [8000, 2.04, call, horn],
};

export function landscapeSample(context, name) {
  if (!cache.has(context)) cache.set(context, new Map());
  const bank = cache.get(context);
  if (bank.has(name)) return bank.get(name);
  const [rate, seconds, fill, ...parameters] = sounds[name];
  const buffer = context.createBuffer(1, Math.round(rate * seconds), rate);
  const samples = buffer.getChannelData(0);
  fill(samples, rate, randomStream(samples.length), ...parameters);
  let energy = 0;
  for (let i = 0; i < samples.length; i++) energy += samples[i] ** 2;
  const scale = .1 * Math.sqrt(samples.length / energy);
  for (let i = 0; i < samples.length; i++) {
    const x = samples[i] * scale;
    samples[i] = x / Math.sqrt(1 + 2 * x * x);
  }
  bank.set(name, buffer);
  return buffer;
}
