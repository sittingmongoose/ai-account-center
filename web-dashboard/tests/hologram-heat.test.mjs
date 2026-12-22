import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { report } from '../../scripts/hologram/heat.mjs';

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), 'aac-heat-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function write(path, rows) {
  writeFileSync(path, rows.map(row => JSON.stringify(row)).join('\n') + '\n');
  return path;
}

const sample = (cameraFrames, extra) => ({ sampleMs: 1000, frames: 120, cameraFrames, ...extra });
const capture = (t, rows) => report([write(join(scratch(t), 'capture.jsonl'), rows)]);

test('separate requested rate, actual capture timestamps, camera pressure and callbacks in the same interval', t => {
  const clock = (rate,seconds) => ({ selectedHz:60, pressure:'nominal', factors:0, exposureMs:9,
    minFrameMs:1000/60, maxFrameMs:1000/60, hz:rate, intervals:rate*seconds,
    medianMs:1000/rate, p95Ms:1000/rate, maxMs:1000/rate });
  const result = capture(t, [
    sample(58,{ now:1, captureTiming:clock(60,1) }),
    sample(30,{ now:2, captureTiming:clock(60,1) }),
    sample(62,{ now:4, sampleMs:2000, captureTiming:{...clock(30,2),maxFrameMs:1000/30,pressure:'serious',factors:3} }),
    sample(29,{ now:5, captureTiming:{...clock(30,1),pressure:'serious',factors:3} }),
    sample(30,{ now:6, captureTiming:{selectedHz:60} }),
    sample(60,{ now:7 }),
  ]);
  const timing=result.whole.capture;
  assert.equal(timing.hz,42);
  assert.equal(timing.intervals,210);
  assert.equal(timing.observedSeconds,5);
  assert.equal(timing.unmeasuredSeconds,2);
  assert.equal(timing.selectedHz.min,60);
  assert.equal(timing.medianStepMs.max,1000/30);
  assert.equal(timing.cameraMaxFrameMs.max,1000/30);
  assert.equal(timing.exposureMs.median,9);
  assert.equal(result.whole.camera60.hz,269/7);
  assert.deepEqual(result.legs[0].pressure.map(r=>[r.elapsedSeconds,r.level,r.factors]),[[0,'nominal',0],[3,'serious',3]]);
});

test('capture intent, negotiated rate and low light adaptation stay separate from measured cadence', t => {
  const clock = { requestedHz:60, selectedHz:60, intervals:30, hz:30, autoFrameRateSupported:true };
  const timing = capture(t, [
    sample(30,{ captureTiming:{ ...clock, autoFrameRateEnabled:false } }),
    sample(30,{ captureTiming:{ ...clock, autoFrameRateEnabled:true } }),
    sample(30,{ captureTiming:{ ...clock, selectedHz:30, autoFrameRateSupported:false, autoFrameRateEnabled:false } }),
    sample(30,{ captureTiming:{ hz:30, intervals:30 } }),
  ]).whole.capture;
  assert.equal(timing.requestedHz.min,60);
  assert.equal(timing.selectedHz.min,30);
  assert.equal(timing.hz,30);
  assert.deepEqual(timing.autoFrameRateSeconds,{ enabled:1, disabled:2, unknown:1, supported:2 });
  const old = capture(t,[sample(60)]).whole.capture;
  assert.equal(old.requestedHz.n,0);
  assert.deepEqual(old.autoFrameRateSeconds,{ enabled:0, disabled:0, unknown:1, supported:0 });
  for (const captureTiming of [{requestedHz:0}, {autoFrameRateEnabled:1}, {autoFrameRateSupported:"false"}]) {
    assert.throws(()=>capture(t,[sample(60,{captureTiming})]),/invalid captureTiming/);
  }
});

test('capture timing cannot invent measurements from a selected rate or invalid samples', t => {
  const missing = capture(t,[sample(60),sample(60,{captureTiming:{selectedHz:60}})]);
  assert.equal(missing.whole.capture.hz,null);
  assert.equal(missing.whole.capture.observedSeconds,0);
  assert.equal(missing.whole.capture.exposureMs.n,0);
  assert.deepEqual(missing.legs[0].pressure,[]);
  for (const captureTiming of [true, [], {intervals:1}, {hz:60}, {pressure:2}, {factors:-1},
    {intervals:0,hz:60}, {intervals:1,hz:0}, {maxFrameMs:-1}, {medianMs:18,p95Ms:15}]) {
    assert.throws(()=>capture(t,[sample(60,{captureTiming})]),/invalid captureTiming/);
  }
});

test('counts over covered time preserve strict dips, stalls, missing fields and idle time', t => {
  const result = capture(t, [
    { now: 20, since: 320000 },
    sample(undefined, { now: 21, alignment: true }),
    sample(60, { now: 23, since: 1, fps: 1 }),
    sample(15, { now: 23.5, since: 0, sampleMs: 500, frames: 40 }),
    sample(0, { now: 24.5, frames: 0 }),
    { now: 25, paused: true }, { now: 30, resumed: true },
    sample(59, { now: 31 }), { now: 32, paused: true }, { now: 35 },
  ]);
  const { camera60, render120 } = result.whole;
  assert.equal(result.elapsedLegSeconds, 15);
  assert.equal(result.legs[0].pausedSeconds, 5);
  assert.equal(result.legs[0].teardownSeconds, 3);
  assert.equal(result.whole.sampleSeconds, 4.5);
  assert.equal(result.byPhase.idleAlignment.sampleSeconds, 1);
  assert.equal(result.byPhase.idleAlignment.camera60.hz, null);
  assert.deepEqual(camera60, { frames: 134, seconds: 3.5, hz: 134 / 3.5,
    missingSeconds: 1, zeroFrameSeconds: 1, belowTargetSeconds: 2.5, halfBandSeconds: 0.5 });
  assert.equal(render120.hz, 400 / 4.5);
  assert.equal(render120.zeroFrameSeconds, 1);
  assert.equal(render120.belowTargetSeconds, 1.5);
  assert.equal(result.whole.batterySeconds.unknown, 4.5);
  assert.equal(result.whole.physicalBytes.max, null);
});

test('camera halving needs a full observation and three consecutive low windows without gaps', t => {
  const rows = [60, 30, 30, undefined, 30, 30, 30, 60, 30, 30, 0, 60, 30, 30, 45, 55, 15, 30, 44]
    .map((hz, i) => sample(hz, { now: 100 + i, since: i % 4, name: 'deck' }));
  assert.deepEqual(capture(t, rows).legs[0].halfRate.map(e => e.elapsedSeconds), [16]);
  rows.splice(17, 0, { now: 116.1, paused: true }, { now: 116.2, resumed: true });
  assert.deepEqual(capture(t, rows).legs[0].halfRate, []);
  const untimed = capture(t, [sample(60), sample(30), sample(30), sample(30)]);
  assert.equal(untimed.legs[0].halfRate[0].elapsedSeconds, null);
  assert.equal(untimed.legs[0].halfRate[0].sampleSeconds, 2);
});

test('events on the device clock stay separate from sampled HDR availability, potential and battery state', t => {
  const r = capture(t, [
    { now: 100, thermal: 0, headroom: 2 },
    sample(60, { now: 101, thermal: 1, brightness: 1, headroom: 2, potential: 8,
      batteryState: 'charging', physicalFootprint: 12000, limit: 1.5 }),
    { now: 101.1, headroom: 1, potential: 8 },
    sample(30, { now: 102, thermal: 2, headroom: 1, potential: 8, batteryState: 'full',
      phys_footprint: 16000, batteryLevel: 1, brightness: 0.8 }),
    { now: 103, thermal: 1, headroom: 1.01 },
  ]);
  const leg = r.legs[0];
  assert.deepEqual(leg.thermal.map(e => [e.state, e.elapsedSeconds]), [[0, 0], [1, 1], [2, 2], [1, 3]]);
  assert.deepEqual(leg.hdr.map(e => e.available), [true, false, true]);
  assert.equal(leg.hdr[1].line, 3);
  assert.equal(r.whole.atOneXSeconds, 1);
  assert.equal(r.whole.potential.min, 8);
  assert.equal(r.whole.appliedLimit.min, 1.5);
  assert.equal(r.whole.physicalBytes.max, 16000);
  assert.equal(r.whole.brightness.min, 0.8);
  assert.deepEqual(r.whole.batterySeconds, { charging: 1, full: 1 });
  assert.equal(r.byThermal[2].camera60.hz, 30);
});

