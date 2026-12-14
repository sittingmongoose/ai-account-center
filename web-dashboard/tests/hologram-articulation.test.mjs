import assert from 'node:assert/strict';
import test from 'node:test';
import { barSeconds, scoreBar } from '../hologram/score.js';
import { scenes } from '../hologram/score-scenes.js';
import { sampleNote } from '../hologram/orchestra.js';
import { orchestra } from '../hologram/sound-bank.js';

const rate = 24000;
const kinds = Object.keys(scenes);
const held = new Set(['cello', 'viola', 'flute', 'clarinet', 'horn']);

function param(value = 0) {
  return {
    value, events: [],
    setValueAtTime(v, t) { this.events.push(['set', v, t]); },
    linearRampToValueAtTime(v, t) { this.events.push(['ramp', v, t]); },
    setValueCurveAtTime(c, t, d) { this.events.push(['curve', Float32Array.from(c), t, d]); },
  };
}

function automation(p, t0, n) {
  const out = new Float32Array(n);
  let v = p.value, at = -Infinity, k = 0;
  const ev = p.events;
  for (let i = 0; i < n; i++) {
    const t = t0 + i / rate;
    while (k < ev.length) {
      const e = ev[k];
      if (e[0] === 'set' && e[2] <= t) { v = e[1]; at = e[2]; k++; continue; }
      if (e[0] === 'ramp' && e[2] <= t) { v = e[1]; at = e[2]; k++; continue; }
      if (e[0] === 'curve' && e[2] + e[3] <= t) { v = e[1].at(-1); at = e[2] + e[3]; k++; continue; }
      break;
    }
    const e = ev[k];
    if (!e || e[0] === 'set') out[i] = v;
    else if (e[0] === 'ramp') out[i] = t <= at ? v : v + (e[1] - v) * (t - at) / (e[2] - at);
    else if (t < e[2]) out[i] = v;
    else {
      const x = (t - e[2]) / e[3] * (e[1].length - 1), j = Math.floor(x);
      out[i] = e[1][j] + (e[1][Math.min(j + 1, e[1].length - 1)] - e[1][j]) * (x - j);
    }
  }
  return out;
}

function context() {
  const sources = [];
  const node = data => ({ ...data, connect(o) { this.output = o; return o; }, disconnect() {} });
  const ctx = {
    sampleRate: rate,
    createBuffer(c, n, r) { const d = new Float32Array(n); return { duration: n / r, sampleRate: r, getChannelData: () => d }; },
    createPeriodicWave: (real, imag) => ({ imag }),
    createGain: () => node({ gain: param(1) }),
    createStereoPanner: () => node({ pan: param(0) }),
    createOscillator() {
      const s = node({ frequency: { value: 0 }, detune: param(), setPeriodicWave(w) { this.wave = w; }, start(t) { this.startTime = t; this.offset = 0; }, stop(t) { this.stopTime = t; } });
      sources.push(s);
      return s;
    },
    createBufferSource() {
      const s = node({ playbackRate: param(1), detune: param(), loop: false, loopStart: 0, loopEnd: 0, start(t, o = 0) { this.startTime = t; this.offset = o; }, stop(t) { this.stopTime = t; } });
      sources.push(s);
      return s;
    },
  };
  const names = new Map();
  for (const [name, takes] of Object.entries(orchestra)) for (const take of takes) {
    names.set(sampleNote(ctx, name, 440 * 2 ** ((take[0] - 69) / 12)).buffer, [name, take[0]]);
  }
  return { ctx, sources, names };
}

