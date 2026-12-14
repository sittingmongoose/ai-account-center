const tau = Math.PI * 2;
const { sin, cos, exp, min, max, abs, tan, sqrt, PI, tanh, round } = Math;

export function svf(r, hz, q = 1) {
  let s1 = 0, s2 = 0, a1 = 0, a2 = 0, a3 = 0;
  const k = 1 / q;
  const set = c => {
    const g = tan(PI * min(.44, max(8e-4, c / r)));
    a1 = 1 / (1 + g * (g + k));
    a2 = g * a1;
    a3 = g * a2;
  };
  const f = (x, c) => {
    if (c) set(c);
    const v3 = x - s2;
    const v1 = a1 * s1 + a2 * v3;
    const v2 = s2 + a2 * s1 + a3 * v3;
    s1 = 2 * v1 - s1;
    s2 = 2 * v2 - s2;
    f.l = v2;
    f.h = x - k * v1 - v2;
    return v1;
  };
  set(hz);
  return f;
}

export function seamless(s, r, step, fade = .18) {
  const n = s.length;
  const m = min(round(n * .24), round(r * fade));
  for (let i = -m; i < n + m; i++) {
    const v = step(i, ((i % n) + n) % n / n);
    if (i >= 0 && i < n) s[i] = v;
    else if (i >= n) {
      const j = i - n;
      const a = j * PI * .5 / m;
      s[j] = s[j] * sin(a) + v * cos(a);
    }
  }
}

export function modes(s, r, at, list, wrap) {
  const n = s.length;
  const st = round(at * r);
  for (let k = 0; k < list.length; k += 3) {
    const hz = list[k], dec = list[k + 1];
    const w = tau * hz / r, c = 2 * cos(w), f = exp(-dec / r);
    const atk = dec > 90 ? 4 : 10;
    const end = min(n, round(6.5 * r / dec));
    for (let j = 0, y1 = sin(w), y2 = 0, a = list[k + 2]; j < end && a > 1e-4; j++) {
      const idx = st + j;
      if (!wrap && idx >= n) break;
      const pos = wrap ? ((idx % n) + n) % n : idx;
      s[pos] += a * y1 * (j < atk ? j / atk : 1);
      const nx = c * y1 - y2;
      y2 = y1;
      y1 = nx;
      a *= f;
    }
  }
}

export function chirp(s, r, pos, f0, f1, dur, amp, click, rnd, dry) {
  const n = s.length;
  const lf = max(8, r * dur);
  const fl = exp(-1 / lf);
  const rf = exp(-1 / (lf * .58));
  const cf = exp(-1 / max(3, r * .0014));
  const end = min(n, round(4.2 * lf));
  for (let j = 0, ph = 0, u = 1, e = amp, ce = amp * click, ls = 0, dl = 0; j < end && e + ce > 1e-4; j++) {
    ph += tau * (f1 - (f1 - f0) * u) / r;
    u *= rf;
    const w = rnd() - .5;
    dl += .44 * (w - ls - dl);
    const body = dry ? .24 * sin(ph) + 1.18 * dl : sin(ph);
    const snap = dry ? .88 * dl : 1.12 * (w - ls);
    const env = (j < 4 ? j / 4 : 1) * (end - j < 10 ? (end - j) / 10 : 1);
    s[((pos + j) % n + n) % n] += (e * body + ce * snap) * env;
    e *= fl;
    ce *= cf;
    ls = w;
  }
}

export function wrapComb(s, r, delaySec, fb, dampHz) {
  const n = s.length;
  const d = max(4, min(n - 2, round(r * delaySec)));
  const a = 1 - exp(-tau * dampHz / r);
  const ring = new Float32Array(d);
  const out = new Float32Array(n);
  let ptr = 0, lp = 0;
  for (let pass = 0; pass < 2; pass++) {
    for (let i = 0; i < n; i++) {
      lp += a * (ring[ptr] - lp);
      const y = s[i] + fb * lp;
      ring[ptr] = y;
      ptr = ptr + 1 < d ? ptr + 1 : 0;
      if (pass) out[i] = y;
    }
  }
  s.set(out);
}