test('process peaks survive sparse samples and stay separate from native PCM and web cache bytes', t => {
  const r = capture(t, [
    sample(60, { now: 1, physicalFootprint: 500, peakPhysicalFootprint: 700, residentBytes: 400, peakResidentBytes: 550,
      processCPU: 2, h34: { native: { pcmBytes: 50, peakPCMBytes: 80 } } }),
    sample(60, { now: 1.7, taskInfoError: 5 }),
    sample(60, { now: 2.5, physicalFootprint: 480, peakPhysicalFootprint: 730, residentBytes: 600, peakResidentBytes: 640,
      processCPU: 2.75, h34: { webBridge: { replies: 1, outputClock: { retained: 95 } } } }),
    { now: 3, paused: true }, { now: 30, resumed: true },
    sample(60, { now: 31, processCPU: 5, h34: { webBridge: { replies: 0, outputClock: { retained: 95 } } } }),
    sample(60, { now: 33, processCPU: 5.125 }),
  ]);
  assert.equal(r.whole.physicalBytes.n, 2);
  assert.equal(r.whole.physicalBytes.max, 500);
  assert.equal(r.whole.residentBytes.max, 600);
  assert.equal(r.whole.nativePCMBytes.max, 50);
  assert.equal(r.whole.nativePeakPCMBytes.max, 80);
  assert.equal(r.whole.webCacheBytes.max, 95);
  assert.equal(r.whole.webCacheBytes.n, 1);
  assert.deepEqual(r.legs[0].appProcess, {
    peakPhysicalBytes: 730, peakResidentBytes: 640, taskInfoFailures: 1,
    cpuSeconds: .875, measuredSeconds: 3.5, cpuMsPerSecond: 250,
  });
  const old = capture(t, [sample(60, { phys_footprint: 500, h34: { native: { peakPCMBytes: 80 } } })]);
  assert.equal(old.legs[0].appProcess.peakPhysicalBytes, null);
  assert.equal(old.legs[0].appProcess.cpuMsPerSecond, null);
  assert.equal(old.whole.webCacheBytes.n, 0);
});

test('impossible process and audio counter readings cannot look like valid memory proof', t => {
  for (const [field, readings] of [
    ['peakPhysicalFootprint', { physicalFootprint: 101, peakPhysicalFootprint: 100 }],
    ['peakResidentBytes', { residentBytes: 101, peakResidentBytes: 100 }],
    ['residentBytes', { residentBytes: -1 }],
    ['peakPCMBytes', { h34: { native: { peakPCMBytes: 7, pcmBytes: 8 } } }],
    ['retained', { h34: { webBridge: { outputClock: { retained: '90' } } } }],
  ]) assert.throws(() => capture(t, [sample(60, readings)]), new RegExp(field));
  for (const key of ['peakPhysicalFootprint', 'peakResidentBytes', 'processCPU']) {
    assert.throws(() => capture(t, [sample(60, { now: 1, [key]: 10 }), sample(60, { now: 2, [key]: 9 })]),
      new RegExp(key));
  }
});

test('raw GPU nearest rank and interval stalls do not combine with window percentiles', t => {
  const raw = [...Array(18).fill(4), 6.67, 10];
  const r = capture(t, [
    sample(60, { gpuTrace: raw, measuredGPU: 20, gpu: 6.67, presentTrace: [8, 12.5, 16], late: 1,
      frameDelay: 60, frameDelay95: 65, age: 70, poseAge95: 80, litAge95: 90 }),
    sample(60, { gpu: 18, late: 2, windows: 30, poseFrames: 0, litHeld: 2 }),
  ]).whole;
  assert.equal(r.gpuTraceMs.p95, 6.67);
  assert.equal(r.gpuTraceMs.framesAboveGoal, 1);
  assert.equal(r.gpuTraceMs.p95OverGoal, null);
  assert.equal(capture(t, [sample(60, { gpuTrace: raw })]).whole.gpuTraceMs.p95OverGoal, false);
  assert.equal(capture(t, [sample(60, { gpuTrace: [6.671] })]).whole.gpuTraceMs.p95OverGoal, true);
  assert.equal(r.gpuTraceMs.missingWindows, 1);
  assert.equal(r.windowGpuP95Ms.p95, 18);
  assert.equal(r.render120.rawIntervalP95Ms, 16);
  assert.equal(r.render120.rawIntervalCount, 3);
  assert.equal(r.render120.lateOver12_5ms.total, 3);
  assert.equal(r.render120.intervals.total, 33);
  assert.equal(r.windowAgeMs.cameraMedian.n, 1);
  assert.equal(r.windowAgeMs.cameraP95.max, 65);
  assert.equal(r.windowAgeMs.faceP95.max, 70);
  assert.equal(r.windowAgeMs.poseP95.max, 80);
  assert.equal(r.windowAgeMs.litP95.max, 90);
  assert.equal(r.counts.litHeld.total, 2);
  const incomplete = capture(t, [{ fps: 120, gpu: 2, cameraFrames: 60 }]);
  assert.equal(incomplete.untimedWindows, 1);
  assert.equal(incomplete.whole.camera60.hz, null);
  assert.equal(incomplete.whole.gpuTraceMs.p95, null);
  assert.equal(incomplete.whole.windowGpuP95Ms.max, 2);
  assert.equal(incomplete.whole.windowFps.max, 120);
  assert.equal(incomplete.whole.atOneXSeconds, null);
});

test('visit windows overlapping the first two seconds stay in totals only', t => {
  const r = capture(t, [
    sample(60, { name: 'deck', inspectRequested: true, since: 2.9 }),
    sample(60, { name: 'deck', inspectRequested: true, since: 3 }),
    sample(30, { name: 'deck', inspectRequested: false, since: 4 }),
  ]);
  assert.equal(r.bySceneView['deck/near'].windows, 2);
  assert.equal(r.steadySceneView['deck/near'].windows, 1);
  assert.equal(r.byView.far.camera60.hz, 30);
});

test('ABBA follows ledger order and rejects a failed leg, view mismatch or non-reversed scene order', t => {
  const dir = scratch(t);
  const ledger = ['one', 'two', 'three', 'four'].map((tag, i) => {
    const leg = join(dir, tag);
    mkdirSync(leg);
    const build = ['A', 'B', 'B', 'A'][i];
    const order = i < 2 ? 'fwd' : 'rev';
    write(join(leg, 'provenance.json'), [{ build, order, camera: 'near', scale: 'fixed' }]);
    const names = i < 2 ? ['heat', 'deck'] : ['deck', 'heat'];
    write(join(leg, 'metrics.jsonl'), names.map(name => sample([60, 58, 54, 60][i], { name })));
    return { tag, kind: 'leg', ok: true, build };
  });
  const file = write(join(dir, 'ledger.jsonl'), ledger);
  const result = report([dir]);
  assert.equal(result.legs.length, 4);
  assert.deepEqual(result.abba[0].bMinusA.cameraHz, { forward: -2, reverse: -6, mean: -4 });
  assert.equal(result.abba[0].bMinusA.gpuP95Ms, null);
  write(file, ledger.map((l, i) => ({ ...l, ok: i !== 2 })));
  assert.deepEqual(report([dir]).abba, []);
  write(file, ledger);
  const last = join(dir, 'four', 'metrics.jsonl');
  write(last, [sample(60, { name: 'deck', inspectRequested: false }), sample(60, { name: 'heat' })]);
  assert.deepEqual(report([dir]).abba, []);
  write(last, [sample(60, { name: 'heat' }), sample(60, { name: 'deck' })]);
  assert.deepEqual(report([dir]).abba, []);
});

test('bad rows halt analysis with a location instead of silently improving coverage', t => {
  const file = join(scratch(t), 'capture.jsonl');
  for (const bad of [{ sampleMs: 0 }, { cameraFrames: false }, { frames: -1 }, { gpuTrace: [null] },
    { gpuTrace: [1], measuredGPU: 2 }, { presentTrace: [13], late: 0 }, { now: 0 }, { brightness: 1.1 }]) {
    write(file, [sample(60, { now: 1 }), sample(60, { now: 2, ...bad })]);
    assert.throws(() => report([file]), /capture.jsonl:2 /);
  }
  write(file, [sample(60, { now: 1 }), sample(60, { now: 2, gpuTrace: [1], measuredGPU: 1 })]);
  assert.equal(report([file]).whole.camera60.hz, 60);
  assert.throws(() => report([file, file]), /Duplicate leg/);
  writeFileSync(file, '{}\n{');
  assert.throws(() => report([file]), /capture.jsonl:2 invalid JSON/);
  write(file, [{ thermal: 0 }]);
  assert.throws(() => report([file]), /no metric windows/);
});

test('session time counts ledger cooldowns apart from the measured leg and its teardown', t => {
  const dir = scratch(t);
  const leg = join(dir, 'trial');
  mkdirSync(leg);
  write(join(dir, 'ledger.jsonl'), [
    { kind: 'idle', start: '2026-12-18T12:00:00Z', end: '2026-12-18T12:02:30Z' },
    { kind: 'leg', tag: 'trial', start: '2026-12-18T12:02:30Z', end: '2026-12-18T12:02:42Z' },
  ]);
  write(join(leg, 'metrics.jsonl'), [
    { now: 0 }, sample(60, { now: 1 }), { now: 2, paused: true }, sample(0, { now: 3 }),
  ]);
  const r = report([dir]);
  assert.equal(r.ledgerSessions[0].idleSeconds, 150);
  assert.equal(r.ledgerSessions[0].elapsedSeconds, 162);
  assert.equal(r.elapsedLegSeconds, 3);
  assert.equal(r.byPhase.active.camera60.hz, 60);
  assert.equal(r.byPhase.teardown.camera60.zeroFrameSeconds, 1);
  assert.equal(r.whole.camera60.hz, 30);
});

