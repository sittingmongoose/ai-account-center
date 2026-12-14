import assert from 'node:assert/strict';
import test from 'node:test';
import { barSeconds, scoreBar, scoreClock, scorePosition } from '../hologram/score.js';
import { scenes } from '../hologram/score-scenes.js';

const kinds = Object.keys(scenes);

function makeContext(recorded = false) {
  const sources = [];
  const param = (init = 0) => ({
    value: init,
    events: [],
    setValueAtTime(value, time) { this.events.push([value, time]); },
    linearRampToValueAtTime(value, time) { this.events.push([value, time]); },
    setValueCurveAtTime(values, time, duration) {
      this.curve = values;
      for (let i = 0; i < values.length; i++) {
        this.events.push([values[i], time + duration * i / (values.length - 1)]);
      }
    },
  });
  const node = () => ({
    connect(output) { this.output = output; return output; },
    disconnect() { this.output = null; },
  });
  const context = {
    sampleRate: 24000,
    createPeriodicWave(real, imaginary) { return { real, imaginary }; },
    createGain: () => ({ ...node(), gain: param(1) }),
    createStereoPanner: () => ({ ...node(), pan: param(0) }),
    createOscillator() {
      const s = {
        ...node(), frequency: { value: 0 }, detune: param(0),
        setPeriodicWave(w) { this.wave = w; },
        start(t) { this.startTime = t; },
        stop(t) { this.stopTime = t; },
      };
      sources.push(s);
      return s;
    },
    ...(recorded ? {
      createBuffer(ch, size, rate) {
        const data = new Float32Array(size);
        return { duration: size / rate, sampleRate: rate, getChannelData: () => data };
      },
      createBufferSource() {
        const s = {
          ...node(), playbackRate: param(1), detune: param(0), loop: false, loopStart: 0, loopEnd: 0,
          start(t) { this.startTime = t; },
          stop(t) { this.stopTime = t; },
        };
        sources.push(s);
        return s;
      },
    } : {}),
  };
  return { context, sources };
}

function capture(kind, numBars = 64, recorded = true) {
  const { context, sources } = makeContext(recorded);
  const bars = [];
  for (let i = 0; i < numBars; i++) {
    const when = 1 + i * barSeconds(kind);
    const first = sources.length;
    scoreBar(context, {}, when, i, kind);
    const voices = sources.slice(first);
    for (const voice of voices) assert.equal(voice.output.gain.value, 0, 'silence before the scheduled attack');
    bars.push({ index: i, when, voices });
  }
  return { bars, sources };
}

const peakGain = source => Math.max(...source.output.gain.events.map(([g]) => g));
const panOf = source => source.output.output.pan.events[0][0];
const foreground = bar => bar.voices.filter(v => v.startTime > bar.when && peakGain(v) > 0.02);

test('all eight tempos keep the harmonic position through a scene change and align an imminent downbeat', () => {
  assert.equal(new Set(kinds.map(barSeconds)).size, 8);
  for (const from of kinds) for (const to of kinds) {
    const previous = scoreClock(null, from, .024);
    const ready = previous.origin + 31.53 * barSeconds(from);
    const clock = scoreClock(previous, to, ready);
    const midway = scorePosition(clock.origin, ready, to);
    assert.equal(midway.when, ready);
    assert.equal(midway.index, 31);
    assert.ok(Math.abs(midway.elapsed / barSeconds(to) - .53) < 1e-12);
    const returning = scoreClock(clock, from, ready);
    assert.ok(Math.abs(returning.origin - previous.origin) < 1e-10);
    const next = previous.origin + 32 * barSeconds(from);
    const late = scoreClock(previous, to, next - .35);
    const after = scorePosition(late.origin, next - .35, to);
    assert.equal(after.index, 32);
    assert.ok(Math.abs(after.when - next) < 1e-10);
    assert.equal(after.elapsed, 0);
  }
});

test('seeking into a phrase preserves future solo timing, pad weight and the release of every part', () => {
  for (const kind of kinds) {
    const {bars}=capture(kind,16,true);
    for (const bar of bars) for (const offset of [.18,1.97,4.15,barSeconds(kind)-.361,barSeconds(kind)-.09]) {
      const ready=bar.when+offset;
      const entry=scorePosition(1,ready,kind);
      const {context,sources}=makeContext(true);
      scoreBar(context,{},entry.when,entry.index,kind,entry.elapsed,'columns');
      assert.ok(sources.every(v=>v.startTime>=ready && v.stopTime>v.startTime));
      for(const voice of sources) {
        assert.equal(voice.output.gain.value,0,'silence before a resumed note');
        const events=voice.output.gain.events;
        assert.ok(events.slice(1).every(([g,t],i)=>t>events[i][1] && g>=0 && g<.18));
        assert.equal(events.at(-1)[0],0);
      }
      if(offset>barSeconds(kind)-.36) {
        assert.equal(entry.index,bar.index+1);
        assert.ok(Math.abs(entry.when-bar.when-barSeconds(kind))<1e-10);
        continue;
      }
      const attacks=voices=>voices.map(v=>v.startTime.toFixed(5));
      assert.deepEqual(attacks(sources.filter(v=>v.startTime>ready)),attacks(bar.voices.filter(v=>v.startTime>ready)));
      assert.deepEqual(sources.filter(v=>v.startTime===ready).map(peakGain),bar.voices.filter(v=>v.startTime===bar.when).map(peakGain));
    }
  }
});