function metroHum(s, r, rnd) {
  const n = s.length;
  const k110 = round(110 * n / r);
  const k147 = round(146.83 * n / r);
  const fAir = svf(r, 195, 1.55);
  const fDuct = svf(r, 460, 2.6);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const breath = .76 + .16 * sin(ph + .4) + .08 * sin(3 * ph + 1.9);
    const hum = .44 * sin(k110 * ph) + .54 * sin(2 * k110 * ph + .3) + .22 * sin(3 * k110 * ph + .8)
      + .28 * sin(k147 * ph + .5) * (.68 + .32 * sin(ph));
    const core = tanh(1.45 * hum) * (.58 + .14 * sin(4 * ph + 1.1));
    return breath * (.64 * core + .66 * fAir(w) + .32 * fDuct(w));
  });
}

function neonRain(s, r, rnd) {
  const n = s.length;
  const fMid = svf(r, 2650, .95);
  const fTop = svf(r, 4850, .82);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const wave = .44 + .36 * sin(ph + .3) + .2 * sin(3 * ph + 2.1);
    const b1 = fMid(w, up && 2350 + 620 * wave);
    const b2 = fTop(w, up && 4350 + 1150 * wave);
    return max(.18, wave) * (.58 * b1 + 1.48 * b2 + .38 * fTop.h);
  });
  for (let k = 0; k < 58; k++) {
    const pos = round(((k * .6180339 + rnd() * .03) % 1) * n);
    const sz = rnd();
    const f0 = 2150 + (1 - sz) * 2650;
    const amp = .18 + .56 * sz * sz;
    chirp(s, r, pos, f0, f0 * 1.38, .0022 + sz * .0036, amp, .78, rnd, 0);
    if (sz > .58) {
      const g = 2650 + rnd() * 2150;
      modes(s, r, pos / r, [g, 280, amp * .38, g * 1.48, 350, amp * .26], 1);
    }
  }
}

function drainGutter(s, r, rnd) {
  const n = s.length;
  const fFlow = svf(r, 580, 1.35);
  const fRush = svf(r, 1520, 1.15);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const surge = .26 + .44 * max(0, sin(ph + .8)) + .3 * max(0, sin(3 * ph + .2));
    return surge * (.92 * fFlow(w, up && 470 + 220 * surge) + .88 * fRush(w, up && 1260 + 620 * surge));
  });
  for (let k = 0; k < 28; k++) {
    const cl = k % 5 === 0 ? .16 : .05;
    const pos = round(((k / 28 + (rnd() - .5) * cl + 1) % 1) * n);
    const sz = rnd();
    const deep = k % 3 === 0;
    const f0 = deep ? 330 + rnd() * 160 : 620 + rnd() * 440;
    const amp = (deep ? .54 : .38) * (.45 + .55 * sz);
    chirp(s, r, pos, f0, f0 * (deep ? 2.1 : 1.58), deep ? .014 + sz * .014 : .0065 + sz * .0075, amp, .48, rnd, 0);
  }
  wrapComb(s, r, .0024, .44, 2250);
}

function tyreSpray(s, r, rnd) {
  const n = s.length;
  const fLow = svf(r, 780, .85);
  const fHi = svf(r, 2850, .75);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const churn = .72 + .22 * sin(2 * ph) + .14 * sin(5 * ph + 1.1);
    return churn * (.86 * fLow(w) + 1.28 * fHi(w) + .46 * fHi.h);
  });
  for (let k = 0; k < 88; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    chirp(s, r, pos, 1450 + rnd() * 2650, 1950 + rnd() * 3100, .0014 + sz * .0024, .18 + .42 * sz, .9, rnd, 0);
  }
}

function oceanTrough(s, r, rnd) {
  const fSub = svf(r, 56, .95);
  const fBody = svf(r, 118, 1.35);
  const fCave = svf(r, 196, 2.2);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const heave = .24 + .76 * max(0, .5 + .5 * sin(ph + .42 * sin(ph))) ** 1.65;
    fSub(w, up && 44 + 28 * heave);
    const mid = fBody(w, up && 96 + 52 * heave);
    const cave = fCave(w, up && 176 + 42 * heave);
    return heave * (2.85 * fSub.l + .88 * mid + .32 * cave);
  });
}