test('raw work uses its own timed support, including known stalls but never window percentiles', t => {
  const { duty } = capture(t, [
    sample(60, { gpuTrace: [2, 8], retired: 3, cpuTrace: [1], ordinary: 1, gpu: 99 }),
    sample(120, { sampleMs: 2000, gpu: 40, cpuTrace: [1, 2, 3], ordinary: 3 }),
    sample(0, { frames: 0, gpuTrace: [], retired: 0, cpuTrace: [], ordinary: 0 }),
    { gpuTrace: [100], cpuTrace: [20] },
  ]).legs[0];
  const { gpu, cpu } = duty.total;
  assert.equal(gpu.samples, 2);
  assert.equal(gpu.totalMs, 10);
  assert.equal(gpu.meanMs, 5);
  assert.equal(gpu.p95Ms, 8);
  assert.equal(gpu.overGoal, 1);
  assert.equal(gpu.knownSeconds, 2);
  assert.equal(gpu.missingSeconds, 2);
  assert.equal(gpu.untraced, 1);
  assert.equal(gpu.msPerSecond, 5);
  assert.equal(cpu.samples, 4);
  assert.equal(cpu.msPerSecond, 7 / 4);
  assert.equal(cpu.knownSeconds, 4);
  assert.equal(duty.total.windows, 3);
  assert.equal(duty.clock, null);
  assert.equal(duty.untimedWindows, 1);
  const missing = capture(t, [sample(60, { gpu: 8, cpu: 2, gpuTrace: [], cpuTrace: [] })]).legs[0].duty.total;
  assert.equal(missing.gpu.totalMs, null);
  assert.equal(missing.cpu.msPerSecond, null);
});

test('presentation lateness follows the requested screen cadence independently of reserve work', t => {
  for (const [peak, displayHz, trace, late] of [
    [60, undefined, [16.67, 25, 25.01, 33.33], 2],
    [120, 60, [16.67, 25, 25.01, 33.33], 2],
    [120, 30, [33.33, 50, 50.01], 1],
    [120, 120, [8.33, 12.5, 12.51, 16.67], 2],
    [144, 144, [6.94, 10, 10.42], 1],
  ]) {
    const data = capture(t, [sample(30, { peak, displayHz, presentTrace:trace, targetWork:175 })]);
    for (const r of [data.legs[0].duty.total.render, data.whole.render120]) {
      assert.equal(r.cadenceIntervals, trace.length);
      assert.equal(r.cadenceLate, late);
      assert.equal(r.cadenceLateFraction, late / trace.length);
    }
    assert.equal(data.whole.render120.lateOver12_5ms.total, trace.filter(ms => ms > 12.5).length);
  }
});

test('intervals without a cadence stay unclassified and bad cadence cannot hide misses', t => {
  const data = capture(t, [sample(60, { presentTrace:[99] }), sample(60, { peak:60, late:1, windows:2 })]);
  assert.equal(data.whole.render120.cadenceLate, null);
  assert.equal(data.whole.render120.cadenceIntervals, 0);
  assert.equal(data.whole.render120.cadenceLateFraction, null);
  for (const displayHz of [0, -5, '60', 121]) {
    assert.throws(() => capture(t, [sample(60, { peak:120, displayHz, presentTrace:[16.67] })]), /invalid displayHz/);
  }
});

test('actual delivery, peak and extra work stay separate from missed slot estimates and HDR ceilings', t => {
  const { total } = capture(t, [
    sample(60, { frames: 59, peak: 60, targetWork: 144, presentTrace: [16.7, 50], skipped: 1,
      headroom: 2, potential: 8, limit: 1, ratio: .75 }),
    sample(60, { frames: 120, peak: 120, presentTrace: [8, 17], headroom: 1.8, limit: 1.5 }),
    sample(60, { frames: 0, presentTrace: [100], potential: 8 }),
  ]).legs[0].duty;
  assert.equal(total.render.hz, 179 / 3);
  assert.equal(total.render.late, 4);
  assert.equal(total.render.skipped, 1);
  assert.equal(total.render.peakHz.min, 60);
  assert.equal(total.render.targetWorkHz.max, 144);
  assert.equal(total.render.ratio.min, .75);
  assert.equal(total.estimates.missedSlotsAtCeiling, 3);
  assert.equal(total.estimates.intervals, 4);
  assert.equal(total.hdr.availableSeconds, 2);
  assert.equal(total.hdr.mappedSeconds, 1);
  assert.equal(total.hdr.availableUnmappedSeconds, 1);
  assert.equal(total.hdr.limitKnownSeconds, 2);
  assert.equal(total.hdr.potential.max, 8);
  assert.equal(capture(t, [sample(0)]).legs[0].duty.total.estimates.missedSlotsAtCeiling, null);
});

test('one triplet cannot straddle missing recording time, overlaps or a pause on either clock', t => {
  const rows = [60, 30, 30, 30].map((hz, i) => sample(hz, { now: 101 + i,
    captureTiming: { intervals: hz, hz } }));
  for (const shift of [22, -.5]) {
    const leg = capture(t, rows.map((r, i) => ({ ...r, now: r.now + (i >= 2 ? shift : 0) }))).legs[0];
    assert.deepEqual(leg.halfRate, []);
    assert.equal(leg.duty.clock.breaks[0].deltaSeconds, shift);
    assert.equal(leg.duty.callbackHalf.status, 'rightCensored');
    assert.equal(leg.duty.captureHalf.status, 'rightCensored');
    assert.equal(leg.duty.callbackHalf.last.elapsedSeconds, 3 + shift);
    assert.equal(leg.duty.fair.status, 'unmeasured');
  }
  const contiguous = capture(t, rows).legs[0];
  assert.equal(contiguous.halfRate[0].line, 2);
  assert.equal(contiguous.duty.captureHalf.first.line, 2);
  assert.equal(contiguous.duty.captureHalf.confirmed.line, 4);
  assert.equal(contiguous.duty.callbackHalf.first.sampleSeconds, 2);
  assert.equal(contiguous.duty.callbackHalf.leadIn.windows, 1);
  assert.equal(contiguous.duty.clock.breaks.length, 0);
  const paused = capture(t, [...rows.slice(0, 2), { paused: true }, { resumed: true }, ...rows.slice(2)]).legs[0];
  assert.equal(paused.duty.clock, null);
  assert.equal(paused.duty.captureHalf.status, 'rightCensored');
});

test('callback halving is not AR capture halving, and censoring ends at the last eligible reading', t => {
  const rows = [60, 30, 30, 30].map((hz, i) => sample(hz, { now: i + 1, thermal: 0,
    captureTiming: { intervals: 60, hz: 60, selectedHz: 60 } }));
  const { duty } = capture(t, [...rows, { now: 6, paused: true }, { now: 81 }]).legs[0];
  assert.equal(duty.callbackHalf.status, 'observed');
  assert.equal(duty.captureHalf.status, 'rightCensored');
  assert.equal(duty.fair.status, 'rightCensored');
  assert.equal(duty.fair.last.elapsedSeconds, 3);
  assert.equal(duty.periods[1].total.callbackHz, 30);
  assert.equal(duty.periods[1].total.captureHz, 60);
  assert.equal(duty.periods[1].total.selectedHz.min, 60);
  const cold = capture(t, [sample(30, { thermal: 2, captureTiming: { selectedHz: 60 } })]).legs[0].duty;
  assert.equal(cold.fair.status, 'alreadyElevated');
  assert.equal(cold.callbackHalf.status, 'noFullRate');
  assert.equal(cold.captureHalf.status, 'unmeasured');
  assert.equal(cold.total.captureHz, null);
  assert.equal(cold.fair.first.elapsedSeconds, null);
});

test('thermal and view events split sustained work from mixed windows, replay, alignment and teardown', t => {
  const frame = (now, extra) => sample(60, { name: 'a', inspectRequested: false, thermal: 0,
    run: 1, now, since: now, gpuTrace: [now], processCPU: now / 2, ...extra });
  const { duty } = capture(t, [
    frame(1), frame(2), frame(3), frame(4),
    { now: 4.5, inspectRequested: true, name: 'a', thermal: 0 },
    ...[5, 6, 7, 8].map(now => frame(now, { inspectRequested: true })),
    { now: 8.1, thermal: 1 },
    frame(9, { thermal: 1, inspectRequested: true }),
    frame(10, { thermal: 1, inspectRequested: true }),
    frame(11, { thermal: 0, inspectRequested: true }),
    frame(12, { run: 2, name: 'b', since: .5 }),
    frame(13, { run: 3, name: 'b', since: .5 }),
    frame(14, { run: 3, name: 'b', since: 1.5, alignment: true }),
    { now: 14.1, paused: true }, frame(15, { run: 3, name: 'b', since: 2.5 }),
  ]).legs[0];
  const [before, boundary, fair, cooled] = duty.periods;
  assert.equal(before.fair, 'before');
  assert.equal(before.total.windows, 8);
  assert.equal(before.groups.find(g => g.kind === 'entry').windows, 2);
  const far = before.groups.find(g => g.kind === 'steady' && g.view === 'far');
  assert.equal(far.windows, 2);
  assert.equal(far.gpu.totalMs, 7);
  assert.equal(far.processCPU.measuredSeconds, 1);
  assert.equal(far.processCPU.msPerSecond, 500);
  const change = before.groups.find(g => g.kind === 'view');
  assert.equal(change.from.view, 'far');
  assert.equal(change.view, 'near');
  assert.equal(change.windows, 3);
  assert.equal(change.spans[0].firstLine, 6);
  assert.equal(change.spans[0].lastLine, 8);
  assert.equal(boundary.fair, 'boundary');
  assert.equal(boundary.total.windows, 1);
  assert.equal(fair.fair, 'after');
  assert.equal(cooled.fair, 'after');
  assert.equal(cooled.thermal, 0);
  assert.equal(cooled.groups.find(g => g.kind === 'scene').from.scene, 'a');
  assert.equal(cooled.groups.find(g => g.kind === 'replay').scene, 'b');
  assert.equal(cooled.groups.find(g => g.kind === 'alignment').windows, 1);
  assert.equal(cooled.groups.find(g => g.kind === 'teardown').windows, 1);
  assert.equal(duty.periods.flatMap(p => p.groups).reduce((n, g) => n + g.gpu.totalMs, 0), 120);
  assert.equal(duty.fair.leadIn.gpu.totalMs, 36);
});