function render(s) {
  const n = Math.max(1, Math.round((s.stopTime - s.startTime) * rate));
  const gain = automation(s.output.gain, s.startTime, n), cents = automation(s.detune, s.startTime, n);
  const out = new Float32Array(n);
  if (s.buffer) {
    const d = s.buffer.getChannelData(0), end = s.loopEnd * rate, span = (s.loopEnd - s.loopStart) * rate;
    let pos = s.offset * rate;
    for (let i = 0; i < n; i++) {
      if (s.loop && pos >= end - 1) pos -= span;
      const j = Math.floor(pos);
      if (j >= d.length - 1) break;
      out[i] = (d[j] + (d[j + 1] - d[j]) * (pos - j)) * gain[i];
      pos += s.playbackRate.value * 2 ** (cents[i] / 1200);
    }
  } else {
    let phase = 0;
    for (let i = 0; i < n; i++) {
      let v = 0;
      for (let k = 1; k < s.wave.imag.length; k++) v += s.wave.imag[k] * Math.sin(k * phase);
      out[i] = v * gain[i];
      phase += 2 * Math.PI * s.frequency.value * 2 ** (cents[i] / 1200) / rate;
    }
  }
  return out;
}

const frames = (x, w = 240) => Float32Array.from({ length: Math.floor(x.length / w) }, (_, f) => {
  let e = 0;
  for (let i = f * w; i < f * w + w; i++) e += x[i] * x[i];
  return Math.sqrt(e / w);
});
const db = x => 20 * Math.log10(x + 1e-9);
const mean = a => a.reduce((s, x) => s + x, 0) / a.length;
const median = a => [...a].sort((x, y) => x - y)[a.length >> 1];
const pan = s => s.output.output.pan.events[0][1];
const peak = s => Math.max(...s.output.gain.events.filter(e => e[0] !== 'curve').map(e => e[1]));

function perform(kind, count = 64) {
  const { ctx, sources, names } = context();
  const bars = [];
  for (let i = 0; i < count; i++) {
    const when = 1 + i * barSeconds(kind), first = sources.length;
    scoreBar(ctx, {}, when, i, kind);
    bars.push({ when, voices: sources.slice(first) });
  }
  for (const s of sources) {
    [s.name, s.take] = s.buffer ? names.get(s.buffer) : ['synth', 0];
    s.pitch = s.buffer ? s.take + 12 * Math.log2(s.playbackRate.value) : 69 + 12 * Math.log2(s.frequency.value / 440);
  }
  const lines = bars.map(({ when, voices }) => {
    const solo = voices.filter(v => v.startTime > when && v.stopTime - v.startTime <= barSeconds(kind));
    return [solo.filter(v => pan(v) < 0), solo.filter(v => pan(v) > 0)];
  });
  return { bars, lines, sources };
}

