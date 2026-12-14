import { svf, seamless, modes, textures } from './landscape-textures.js';

const cache = new WeakMap();
const tau = Math.PI * 2;
const { sin, cos, exp, min, max, abs, sqrt, PI, tanh, round } = Math;

function randomStream(seed) {
  return () => (seed = Math.imul(seed, 1664525) + 1013904223 | 0) / 4294967296 + .5;
}

function nameSeed(name, length) {
  let h = length | 0;
  for (let i = 0; i < name.length; i++) h = Math.imul(h ^ name.charCodeAt(i), 2654435761);
  return h | 0;
}

function reflect(s, r, d, g, hz) {
  const n = s.length, dry = s.slice();
  for (let k = 0; k < 3; k++) {
    const off = round(r * d * [1, 2.25, 3.8][k]);
    const gn = g * .56 ** k;
    const a = 1 - exp(-tau * hz * .63 ** k / r);
    for (let i = 0, lp = 0; i + off < n; i++) s[i + off] += gn * (lp += a * (dry[i] - lp));
  }
  for (let i = 0, t = round(r * .018); i < t; i++) s[n - 1 - i] *= i / t;
  for (let i = 0; i < 6 && i < n; i++) s[i] *= i / 6;
}

const bellSpec = [1.5, 2.2, .48, 2, 2.8, .66, 2.756, 4.8, .44, 3.9, 10, .26, 5.4, 20, .14];
function bronze(s, r, at, f0, ds, hum) {
  const a0 = ds > 2 ? .42 : 1;
  const m = [f0 - .6, 1.7 * ds, a0, f0 + .6, 1.7 * ds, .94 * a0, f0 * 2.1, 340, .36, f0 * 3.5, 360, .25];
  for (let i = 0; i < bellSpec.length; i += 3) m.push(f0 * bellSpec[i], bellSpec[i + 1] * ds, bellSpec[i + 2]);
  if (hum) m.push(f0 * .5, 1.2 * ds, hum);
  modes(s, r, at, m);
}

function sheaves(s, r, rnd) {
  const n = s.length, f1 = svf(r, 210, 1.3), f2 = svf(r, 2100, .9);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5, ph = tau * p;
    return (.34 + .78 * (max(0, sin(7 * ph - 1.1 + .4 * sin(2 * ph))) ** 8 + .55 * max(0, sin(11 * ph - 1.4)) ** 10)) * (.7 * f1(w) + 1.65 * f2(w));
  });
  for (let i = 0; i < n; i++) {
    const ph = tau * i / n, fm = .34 * sin(2 * ph) + .24 * sin(7 * ph - 1.1), s7 = max(0, sin(7 * ph - 1.1));
    s[i] = .58 * s[i] + .13 * (sin(200 * ph + fm) + .46 * sin(400 * ph + fm) + .26 * sin(600 * ph + fm) + .16 * sin(1e3 * ph + fm))
      + (.14 + .64 * s7 * s7) * (.19 * sin(3302 * ph + .6 * sin(7 * ph)) + .11 * sin(4953 * ph));
  }
  for (let k = 0; k < 11; k++) {
    const m = k < 7, sc = m ? 1 : .62, fr = m ? 1 : 1.32;
    modes(s, r, ((m ? (k + .35) / 7 : (k - 6.6) / 4) % 1) * n / r, [185 * fr, 62, .26 * sc, 1480 * fr, 120, .28 * sc, 2740 * fr, 165, .19 * sc], 1);
  }
}

function arrival(s, r, rnd) {
  const fL = svf(r, 2200, 1.4);
  for (let i = 0; i < round(r * .2); i++) {
    const t = i / r, w = rnd() - .5;
    s[i] = .58 * fL(w) * exp(-52 * t) + (t >= .036 ? .28 * w * exp(-140 * (t - .036)) : 0) + (t >= .112 ? .32 * w * exp(-310 * (t - .112)) : 0);
  }
  modes(s, r, 0, [122, 48, .62, 265, 56, .28]);
  modes(s, r, .036, [1520, 135, .36, 2960, 165, .28]);
  bronze(s, r, .112, 587.33, 2.75, 0);
  reflect(s, r, .026, .19, 3100);
}