test('invalid CPU samples, coverage and cadence metadata fail at the original row', t => {
  for (const bad of [{ cpuTrace: [-1] }, { cpuTrace: false }, { cpuTrace: [1], ordinary: 2 },
    { gpuTrace: [1, 2], retired: 1 }, { ratio: -1 }, { peak: 0 }, { changing: 'yes' }]) {
    assert.throws(() => capture(t, [sample(60), sample(60, bad)]), /capture.jsonl:2 invalid/);
  }
  assert.equal(capture(t, [sample(60, { cpuTrace: [0], ordinary: 1 })]).legs[0].duty.total.cpu.totalMs, 0);
});

function trial(t, edit = () => {}, orders = ['rev', 'rev', 'fwd', 'fwd']) {
  const dir = scratch(t);
  const ledger = ['a1', 'b1', 'b2', 'a2'].map((tag, i) => {
    const leg = join(dir, tag);
    mkdirSync(leg);
    const build = ['A', 'B', 'B', 'A'][i];
    const spec = { order: orders[i], scale: 'fixed', camera: 'far', condition: 'same rig' };
    const rows = Array.from({ length: 6 }, (_, j) => sample(60, {
      name: 'land', now: j + 1, since: j + 1, thermal: 0, headroom: 2, limit: 1.5, peak: 120, ratio: 1,
      brightness: 1, lowPower: false, pixels: [200, 400], targetWork: 120, policy: 'native', layout: 'duo',
      gpuTrace: Array(120).fill(j < 2 ? 20 : [5, 4, 3, 5][i]), retired: 120,
      cpuTrace: Array(120).fill([1, 1, 2, 1][i]), ordinary: 120, skipped: 0, windows: 120, late: 0, faults: 0,
      captureTiming: { hz: 60, intervals: 60, selectedHz: 60 },
    }));
    edit(rows, spec, i);
    write(join(leg, 'metrics.jsonl'), rows);
    return { tag, kind: 'leg', build, spec, ok: true };
  });
  write(join(dir, 'ledger.jsonl'), ledger);
  return report([dir]).abba[0].steady[0];
}

test('paired floors require reductions in duty and per trace in both orders after warmup', t => {
  const s = trial(t);
  assert.equal(s.scene, 'land');
  assert.deepEqual(s.seconds, [4, 4, 4, 4]);
  assert.deepEqual(s.issues, []);
  assert.deepEqual(s.bMinusA.gpuMsPerSecond, { forward: -240, reverse: -120, mean: -180 });
  assert.deepEqual(s.bMinusA.cpuMeanMs, { forward: 1, reverse: 0, mean: .5 });
  assert.equal(s.floorPercent.gpu, 20);
  assert.equal(s.floorPercent.cpu, -100);
  const fewer = trial(t, (rows, spec, i) => {
    if (i === 2) for (const r of rows) {
      r.gpuTrace = Array(60).fill(6);
      r.retired = 60;
    }
  });
  assert.equal(fewer.floorPercent.gpu, -20);
});

test('paired duty withholds a floor when conditions, cadence, quality or trace support differ', t => {
  const cases = [
    ['condition', (rows, spec) => { delete spec.condition; }],
    ['thermal', rows => { rows[3].thermal = 1; }],
    ['ratio', rows => { rows[3].ratio = .6; }],
    ['limit', rows => { rows[3].limit = 1; }],
    ['coverage', rows => { delete rows[4].gpuTrace; }],
    ['coverage', rows => { rows[2].retired++; }],
    ['coverage', rows => { delete rows[3].captureTiming; }],
    ['cadence', rows => { rows[2].frames = 118; }],
    ['cadence', rows => { rows[2].cameraFrames = 30; }],
    ['cadence', rows => { rows[3].captureTiming.hz = 30; }],
    ['presentation', rows => { rows[2].late = 1; }],
    ['recording', rows => { rows[5].now += 20; }],
    ['duration', rows => { rows.splice(4); }],
  ];
  for (const [issue, edit] of cases) {
    const result = trial(t, (rows, spec, i) => { if (i === 1) edit(rows, spec); });
    assert.ok(result.issues.includes(issue), issue + ' absent from ' + result.issues);
    assert.equal(result.floorPercent, null, issue);
  }
});

test('normal scene completions reset the detector without disqualifying continuous paired recordings', t => {
  const s = trial(t, (rows, spec) => {
    const names = spec.order === 'fwd' ? ['land', 'sea'] : ['sea', 'land'];
    const second = rows.map(r => ({ ...r, name: names[1], now: r.now + 6 }));
    for (const r of rows) r.name = names[0];
    rows.push({ now: 6, name: names[0], complete: names[0] },
      { now: 6, name: names[1], requested: 2, since: 0 }, ...second);
  });
  assert.deepEqual(s.issues, []);
  assert.equal(s.floorPercent.gpu, 20);
});

test('raw presentation intervals can cross reporting boundaries without creating clock gaps', t => {
  const { duty } = capture(t, [
    sample(60, { now: 1, sampledAt: 100, peak: 144, presentTrace: [8, 12] }),
    sample(60, { now: 2.1, sampledAt: 101, peak: 144, presentTrace: [1200, 8] }),
  ]).legs[0];
  assert.deepEqual(duty.clock.breaks, []);
  assert.equal(duty.total.render.ceilingHz.max, 120);
  assert.equal(duty.total.render.rawIntervalMaxMs, 1200);
  assert.equal(duty.total.render.rawIntervalSeconds, 1.228);
  assert.equal(duty.total.render.rawIntervalP95Ms, 1200);
  assert.equal(duty.total.sampleSeconds, 2);
  assert.equal(duty.total.estimates.missedSlotsAtCeiling, 143);
});

test('event lead-in uses only whole contiguous active windows and exposes scene mixture', t => {
  const rows = Array.from({ length: 35 }, (_, i) => sample(60, { now: 100 + i, name: 'land',
    inspectRequested: i > 29, since: i + 1, thermal: i === 34 ? 1 : 0 }));
  const lead = capture(t, rows).legs[0].duty.fair.leadIn;
  assert.equal(lead.sampleSeconds, 30);
  assert.deepEqual(lead.groups.map(g => [g.kind, g.windows]), [['steady', 26], ['view', 3], ['steady', 1]]);
  rows[30].alignment = true;
  assert.equal(capture(t, rows).legs[0].duty.fair.leadIn.sampleSeconds, 3);
  rows[30].alignment = false;
  rows[34].now += 20;
  assert.equal(capture(t, rows).legs[0].duty.fair.leadIn, null);
});

test('a visit clock can expose a gap without manufacturing elapsed leg time or joining two visits', t => {
  const rows = [60, 30, 30, 30].map((hz, i) => sample(hz, { run: 4, name: 'a', since: i + 1 }));
  const gap = capture(t, rows.map((r, i) => i < 2 ? r : { ...r, since: r.since + 7 })).legs[0];
  assert.equal(gap.elapsedSeconds, null);
  assert.deepEqual(gap.halfRate, []);
  assert.equal(gap.duty.clock.breaks[0].source, 'since');
  assert.equal(gap.duty.clock.breaks[0].deltaSeconds, 7);
  assert.equal(gap.duty.clock.elapsedMinusSampleSeconds, null);
  const other = capture(t, rows.map((r, i) => i < 2 ? r : { ...r, run: 5, since: r.since - 2 })).legs[0];
  assert.equal(other.duty.clock, null);
  assert.deepEqual(other.halfRate, []);
  const same = capture(t, rows).legs[0];
  assert.equal(same.halfRate[0].elapsedSeconds, null);
  assert.equal(same.halfRate[0].line, 2);
});

test('the end of an incomplete low-rate sequence is censored and never a confirmed loss', t => {
  const { duty } = capture(t, [sample(60, { now: 0 }), sample(30, { now: 1 }), sample(30, { now: 2 }),
    { now: 3, paused: true }, { now: 80 }]).legs[0];
  assert.equal(duty.callbackHalf.status, 'rightCensored');
  assert.equal(duty.callbackHalf.first, null);
  assert.equal(duty.callbackHalf.last.elapsedSeconds, 2);
  assert.equal(duty.callbackHalf.pendingLowWindows, 2);
  assert.equal(duty.callbackHalf.baseline.line, 1);
});