function shingleWash(s, r, rnd) {
  const n = s.length;
  const fSurf = svf(r, 640, .88);
  const fDrag = svf(r, 1980, .85);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const surge = .18 + .82 * max(0, .5 + .5 * sin(ph - .45 * sin(ph))) ** 1.75;
    return surge * (.84 * fSurf(w, up && 500 + 380 * surge) + 1.12 * fDrag(w, up && 1480 + 1040 * surge));
  });
  for (let k = 0; k < 122; k++) {
    const u = rnd();
    const dragZone = (.3 + u * .54 + (rnd() - .5) * .12 + 1) % 1;
    const pos = round(dragZone * n);
    const sz = rnd();
    const f1 = 1080 + sz * 2350;
    const amp = (.28 + .66 * sz * sz) * (.42 + .58 * sin(PI * u));
    modes(s, r, pos / r, [f1, 320 + 180 * sz, amp, f1 * 1.64, 410, amp * .7], 1);
    if (sz > .52) chirp(s, r, pos + 5, 820 + rnd() * 720, 1280 + rnd() * 820, .0036, amp * .36, .52, rnd, 0);
  }
}

function saltSpindrift(s, r, rnd) {
  const n = s.length;
  const fMist = svf(r, 2750, .82);
  const fAir = svf(r, 4750, 1.05);
  const fRail = svf(r, 784, 14);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const gust = .28 + .72 * max(0, sin(ph + .2)) ** 1.5;
    const rail = max(0, sin(ph - .55)) ** 2.6;
    return gust * (.92 * fMist(w, up && 2350 + 980 * gust) + 1.02 * fAir(w, up && 4050 + 1250 * gust))
      + rail * .36 * fRail(w, up && 768 + 44 * rail);
  });
  for (let k = 0; k < 38; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    chirp(s, r, pos, 2300 + rnd() * 2450, 3050 + rnd() * 2400, .0016 + sz * .0022, .24 + .38 * sz, .9, rnd, 0);
  }
}

function breakerCrash(s, r, rnd) {
  const fWall = svf(r, 88, 1.05);
  const fSlam = svf(r, 310, .92);
  const fRoar = svf(r, 1060, .72);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const turb = .68 + .32 * sin(2 * ph + .7 * sin(3 * ph));
    fWall(w);
    return turb * tanh(1.85 * (1.95 * fWall.l + 1.25 * fSlam(w) + 1.1 * fRoar(w)));
  });
}

function brineFoam(s, r, rnd) {
  const n = s.length;
  const fFroth = svf(r, 2820, .74);
  const fHiss = svf(r, 4650, .88);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const seethe = .62 + .38 * (.5 + .5 * sin(2 * ph + .5 * sin(ph)));
    return seethe * (.95 * fFroth(w) + .86 * fHiss(w));
  });
  for (let k = 0; k < 144; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    const f0 = 1180 + rnd() * 3150;
    chirp(s, r, pos, f0, f0 * 1.48, .0018 + sz * .0038, .2 + .46 * sz * sz, .72, rnd, 0);
  }
}

function funnelDraw(s, r, rnd) {
  const fSub = svf(r, 68, 1.08);
  const fVort = svf(r, 152, 1.38);
  const fSilo = svf(r, 146.8, 9.5);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const eddy = .38 + .38 * sin(3 * ph + .5 * sin(ph)) + .24 * sin(6 * ph + 1.4);
    fSub(w, up && 56 + 32 * eddy);
    const core = 2.15 * fSub.l + 1.05 * fVort(w, up && 128 + 68 * eddy);
    const silo = .32 * fSilo(w, up && 145 + 8 * eddy);
    return max(.12, eddy) * (core + silo * (.45 + .55 * eddy));
  });
}