function rail(s, r, rnd, dep) {
  const fR = svf(r, 180, 1.1), fP = svf(r, 1600, 1.2), fA = svf(r, 2800);
  let ph = 0, d = 0, nx = .25, lp = 0;
  const js = [];
  for (let i = 0; i < s.length; i++) {
    const t = i / r, w = rnd() - .5, up = !(i & 63);
    const rl = dep ? min(1, t / 2.2) : max(0, 1 - t / 2.15);
    const v = dep ? rl : rl * (.75 + .25 * rl);
    ph += tau * (dep ? 76 + 158 * v ** 1.16 : 36 + 132 * v) / r;
    d += (dep ? .22 + 1.18 * v : .08 + .92 * v) / r;
    if ((dep ? t < 3.6 : v > .06) && d >= nx) {
      js.push([t, v]);
      nx += dep ? .37 : .26;
    }
    const bR = fR(w, up && 100 + (dep ? 290 : 175) * v);
    const bP = fP(w, up && 950 + (dep ? 1450 : 1680) * v);
    if (dep) {
      const rec = max(0, t - 1.25);
      const inv = .25 * sin(ph) + .18 * sin(3 * ph) + .14 * sin(5 * ph) + (.11 * sin(8 * ph) + .08 * sin(12 * ph)) * min(1, 2 * v);
      s[i] = lp += (1 - exp(-tau * max(1450, 5400 * exp(-.42 * rec)) / r)) * ((inv + .82 * bR + .74 * bP) * (v ** .75) * exp(-.92 * rec) - lp);
    } else {
      const rel = max(0, t - 1.99);
      const sf = tau * t * (1 - .025 * t);
      const sq = t > .32 && t < 2.02 ? sin(PI * (t - .32) / 1.7) ** 2 * (.75 + .25 * sin(92 * t + 2.2 * sin(16 * t))) : 0;
      s[i] = ((v > 0 ? (.26 * sin(ph) + .11 * sin(1.5 * ph) + .85 * bR + bP * (.55 + .45 * sin(.5 * ph)) * v) * sqrt(v) : 0)
        + sq * (.26 * sin(1660 * sf + .35 * sin(23 * t)) + .18 * sin(2780 * sf))) * min(1, 7 * t)
        + (t >= 1.99 ? fA(w, up && max(1150, 3600 * exp(-1.45 * rel))) * min(1, 28 * rel) * exp(-4.2 * rel) * 2.15 + .45 * w * exp(-210 * rel) : 0);
    }
  }
  for (const [t, v] of js) {
    const a = dep ? (.24 + .42 * v) * exp(-.92 * max(0, t - 1.25)) : v;
    const g = dep ? max(.055, .17 / (.45 + v)) : min(.22, .085 / max(.3, v));
    for (const [o, sc] of [[0, 1], [g, .85]]) {
      if (t + o < (dep ? 4.5 : 2.12)) modes(s, r, t + o, [122, 50, .36 * a * sc, 1300, 115, .31 * a * sc, 2450, 160, .2 * a * sc]);
    }
  }
  if (!dep) modes(s, r, 2.01, [100, 34, .44, 255, 44, .26, 2350, 210, .3]);
  reflect(s, r, .032, dep ? .18 : .22, 3e3);
}

function platform(s, r, rnd) {
  const fD = svf(r, 1450, 1.3), fA = svf(r, 2200);
  for (let i = 0; i < s.length; i++) {
    const t = i / r, w = rnd() - .5, d = max(0, t - 1.013);
    s[i] = .15 * w * (exp(-100 * t) + (t >= .229 ? exp(-100 * (t - .229)) : 0))
      + (t > .57 && t < 1.02 ? sin(PI * (t - .57) / .45) * (.24 * fD(w) + .04 * sin(1055 * t)) : 0)
      + (d > 0 ? fA(w) * min(1, 75 * d) * exp(-24 * d) : 0);
  }
  for (const [at, hz, sc] of [[0, 739.99, 1], [.229, 587.33, .82]]) {
    modes(s, r, at, [hz, 5.4, sc, hz * 2, 5.8, .72 * sc, hz * 3, 8, .36 * sc, hz * 4, 12, .18 * sc, hz * 2.756, 95, .26 * sc]);
  }
  modes(s, r, 1.013, [128, 42, .45, 292, 48, .26, 1680, 125, .36, 3320, 145, .3]);
  modes(s, r, 1.044, [1890, 145, .3, 3560, 165, .24]);
  reflect(s, r, .03, .22, 3100);
}