const timedWindow = (now, { requestedHz = 30, selectedHz = 30, hz = 30, intervals = hz, maxMs = 1000 / hz,
  cameraFrames = hz, poses = cameraFrames, sampleMs = 1000, thermal = 0, ...rest } = {}) => sample(cameraFrames, {
  now, sampleMs, poses, thermal,
  captureTiming: {
    ...(requestedHz != null && { requestedHz }),
    ...(selectedHz != null && { selectedHz }),
    ...(intervals != null && { intervals }),
    ...(hz != null && { hz }),
    ...(maxMs != null && { maxMs }),
  },
  ...rest,
});

test('intentional steady 30 Hz camera continuity stays distinct from old 60 diagnostics across 120 and 60 Hz displays', t => {
  const duo = capture(t, [1, 2, 3, 4].map(now => timedWindow(now, {
    frames: 120, peak: 120, displayHz: 120, presentTrace: [8.3, 12.5], maxMs: 34,
  })));
  const mac = capture(t, [1, 2, 3, 4].map(now => timedWindow(now, {
    frames: 60, peak: 60, displayHz: 60, presentTrace: [16.7, 25], maxMs: 34,
  })));
  assert.equal(duo.cameraContinuityThresholds.consecutiveWindows, 3);
  assert.equal(duo.cameraContinuityThresholds.targetMinRatio, 0.9);
  for (const [result, late12_5] of [[duo, 0], [mac, 8]]) {
    const leg = result.legs[0];
    const c = leg.cameraContinuity;
    assert.equal(c.status, 'steady');
    assert.equal(c.steadyConfirmed, true);
    assert.equal(c.target.status, 'known');
    assert.equal(c.target.requestedHz, 30);
    assert.deepEqual(c.target.distinctRequestedHz, [30]);
    assert.equal(c.selection.matchedSeconds, 4);
    assert.equal(c.selection.belowRequestedSeconds, 0);
    assert.equal(c.selection.aboveRequestedSeconds, 0);
    assert.equal(c.timestamps.status, 'steady');
    assert.equal(c.timestamps.hz, 30);
    assert.equal(c.timestamps.coverageFraction, 1);
    assert.equal(c.timestamps.unobservedSeconds, 0);
    assert.equal(c.timestamps.onTargetSeconds, 4);
    assert.equal(c.timestamps.lowCadenceSeconds, 0);
    assert.equal(c.timestamps.aboveTargetSeconds, 0);
    assert.equal(c.timestamps.gapSeconds, 0);
    assert.equal(c.gaps.stepGapsVerified, true);
    assert.equal(c.callbacks.status, 'steady');
    assert.equal(c.callbacks.hz, 30);
    assert.equal(c.observations.status, 'steady');
    assert.equal(c.observations.hz, 30);
    assert.equal(c.observations.acceptedPerCallback, 1);
    assert.equal(c.fallback.detected, false);
    assert.equal(c.fallback.mechanism, null);
    assert.equal(result.whole.camera60.belowTargetSeconds, 4);
    assert.equal(result.whole.camera60.halfBandSeconds, 4);
    assert.equal(leg.duty.callbackHalf.status, 'noFullRate');
    assert.equal(leg.duty.captureHalf.status, 'noFullRate');
    assert.deepEqual(leg.halfRate, []);
    assert.equal(result.whole.render120.cadenceLate, 0);
    assert.equal(result.whole.render120.lateOver12_5ms.total, late12_5);
  }
  const jitter = capture(t, [
    timedWindow(1, { sampleMs: 700, intervals: 20, hz: 20 / 0.7, maxMs: 50, cameraFrames: 20, poses: 20 }),
    timedWindow(1.7, { sampleMs: 700, intervals: 22, hz: 22 / 0.7, maxMs: 50, cameraFrames: 22, poses: 22 }),
    timedWindow(2.4, { sampleMs: 700, intervals: 21, hz: 30, maxMs: 35, cameraFrames: 21, poses: 21 }),
  ]).legs[0].cameraContinuity;
  assert.equal(jitter.status, 'steady');
  assert.equal(jitter.steadyConfirmed, true);
  assert.ok(Math.abs(jitter.timestamps.hz - 30) < 1e-12);
});

test('fallback 60 to 30 is distinct from intentionally steady 30 across runtime drops, negotiated rates and thermal states', t => {
  const runtime = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { requestedHz: 60, selectedHz: 60, hz: 60, maxMs: 17, thermal: 0 })),
    ...[4, 5, 6].map(now => timedWindow(now, { requestedHz: 60, selectedHz: 60, hz: 30, maxMs: 34, thermal: 1 })),
    ...[7, 8, 9].map(now => timedWindow(now, { requestedHz: 60, selectedHz: 60, hz: 60, maxMs: 17, thermal: 0 })),
  ]).legs[0];
  const rc = runtime.cameraContinuity;
  assert.equal(rc.status, 'recovered');
  assert.equal(rc.steadyConfirmed, false);
  assert.equal(rc.target.requestedHz, 60);
  assert.equal(rc.selection.matchedSeconds, 9);
  assert.equal(rc.fallback.detected, true);
  assert.equal(rc.fallback.negotiated, false);
  assert.equal(rc.fallback.runtimeCadence, true);
  assert.equal(rc.fallback.mechanism, 'runtimeCadence');
  assert.equal(rc.timestamps.hz, 50);
  assert.equal(rc.timestamps.missedTarget.length, 1);
  assert.equal(rc.timestamps.missedTarget[0].direction, 'below');
  assert.equal(rc.timestamps.missedTarget[0].requestedHz, 60);
  assert.equal(rc.timestamps.missedTarget[0].observedHz, 30);
  assert.equal(rc.timestamps.missedTarget[0].halfBand, true);
  assert.equal(rc.timestamps.missedTarget[0].first.line, 4);
  assert.equal(rc.timestamps.missedTarget[0].first.thermal, 1);
  assert.equal(rc.timestamps.missedTarget[0].confirmed.line, 6);
  assert.equal(rc.timestamps.missedTarget[0].recovery.first.line, 7);
  assert.equal(rc.timestamps.missedTarget[0].recovery.confirmed.line, 9);
  assert.equal(rc.timestamps.recoveries.length, 1);
  assert.equal(rc.byThermal[0].timestamps.hz, 60);
  assert.equal(rc.byThermal[0].timestamps.onTargetSeconds, 6);
  assert.equal(rc.byThermal[1].timestamps.hz, 30);
  assert.equal(rc.byThermal[1].timestamps.lowCadenceSeconds, 3);
  assert.equal(runtime.halfRate[0].line, 4);
  assert.equal(runtime.duty.callbackHalf.status, 'observed');
  assert.equal(runtime.duty.captureHalf.status, 'observed');

  const negotiated = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    requestedHz: 60, selectedHz: 30, hz: 30, maxMs: 34,
  }))).legs[0].cameraContinuity;
  assert.equal(negotiated.status, 'missedTarget');
  assert.equal(negotiated.selection.belowRequestedSeconds, 3);
  assert.deepEqual(negotiated.selection.mismatches, [{ requestedHz: 60, selectedHz: 30, direction: 'below', seconds: 3 }]);
  assert.equal(negotiated.fallback.detected, true);
  assert.equal(negotiated.fallback.negotiated, true);
  assert.equal(negotiated.fallback.runtimeCadence, true);
  assert.equal(negotiated.fallback.mechanism, 'negotiatedAndRuntime');

  const shortNegotiated = capture(t, [1, 2].map(now => timedWindow(now, {
    requestedHz: 60, selectedHz: 30, hz: 30, maxMs: 34,
  }))).legs[0].cameraContinuity;
  assert.equal(shortNegotiated.status, 'selectionMismatch');
  assert.equal(shortNegotiated.timestamps.missedTarget.length, 0);
  assert.equal(shortNegotiated.timestamps.pendingBelowWindows, 2);
  assert.equal(shortNegotiated.fallback.detected, true);
  assert.equal(shortNegotiated.fallback.mechanism, 'negotiated');

  const steady60 = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    requestedHz: 60, selectedHz: 60, hz: 60, maxMs: 17,
  }))).legs[0].cameraContinuity;
  assert.equal(steady60.status, 'steady');
  assert.equal(steady60.target.requestedHz, 60);
  assert.equal(steady60.fallback.detected, false);
});