function barnTimber(s, r, rnd) {
  const n = s.length;
  const fLoft = svf(r, 520, 1.35);
  const fCrack = svf(r, 1680, 1.35);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const quiet = .15 + .3 * max(0, sin(2 * ph + .3)) + .22 * max(0, sin(5 * ph + 2));
    return quiet * (.54 * fLoft(w) + .42 * fCrack(w));
  });
  const creaks = [[.07, .22, 1], [.45, .26, .88], [.77, .19, .94]];
  for (const [startP, spanP, strength] of creaks) {
    const start = startP * n / r;
    const span = spanP * n / r;
    const pulses = round(12 + 6 * rnd());
    for (let k = 0; k < pulses; k++) {
      const u = k / pulses;
      const t = start + span * (u ** 1.2);
      const env = sin(PI * u) * strength * (.55 + .45 * rnd());
      const bend = 1.08 - .24 * u;
      modes(s, r, t, [
        340 * bend, 52, .42 * env,
        590 * bend, 66, .66 * env,
        980 * bend, 92, .62 * env,
        1580 * bend, 132, .56 * env,
        2420 * bend, 185, .38 * env,
      ], 1);
    }
  }
  for (const atP of [.28, .64, .88]) {
    for (let j = 0; j < 4; j++) {
      const t = (atP + j * (.013 + .008 * rnd())) * n / r;
      const a = (.62 - .11 * j) * (.75 + .25 * rnd());
      modes(s, r, t, [460 + rnd() * 90, 78, a * .56, 1120 + rnd() * 220, 125, a * .62, 2240 + rnd() * 420, 190, a * .52], 1);
    }
  }
}

function wheatChaff(s, r, rnd) {
  const n = s.length;
  const fStalk = svf(r, 1720, 1.55);
  const fHusk = svf(r, 2480, 1.75);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const gust = .18 + .82 * (max(0, sin(2 * ph - .4)) ** 1.6 + .68 * max(0, sin(5 * ph + 1.3)) ** 2.4);
    return gust * (1.28 * fStalk(w, up && 1520 + 480 * gust) + 1.56 * fHusk(w, up && 2240 + 580 * gust));
  });
  for (let k = 0; k < 156; k++) {
    const u = (k * .6180339 + rnd() * .04) % 1;
    const gust = .24 + .76 * max(0, sin(2 * tau * u - .4), .8 * sin(5 * tau * u + 1.3));
    const pos = round(u * n);
    const sz = rnd();
    const f0 = 1680 + rnd() * 1280;
    chirp(s, r, pos, f0, f0 * .84, .0013 + sz * .0018, (.22 + .54 * sz * sz) * gust, .36, rnd, 1);
  }
  const fCap = svf(r, 3150, .72);
  for (let pass = 0; pass < 2; pass++) {
    for (let i = 0; i < n; i++) {
      fCap(s[i]);
      if (pass) s[i] = fCap.l;
    }
  }
}

function twisterFoot(s, r, rnd) {
  const n = s.length;
  const fSub = svf(r, 90, .92);
  const fGrind = svf(r, 380, .88);
  const fDirt = svf(r, 1580, .95);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const swirl = .62 + .38 * sin(2 * ph + .8 * sin(3 * ph));
    fSub(w);
    return swirl * (tanh(1.9 * (1.75 * fSub.l + 1.35 * fGrind(w))) + .65 * fDirt(w));
  });
  for (let k = 0; k < 44; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    chirp(s, r, pos, 980 + rnd() * 1650, 780 + rnd() * 1400, .0016 + sz * .0025, .28 + .48 * sz, .8, rnd, 1);
  }
}

function mesaDraft(s, r, rnd) {
  const fAir = svf(r, 365, 1.45);
  const fCliff = svf(r, 740, 1.45);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const breath = .11 + .89 * max(0, sin(ph - .25)) ** 2.05;
    const shimmer = .84 + .16 * sin(3 * ph + 1.1);
    return breath * shimmer * (1.15 * fAir(w, up && 295 + 165 * breath) + .74 * fCliff(w, up && 630 + 280 * breath));
  });
}

function archFlute(s, r, rnd) {
  const f1 = svf(r, 261.6, 16.5);
  const f2 = svf(r, 349.2, 19.5);
  const f3 = svf(r, 523.3, 21.5);
  const fBreath = svf(r, 560, 1.8);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const open = max(0, sin(ph - .15));
    const swell = .07 + .93 * open ** 2.25;
    const drift = 1 + .034 * sin(ph + .7) + .014 * sin(2 * ph);
    const t1 = f1(w, up && 261.6 * drift);
    const t2 = f2(w, up && 349.2 * drift);
    const t3 = f3(w, up && 523.3 * drift);
    return swell * (.72 * t1 + .84 * t2 * (.4 + .6 * open) + .42 * t3 * open * open + .24 * fBreath(w));
  });
  wrapComb(s, r, .029, .26, 1450);
}

