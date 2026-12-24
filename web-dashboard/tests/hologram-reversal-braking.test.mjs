import assert from 'node:assert/strict';
import test from 'node:test';
import { presentationEye } from '../../ios-app/Renderer/presentation-eye.js';
import { defaults } from '../hologram/eye.js';

const flat = {
  ...defaults, mode: 'flat', window: true, widthMm: 290.53, heightMm: 188.8445,
  auto: true, tabletop: true, mirror: false, instrument: false, gentle: false,
  hinge: .5, stripMm: 0, angle: 180, eyeX: 0, eyeY: 0, eyeZ: 550,
};
const folded = {
  ...defaults, mode: 'duo', auto: true, tabletop: true, viewResponse: 'window',
  gentle: false, angle: 125.83,
};
const ease = t => .5 - .5 * Math.cos(Math.PI * Math.min(1, Math.max(0, t)));
const diff = a => a.slice(1).map((v, i) => v - a[i]);
const peak = a => Math.max(...a.map(Math.abs));
const rms = a => Math.sqrt(a.reduce((sum, x) => sum + x * x, 0) / a.length);
const mean = a => a.reduce((sum, x) => sum + x, 0) / a.length;

function replay({
  fps = 30, hz = 60, latency = 72, jitter = 1, phase = 0,
  settings = flat, motion, event, latFn, seconds = 2.4, snapshotAt,
}) {
  const observer = presentationEye();
  const dt = 1000 / hz;
  const rows = [];
  const raw = [];
  let n = 0, copy, lastTime = null;
  for (let i = 0; i < hz * seconds; i++) {
    const now = i * dt;
    const dispatch = now - 16 - 1.2 * jitter * Math.sin(i * .49);
    while (true) {
      const capture = (n + phase) * 1000 / fps
        + (1.4 * Math.sin(n * .81) + .7 * Math.cos(n * .74)) * jitter;
      const delay = latFn
        ? latFn(capture, n)
        : latency + (6 * Math.sin(n * .93) + 2 * Math.cos(n * 1.36)) * jitter;
      const arrival = capture + delay;
      if (arrival > dispatch) break;
      const time = capture + (.9 * Math.sin(n * 1.56) + .4 * Math.cos(n * .51)) * jitter;
      const [x, y, z] = motion(capture, n);
      const sample = { time, valid: true, world: true, x, y, z };
      if (event?.(sample, n, capture) !== false) {
        observer.receive(sample, arrival, settings);
        copy?.receive(sample, arrival, settings);
        if (sample.valid) {
          lastTime = time;
          raw.push({ time, arrival, x, y, z });
        }
      }
      n++;
    }
    const pose = observer.sample(now, dt, settings);
    if (copy) assert.deepEqual(copy.sample(now, dt, settings), pose);
    if (!copy && snapshotAt !== undefined && now >= snapshotAt) {
      copy = presentationEye();
      copy.restore(JSON.parse(JSON.stringify(observer.capture())));
    }
    if (!pose.held && pose.valid) assert.equal(pose.time, lastTime);
    rows.push({ now, ...pose, ...pose.eye });
  }
  return { rows, raw };
}

function crossing(rows, at, direction, read = r => r.y) {
  const i = rows.findIndex(r => r.now > at - 100 && read(r) * direction > 0);
  assert.ok(i > 0);
  const a = rows[i - 1], b = rows[i];
  const va = read(a), vb = read(b);
  return a.now - (b.now - a.now) * va / (vb - va) - at;
}

function peakInfo(rows, start, end, read = r => r.y) {
  let value = -Infinity, at = 0;
  for (const r of rows) {
    if (r.now < start || r.now > end) continue;
    const v = read(r);
    if (v > value) { value = v; at = r.now; }
  }
  return { value, at };
}

const reversal = (speed, peakAt = 1200, peakY = 55) => t => [
  0, Math.max(-peakY, peakY - Math.abs(t - peakAt) * speed), 0,
];
const abruptStop = (speed, stopAt = 1200, peakY = 55) => t => [
  0, Math.min(peakY, Math.max(0, peakY + (t - stopAt) * speed)), 0,
];