test('selected 30 requested distinguishes 60 Hz over-delivery, 15 Hz low cadence, recovery and non-merging bands', t => {
  const over = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    requestedHz: 30, selectedHz: 30, hz: 60, maxMs: 17,
  }))).legs[0].cameraContinuity;
  assert.equal(over.status, 'missedTarget');
  assert.equal(over.selection.matchedSeconds, 3);
  assert.equal(over.timestamps.aboveTargetSeconds, 3);
  assert.equal(over.timestamps.lowCadenceSeconds, 0);
  assert.equal(over.timestamps.missedTarget[0].direction, 'above');
  assert.equal(over.timestamps.missedTarget[0].observedHz, 60);
  assert.equal(over.callbacks.missedTarget[0].direction, 'above');
  assert.equal(over.fallback.detected, false);

  const overSelected = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    requestedHz: 30, selectedHz: 60, hz: 60, maxMs: 17,
  }))).legs[0].cameraContinuity;
  assert.equal(overSelected.status, 'missedTarget');
  assert.equal(overSelected.selection.aboveRequestedSeconds, 3);
  assert.deepEqual(overSelected.selection.mismatches, [{ requestedHz: 30, selectedHz: 60, direction: 'above', seconds: 3 }]);
  assert.equal(overSelected.fallback.detected, false);

  const lowAndRecover = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { requestedHz: 30, selectedHz: 30, hz: 30, maxMs: 34, thermal: 0 })),
    ...[4, 5, 6].map(now => timedWindow(now, { requestedHz: 30, selectedHz: 30, hz: 15, maxMs: 67, thermal: 2 })),
    ...[7, 8, 9].map(now => timedWindow(now, { requestedHz: 30, selectedHz: 30, hz: 30, maxMs: 34, thermal: 1 })),
  ]).legs[0];
  const lc = lowAndRecover.cameraContinuity;
  assert.equal(lc.status, 'recovered');
  assert.equal(lc.timestamps.missedTarget.length, 1);
  assert.equal(lc.timestamps.missedTarget[0].direction, 'below');
  assert.equal(lc.timestamps.missedTarget[0].observedHz, 15);
  assert.equal(lc.timestamps.missedTarget[0].halfBand, true);
  assert.equal(lc.timestamps.missedTarget[0].recovery.first.line, 7);
  assert.equal(lc.timestamps.missedTarget[0].recovery.confirmed.line, 9);
  assert.equal(lc.gaps.stepGapWindows, 0);
  assert.equal(lc.fallback.detected, true);
  assert.equal(lc.fallback.runtimeEvents[0].requestedHz, 30);
  assert.deepEqual(lowAndRecover.halfRate, []);

  const opposing = capture(t, [
    timedWindow(1, { requestedHz: 30, selectedHz: 30, hz: 60, maxMs: 17 }),
    timedWindow(2, { requestedHz: 30, selectedHz: 30, hz: 15, maxMs: 67 }),
    timedWindow(3, { requestedHz: 30, selectedHz: 30, hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(opposing.timestamps.missedTarget.length, 0);
  assert.equal(opposing.timestamps.pendingBelowWindows, 2);
  assert.equal(opposing.timestamps.aboveTargetSeconds, 1);
  assert.equal(opposing.timestamps.lowCadenceSeconds, 2);
  assert.equal(opposing.status, 'incomplete');
});

test('time-weighted continuity separates original timestamps, callbacks, accepted observations and thermal states', t => {
  const c = capture(t, [
    timedWindow(0.5, { sampleMs: 500, intervals: 15, hz: 30, maxMs: 34, cameraFrames: 15, poses: 15, thermal: 0 }),
    timedWindow(2.5, { sampleMs: 2000, intervals: 60, hz: 30, maxMs: 34, cameraFrames: 30, poses: 10, thermal: 1 }),
    timedWindow(3.5, { sampleMs: 1000, intervals: 30, hz: 30, maxMs: 34, cameraFrames: 15, poses: 5, thermal: 1 }),
    timedWindow(4.5, { sampleMs: 1000, intervals: 30, hz: 30, maxMs: 34, cameraFrames: 15, poses: 5, thermal: 1 }),
  ]).legs[0].cameraContinuity;
  assert.equal(c.activeSeconds, 4.5);
  assert.equal(c.timestamps.status, 'steady');
  assert.equal(c.timestamps.hz, 30);
  assert.equal(c.callbacks.status, 'missedTarget');
  assert.equal(c.callbacks.hz, 75 / 4.5);
  assert.equal(c.callbacks.onTargetSeconds, 0.5);
  assert.equal(c.callbacks.lowCadenceSeconds, 4);
  assert.equal(c.callbacks.missedTarget[0].observedHz, 15);
  assert.equal(c.callbacks.missedTarget[0].seconds, 4);
  assert.equal(c.observations.status, 'missedTarget');
  assert.equal(c.observations.hz, 35 / 4.5);
  assert.equal(c.observations.acceptedPerCallback, 35 / 75);
  assert.equal(c.observations.missedTarget[0].observedHz, 5);
  assert.equal(c.status, 'missedTarget');
  assert.equal(c.byThermal[0].sampleSeconds, 0.5);
  assert.equal(c.byThermal[0].callbacks.hz, 30);
  assert.equal(c.byThermal[0].observations.acceptedPerCallback, 1);
  assert.equal(c.byThermal[1].sampleSeconds, 4);
  assert.equal(c.byThermal[1].timestamps.hz, 30);
  assert.equal(c.byThermal[1].callbacks.hz, 15);
  assert.equal(c.byThermal[1].observations.hz, 5);
  assert.equal(c.byThermal[1].observations.acceptedPerCallback, 1 / 3);

  const faceLost = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    requestedHz: 30, selectedHz: 30, hz: 30, maxMs: 34, cameraFrames: 30, poses: 0,
  }))).legs[0].cameraContinuity;
  assert.equal(faceLost.timestamps.status, 'steady');
  assert.equal(faceLost.callbacks.status, 'steady');
  assert.equal(faceLost.observations.status, 'missedTarget');
  assert.equal(faceLost.observations.zeroSeconds, 3);
  assert.equal(faceLost.observations.acceptedPerCallback, 0);
  assert.equal(faceLost.status, 'steady');
});

test('gaps stay separate from low cadence and unobserved intervals never fabricate claims or deadlines', t => {
  const stepGapOnly = capture(t, [
    timedWindow(1, { maxMs: 34 }),
    timedWindow(2, { intervals: 25, hz: 25, maxMs: 200, cameraFrames: 25 }),
    timedWindow(3, { maxMs: 34 }),
  ]).legs[0].cameraContinuity;
  assert.equal(stepGapOnly.status, 'gapped');
  assert.equal(stepGapOnly.gaps.stepGapWindows, 1);
  assert.equal(stepGapOnly.gaps.gapOnlyWindows, 1);
  assert.equal(stepGapOnly.gaps.gapWithLowCadenceWindows, 0);
  assert.equal(stepGapOnly.gaps.events[0].kind, 'stepGap');
  assert.equal(stepGapOnly.gaps.events[0].excludingMaxHz, 30);
  assert.equal(stepGapOnly.gaps.events[0].lowCadenceOutsideGap, false);
  assert.equal(stepGapOnly.timestamps.gapSeconds, 1);
  assert.equal(stepGapOnly.timestamps.lowCadenceSeconds, 0);
  assert.equal(stepGapOnly.timestamps.onTargetSeconds, 2);

  const steadyLow10 = capture(t, [1, 2, 3].map(now => timedWindow(now, {
    intervals: 10, hz: 10, maxMs: 100, cameraFrames: 10,
  }))).legs[0].cameraContinuity;
  assert.equal(steadyLow10.gaps.stepGapWindows, 0);
  assert.equal(steadyLow10.timestamps.gapSeconds, 0);
  assert.equal(steadyLow10.timestamps.lowCadenceSeconds, 3);
  assert.equal(steadyLow10.timestamps.status, 'missedTarget');

  const gapAndLow = capture(t, [
    timedWindow(1, { intervals: 11, hz: 11, maxMs: 1000 / 3, cameraFrames: 11 }),
  ]).legs[0].cameraContinuity;
  assert.equal(gapAndLow.gaps.stepGapWindows, 1);
  assert.equal(gapAndLow.gaps.gapWithLowCadenceWindows, 1);
  assert.equal(gapAndLow.gaps.gapOnlyWindows, 0);
  assert.equal(gapAndLow.gaps.events[0].lowCadenceOutsideGap, true);
  assert.ok(Math.abs(gapAndLow.gaps.events[0].excludingMaxHz - 15) < 1e-9);

  const partial = capture(t, [
    timedWindow(1, { intervals: 32, hz: 30, maxMs: 34 }),
    timedWindow(2, { intervals: 15, hz: 30, maxMs: 34 }),
  ]).legs[0].cameraContinuity;
  assert.equal(partial.status, 'gapped');
  assert.equal(partial.timestamps.coveredSampleSeconds, 1.5);
  assert.equal(partial.timestamps.unobservedSeconds, 0.5);
  assert.equal(partial.timestamps.coverageFraction, 0.75);
  assert.equal(partial.gaps.coverageGapWindows, 1);
  assert.equal(partial.gaps.partialUnobservedSeconds, 0.5);
  assert.equal(partial.timestamps.gapSeconds, 0.5);
  assert.ok(Math.abs(partial.timestamps.onTargetSeconds - 32 / 30) < 1e-9);

  const unmeasured = capture(t, [1, 2, 3].map(now => sample(30, {
    now, poses: 30, captureTiming: { requestedHz: 30, selectedHz: 30 },
  }))).legs[0].cameraContinuity;
  assert.equal(unmeasured.timestamps.hz, null);
  assert.equal(unmeasured.timestamps.observedSeconds, 0);
  assert.equal(unmeasured.timestamps.unobservedSeconds, 3);
  assert.equal(unmeasured.timestamps.coverageFraction, 0);
  assert.equal(unmeasured.timestamps.status, 'unmeasured');
  assert.equal(unmeasured.callbacks.status, 'steady');
  assert.equal(unmeasured.status, 'incomplete');

  const noMaxMs = capture(t, [1, 2, 3].map(now => timedWindow(now, { maxMs: null }))).legs[0].cameraContinuity;
  assert.equal(noMaxMs.gaps.stepGapsVerified, false);
  assert.equal(noMaxMs.gaps.stepGapUncheckedSeconds, 3);
  assert.equal(noMaxMs.timestamps.status, 'incomplete');
  assert.equal(noMaxMs.steadyConfirmed, false);

  const hiddenHitch = capture(t, [
    timedWindow(1, { intervals: 29, hz: 29 / (28 / 30 + 0.1), maxMs: 100, cameraFrames: 29 }),
  ]).legs[0].cameraContinuity;
  assert.equal(hiddenHitch.status, 'gapped');
  assert.equal(hiddenHitch.gaps.stepGapWindows, 1);
  assert.equal(hiddenHitch.gaps.gapOnlyWindows, 1);
  assert.equal(hiddenHitch.timestamps.onTargetSeconds, 0);
  assert.ok(Math.abs(hiddenHitch.gaps.events[0].excludingMaxHz - 30) < 1e-9);

  const singleFreeze = capture(t, [
    timedWindow(1, { intervals: 1, hz: 1, maxMs: 1000, cameraFrames: 1 }),
  ]).legs[0].cameraContinuity;
  assert.equal(singleFreeze.gaps.stepGapWindows, 1);
  assert.equal(singleFreeze.gaps.gapOnlyWindows, 1);
  assert.equal(singleFreeze.gaps.events[0].excludingMaxHz, null);
});