test('the final Cove phrase recalls the rising fourth and resolves to the home chord before the room rings out',()=>{
  const bar=capture('ring',16,false).bars[15];
  const pitch=voice=>Math.round(69+12*Math.log2(voice.frequency.value/440));
  const notes=bar.voices.filter(v=>v.startTime>bar.when).sort((a,b)=>a.startTime-b.startTime);
  assert.deepEqual(notes.map(pitch),[64,69,60,57]);
  assert.ok(notes.at(-1).startTime>bar.when+4.4 && notes.at(-1).startTime<bar.when+4.95);
  assert.deepEqual(bar.voices.filter(v=>v.startTime===bar.when).map(pitch),[33,40,52,60]);
});

test('bar-8 climax phrasing follows actual pitch contour and widens solo dynamic life across all eight worlds', () => {
  const ascending = ['skyline', 'ribbon', 'stack', 'beams', 'heat'];
  for (const kind of kinds) {
    const { bars } = capture(kind, 16, true);
    const b8Lead = foreground(bars[8]).filter(v => panOf(v) < 0);
    const pks = b8Lead.map(peakGain);
    assert.equal(pks.length, 4, kind);
    if (ascending.includes(kind)) {
      assert.ok(pks[0] < pks[1] && pks[1] < pks[2] && pks[2] < pks[3], `${kind} bar 8 crescendo ${pks}`);
    } else if (kind === 'deck' || kind === 'ring') {
      assert.ok(pks[2] > pks[1] && pks[2] > pks[3] && pks[1] > pks[0], `${kind} bar 8 arch ${pks}`);
    } else if (kind === 'columns') {
      assert.ok(pks[1] > pks[0] && pks[1] > pks[2] && pks[2] > pks[3], `columns bar 8 fourth-and-sigh ${pks}`);
    }
    const allSoloPeaks = bars.flatMap(b => foreground(b).filter(v => panOf(v) < 0).map(peakGain));
    const dbRange = 20 * Math.log10(Math.max(...allSoloPeaks) / Math.min(...allSoloPeaks));
    assert.ok(dbRange >= 8.5, `${kind} solo dynamic range ${dbRange.toFixed(1)} dB < 8.5 dB`);
  }
});

test('each world expresses distinct articulation, harmonic landmarks, zero onset collisions, and idiomatic inflection', () => {
  const landmarks = [
    ['stack', 11, 14],
    ['beams', 11, 14],
    ['ribbon', 9, 12],
    ['ring', 6, 13],
  ];
  for (const [kind, hiBar, loBar] of landmarks) {
    const { bars } = capture(kind, 16, true);
    const hiPeak = Math.max(...foreground(bars[hiBar]).map(peakGain));
    const loPeak = Math.max(...foreground(bars[loBar]).map(peakGain));
    assert.ok(hiPeak > loPeak * 1.3, `${kind} landmark bar ${hiBar} (${hiPeak}) vs ${loBar} (${loPeak})`);
  }

  for (const kind of ['skyline', 'stack', 'deck', 'beams']) {
    const { bars } = capture(kind, 16, true);
    const leadDurs = bars.flatMap(b => foreground(b).filter(v => panOf(v) < 0).map(v => v.stopTime - v.startTime));
    assert.ok(Math.max(...leadDurs) - Math.min(...leadDurs) >= 1, `${kind} decayed ring/damp range`);
  }

  for (const kind of kinds) {
    const { bars } = capture(kind, 64, true);
    for (const b of bars) {
      const solos = foreground(b);
      const left = solos.filter(v => panOf(v) < 0);
      const right = solos.filter(v => panOf(v) > 0);
      for (const a of left) {
        for (const c of right) {
          assert.ok(Math.abs(a.startTime - c.startTime) >= 0.06, `${kind} bar ${b.index} collision`);
        }
      }
    }
  }

  const { bars: ribbonBars } = capture('ribbon', 16, true);
  const r0Lead = foreground(ribbonBars[0]).filter(v => panOf(v) < 0);
  assert.ok(r0Lead[1].detune.curve[0] < -5, 'rising fourth leans from below');
  assert.ok(r0Lead[2].detune.curve[0] > 0, 'falling step settles from above');
  assert.ok(r0Lead[0].stopTime < r0Lead[1].startTime + 0.01, 'sustained flute breathes before rising fourth');

  const { bars: deckBars } = capture('deck', 16, true);
  const d0Lead = foreground(deckBars[0]).filter(v => panOf(v) < 0);
  assert.ok(d0Lead[1].detune.events[0][0] > d0Lead[0].detune.events[0][0], 'zither accents rising fourth with wider silk bend');
});