function screeGrains(s, r, rnd) {
  const n = s.length;
  const fDust = svf(r, 2450, 1.55);
  const fHeat = svf(r, 3850, 3.8);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const rest = .12 + .46 * max(0, sin(ph + 1.1)) ** 2.4;
    return rest * (.58 * fDust(w) + .2 * fHeat(w));
  });
  const clusters = [.12, .51, .82];
  for (const center of clusters) {
    for (let k = 0; k < 10; k++) {
      const pos = round(((center + (rnd() - .5) * .13 + 1) % 1) * n);
      const sz = rnd();
      const f0 = 1650 + rnd() * 2800;
      chirp(s, r, pos, f0, f0 * .88, .001 + sz * .002, .26 + .62 * sz * sz, .85, rnd, 1);
    }
  }
}

function burnerJet(s, r, rnd) {
  const fFlame = svf(r, 215, 1.05);
  const fRoar = svf(r, 640, .88);
  const fNozzle = svf(r, 2380, 1.08);
  const fHiss = svf(r, 3850, 1.3);
  const kFlut = round(41 * s.length / r);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const flutter = .78 + .22 * sin(kFlut * ph + .7 * sin(3 * ph));
    return flutter * (1.25 * fFlame(w) + 1.05 * fRoar(w) + .84 * fNozzle(w) + .64 * fHiss(w));
  });
}

function harborDiesel(s, r, rnd) {
  const n = s.length;
  const kB1 = round(61.74 * n / r);
  const kChug = round(6.8 * n / r);
  const fHull = svf(r, 148, 1.7);
  const fExh = svf(r, 320, 1.4);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const stroke = .34 + .48 * max(0, sin(kChug * ph)) ** 1.2 + .18 * max(0, sin(2 * kChug * ph + .5));
    const engine = .58 * sin(kB1 * ph) + .46 * sin(2 * kB1 * ph + .25) + .24 * sin(3 * kB1 * ph + .7) + .16 * sin(4 * kB1 * ph);
    const heave = .84 + .16 * sin(ph + .9);
    return heave * (.72 * tanh(1.7 * engine) * stroke + .84 * fHull(w) * stroke + .42 * fExh(w));
  });
}

function quaySlap(s, r, rnd) {
  const n = s.length;
  const fWater = svf(r, 470, 1.25);
  const fLap = svf(r, 1420, 1.05);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const chop = .22 + .48 * max(0, sin(3 * ph + .3)) + .3 * max(0, sin(7 * ph + 2.1));
    return chop * (.68 * fWater(w) + .48 * fLap(w));
  });
  const slaps = [.06, .2, .38, .53, .67, .81, .94];
  for (const at of slaps) {
    const pos = round(((at + (rnd() - .5) * .025 + 1) % 1) * n);
    const sz = .55 + .45 * rnd();
    chirp(s, r, pos, 175 + rnd() * 75, 420 + rnd() * 150, .034 + sz * .032, .64 * sz, .38, rnd, 0);
    for (let j = 0; j < 4; j++) {
      const off = round(r * (.008 + j * .017 + rnd() * .01));
      chirp(s, r, pos + off, 860 + rnd() * 1450, 1420 + rnd() * 1650, .005 + rnd() * .008, .38 * sz * (1 - .15 * j), .78, rnd, 0);
    }
  }
}

function yardRigging(s, r, rnd) {
  const n = s.length;
  const kWinch = round(246.94 * n / r);
  const fAir = svf(r, 820, 1.45);
  const fPneu = svf(r, 2150, 1.35);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const hoist = max(0, sin(ph - .4)) ** 1.9;
    const pneu = max(0, sin(3 * ph + 2.2)) ** 6;
    const winch = (.34 * sin(kWinch * ph) + .26 * sin(round(1.5 * kWinch) * ph) + .18 * sin(2 * kWinch * ph)) * hoist;
    return .24 * fAir(w) + .48 * winch + .58 * pneu * fPneu(w);
  });
  const clinks = [.04, .08, .13, .31, .35, .52, .56, .68, .72, .85, .9, .95];
  for (const at of clinks) {
    const t = ((at + (rnd() - .5) * .014 + 1) % 1) * n / r;
    const f0 = 1120 + rnd() * 580;
    const amp = .38 + .52 * rnd();
    modes(s, r, t, [f0, 32, amp, f0 * 1.72, 48, amp * .72, f0 * 2.58, 78, amp * .44], 1);
  }
}