test('missing targets stay unknown and mixed requests, gaps or censoring never create confirmations', t => {
  for (const rows of [
    [1, 2, 3].map(now => sample(60, { now, poses: 60 })),
    [1, 2, 3].map(now => timedWindow(now, { requestedHz: null, selectedHz: 30, hz: 30, maxMs: 34 })),
    [1, 2, 3].map(now => timedWindow(now, { requestedHz: null, selectedHz: 60, hz: 60, maxMs: 17 })),
  ]) {
    const u = capture(t, rows).legs[0].cameraContinuity;
    assert.equal(u.target.status, 'unknown');
    assert.equal(u.target.requestedHz, null);
    assert.equal(u.status, 'unknown');
    assert.equal(u.steadyConfirmed, false);
    assert.equal(u.timestamps.onTargetSeconds, 0);
    assert.equal(u.fallback.status, 'unknown');
    assert.equal(u.fallback.detected, false);
  }

  const partialTarget = capture(t, [
    timedWindow(1), timedWindow(2), timedWindow(3),
    timedWindow(4, { requestedHz: null }),
  ]).legs[0].cameraContinuity;
  assert.equal(partialTarget.target.status, 'partial');
  assert.equal(partialTarget.target.requestedHz, null);
  assert.equal(partialTarget.target.missingSeconds, 1);
  assert.equal(partialTarget.status, 'incomplete');
  assert.equal(partialTarget.steadyConfirmed, false);

  const mixedMiss = capture(t, [
    timedWindow(1, { requestedHz: 60, selectedHz: 60, hz: 30, maxMs: 34 }),
    timedWindow(2, { requestedHz: 60, selectedHz: 60, hz: 30, maxMs: 34 }),
    timedWindow(3, { requestedHz: 30, selectedHz: 30, hz: 15, maxMs: 67 }),
    timedWindow(4, { requestedHz: 30, selectedHz: 30, hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(mixedMiss.target.status, 'mixed');
  assert.deepEqual(mixedMiss.target.distinctRequestedHz, [30, 60]);
  assert.equal(mixedMiss.status, 'mixed');
  assert.equal(mixedMiss.timestamps.missedTarget.length, 0);
  assert.equal(mixedMiss.callbacks.missedTarget.length, 0);

  const mixedRecovery = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { requestedHz: 60, selectedHz: 60, hz: 30, maxMs: 34 })),
    ...[4, 5, 6].map(now => timedWindow(now, { requestedHz: 30, selectedHz: 30, hz: 30, maxMs: 34 })),
  ]).legs[0].cameraContinuity;
  assert.equal(mixedRecovery.status, 'mixed');
  assert.equal(mixedRecovery.timestamps.missedTarget.length, 1);
  assert.equal(mixedRecovery.timestamps.missedTarget[0].recovery, null);
  assert.equal(mixedRecovery.timestamps.recoveries.length, 0);

  const mixedClean = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { requestedHz: 60, selectedHz: 60, hz: 60, maxMs: 17 })),
    ...[4, 5, 6].map(now => timedWindow(now, { requestedHz: 30, selectedHz: 30, hz: 30, maxMs: 34 })),
  ]).legs[0].cameraContinuity;
  assert.equal(mixedClean.status, 'mixed');
  assert.equal(mixedClean.steadyConfirmed, false);
  assert.equal(mixedClean.fallback.detected, false);

  const gappedMiss = capture(t, [
    timedWindow(1, { hz: 15, maxMs: 67 }),
    timedWindow(2, { hz: 15, maxMs: 67 }),
    timedWindow(22, { hz: 15, maxMs: 67 }),
    timedWindow(23, { hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(gappedMiss.gaps.recordingGaps, 1);
  assert.equal(gappedMiss.timestamps.missedTarget.length, 0);
  assert.equal(gappedMiss.callbacks.missedTarget.length, 0);

  const gappedRecovery = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 15, maxMs: 67 })),
    { now: 3.5, paused: true }, { now: 10, resumed: true },
    ...[11, 12, 13].map(now => timedWindow(now, { hz: 30, maxMs: 34 })),
  ]).legs[0].cameraContinuity;
  assert.equal(gappedRecovery.timestamps.missedTarget.length, 1);
  assert.equal(gappedRecovery.timestamps.missedTarget[0].recovery, null);
  assert.equal(gappedRecovery.timestamps.recoveries.length, 0);

  const stepGapBreaksMiss = capture(t, [
    timedWindow(1, { hz: 15, maxMs: 67 }),
    timedWindow(2, { hz: 15, maxMs: 67 }),
    timedWindow(3, { intervals: 25, hz: 25, maxMs: 200, cameraFrames: 25 }),
    timedWindow(4, { hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(stepGapBreaksMiss.timestamps.missedTarget.length, 0);

  const coverageGapBreaksRecovery = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 15, maxMs: 67 })),
    timedWindow(4, { hz: 30, maxMs: 34 }),
    timedWindow(5, { hz: 30, maxMs: 34 }),
    timedWindow(6, { intervals: 10, hz: 30, maxMs: 34 }),
    timedWindow(7, { hz: 30, maxMs: 34 }),
  ]).legs[0].cameraContinuity;
  assert.equal(coverageGapBreaksRecovery.timestamps.missedTarget[0].recovery, null);

  const censored = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 30, maxMs: 34 })),
    timedWindow(4, { hz: 15, maxMs: 67 }),
    timedWindow(5, { hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(censored.timestamps.missedTarget.length, 0);
  assert.equal(censored.timestamps.pendingBelowWindows, 2);
  assert.equal(censored.status, 'incomplete');

  const censoredRecovery = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 15, maxMs: 67 })),
    timedWindow(4, { hz: 30, maxMs: 34 }),
    timedWindow(5, { hz: 30, maxMs: 34 }),
  ]).legs[0].cameraContinuity;
  assert.equal(censoredRecovery.timestamps.missedTarget[0].recovery, null);
  assert.equal(censoredRecovery.timestamps.pendingRecoveryWindows, 2);
  assert.equal(censoredRecovery.status, 'missedTarget');

  const transientDip = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 30, maxMs: 34 })),
    timedWindow(4, { hz: 15, maxMs: 67 }),
    ...[5, 6, 7].map(now => timedWindow(now, { hz: 30, maxMs: 34 })),
  ]).legs[0].cameraContinuity;
  assert.equal(transientDip.timestamps.missedTarget.length, 0);
  assert.equal(transientDip.timestamps.lowCadenceSeconds, 1);
  assert.equal(transientDip.status, 'transientOffTarget');
  assert.equal(transientDip.steadyConfirmed, false);

  const relapse = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { hz: 15, maxMs: 67 })),
    ...[4, 5, 6].map(now => timedWindow(now, { hz: 30, maxMs: 34 })),
    ...[7, 8, 9].map(now => timedWindow(now, { hz: 15, maxMs: 67 })),
  ]).legs[0].cameraContinuity;
  assert.equal(relapse.timestamps.missedTarget.length, 2);
  assert.equal(relapse.timestamps.recoveries.length, 1);
  assert.equal(relapse.timestamps.missedTarget[1].recovery, null);
  assert.equal(relapse.status, 'missedTarget');

  const alignmentBreak = capture(t, [
    timedWindow(1, { hz: 15, maxMs: 67 }),
    timedWindow(2, { hz: 15, maxMs: 67 }),
    timedWindow(3, { hz: 15, maxMs: 67, alignment: true }),
    timedWindow(4, { hz: 15, maxMs: 67 }),
  ]).legs[0].cameraContinuity;
  assert.equal(alignmentBreak.nonActiveSeconds, 1);
  assert.equal(alignmentBreak.timestamps.missedTarget.length, 0);

  const untimedPresent = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { maxMs: 34 })),
    { fps: 120, cameraFrames: 30 },
  ]).legs[0].cameraContinuity;
  assert.equal(untimedPresent.untimedWindows, 1);
  assert.equal(untimedPresent.status, 'incomplete');
  assert.equal(untimedPresent.steadyConfirmed, false);

  const onlyAlignment = capture(t, [
    sample(undefined, { now: 1, alignment: true }),
  ]).legs[0].cameraContinuity;
  assert.equal(onlyAlignment.activeWindows, 0);
  assert.equal(onlyAlignment.status, 'unknown');
  assert.equal(onlyAlignment.timestamps.coverageFraction, null);

  const multiSceneControl = capture(t, [
    ...[1, 2, 3].map(now => timedWindow(now, { name: 'land', maxMs: 34 })),
    { now: 3, name: 'land', complete: 'land' },
    { now: 3, name: 'sea', requested: 2, since: 0 },
    ...[4, 5, 6].map(now => timedWindow(now, { name: 'sea', maxMs: 34 })),
  ]).legs[0].cameraContinuity;
  assert.equal(multiSceneControl.gaps.recordingGaps, 0);
  assert.equal(multiSceneControl.gaps.visitBreaks, 1);
  assert.equal(multiSceneControl.status, 'steady');
  assert.equal(multiSceneControl.steadyConfirmed, true);
});