function raptor(s, r, rnd) {
  const f1 = svf(r, 2100, 3.1), f2 = svf(r, 3600, 2.5);
  for (let i = 0, ph = 0; i < s.length; i++) {
    const t = i / r;
    if (t > .92) break;
    const w = rnd() - .5, up = !(i & 63), u = t / .9;
    const f = 1740 + 680 * (1 - exp(-56 * t)) - 1090 * u ** 1.15 + 36 * sin(258 * t) + 17 * sin(748 * t);
    ph += tau * f / r;
    const core = tanh(2 * (sin(ph) + .46 * sin(2 * ph) + .24 * sin(3 * ph) + .12 * sin(4 * ph))) * (.76 + .24 * sin(980 * t + .75 * sin(232 * t)));
    s[i] = (core + .48 * (1.45 * f1(w, up && f * 1.06) + 1.15 * f2(w, up && min(4800, f * 1.88)))) * (1 - exp(-48 * t)) * max(0, 1 - u * u) ** 1.65;
  }
  reflect(s, r, .14, .31, 2500);
}

function windBell(s, r, rnd) {
  const fT = svf(r, 2800, 1.8);
  for (let i = 0; i < round(r * .05); i++) s[i] = .75 * fT(rnd() - .5) * exp(-340 * i / r);
  bronze(s, r, 0, 1174.66, 1, .25);
  reflect(s, r, .025, .21, 3300);
}

function escapement(s, r) {
  modes(s, r, 0, [538, 127, .41, 1765, 243, .35, 3470, 395, .42]);
  modes(s, r, .017, [1174.66, 3.83, .77, 1178.1, 4.44, .25, 2349, 8, .26, 3035, 12, .34, 4727, 29, .16, 5755, 64, .08]);
  modes(s, r, .048, [653, 163, .21, 2357, 223, .25]);
  reflect(s, r, .016, .14, 4720);
}

function horn(s, r, rnd) {
  const fA = svf(r, 1850, 1.15), fB = svf(r, 1280, 1.55);
  for (let i = 0, p1 = 0; i < s.length; i++) {
    const t = i / r;
    if (t > 1.56) break;
    const w = rnd() - .5, rl = max(0, t - 1.18);
    const env = (1 - exp(-14 * t)) * min(1, max(0, (1.51 - t) * 3.8)) * exp(-4.5 * rl);
    p1 += tau * 123.47 * (1 - .015 * exp(-11 * t) - .075 * rl * rl) * (1 + .0016 * sin(35 * t)) / r;
    let sp = 0, sc = sin(p1), br = 0;
    const c1 = 2 * cos(p1);
    for (let h = 0; h < 12; h++) {
      br += (1 / (1 + .22 * h) + (h > 4 && h < 10 ? .24 : 0)) * sc;
      const nx = c1 * sc - sp;
      sp = sc;
      sc = nx;
    }
    const drv = tanh(1.2 * (.44 * br + (t > .02 ? (1 - exp(18 * (.02 - t))) * (.24 * sin(1.5 * p1) + .14 * sin(3 * p1)) : 0)));
    s[i] = env * (.72 * drv + .74 * fB(drv) + (.58 * exp(-8.5 * t) + .16 + (rl > 0 ? .38 * exp(-11 * rl) : 0)) * .48 * fA(w));
  }
  reflect(s, r, .095, .27, 2100);
}