test('bar-7 clearing breathes before bar 8 and voice-leading shapes pad releases cleanly', () => {
  for (const kind of kinds) {
    const { bars } = capture(kind, 17, false);
    const b7 = bars[7];
    assert.ok(b7.voices.every(v => v.startTime === b7.when), `${kind} bar 7 has only pads`);
    assert.equal(b7.voices.length, 5, `${kind} bar 7 swells with inner viola`);
    for (const pad of b7.voices) {
      const ev = pad.output.gain.events;
      const pk = Math.max(...ev.map(([g]) => g));
      const atEnd = ev.find(([, t]) => Math.abs(t - (b7.when + barSeconds(kind))) < 1e-6)[0];
      assert.ok(atEnd / pk <= 0.7, `${kind} bar 7 exhales cleanly before bar 8`);
      assert.ok(pad.stopTime - (b7.when + barSeconds(kind)) <= 1.25, `${kind} bar 7 releases cleanly`);
    }
    const b15Pads = bars[15].voices.filter(v => v.startTime === bars[15].when);
    assert.ok(b15Pads.every(v => v.stopTime - (bars[15].when + barSeconds(kind)) >= 1.85), `${kind} bar 15 overlaps seamlessly into bar 16`);
  }
});

test('four 16-bar cycles deliver distinct musical returns with deterministic seek and bounded budgets', () => {
  for (const kind of kinds) {
    const { bars, sources } = capture(kind, 64, true);
    const cycleSig = c => bars.slice(c * 16, c * 16 + 16).map(b =>
      foreground(b).map(v => `${(v.startTime - b.when).toFixed(3)}:${peakGain(v).toFixed(3)}:${panOf(v).toFixed(2)}`).join(','),
    ).join('|');
    assert.equal(new Set([0, 1, 2, 3].map(cycleSig)).size, 4, `${kind} four unique cycles`);

    const openSig = idx => foreground(bars[idx]).map(v => `${(v.startTime - bars[idx].when).toFixed(3)}:${peakGain(v).toFixed(3)}`).join(',');
    assert.equal(new Set([0, 16, 32, 48].map(openSig)).size, 4, `${kind} four distinct opening returns`);

    const b10Pan0 = panOf(foreground(bars[10])[0]);
    const b42Pan0 = panOf(foreground(bars[42])[0]);
    assert.ok(b10Pan0 < 0 && b42Pan0 > 0, `${kind} Cycle 2 bar 42 swaps spotlight`);

    for (const target of [0, 7, 16, 37, 42, 51]) {
      const { context, sources: seekSources } = makeContext(true);
      const when = 1 + target * barSeconds(kind);
      scoreBar(context, {}, when, target, kind);
      const seq = bars[target].voices;
      assert.equal(seekSources.length, seq.length, `${kind} seek bar ${target} voice count`);
      for (let i = 0; i < seq.length; i++) {
        assert.equal(seekSources[i].startTime, seq[i].startTime);
        assert.equal(seekSources[i].stopTime, seq[i].stopTime);
        assert.deepEqual(seekSources[i].output.gain.events, seq[i].output.gain.events);
        assert.deepEqual(seekSources[i].output.output.pan.events, seq[i].output.output.pan.events);
      }
    }

    for (let c = 0; c < 4; c++) {
      const tot = bars.slice(c * 16, c * 16 + 16).reduce((sum, b) => sum + b.voices.length, 0);
      assert.ok(tot <= 144, `${kind} cycle ${c} total voices ${tot} > 144`);
    }
    for (const b of bars) {
      assert.ok(b.voices.length <= 12, `${kind} bar ${b.index} voices ${b.voices.length} > 12`);
      for (const s of b.voices) {
        assert.ok(s.startTime >= b.when && s.startTime < b.when + barSeconds(kind));
        assert.ok(s.stopTime > s.startTime && s.stopTime <= b.when + barSeconds(kind) + 2);
        assert.ok(Math.abs(panOf(s)) <= 1);
        const ev = s.output.gain.events;
        assert.deepEqual(ev[0], [0, s.startTime]);
        assert.deepEqual(ev.at(-1), [0, s.stopTime]);
        for (let j = 1; j < ev.length; j++) {
          assert.ok(ev[j][1] > ev[j - 1][1]);
          assert.ok(ev[j][0] >= 0 && ev[j][0] < 0.18);
        }
        const dev = s.detune.events;
        for (let j = 0; j < dev.length; j++) {
          assert.ok(Math.abs(dev[j][0]) <= 25);
          if (j > 0) assert.ok(dev[j][1] > dev[j - 1][1]);
        }
      }
    }
    for (const s of sources) {
      let active = 0;
      for (const v of sources) if (v.startTime <= s.startTime && v.stopTime > s.startTime) active++;
      assert.ok(active <= 16, `${kind} simultaneous active voices ${active} > 16`);
    }
  }
});