const recordedWindow = (now, dropped = 0) => {
  const frameMs = 1000 / 30;
  const intervals = 30 - dropped;
  return timedWindow(now, {
    cameraFrames: intervals,
    captureTiming: {
      requestedHz: 30, selectedHz: 30, hz: intervals, intervals, spanMs: 1000,
      medianMs: frameMs, p95Ms: frameMs, maxMs: frameMs * (dropped + 1),
      longIntervals: dropped ? 1 : 0, missedFramesEstimate: dropped,
    },
  });
};

test('a single two-period sensor step cannot hide behind a healthy one-second average', t => {
  const series = [1, 2, 3, 4].map(now => recordedWindow(now));
  const full = capture(t, series);
  const missing = capture(t, [...series, recordedWindow(5, 1)]);
  assert.equal(full.legs[0].cameraContinuity.status, 'steady');
  assert.equal(missing.legs[0].cameraContinuity.status, 'gapped');
  const one = missing.legs[0].cameraContinuity;
  assert.equal(one.gaps.stepGapWindows, 1);
  assert.equal(one.gaps.events[0].line, 5);
  assert.equal(one.callbacks.status, 'steady');
  assert.equal(one.fallback.detected, false);
  assert.equal(missing.whole.capture.longIntervals, 1);
  assert.equal(missing.whole.capture.missedFramesEstimate, 1);
  assert.equal(missing.whole.capture.cadenceCountedSeconds, 5);
  assert.equal(full.whole.capture.missedFramesEstimate, 0);
  const more = capture(t, [...series, recordedWindow(5, 3), timedWindow(6)]);
  assert.equal(more.whole.capture.longIntervals, 1);
  assert.equal(more.whole.capture.missedFramesEstimate, 3);
  assert.equal(more.whole.capture.cadenceCountedSeconds, 5);
  assert.equal(more.legs[0].cameraContinuity.byThermal[0].timestamps.missedFramesEstimate, 3);
});

test('30 Hz under a 60 Hz request remains a sustained miss even if every interval is counted long', t => {
  const rows = [1, 2, 3].map(now => recordedWindow(now));
  for (const r of rows) Object.assign(r.captureTiming, {
    requestedHz: 60, selectedHz: 60, longIntervals: 30, missedFramesEstimate: 30,
  });
  const result = capture(t, rows);
  const c = result.legs[0].cameraContinuity;
  assert.equal(c.status, 'missedTarget');
  assert.equal(c.gaps.stepGapWindows, 0);
  assert.equal(c.timestamps.missedTarget[0].halfBand, true);
  assert.equal(c.timestamps.missedFramesEstimate, 90);
  assert.equal(c.fallback.runtimeCadence, true);
});

test('a selected rate alone cannot establish the request and unknown selection cannot certify a run', t => {
  const recent = [1, 2, 3, 4].map(now => timedWindow(now, { selectedHz: null }));
  const incomplete = capture(t, recent);
  assert.equal(incomplete.legs[0].cameraContinuity.status, 'incomplete');
  assert.equal(incomplete.whole.capture.missedFramesEstimate, null);
  assert.equal(incomplete.whole.capture.longIntervals, null);
  const legacy = capture(t, recent.map(row => sample(row.cameraFrames, { now: row.now, gates: { sensor: 30 } })));
  assert.equal(legacy.whole.capture.selectedHz.median, 30);
  assert.equal(legacy.whole.capture.requestedHz.median, null);
  assert.equal(legacy.whole.capture.hz, null);
  assert.equal(legacy.legs[0].cameraContinuity.status, 'unknown');
  const valid = capture(t, recent.map(row => ({ ...row, gates: { sensor: 30 } })));
  assert.equal(valid.legs[0].cameraContinuity.status, 'steady');
});

test('malformed sensor intervals stop at the affected window, including a mismatched timestamp span', t => {
  const complete = recordedWindow(1);
  const missed = recordedWindow(2, 1);
  const changed = extra => ({ ...missed, captureTiming: { ...missed.captureTiming, ...extra } });
  for (const bad of [
    { spanMs: -1 }, { spanMs: 1010 }, { longIntervals: 0.5 }, { longIntervals: 30 },
    { longIntervals: 0 }, { missedFramesEstimate: -1 }, { missedFramesEstimate: 0 },
    { missedFramesEstimate: null }, { requestedHz: null }, { hz: null, intervals: null },
  ]) assert.throws(() => capture(t, [complete, changed(bad)]), /capture\.jsonl:2 invalid captureTiming/);
  assert.equal(capture(t, [complete, changed({ spanMs: 1000 + 1e-12 })]).whole.capture.intervals, 59);
});

const deliveryWindow = (now, losses = {}, gaps = 0) => {
  const row = recordedWindow(now, gaps);
  Object.assign(row.captureTiming, {
    avLate: 0, avBuffers: 0, avDiscontinuity: 0, avOther: 0, avMissingImage: 0, avFormat: 0, avClock: 0,
  }, losses);
  return row;
};

test('a late camera frame is counted even when the timestamp gap crosses a reporting boundary', t => {
  const series = [1, 2, 3].map(now => deliveryWindow(now));
  const late = capture(t, [...series, deliveryWindow(4, { avLate: 1 })]);
  assert.equal(late.legs[0].cameraContinuity.status, 'gapped');
  assert.equal(late.whole.capture.missedFramesEstimate, 0);
  assert.equal(late.whole.capture.delivery.dropped, 1);
  const neighbor = capture(t, series);
  assert.equal(neighbor.legs[0].cameraContinuity.status, 'steady');
  assert.equal(neighbor.whole.capture.delivery.dropped, 0);
  assert.equal(neighbor.whole.capture.delivery.observedSeconds, 3);
});

test('sensor gaps, dropped frames and unusable camera buffers remain separate', t => {
  const gaps = capture(t, [
    recordedWindow(1), deliveryWindow(2, { avLate: 2, avOther: 1 }, 2),
    { ...deliveryWindow(3, { avBuffers: 1, avMissingImage: 1, avDiscontinuity: 1 }), thermal: 1 },
    { ...deliveryWindow(4, { avFormat: 1, avClock: 1 }), thermal: 1 },
  ]);
  const delivery = gaps.whole.capture.delivery;
  assert.equal(delivery.dropped, 5);
  assert.equal(delivery.rejected, 3);
  assert.equal(delivery.avLate, 2);
  assert.equal(delivery.observedSeconds, 3);
  assert.equal(gaps.whole.capture.missedFramesEstimate, 2);
  assert.equal(gaps.legs[0].cameraContinuity.byThermal[1].delivery.avLate, 0);
  assert.equal(gaps.legs[0].cameraContinuity.byThermal[1].delivery.avDiscontinuity, 1);
  const legacy = capture(t, [recordedWindow(1, 2)]);
  assert.equal(legacy.whole.capture.delivery, null);
  const missing = deliveryWindow(1, { avBuffers: 1 });
  for (const key of ['intervals', 'hz', 'spanMs', 'longIntervals', 'missedFramesEstimate']) delete missing.captureTiming[key];
  const noClock = capture(t, [missing]);
  assert.equal(noClock.whole.capture.delivery.avBuffers, 1);
  assert.equal(noClock.whole.capture.hz, null);
});

test('camera loss reports reject partial, malformed, or negative reasons', t => {
  for (const loss of [{ avLate: -1 }, { avFormat: 0.5 }, { avBuffers: null }, { avOther: '3' }]) {
    assert.throws(() => capture(t, [deliveryWindow(1, loss)]), /capture\.jsonl:1 invalid captureTiming\.av/);
  }
  const missing = deliveryWindow(1);
  delete missing.captureTiming.avDiscontinuity;
  assert.throws(() => capture(t, [missing]), /invalid captureTiming\.avDiscontinuity/);
  assert.equal(capture(t, [deliveryWindow(1)]).whole.capture.delivery.rejected, 0);
});