test('Abrupt sign reversals bound peak overshoot across rates and latencies while keeping causal displayed timing', t => {
  for (const [fps, hz, latency, limit] of [
    [30, 60, 72, 2.7],
    [30, 60, 23, 0.95],
    [30, 120, 72, 2.7],
    [24, 60, 72, 3.0],
    [15, 60, 72, 3.1],
    [60, 60, 72, 0.7],
    [60, 120, 23, 0.5],
  ]) {
    const overs = [], peakLags = [], crossLags = [], rawPeakOffsets = [];
    for (let p = 0; p < 5; p++) {
      const { rows, raw } = replay({
        fps, hz, latency, phase: p / 5, motion: reversal(.16), snapshotAt: 1300,
      });
      const shownPeak = peakInfo(rows, 950, 1750);
      const rawPeak = raw.reduce((best, r) => (r.y > best.y ? r : best), { y: -Infinity, time: 0 });
      const returnAt = 1200 + 30 / .16;
      const returnLeg = rows.filter(r => r.now >= 1250);
      const lag = crossing(returnLeg, returnAt, -1, r => r.y - 25);
      const rawIdx = raw.findIndex(r => r.time >= 1200 && r.y < 25);
      const rawA = raw[rawIdx - 1], rawB = raw[rawIdx];
      const rawReturn = rawA.time - (rawB.time - rawA.time) * (rawA.y - 25) / (rawB.y - rawA.y);
      overs.push(shownPeak.value - 55);
      peakLags.push(shownPeak.at - rawPeak.time);
      rawPeakOffsets.push(Math.abs(rawPeak.time - 1200));
      crossLags.push(returnAt + lag - rawReturn);
    }
    const avgOver = mean(overs);
    const avgPeakLag = mean(peakLags);
    const avgReturnLag = mean(crossLags);
    t.diagnostic(JSON.stringify({
      fps, hz, latency, avgOver, maxOver: Math.max(...overs), avgPeakLag,
      maxRawPeakOffset: Math.max(...rawPeakOffsets), avgReturnLag,
    }));
    assert.ok(avgOver < limit, `${fps}/${hz} at ${latency} ms overshot by ${avgOver.toFixed(3)} mm (limit ${limit})`);
    assert.ok(avgPeakLag > latency && avgPeakLag < latency + 115,
      `Displayed peak lagged raw peak by ${avgPeakLag.toFixed(1)} ms at ${latency} ms delivery`);
    assert.ok(avgReturnLag > latency && avgReturnLag < latency + 95,
      `Displayed return crossing lagged raw capture by ${avgReturnLag.toFixed(1)} ms`);
  }
});

test('Abrupt stops and axis-symmetric reversals settle cleanly on flat and folded window tracking', t => {
  for (const [label, settings, offset] of [
    ['flat', flat, { x: 0, y: 0, z: 550 }],
    ['folded', folded, { x: 0, y: 260, z: 350 }],
  ]) {
    const overs = [];
    for (let p = 0; p < 5; p++) {
      const { rows } = replay({
        fps: 30, hz: 60, latency: 72, phase: p / 5, settings, motion: abruptStop(.22),
      });
      const shownPeak = peakInfo(rows, 950, 1900, r => r.y - offset.y);
      overs.push(shownPeak.value - 55);
      assert.ok(Math.abs((rows.at(-1).y - offset.y) - 55) < .05);
    }
    const avgOver = mean(overs);
    t.diagnostic(JSON.stringify({ label, stopOvershoot: avgOver }));
    assert.ok(avgOver < 4.6, `${label} abrupt stop overshot by ${avgOver.toFixed(3)} mm`);
  }
  const axisPeaks = [];
  for (const [sign, axis] of [[1, 'x'], [-1, 'x'], [1, 'y'], [-1, 'y'], [1, 'z'], [-1, 'z']]) {
    const base = axis === 'z' ? 550 : 0;
    const motion = t => {
      const v = sign * Math.max(-55, 55 - Math.abs(t - 1200) * .22);
      return [axis === 'x' ? v : 0, axis === 'y' ? v : 0, axis === 'z' ? v : 0];
    };
    const { rows } = replay({ motion });
    const shownPeak = peakInfo(rows, 950, 1750, r => sign * (r[axis] - base));
    axisPeaks.push(shownPeak.value - 55);
  }
  for (const value of axisPeaks) {
    assert.ok(Math.abs(value - axisPeaks[0]) < 1e-9);
    assert.ok(value < 4.7);
  }
});