test('real sampled-orchestra stereo mix stays clean, balanced, wide, and dynamically shaped across all eight worlds', () => {
  const rate = 6000;
  for (const kind of kinds) {
    const { context, sources } = makeContext(true);
    for (let i = 0; i < 17; i++) scoreBar(context, {}, i * barSeconds(kind), i, kind);
    const period = barSeconds(kind);
    const total = Math.round(17 * period * rate);
    const L = new Float32Array(total), R = new Float32Array(total);
    const soloL = new Float32Array(total), soloR = new Float32Array(total);
    for (const s of sources) {
      if (!s.buffer) continue;
      const buf = s.buffer.getChannelData(0), ev = s.output.gain.events;
      const pan = panOf(s), angle = (1 + pan) * Math.PI / 4;
      const gL = Math.cos(angle), gR = Math.sin(angle);
      const isSolo = s.stopTime - s.startTime <= barSeconds(kind);
      const i0 = Math.max(0, Math.round(s.startTime * rate));
      const i1 = Math.min(total, Math.round(s.stopTime * rate));
      const step = s.playbackRate.value * (s.buffer.sampleRate / rate);
      const lS = s.loopStart * s.buffer.sampleRate;
      const lE = (s.loopEnd || s.buffer.duration) * s.buffer.sampleRate;
      const lL = lE - lS;
      let pos = 0, seg = 1;
      for (let idx = i0; idx < i1; idx++) {
        const t = idx / rate;
        while (seg + 1 < ev.length && ev[seg][1] < t) seg++;
        const [v0, t0] = ev[seg - 1], [v1, t1] = ev[seg];
        const gain = t1 > t0 ? v0 + (v1 - v0) * Math.min(1, Math.max(0, (t - t0) / (t1 - t0))) : v1;
        if (s.loop && pos >= lE - 1) pos = lS + ((pos - lS) % lL);
        const fi = Math.floor(pos);
        if (fi >= buf.length - 1) break;
        const sample = (buf[fi] + (buf[fi + 1] - buf[fi]) * (pos - fi)) * gain;
        L[idx] += sample * gL;
        R[idx] += sample * gR;
        if (isSolo) { soloL[idx] += sample * gL; soloR[idx] += sample * gR; }
        pos += step;
      }
    }
    const rms = (a, b, arrL = L, arrR = R) => {
      const s0 = Math.round(a * rate), s1 = Math.round(b * rate);
      let sq = 0;
      for (let i = s0; i < s1; i++) sq += arrL[i] ** 2 + arrR[i] ** 2;
      return Math.sqrt(sq / (2 * (s1 - s0)));
    };
    let peak = 0, sideSq = 0;
    for (let i = 0; i < total; i++) {
      peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
      sideSq += (L[i] - R[i]) ** 2;
    }
    const avg = rms(0, 16 * period);
    const stereo = Math.sqrt(sideSq / total);
    const b7to8Db = 20 * Math.log10((rms(8 * period, (8 + 2/3) * period) + 1e-9) / (rms(7.8 * period, 8 * period) + 1e-9));
    const soloClimaxVsDuskDb = 20 * Math.log10((rms(8 * period, 11 * period, soloL, soloR) + 1e-9) / (rms(12 * period, 16 * period, soloL, soloR) + 1e-9));
    assert.ok(peak > 0.12 && peak < 0.65, `${kind} peak ${peak}`);
    assert.ok(avg > 0.024 && avg < 0.045, `${kind} avg RMS ${avg}`);
    assert.ok(stereo > 0.01, `${kind} stereo ${stereo}`);
    assert.ok(b7to8Db >= 4.5, `${kind} bar-7->8 lift ${b7to8Db.toFixed(1)} dB`);
    assert.ok(soloClimaxVsDuskDb >= 4.5, `${kind} solo climax vs dusk ${soloClimaxVsDuskDb.toFixed(1)} dB`);
  }
});