function thunderhead(s, r, rnd) {
  const n = s.length, fS = svf(r, 2650, .85);
  for (let i = 0, body = 0, air = 0; i < n; i++) {
    const t = i / r, w = rnd() - .5;
    body += .09 * (w - body);
    air += .48 * (w - air);
    const sh = tanh(1.65 * sin(tau * (78 * t + 2.55 * (1 - exp(-72 * t)))));
    const ld = exp(-92 * t) + .74 * exp(-195 * abs(t - .0085)) + .52 * exp(-210 * abs(t - .0195)) + .34 * exp(-220 * abs(t - .032));
    s[i] = (.36 * sh + (2.1 * fS(w) + .75 * (w - air)) * ld + .55 * air + 2.25 * body) * min(1, i / 6, (n - i) / 190);
  }
  reflect(s, r, .014, .26, 2200);
}

function yard(s, r, rnd, sheet) {
  const low = svf(r, sheet ? 360 : 210, 2.8), grit = svf(r, sheet ? 3420 : 1480, .89);
  const knocks = sheet ? [0, .035, .121, .362, .722] : [0, .014, .041, .063, .122, .205];
  for (let k = 0; k < knocks.length; k++) {
    const force = (1 - .072 * k) * exp(-2.8 * knocks[k]);
    const tone = sheet ? 1 + .003 * k : .94 + .26 * rnd();
    for (let i = round(knocks[k] * r), t = 0; i < s.length && t < .17; i++, t += 1 / r) {
      const x = (rnd() - .5) * force;
      s[i] += low(x) * 1.9 * exp(-23 * t) + (grit(x) * 2 + .43 * x) * exp(-(sheet ? 154 : 68) * t);
    }
    const partials = sheet
      ? [167, 11, .6, 374, 8, .35, 643, 9, .24, 1162, 15, .22, 2685, 26, .15]
      : [111, 21, .85, 292, 30, .53, 473, 42, .41, 937, 61, .47, 2514, 114, .29];
    for (let j = 0; j < partials.length; j += 3) {
      partials[j] *= tone;
      partials[j + 2] *= force;
    }
    modes(s, r, knocks[k], partials);
  }
  reflect(s, r, .029, .16, 2700);
}

const sounds = {
  ...textures,
  rail: [11025, .38, yard, 0],
  tin: [11025, .9, yard, 1],
  sheaves: [12e3, 1.72, sheaves],
  arrival: [12e3, .82, arrival],
  brakes: [12e3, 3.14, rail, 0],
  platform: [12e3, 1.43, platform],
  traction: [12e3, 4.93, rail, 1],
  raptor: [12e3, 1.38, raptor],
  bell: [16e3, 2.99, windBell],
  escapement: [16e3, 1.36, escapement],
  horn: [12e3, 1.85, horn],
  thunderhead: [16e3, .056, thunderhead],
};

function startQuietly(s, rate) {
  let best = Infinity, start = 0;
  for (let i = 1; i <= Math.ceil(.006 * rate); i++) {
    const slope = abs(s[i] - s[i - 1]);
    const cost = slope + .25 * abs(s[i]) + .125 * abs(s[i + 1] - s[i]);
    if (cost < best) {
      best = cost;
      start = i;
    }
  }
  const head = s.slice(0, start);
  s.copyWithin(0, start);
  s.set(head, s.length - start);
}

export function landscapeDuration(name) {
  const [rate, seconds] = sounds[name];
  return round(rate * seconds) / rate;
}

export function landscapeSample(ctx, name) {
  if (!cache.has(ctx)) cache.set(ctx, new Map());
  const bank = cache.get(ctx);
  if (bank.has(name)) return bank.get(name);
  const [r, sec, fill, ...p] = sounds[name];
  const a = ctx.createBuffer(1, round(r * sec), r);
  const s = a.getChannelData(0), n = s.length;
  fill(s, r, randomStream(nameSeed(name, n)), ...p);
  let mean = 0, e = 0;
  for (let i = 0; i < n; i++) mean += s[i];
  for (let i = 0; i < n; i++) e += (s[i] -= mean / n) ** 2;
  const sc = .1 * sqrt(n / (e || 1));
  for (let i = 0; i < n; i++) {
    const x = s[i] * sc;
    s[i] = x / sqrt(1 + 2 * x * x);
  }
  if (name === 'sheaves' || Object.hasOwn(textures, name)) startQuietly(s, r);
  bank.set(name, a);
  return a;
}