test('Return after a lost sample at a reversal and latency jitter preserve monotonicity and timing', t => {
  const drawn = {};
  for (const loss of ['absent', 'invalid']) {
    let missed = false;
    const { rows, raw } = drawn[loss] = replay({
      fps: 30, hz: 60, latency: 72, motion: reversal(.2),
      event(sample, _n, capture) {
        if (missed || capture < 1190) return;
        missed = true;
        if (loss === 'absent') return false;
        sample.valid = false;
      },
    });
    const shownPeak = peakInfo(rows, 950, 1800);
    assert.ok(rows.every(r => r.now <= 950 || r.now >= 1800 || !r.held));
    assert.ok(shownPeak.value - 55 < 3.6, `${loss} reversal overshot by ${(shownPeak.value - 55).toFixed(3)} mm`);
    assert.ok(raw.length > 50 && rows.at(-1).y < -40);
  }
  assert.deepEqual(drawn.invalid, drawn.absent);
  const jitterStep = (capture, n) => (capture < 1000 ? 23 : capture < 1600 ? 95 : 23)
    + 12 * Math.sin(n * .93) + 5 * Math.cos(n * 1.37);
  const jitOvers = [];
  for (let p = 0; p < 5; p++) {
    const { rows } = replay({ fps: 30, hz: 60, phase: p / 5, latFn: jitterStep, motion: reversal(.2) });
    jitOvers.push(peakInfo(rows, 950, 1800).value - 55);
  }
  const skewed = replay({ fps: 30, hz: 60, latency: -3, jitter: 0, motion: reversal(.2) });
  assert.ok(skewed.rows.every(r => Number.isFinite(r.y) && (!r.valid || r.age >= 0)));
  t.diagnostic(JSON.stringify({ jitterStepOvershoot: mean(jitOvers) }));
  assert.ok(mean(jitOvers) < 4.0, `Latency jitter step overshot by ${mean(jitOvers).toFixed(3)} mm`);
});

test('Valid neighbors keep smooth glide cadence, low turn jerk, and raw-to-displayed crossing timing', t => {
  const glide = time => {
    const side = ease((time - 50) / 480);
    return [-64 * side, .16 * (Math.min(1750, Math.max(650, time)) - 1200) * side, 0];
  };
  const { rows: gRows, raw: gRaw } = replay({
    settings: { ...flat, gentle: true }, motion: glide, seconds: 2.1,
  });
  const gLeg = gRows.filter(r => r.now >= 1000 && r.now < 1800);
  const gStep = diff(gLeg.map(r => r.y));
  const gSpeeds = gStep.filter((_, i) => Math.abs(gLeg[i].y) > 10 && Math.abs(gLeg[i + 1].y) > 10);
  const variation = rms(gSpeeds.map(x => x - .49 * .16 * 1000 / 60));
  const displayedLag = crossing(gLeg, 1200, 1);
  const rawCrossIndex = gRaw.findIndex(r => r.time > 1100 && r.y > 0);
  const rawA = gRaw[rawCrossIndex - 1], rawB = gRaw[rawCrossIndex];
  const rawCrossTime = rawA.time - (rawB.time - rawA.time) * rawA.y / (rawB.y - rawA.y);
  const displayedCrossTime = 1200 + displayedLag;
  t.diagnostic(JSON.stringify({
    variation, rawCrossTime, displayedCrossTime,
    displayedMinusRawMs: displayedCrossTime - rawCrossTime,
  }));
  assert.ok(gStep.every(v => v > 0));
  assert.ok(variation < .08, `Glide cadence error ${variation.toFixed(4)} mm RMS`);
  assert.ok(displayedLag > 0 && displayedLag < 100);
  assert.ok(displayedCrossTime - rawCrossTime > 72 && displayedCrossTime - rawCrossTime < 100);

  const sweep = (time, n) => [
    -64 * ease(time / 480) + .9 * Math.sin(n * 1.88),
    -55 * ease((time - 270) / 490) + 110 * ease((time - 820) / 700) - 110 * ease((time - 1520) / 700)
      + .61 * Math.sin(n * 1.29),
    Math.sin(n * .74),
  ];
  const { rows: sRows } = replay({ fps: 30, hz: 60, motion: sweep, seconds: 3.5 });
  const sLeg = sRows.filter(r => r.now >= 820 && r.now < 2500);
  const sAcc = diff(diff(sLeg.map(r => r.y)));
  const sJerk = rms(diff(sAcc));
  const sOver = peak(sLeg.map(r => r.y)) - 55;
  t.diagnostic(JSON.stringify({ sweepPeakAcc: peak(sAcc), sweepJerk: sJerk, sweepOvershoot: sOver }));
  assert.ok(peak(sAcc) < 1 && sJerk < .28 && sOver < 2);
});