function tugWake(s, r, rnd) {
  const n = s.length;
  const kProp = round(16 * n / r);
  const fCav = svf(r, 410, 1.0);
  const fWash = svf(r, 1520, .88);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const prop = .66 + .34 * sin(kProp * ph);
    return prop * (1.05 * fCav(w) + 1.15 * fWash(w));
  });
  for (let k = 0; k < 68; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    const f0 = 540 + rnd() * 1550;
    chirp(s, r, pos, f0, f0 * 1.44, .003 + sz * .005, .24 + .44 * sz * sz, .6, rnd, 0);
  }
}

function glacierCreak(s, r, rnd) {
  const n = s.length;
  const fCold = svf(r, 185, 1.65);
  const fMist = svf(r, 860, 1.8);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const still = .18 + .32 * max(0, sin(ph + .6)) ** 1.8;
    return still * (.58 * fCold(w) + .26 * fMist(w));
  });
  for (const [atP, fStart] of [[.14, 345], [.52, 280], [.8, 415]]) {
    const st = round(atP * n);
    const len = round(r * (.16 + .08 * rnd()));
    let ph = 0;
    for (let j = 0; j < len; j++) {
      const u = j / len;
      const hz = fStart * (1 - .36 * u) + 18 * sin(38 * u);
      ph += tau * hz / r;
      const env = sin(PI * u) ** 1.4 * (.75 + .25 * sin(86 * u));
      s[(st + j) % n] += .54 * env * (sin(ph) + .48 * sin(2.31 * ph) + .32 * sin(4.12 * ph));
    }
  }
  for (let k = 0; k < 18; k++) {
    const pos = round(((k * .6180339 + rnd() * .04) % 1) * n);
    const sz = rnd();
    const f0 = 1650 + rnd() * 2550;
    modes(s, r, pos / r, [f0, 175, .38 + .52 * sz, f0 * 1.93, 255, .3 + .34 * sz], 1);
  }
}

function cableSing(s, r, rnd) {
  const f1 = svf(r, 293.66, 20);
  const f2 = svf(r, 440, 22);
  const f3 = svf(r, 587.33, 24);
  const f4 = svf(r, 739.99, 24);
  const fAir = svf(r, 1480, 1.6);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const wind = .14 + .86 * max(0, sin(ph - .3) + .35 * sin(2 * ph + 1.4)) ** 1.4;
    const drift = 1 + .012 * sin(ph + 1.2);
    return wind * (
      .56 * f1(w, up && 293.66 * drift) +
      .62 * f2(w, up && 440 * drift) +
      .58 * f3(w, up && 587.33 * drift) * (.45 + .55 * wind) +
      .42 * f4(w, up && 739.99 * drift) * wind +
      .2 * fAir(w)
    );
  });
}

function spindriftIce(s, r, rnd) {
  const n = s.length;
  const fIce = svf(r, 3650, 1.05);
  const fDust = svf(r, 5450, 1.15);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const drift = .24 + .76 * max(0, .5 + .5 * sin(ph + .5) + .22 * sin(3 * ph)) ** 1.6;
    return drift * (.86 * fIce(w, up && 3250 + 950 * drift) + 1.12 * fDust(w, up && 4950 + 1100 * drift));
  });
  for (let k = 0; k < 68; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    const f0 = 3350 + rnd() * 2650;
    chirp(s, r, pos, f0, f0 * 1.12, .0009 + sz * .0016, .22 + .46 * sz * sz, .72, rnd, 1);
  }
}

function powderThump(s, r, rnd) {
  const fThud = svf(r, 114, 1.25);
  const fShed = svf(r, 520, .88);
  const fPoof = svf(r, 1820, .82);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const pack = .64 + .36 * sin(2 * ph + .6);
    fThud(w);
    return pack * (1.85 * fThud.l + 1.12 * fShed(w) + .68 * fPoof(w));
  });
}

function alleyStill(s, r, rnd) {
  const fWood = svf(r, 230, 1.35);
  const fEave = svf(r, 560, 1.15);
  const fSpout = svf(r, 1120, 2.2);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const calm = .34 + .42 * max(0, sin(ph + .4)) + .24 * max(0, sin(2 * ph + 2.3));
    return calm * (.66 * fWood(w) + .68 * fEave(w) + .34 * fSpout(w) * (.5 + .5 * sin(3 * ph)));
  });
  wrapComb(s, r, .0044, .26, 1520);
}