function measure(kind) {
  const { bars, lines, sources } = perform(kind);
  const rises = [], dips = [], depth = [], yields = [], tones = [], entered = [];
  for (const line of lines.flat()) {
    line.forEach((v, i) => {
      if (!held.has(v.name)) return;
      const env = frames(render(v));
      entered.push(v.offset > 0);
      rises.push(mean(Array.from(env.slice(2, 7))) / mean(Array.from(env.slice(15, 30))));
      const near = orchestra[v.name].reduce((a, b) => Math.abs(v.pitch - a[0]) < Math.abs(v.pitch - b[0]) ? a : b)[0];
      tones.push(near === v.take ? 0 : v.pitch - v.take);
      const curve = v.detune.events.find(e => e[0] === 'curve');
      if (curve && v.stopTime - v.startTime > .9) {
        const tail = curve[1].slice(curve[1].length >> 1);
        depth.push([(Math.max(...tail) - Math.min(...tail)) / 2, peak(v)]);
      }
      const prev = line[i - 1];
      if (prev && held.has(prev.name) && prev.stopTime > v.startTime && Math.abs(v.pitch - prev.pitch) <= 3) {
        const t0 = prev.startTime, n = Math.round((v.stopTime - t0) * rate), mix = new Float32Array(n);
        for (const s of [prev, v]) render(s).forEach((x, k) => { const j = k + Math.round((s.startTime - t0) * rate); if (j < n) mix[j] += x; });
        const env = frames(mix), at = Math.round((v.startTime - t0) * 100);
        const sides = Math.min(mean(Array.from(env.slice(at - 8, at - 2))), mean(Array.from(env.slice(at + 25, at + 45))));
        if (sides > 0) dips.push(db(Math.min(...env.slice(at - 2, at + 20)) / sides));
      }
    });
  }
  bars.forEach((_, b) => {
    const [lead, reply] = lines[b];
    for (const v of lead) if (held.has(v.name)) for (const r of reply) {
      if (r.startTime < v.startTime + .45 || r.startTime > v.stopTime - .85) continue;
      const g = automation(v.output.gain, r.startTime - .02, Math.round(.8 * rate)), low = g[Math.round(.3 * rate)];
      yields.push(db((g[0] * .625 + g.at(-1) * .375) / low) >= 1);
    }
  });
  const order = a => a.map(x => a.filter(y => y < x).length);
  const [dr, pr] = [order(depth.map(d => d[0])), order(depth.map(d => d[1]))];
  const rho = depth.length > 2 ? 1 - 6 * dr.reduce((s, x, i) => s + (x - pr[i]) ** 2, 0) / (depth.length * (depth.length ** 2 - 1)) : 0;
  const quick = rises.filter(r => r >= .75).length / rises.length, slow = rises.filter(r => r <= .5).length / rises.length;
  return {
    kind, notes: rises.length, quick, slow, entered: mean(entered.map(Number)),
    dip: dips.length ? median(dips) : 0, slurs: dips.length,
    vibrato: depth.length ? Math.max(...depth.map(d => d[0])) / Math.max(.1, Math.min(...depth.map(d => d[0]))) : 0, rho,
    yieldDb: yields.length ? mean(yields.map(Number)) : 0, yields: yields.length,
    colours: tones.filter(t => t).length, widest: Math.max(0, ...tones.map(Math.abs)),
    sources,
  };
}

const results = new Map(kinds.map(kind => [kind, measure(kind)]));

test('sustained soloists mix tongued or bowed attacks with slurred entries that speak at once', () => {
  const all = [...results.values()];
  for (const r of all) {
    assert.ok(r.entered >= .15 && r.entered <= .75, `${r.kind} connected share ${r.entered}`);
    assert.ok(r.quick <= .7, `${r.kind} articulated share ${1 - r.quick}`);
  }
  assert.ok(all.filter(r => r.quick >= .1).length >= 6 && mean(all.map(r => r.quick)) >= .2);
});

test('a slur connects stepwise notes without the re-attack dip of a restarted sample', () => {
  for (const r of results.values()) if (r.slurs >= 4) assert.ok(r.dip > -3, `${r.kind} slur dip ${r.dip.toFixed(2)} dB`);
});

test('vibrato widens with the dynamic and varies from note to note', () => {
  for (const r of results.values()) if (r.vibrato) {
    assert.ok(r.vibrato >= 5, `${r.kind} vibrato spread ${r.vibrato}`);
    assert.ok(r.rho >= .45, `${r.kind} vibrato follows dynamics ${r.rho}`);
  }
});

test('the lead yields when the answer speaks over a held note', () => {
  for (const r of results.values()) if (r.yields >= 3) assert.ok(r.yieldDb >= .2, `${r.kind} lead yields in ${r.yieldDb}`);
});

test('accents and soft notes borrow a neighbouring recording within a major third', () => {
  const all = [...results.values()];
  assert.ok(all.filter(r => r.colours >= 3).length >= 5 && all.reduce((s, r) => s + r.colours, 0) >= 60);
  for (const r of all) assert.ok(r.widest < 5, `${r.kind} transposition ${r.widest}`);
});

test('only sustained voices start mid-recording and leave room before the loop wraps', () => {
  for (const r of results.values()) for (const s of r.sources) {
    assert.ok(s.offset >= 0 && (!s.buffer || s.offset < (s.loop ? s.buffer.duration - .2 : .001)), `${r.kind} offset ${s.offset}`);
  }
});