const tileScale = [659.25, 783.99, 880, 1046.5, 1174.66, 1318.5];
function ceramicRoof(s, r, rnd) {
  const n = s.length;
  const fSoft = svf(r, 1350, 1.2);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    return (.09 + .07 * sin(tau * p)) * fSoft(w);
  });
  for (let k = 0; k < 28; k++) {
    const u = (k * .6180339 + rnd() * .035) % 1;
    if (u > .58 && u < .78) continue;
    const t = u * n / r;
    const base = tileScale[k % tileScale.length] * (.95 + .1 * rnd());
    const amp = .38 + .58 * rnd() ** 1.4;
    modes(s, r, t, [
      base, 84 + 34 * rnd(), amp,
      base * 2.28, 145, amp * .68,
      base * 3.65, 225, amp * .38,
    ], 1);
    chirp(s, r, round(u * n), base * 1.35, base * 1.98, .0028, amp * .42, .8, rnd, 0);
  }
}

function silkDrizzle(s, r, rnd) {
  const n = s.length;
  const fMist = svf(r, 3250, .86);
  const fSilk = svf(r, 5150, 1.05);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const breeze = .32 + .46 * max(0, sin(ph + 1.1)) + .22 * max(0, sin(3 * ph + .3));
    return breeze * (.84 * fMist(w) + .96 * fSilk(w));
  });
  for (let k = 0; k < 26; k++) {
    const u = (k * .6180339 + rnd() * .04) % 1;
    if (u > .25 && u < .42) continue;
    const f0 = 560 + rnd() * 520;
    const amp = .32 + .46 * rnd();
    modes(s, r, u * n / r, [f0, 120, amp, f0 * 1.66, 180, amp * .5], 1);
  }
}

function rainChain(s, r, rnd) {
  const n = s.length;
  const fLink = svf(r, 1620, 1.45);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const thread = .12 + .26 * max(0, sin(ph + .8)) ** 1.4 + .18 * max(0, sin(4 * ph));
    return thread * fLink(w);
  });
  for (let k = 0; k < 16; k++) {
    const u = (k * .6180339 + rnd() * .025) % 1;
    const t = u * n / r;
    const fCup = 1020 + (k % 5) * 155 + rnd() * 65;
    const amp = .34 + .48 * rnd();
    modes(s, r, t, [
      fCup, 34 + 16 * rnd(), amp,
      fCup * 2.18, 62, amp * .66,
      fCup * 3.62, 114, amp * .36,
    ], 1);
    const dropPos = round(((u + .035 + rnd() * .02) % 1) * n);
    const fDrop = 520 + rnd() * 380;
    chirp(s, r, dropPos, fDrop, fDrop * 2.2, .009 + rnd() * .011, amp * .88, .66, rnd, 0);
  }
  for (let k = 0; k < 14; k++) {
    const pos = round(rnd() * n);
    const f0 = 720 + rnd() * 560;
    chirp(s, r, pos, f0, f0 * 1.92, .007 + rnd() * .009, .28 + .44 * rnd(), .6, rnd, 0);
  }
}

function magmaVent(s, r, rnd) {
  const n = s.length;
  const fSub = svf(r, 46, 1.3);
  const fChim = svf(r, 82.4, 4.8);
  const fPop = svf(r, 640, 1.6);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const boil = .38 + .38 * sin(ph + .5) + .24 * sin(4 * ph + 1.2);
    fSub(w, up && 40 + 20 * boil);
    return boil * (3.65 * fSub.l + .62 * fChim(w, up && 74 + 14 * boil) + .18 * fPop(w));
  });
  for (let k = 0; k < 14; k++) {
    const u = (k * .6180339 + rnd() * .04) % 1;
    const pos = round(u * n);
    const sz = .48 + .52 * rnd();
    const f0 = 44 + rnd() * 24;
    chirp(s, r, pos, f0, f0 * (1.82 + .24 * sz), .034 + sz * .04, .88 * sz, .18, rnd, 0);
    chirp(s, r, pos + round(r * .014), 680 + rnd() * 560, 440 + rnd() * 320, .0054, .34 * sz, .88, rnd, 1);
  }
}

function fumaroleJet(s, r, rnd) {
  const fThroat = svf(r, 780, 1.25);
  const fVent = svf(r, 1780, 1.05);
  const fFiss = svf(r, 1240, 6.2);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const up = !(i & 63);
    const ph = tau * p;
    const chug = .14 + .86 * (max(0, sin(3 * ph + .3 * sin(ph))) ** 1.55 + .58 * max(0, sin(6 * ph + 1.9)) ** 2.6);
    return chug * (
      1.32 * fThroat(w, up && 640 + 360 * chug) +
      1.24 * fVent(w, up && 1480 + 780 * chug) +
      .68 * fFiss(w, up && 1120 + 360 * chug) * chug
    );
  });
}

function basaltCrackle(s, r, rnd) {
  const n = s.length;
  const fHeat = svf(r, 2650, 1.25);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    return (.14 + .12 * sin(2 * tau * p + 1.4)) * fHeat(w);
  });
  for (let k = 0; k < 76; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    const f0 = 1850 + rnd() * 4150;
    modes(s, r, pos / r, [f0, 310 + 230 * sz, .34 + .6 * sz * sz, f0 * 1.47, 410, .26 + .32 * sz], 1);
  }
  for (let k = 0; k < 20; k++) {
    const pos = round(((k * .6180339 + rnd() * .03) % 1) * n);
    const f0 = 3050 + rnd() * 2450;
    chirp(s, r, pos, f0, f0 * .82, .016 + rnd() * .026, .36 + .4 * rnd(), .68, rnd, 1);
  }
}

function boltRip(s, r, rnd) {
  const n = s.length;
  const fShock = svf(r, 260, .82);
  const fTear = svf(r, 1820, .72);
  const fArc = svf(r, 3750, .9);
  seamless(s, r, (i, p) => {
    const w = rnd() - .5;
    const ph = tau * p;
    const rip = .62 + .38 * sin(3 * ph + .7 * sin(5 * ph));
    return rip * (tanh(2.1 * (1.55 * fShock(w) + 1.18 * fTear(w))) + .85 * fArc(w));
  });
  for (let k = 0; k < 46; k++) {
    const pos = round(rnd() * n);
    const sz = rnd();
    chirp(s, r, pos, 1650 + rnd() * 3200, 920 + rnd() * 1900, .0014 + sz * .0026, .42 + .52 * sz, .95, rnd, 1);
  }
}

export const textures = {
  metroHum: [8000, 2.27, metroHum],
  neonRain: [12800, 1.49, neonRain],
  drainGutter: [9600, 1.79, drainGutter],
  tyreSpray: [11500, 1.07, tyreSpray],
  oceanTrough: [8000, 2.29, oceanTrough],
  shingleWash: [10000, 1.81, shingleWash],
  saltSpindrift: [12000, 1.37, saltSpindrift],
  breakerCrash: [8000, .93, breakerCrash],
  brineFoam: [11500, .97, brineFoam],
  funnelDraw: [8000, 2.23, funnelDraw],
  barnTimber: [9600, 1.89, barnTimber],
  wheatChaff: [13200, 1.43, wheatChaff],
  twisterFoot: [8000, 1.11, twisterFoot],
  mesaDraft: [8000, 1.99, mesaDraft],
  archFlute: [9600, 2.13, archFlute],
  screeGrains: [12000, 1.47, screeGrains],
  burnerJet: [9600, 1.03, burnerJet],
  harborDiesel: [8000, 2.21, harborDiesel],
  quaySlap: [10000, 1.77, quaySlap],
  yardRigging: [12000, 1.43, yardRigging],
  tugWake: [9600, 1.07, tugWake],
  glacierCreak: [9600, 1.83, glacierCreak],
  cableSing: [10000, 1.63, cableSing],
  spindriftIce: [13000, 1.23, spindriftIce],
  powderThump: [8000, .91, powderThump],
  alleyStill: [8000, 1.97, alleyStill],
  ceramicRoof: [11500, 1.59, ceramicRoof],
  silkDrizzle: [12800, 1.23, silkDrizzle],
  rainChain: [12000, 1.43, rainChain],
  magmaVent: [8000, 2.09, magmaVent],
  fumaroleJet: [10000, 1.59, fumaroleJet],
  basaltCrackle: [13200, 1.27, basaltCrackle],
  boltRip: [11025, 1.01, boltRip],
};
