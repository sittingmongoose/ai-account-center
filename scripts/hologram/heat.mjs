import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { frameMeter } from '../../web-dashboard/hologram/cadence.js';

const gpuGoalMs = 6.67;
const visitWarmup = 2;
const leadInSeconds = 30;
const renderGoalHz = 120;
const clockTolerance = 1 / renderGoalHz;
const cameraThresholds = { fullHz: 55, halfMinHz: 15, halfMaxExclusiveHz: 45, consecutiveWindows: 3 };
const droppedReasons = ['avLate', 'avBuffers', 'avDiscontinuity', 'avOther'];
const rejectedReasons = ['avMissingImage', 'avFormat', 'avClock'];
const deliveryReasons = [...droppedReasons, ...rejectedReasons];
const cameraContinuityThresholds = {
  targetMinRatio: 0.9,
  targetMaxRatio: 1.1,
  selectionToleranceRatio: 0.05,
  halfBandMinRatio: 0.25,
  halfBandMaxExclusiveRatio: 0.75,
  minCoverageRatio: 0.9,
  coveragePeriodSlack: 1.5,
  gapStepMultiplier: 2.5,
  gapOutlierRatio: 1.75,
  consecutiveWindows: 3,
};
const inHalfBand = hz => hz >= cameraThresholds.halfMinHz && hz < cameraThresholds.halfMaxExclusiveHz;
const count = n => Number.isSafeInteger(n) && n >= 0;
const number = n => Number.isFinite(n) && n >= 0;
const sum = (rows, value) => rows.reduce((total, row) => total + value(row), 0);
const seconds = rows => sum(rows, r => r.sampleMs ?? 0) / 1000;
const ageFields = {
  cameraMedian: 'frameDelay', cameraP95: 'frameDelay95', faceMedian: 'ageMedian', faceP95: 'age',
  poseMedian: 'poseAge50', poseP95: 'poseAge95', litMedian: 'litAge50', litP95: 'litAge95',
};
const counters = ['retired', 'ordinary', 'frames', 'cameraFrames', 'late', 'windows', 'skipped', 'faults', 'measuredGPU',
  'poses', 'poseFrames', 'litFrames', 'litHeld', 'litUnreported', 'physicalFootprint', 'phys_footprint',
  'peakPhysicalFootprint', 'residentBytes', 'peakResidentBytes'];

export function* objects(file) {
  let line = 0;
  for (const text of readFileSync(file, 'utf8').split('\n')) {
    line++;
    if (!text.trim()) continue;
    let row;
    try { row = JSON.parse(text); } catch {}
    if (!row || typeof row !== 'object' || Array.isArray(row)) throw Error(`${file}:${line} invalid JSON object`);
    yield { row, line };
  }
}

function normalize(r, where) {
  const invalid = key => { throw Error(where + ' invalid ' + key); };
  for (const key of counters) if (r[key] != null && !count(r[key])) invalid(key);
  for (const key of ['now', 'since', 'sampledAt', 'ratio', 'progress', 'peak', 'targetWork', 'fps', 'gpu',
    'brightness', 'headroom', 'potential', 'limit', ...Object.values(ageFields)]) {
    if (r[key] != null && !number(r[key])) invalid(key);
  }
  if (r.peak === 0) invalid('peak');
  if (r.displayHz != null && (!number(r.displayHz) || r.displayHz === 0 ||
      (r.peak && r.displayHz > r.peak))) invalid('displayHz');
  if (r.ratio === 0) invalid('ratio');
  if (r.thermal != null && (!count(r.thermal) || r.thermal > 3)) invalid('thermal');
  const capture = r.captureTiming;
  if (capture != null) {
    if (typeof capture !== 'object' || Array.isArray(capture) ||
        (capture.hz == null) !== (capture.intervals == null) ||
        (capture.intervals != null && (!count(capture.intervals) || !capture.intervals)) ||
        (capture.factors != null && !count(capture.factors)) ||
        (capture.pressure != null && typeof capture.pressure !== 'string')) invalid('captureTiming');
    for (const key of ['autoFrameRateEnabled', 'autoFrameRateSupported']) {
      if (capture[key] != null && typeof capture[key] !== 'boolean') invalid('captureTiming.' + key);
    }
    for (const key of ['requestedHz','selectedHz','hz','medianMs','p95Ms','maxMs','minFrameMs','maxFrameMs','exposureMs']) {
      const value = capture[key];
      if (value != null && (!number(value) || !value)) invalid('captureTiming.' + key);
    }
    if (capture.p95Ms < capture.medianMs || capture.maxMs < capture.p95Ms ||
        capture.maxFrameMs < capture.minFrameMs) invalid('captureTiming');
    if (deliveryReasons.some(key => Object.hasOwn(capture, key))) {
      for (const key of deliveryReasons) {
        if (!count(capture[key])) invalid('captureTiming.' + key);
      }
    }
    const { intervals, hz, spanMs, longIntervals, missedFramesEstimate } = capture;
    if (spanMs != null && (!intervals || !number(spanMs) || !spanMs ||
        Math.abs(spanMs * hz / 1000 - intervals) > 1e-9 * intervals)) invalid('captureTiming.spanMs');
    if (longIntervals != null || missedFramesEstimate != null) {
      if (!intervals || !capture.requestedHz || !count(longIntervals) || longIntervals > intervals ||
          !count(missedFramesEstimate) || missedFramesEstimate < longIntervals ||
          (!longIntervals && missedFramesEstimate)) invalid('captureTiming.longIntervals');
    }
  }
  if (r.batteryLevel != null && (!number(r.batteryLevel) || r.batteryLevel > 1)) invalid('batteryLevel');
  if (r.batteryState != null && typeof r.batteryState !== 'string') invalid('batteryState');
  if (r.brightness > 1 || r.headroom === 0 || r.potential === 0) invalid('display');
  if (r.sampleMs != null && (!number(r.sampleMs) || r.sampleMs === 0)) invalid('sampleMs');
  for (const key of ['lowPower', 'changing', 'inspectRequested', 'paused', 'resumed', 'alignment']) {
    if (r[key] != null && typeof r[key] !== 'boolean') invalid(key);
  }
  if (r.physicalFootprint != null && r.phys_footprint != null && r.physicalFootprint !== r.phys_footprint) invalid('physicalFootprint');
  for (const [key, size] of [['cpuTrace', r.ordinary], ['gpuTrace', r.measuredGPU], ['presentTrace', r.windows]]) {
    const trace = r[key];
    if (trace == null) continue;
    if (!Array.isArray(trace) || trace.some(t => !number(t) || (key !== 'cpuTrace' && t === 0)) ||
        (size != null && trace.length !== size)) invalid(key);
  }
  if (count(r.retired) && (r.measuredGPU ?? r.gpuTrace?.length) > r.retired) invalid('retired');
  if (r.presentTrace) {
    const late = r.presentTrace.filter(t => t > 12.5).length;
    if (r.late != null && r.late !== late) invalid('late');
    r.windows = r.presentTrace.length;
    r.late = late;
  }
  if (count(r.windows) && r.late > r.windows) invalid('late');
  r.physicalFootprint ??= r.phys_footprint;
  if (r.peakPhysicalFootprint != null && r.peakPhysicalFootprint < r.physicalFootprint) invalid('peakPhysicalFootprint');
  if (r.peakResidentBytes != null && r.peakResidentBytes < r.residentBytes) invalid('peakResidentBytes');
  if (r.processCPU != null && !number(r.processCPU)) invalid('processCPU');
  const native = r.h34?.native;
  const bridge = r.h34?.webBridge;
  for (const [key, value] of Object.entries({ pcmBytes: native?.pcmBytes, peakPCMBytes: native?.peakPCMBytes,
    retained: bridge?.outputClock?.retained })) {
    if (value != null && !count(value)) invalid(key);
  }
  if (native?.peakPCMBytes != null && native.peakPCMBytes < native.pcmBytes) invalid('peakPCMBytes');
}

function distribution(values) {
  const sorted = values.filter(number).sort((a, b) => a - b);
  const rank = q => sorted[Math.ceil(sorted.length * q) - 1] ?? null;
  return { n: sorted.length, min: sorted[0] ?? null, median: rank(.5), p95: rank(.95), max: sorted.at(-1) ?? null };
}

function delivery(rows, key, target) {
  const measured = rows.filter(r => r.sampleMs && count(r[key]));
  const duration = seconds(measured);
  const frames = sum(measured, r => r[key]);
  return {
    frames: duration ? frames : null, seconds: duration, hz: duration ? frames / duration : null,
    missingSeconds: seconds(rows.filter(r => !count(r[key]))),
    zeroFrameSeconds: duration ? seconds(measured.filter(r => r[key] === 0)) : null,
    belowTargetSeconds: duration ? seconds(measured.filter(r => r[key] * 1000 < target * r.sampleMs)) : null,
  };
}

function captureLoss(rows) {
  const counted = rows.filter(r => r.captureTiming?.longIntervals != null);
  const total = key => counted.length ? sum(counted, row => row.captureTiming[key]) : null;
  return {
    longIntervals: total('longIntervals'),
    missedFramesEstimate: total('missedFramesEstimate'),
    cadenceCountedSeconds: seconds(counted),
  };
}

function deliveryLoss(rows) {
  const covered = rows.filter(row => row.captureTiming?.avLate != null);
  if (!covered.length) return null;
  const totals = Object.fromEntries(deliveryReasons.map(key => [key, sum(covered, row => row.captureTiming[key])]));
  return {
    ...totals,
    observedSeconds: seconds(covered),
    dropped: sum(droppedReasons, key => totals[key]),
    rejected: sum(rejectedReasons, key => totals[key]),
  };
}

function captureClock(rows) {
  const measured = rows.filter(r => r.captureTiming?.intervals);
  const intervals = sum(measured, r => r.captureTiming.intervals);
  const observedSeconds = sum(measured, r => r.captureTiming.intervals / r.captureTiming.hz);
  const stats = key => distribution(rows.map(r => r.captureTiming?.[key]));
  return {
    delivery: deliveryLoss(rows),
    ...captureLoss(measured), intervals, observedSeconds, hz: observedSeconds ? intervals / observedSeconds : null,
    unmeasuredSeconds: seconds(rows.filter(r => !r.captureTiming?.intervals)),
    requestedHz: stats('requestedHz'), selectedHz: stats('selectedHz'),
    autoFrameRateSeconds: {
      enabled: seconds(rows.filter(r => r.captureTiming?.autoFrameRateEnabled === true)),
      disabled: seconds(rows.filter(r => r.captureTiming?.autoFrameRateEnabled === false)),
      unknown: seconds(rows.filter(r => r.captureTiming?.autoFrameRateEnabled == null)),
      supported: seconds(rows.filter(r => r.captureTiming?.autoFrameRateSupported === true)),
    },
    medianStepMs: stats('medianMs'), p95StepMs: stats('p95Ms'),
    maxStepMs: stats('maxMs'), cameraMinFrameMs: stats('minFrameMs'),
    cameraMaxFrameMs: stats('maxFrameMs'), exposureMs: stats('exposureMs'),
  };
}

function counter(rows, key) {
  const known = rows.filter(r => count(r[key]));
  return { windows: known.length, total: known.length ? sum(known, r => r[key]) : null };
}

function presentations(rows) {
  const meter = frameMeter();
  let count = 0, duration = 0, longest = 0, cadenceIntervals = 0, cadenceLate = 0;
  for (const r of rows) for (const t of r.presentTrace ?? []) {
    const hz = r.displayHz ?? (r.peak && Math.min(renderGoalHz, r.peak));
    if (hz) {
      cadenceIntervals++;
      if (t > 1500 / hz) cadenceLate++;
    }
    meter.add(t, 0);
    count++;
    duration += t;
    longest = Math.max(longest, t);
  }
  const intervals = meter.read(true);
  return {
    cadenceIntervals, cadenceLate: cadenceIntervals ? cadenceLate : null,
    cadenceLateFraction: cadenceIntervals ? cadenceLate / cadenceIntervals : null,
    rawIntervalP95Ms: intervals?.p95 ?? null, rawIntervalHz: intervals?.fps ?? null,
    rawIntervalCount: count, rawIntervalSeconds: duration / 1000, rawIntervalMaxMs: longest || null,
  };
}

function summarize(rows) {
  const gpu = rows.flatMap(r => r.gpuTrace ?? []);
  const aggregate = key => counter(rows, key);
  const stats = key => distribution(rows.map(r => r[key]));
  const gpuMs = distribution(gpu);
  const missingWindows = rows.filter(r => !r.gpuTrace?.length).length;
  const hdr = rows.filter(r => r.sampleMs && number(r.headroom));
  const camera60 = delivery(rows, 'cameraFrames', 60);
  camera60.halfBandSeconds = camera60.seconds ? seconds(rows.filter(r => inHalfBand(r.cameraHz))) : null;
  return {
    windows: rows.length, sampleSeconds: seconds(rows),
    camera60, capture: captureClock(rows),
    render120: {
      ...delivery(rows, 'frames', renderGoalHz),
      ...presentations(rows),
      lateOver12_5ms: aggregate('late'), intervals: aggregate('windows'),
      skipped: aggregate('skipped'), faults: aggregate('faults'),
    },
    gpuTraceMs: { ...gpuMs, goal: gpuGoalMs, missingWindows,
      framesAboveGoal: gpu.length ? gpu.filter(t => t > gpuGoalMs).length : null,
      p95OverGoal: missingWindows || !gpu.length ? null : gpuMs.p95 > gpuGoalMs },
    windowGpuP95Ms: stats('gpu'), windowFps: stats('fps'),
    windowAgeMs: Object.fromEntries(Object.entries(ageFields).map(([name, key]) => [name, stats(key)])),
    counts: Object.fromEntries(['poses', 'poseFrames', 'litFrames', 'litHeld', 'litUnreported'].map(key => [key, aggregate(key)])),
    current: stats('headroom'), potential: stats('potential'), appliedLimit: stats('limit'),
    atOneXSeconds: hdr.length ? seconds(hdr.filter(r => r.headroom <= 1)) : null,
    brightness: stats('brightness'), batteryLevel: stats('batteryLevel'), physicalBytes: stats('physicalFootprint'),
    residentBytes: stats('residentBytes'), nativePCMBytes: stats('nativePCMBytes'),
    nativePeakPCMBytes: stats('nativePeakPCMBytes'), webCacheBytes: stats('webCacheBytes'),
    batterySeconds: Object.fromEntries(Object.entries(Object.groupBy(rows, r => r.batteryState ?? 'unknown'))
      .map(([state, group]) => [state, seconds(group)])),
  };
}

function grouped(rows, key) {
  return Object.fromEntries(Object.entries(Object.groupBy(rows, key)).map(([name, group]) => [name, summarize(group)]));
}

const pastWarmup = (age, r) => age - r.sampleMs / 1000 >= visitWarmup;
const steadyVisit = r => r.phase === 'active' && r.sampleMs && pastWarmup(r.since, r);

function traceWork(rows, key, expected) {
  const measured = r => r[key]?.length || (r[key] && r[expected] === 0);
  const covered = rows.filter(measured);
  const samples = covered.flatMap(r => r[key]);
  const knownSeconds = seconds(covered);
  const totalMs = knownSeconds ? sum(samples, ms => ms) : null;
  const counted = rows.filter(r => count(r[expected]));
  return {
    samples: samples.length, windows: covered.length, knownSeconds,
    missingSeconds: seconds(rows.filter(r => !measured(r))),
    countedWindows: counted.length,
    untraced: counted.length ? sum(counted, r => r[expected] - (r[key]?.length ?? 0)) : null,
    totalMs, msPerSecond: knownSeconds ? totalMs / knownSeconds : null,
    meanMs: samples.length ? totalMs / samples.length : null, p95Ms: distribution(samples).p95,
    ...(key === 'gpuTrace' && { overGoal: samples.length ? samples.filter(ms => ms > gpuGoalMs).length : null }),
  };
}

function work(rows) {
  const aggregate = key => counter(rows, key).total;
  const hdrSeconds = (key, test) => {
    const known = rows.filter(r => number(r[key]));
    return known.length ? seconds(known.filter(test)) : null;
  };
  const hdrPair = rows.filter(r => number(r.headroom) && number(r.limit));
  const callback = delivery(rows, 'cameraFrames', 60);
  const render = delivery(rows, 'frames', renderGoalHz);
  const capture = captureClock(rows);
  const late = rows.filter(r => count(r.late) && count(r.windows));
  const intervals = sum(late, r => r.windows);
  const ceiling = r => Math.min(renderGoalHz, r.peak);
  const active = rows.filter(r => r.phase === 'active' && r.peak);
  const estimated = active.filter(r => r.presentTrace?.length);
  let measuredSeconds = 0, cpuSeconds = 0;
  for (const [i, r] of rows.entries()) {
    const prev = rows[i - 1];
    if (!r.breakBefore && prev?.index === r.index - 1 && number(prev.now) && r.now > prev.now &&
        number(r.processCPU) && number(prev.processCPU)) {
      measuredSeconds += r.now - prev.now;
      cpuSeconds += r.processCPU - prev.processCPU;
    }
  }
  return {
    windows: rows.length, sampleSeconds: seconds(rows),
    gpu: traceWork(rows, 'gpuTrace', 'retired'), cpu: traceWork(rows, 'cpuTrace', 'ordinary'),
    processCPU: { measuredSeconds, cpuSeconds: measuredSeconds ? cpuSeconds : null,
      msPerSecond: measuredSeconds ? 1000 * cpuSeconds / measuredSeconds : null },
    callbackHz: callback.hz, callbackSeconds: callback.seconds, zeroCallbackSeconds: callback.zeroFrameSeconds,
    captureHz: capture.hz, captureSeconds: capture.observedSeconds, selectedHz: capture.selectedHz,
    render: {
      frames: render.frames, hz: render.hz, seconds: render.seconds,
      ...presentations(rows), ceilingHz: distribution(active.map(ceiling)),
      peakHz: distribution(rows.map(r => r.peak)), targetWorkHz: distribution(rows.map(r => r.targetWork)),
      ratio: distribution(rows.map(r => r.ratio)), late: aggregate('late'), intervals: aggregate('windows'),
      lateFraction: intervals ? sum(late, r => r.late) / intervals : null, pairedIntervals: intervals,
      skipped: aggregate('skipped'), faults: aggregate('faults'),
    },
    estimates: {
      intervals: sum(estimated, r => r.presentTrace.length),
      missedSlotsAtCeiling: estimated.length ? sum(estimated, r =>
        sum(r.presentTrace, ms => Math.max(0, Math.round(ms * ceiling(r) / 1000) - 1))) : null,
    },
    hdr: {
      current: distribution(rows.map(r => r.headroom)), potential: distribution(rows.map(r => r.potential)),
      limit: distribution(rows.map(r => r.limit)),
      headroomKnownSeconds: seconds(rows.filter(r => number(r.headroom))),
      limitKnownSeconds: seconds(rows.filter(r => number(r.limit))),
      availableSeconds: hdrSeconds('headroom', r => r.headroom > 1),
      mappedSeconds: hdrSeconds('limit', r => r.limit > 1),
      pairedSeconds: seconds(hdrPair),
      availableUnmappedSeconds: hdrPair.length ? seconds(hdrPair.filter(r => r.headroom > 1 && r.limit <= 1)) : null,
    },
  };
}

function halfEvents(rows, rate) {
  const events = [];
  let full = false, low = [], baseline, last;
  for (const r of rows) {
    const hz = r.phase === 'active' && r.sampleMs ? rate(r) : null;
    if (r.breakBefore || !hz) full = false;
    if (!full) low = [];
    if (!number(hz)) continue;
    last = { ...r.point, hz };
    if (hz >= cameraThresholds.fullHz) {
      baseline ??= last;
      full = true;
    }
    if (full && inHalfBand(hz)) {
      low.push(last);
      if (low.length === cameraThresholds.consecutiveWindows) {
        events.push({ first: low[0], confirmed: last });
        full = false;
      }
    } else low = [];
  }
  return { events, last, baseline, pendingLowWindows: full ? low.length : 0 };
}

function observation(rows, first, last, status, confirmed) {
  const before = [];
  if (first) {
    let duration = 0;
    const index = rows.findIndex(r => r.point.line >= first.line);
    const next = rows[index];
    const stop = index < 0 ? rows.length : index;
    if (next?.point.line !== first.line && stop && number(first.elapsedSeconds)) {
      duration = (first.elapsedSeconds - rows[stop - 1].point.elapsedSeconds) * 1000;
    }
    for (let i = stop - 1; !next?.breakBefore && i >= 0; i--) {
      const r = rows[i];
      if (r.phase !== 'active' || !r.sampleMs || duration + r.sampleMs > leadInSeconds * 1000) break;
      before.unshift(r);
      duration += r.sampleMs;
      if (r.breakBefore) break;
    }
  }
  return { status, first: first ?? null, confirmed, last: last ?? null,
    leadIn: before.length ? { ...work(before), groups: workGroups(before) } : null };
}

function workGroups(rows) {
  const groups = Object.groupBy(rows, r => JSON.stringify(r.attribution));
  return Object.values(groups).map(group => {
    const spans = [];
    for (const [i, r] of group.entries()) {
      if (r.breakBefore || group[i - 1]?.index !== r.index - 1) {
        spans.push({ firstLine: r.point.line, firstEndSeconds: r.point.elapsedSeconds, sampleSeconds: 0 });
      }
      const span = spans.at(-1);
      span.lastLine = r.point.line;
      span.lastEndSeconds = r.point.elapsedSeconds;
      span.sampleSeconds += r.sampleMs / 1000;
    }
    return { ...group[0].attribution, spans, ...work(group) };
  });
}

function targetBand(hz, requestedHz) {
  const ratio = hz / requestedHz;
  if (ratio < cameraContinuityThresholds.targetMinRatio - 1e-12) return 'below';
  if (ratio > cameraContinuityThresholds.targetMaxRatio + 1e-12) return 'above';
  return 'onTarget';
}

function inRelativeHalfBand(hz, requestedHz) {
  return hz >= requestedHz * cameraContinuityThresholds.halfBandMinRatio &&
    hz < requestedHz * cameraContinuityThresholds.halfBandMaxExclusiveRatio;
}

function selectionRelation(selectedHz, requestedHz) {
  if (selectedHz == null) return 'missing';
  const tol = cameraContinuityThresholds.selectionToleranceRatio;
  if (selectedHz < requestedHz * (1 - tol) - 1e-12) return 'below';
  if (selectedHz > requestedHz * (1 + tol) + 1e-12) return 'above';
  return 'matched';
}

function inspectTimestampWindow(row) {
  const sampleSec = row.sampleMs / 1000;
  const capture = row.captureTiming;
  const requestedHz = capture?.requestedHz ?? null;
  const selectedHz = capture?.selectedHz ?? null;
  const intervals = capture?.intervals ?? null;
  const hz = capture?.hz ?? null;
  if (!intervals || !hz) {
    return {
      row, sampleSec, requestedHz, selectedHz, measured: false,
      intervals: 0, hz: null, observedSeconds: 0,
      coveredSampleSeconds: 0, uncoveredSeconds: sampleSec,
      maxMs: capture?.maxMs ?? null, excludingMaxHz: null,
      stepGap: null, coverageGap: false, hasGap: false,
      lowCadenceOutsideGap: null, band: null,
    };
  }
  const observedSeconds = intervals / hz;
  const rawUncovered = sampleSec - observedSeconds;
  const uncoveredSeconds = rawUncovered > 1e-12 ? rawUncovered : 0;
  const coveredSampleSeconds = sampleSec - uncoveredSeconds;
  const maxMs = capture.maxMs ?? null;
  const totalObservedMs = observedSeconds * 1000;
  const excludingMaxHz = number(maxMs) && intervals > 1 && totalObservedMs > maxMs
    ? (intervals - 1) * 1000 / (totalObservedMs - maxMs) : null;
  if (requestedHz == null) {
    return {
      row, sampleSec, requestedHz, selectedHz, measured: true,
      intervals, hz, observedSeconds, coveredSampleSeconds, uncoveredSeconds,
      maxMs, excludingMaxHz, stepGap: null, coverageGap: false, hasGap: false,
      lowCadenceOutsideGap: null, band: null,
    };
  }
  const coverageTolerance = Math.max(
    cameraContinuityThresholds.coveragePeriodSlack / Math.min(requestedHz, hz),
    sampleSec * (1 - cameraContinuityThresholds.minCoverageRatio),
  );
  const coverageGap = uncoveredSeconds > coverageTolerance + 1e-12;
  const expectedStepMs = 1000 / requestedHz;
  const typicalStepMs = capture.medianMs ?? (1000 / hz);
  const isolatedLoss = capture.longIntervals > 0 && capture.longIntervals < intervals &&
    targetBand(1000 / typicalStepMs, requestedHz) === 'onTarget';
  const stepGap = isolatedLoss || (number(maxMs)
    ? maxMs > expectedStepMs * cameraContinuityThresholds.gapStepMultiplier + 1e-12 &&
      (intervals === 1 || maxMs > typicalStepMs * cameraContinuityThresholds.gapOutlierRatio + 1e-12)
    : null);
  const lowCadenceOutsideGap = stepGap
    ? (excludingMaxHz != null && targetBand(excludingMaxHz, requestedHz) === 'below')
    : null;
  const hasGap = Boolean(stepGap) || coverageGap;
  const band = hasGap ? 'gap' : targetBand(hz, requestedHz);
  return {
    row, sampleSec, requestedHz, selectedHz, measured: true,
    intervals, hz, observedSeconds, coveredSampleSeconds, uncoveredSeconds,
    maxMs, excludingMaxHz, stepGap, coverageGap, hasGap, lowCadenceOutsideGap, band,
  };
}

function summarizeTarget(items) {
  const secondsByHz = {};
  let knownSeconds = 0, missingSeconds = 0;
  for (const { sampleSec, requestedHz } of items) {
    if (requestedHz == null) {
      missingSeconds += sampleSec;
    } else {
      knownSeconds += sampleSec;
      const key = String(requestedHz);
      secondsByHz[key] = (secondsByHz[key] ?? 0) + sampleSec;
    }
  }
  const distinctRequestedHz = Object.keys(secondsByHz).map(Number).sort((a, b) => a - b);
  const status = !distinctRequestedHz.length ? 'unknown'
    : distinctRequestedHz.length > 1 ? 'mixed'
    : missingSeconds > 0 ? 'partial' : 'known';
  return {
    status,
    requestedHz: status === 'known' ? distinctRequestedHz[0] : null,
    distinctRequestedHz,
    knownSeconds,
    missingSeconds,
    secondsByHz,
  };
}

function summarizeSelection(items) {
  let knownTargetSeconds = 0, matchedSeconds = 0, belowRequestedSeconds = 0, aboveRequestedSeconds = 0, missingSeconds = 0;
  const mismatchMap = new Map();
  for (const { sampleSec, requestedHz, selectedHz } of items) {
    if (requestedHz == null) continue;
    knownTargetSeconds += sampleSec;
    const relation = selectionRelation(selectedHz, requestedHz);
    if (relation === 'matched') matchedSeconds += sampleSec;
    else if (relation === 'missing') missingSeconds += sampleSec;
    else {
      if (relation === 'below') belowRequestedSeconds += sampleSec;
      else aboveRequestedSeconds += sampleSec;
      const key = requestedHz + '>' + selectedHz;
      const entry = mismatchMap.get(key) ?? { requestedHz, selectedHz, direction: relation, seconds: 0 };
      entry.seconds += sampleSec;
      mismatchMap.set(key, entry);
    }
  }
  const mismatches = [...mismatchMap.values()].sort((a, b) =>
    a.requestedHz - b.requestedHz || a.selectedHz - b.selectedHz);
  return { knownTargetSeconds, matchedSeconds, belowRequestedSeconds, aboveRequestedSeconds, missingSeconds, mismatches };
}

function summarizeTimestampMetrics(items) {
  let activeSeconds = 0, intervals = 0, observedSeconds = 0, knownTargetIntervals = 0, knownTargetObservedSeconds = 0;
  let unknownTargetObservedSeconds = 0, coveredSampleSeconds = 0, unmeasuredSeconds = 0, partialUnobservedSeconds = 0;
  let onTargetSeconds = 0, lowCadenceSeconds = 0, aboveTargetSeconds = 0, gapSeconds = 0;
  let unmeasuredWindows = 0, coverageGapWindows = 0, coverageGapSeconds = 0;
  let stepGapWindows = 0, stepGapSeconds = 0, gapOnlyWindows = 0, gapOnlySeconds = 0;
  let gapWithLowCadenceWindows = 0, gapWithLowCadenceSeconds = 0;
  let stepGapCheckedSeconds = 0, stepGapUncheckedSeconds = 0;
  const maxSteps = [];
  for (const item of items) {
    activeSeconds += item.sampleSec;
    if (number(item.maxMs)) maxSteps.push(item.maxMs);
    if (!item.measured) {
      unmeasuredWindows++;
      unmeasuredSeconds += item.sampleSec;
      continue;
    }
    intervals += item.intervals;
    observedSeconds += item.observedSeconds;
    coveredSampleSeconds += item.coveredSampleSeconds;
    partialUnobservedSeconds += item.uncoveredSeconds;
    if (item.requestedHz == null) {
      unknownTargetObservedSeconds += item.observedSeconds;
      continue;
    }
    knownTargetIntervals += item.intervals;
    knownTargetObservedSeconds += item.observedSeconds;
    if (item.stepGap === null) stepGapUncheckedSeconds += item.observedSeconds;
    else stepGapCheckedSeconds += item.observedSeconds;
    if (item.coverageGap) {
      coverageGapWindows++;
      coverageGapSeconds += item.observedSeconds;
    }
    if (item.stepGap) {
      stepGapWindows++;
      stepGapSeconds += item.observedSeconds;
      if (item.lowCadenceOutsideGap) {
        gapWithLowCadenceWindows++;
        gapWithLowCadenceSeconds += item.observedSeconds;
      } else {
        gapOnlyWindows++;
        gapOnlySeconds += item.observedSeconds;
      }
    }
    if (item.band === 'onTarget') onTargetSeconds += item.observedSeconds;
    else if (item.band === 'below') lowCadenceSeconds += item.observedSeconds;
    else if (item.band === 'above') aboveTargetSeconds += item.observedSeconds;
    else if (item.band === 'gap') gapSeconds += item.observedSeconds;
  }
  const unobservedSeconds = unmeasuredSeconds + partialUnobservedSeconds;
  return {
    ...captureLoss(items.map(item => item.row)),
    intervals, observedSeconds,
    hz: observedSeconds ? intervals / observedSeconds : null,
    knownTargetObservedSeconds,
    knownTargetHz: knownTargetObservedSeconds ? knownTargetIntervals / knownTargetObservedSeconds : null,
    unknownTargetObservedSeconds,
    coveredSampleSeconds, unobservedSeconds, unmeasuredSeconds, partialUnobservedSeconds,
    coverageFraction: activeSeconds ? coveredSampleSeconds / activeSeconds : null,
    onTargetSeconds, lowCadenceSeconds, aboveTargetSeconds, gapSeconds,
    unmeasuredWindows, coverageGapWindows, coverageGapSeconds,
    stepGapWindows, stepGapSeconds, gapOnlyWindows, gapOnlySeconds,
    gapWithLowCadenceWindows, gapWithLowCadenceSeconds,
    stepGapCheckedSeconds, stepGapUncheckedSeconds,
    stepGapsVerified: knownTargetObservedSeconds > 0 && stepGapUncheckedSeconds === 0,
    maxStepMs: distribution(maxSteps),
  };
}

function summarizeRateStream(items, key, countField, pairWithCallbacks = false) {
  let total = 0, measuredSeconds = 0, missingSeconds = 0, zeroSeconds = 0;
  let knownTargetCount = 0, knownTargetSeconds = 0, unknownTargetSeconds = 0;
  let onTargetSeconds = 0, lowCadenceSeconds = 0, aboveTargetSeconds = 0;
  let pairedSeconds = 0, pairedCount = 0, pairedCallbacks = 0;
  for (const { row, sampleSec, requestedHz } of items) {
    if (!count(row[key])) {
      missingSeconds += sampleSec;
      continue;
    }
    const value = row[key];
    total += value;
    measuredSeconds += sampleSec;
    if (value === 0) zeroSeconds += sampleSec;
    if (pairWithCallbacks && count(row.cameraFrames)) {
      pairedSeconds += sampleSec;
      pairedCount += value;
      pairedCallbacks += row.cameraFrames;
    }
    if (requestedHz == null) {
      unknownTargetSeconds += sampleSec;
      continue;
    }
    knownTargetCount += value;
    knownTargetSeconds += sampleSec;
    const band = targetBand(value / sampleSec, requestedHz);
    if (band === 'onTarget') onTargetSeconds += sampleSec;
    else if (band === 'below') lowCadenceSeconds += sampleSec;
    else aboveTargetSeconds += sampleSec;
  }
  return {
    [countField]: measuredSeconds ? total : null,
    seconds: measuredSeconds,
    hz: measuredSeconds ? total / measuredSeconds : null,
    missingSeconds, zeroSeconds,
    ...(pairWithCallbacks && {
      pairedSeconds,
      acceptedPerCallback: pairedCallbacks > 0 ? pairedCount / pairedCallbacks : null,
    }),
    knownTargetSeconds,
    knownTargetHz: knownTargetSeconds ? knownTargetCount / knownTargetSeconds : null,
    unknownTargetSeconds,
    onTargetSeconds, lowCadenceSeconds, aboveTargetSeconds,
  };
}

function trackStreamContinuity(rows, extract) {
  const need = cameraContinuityThresholds.consecutiveWindows;
  const missedTarget = [], recoveries = [];
  let currentTarget = null, activeMiss = null;
  let pendingBelow = [], pendingAbove = [], pendingRecovery = [];
  let streakWindows = 0, streakSeconds = 0;
  let longestOnTargetStreakWindows = 0, longestOnTargetStreakSeconds = 0;
  const reset = () => {
    activeMiss = null;
    pendingBelow = [];
    pendingAbove = [];
    pendingRecovery = [];
    streakWindows = 0;
    streakSeconds = 0;
  };
  const finalizeMiss = episode => ({
    direction: episode.direction,
    requestedHz: episode.requestedHz,
    first: episode.first,
    confirmed: episode.confirmed,
    windows: episode.windows,
    seconds: episode.seconds,
    observedHz: episode.seconds ? episode.count / episode.seconds : null,
    ratioToRequested: episode.seconds ? (episode.count / episode.seconds) / episode.requestedHz : null,
    halfBand: episode.seconds ? inRelativeHalfBand(episode.count / episode.seconds, episode.requestedHz) : false,
    ...(episode.stepGapsVerified != null && { stepGapsVerified: episode.stepGapsVerified }),
    recovery: episode.recovery,
  });
  for (const r of rows) {
    if (r.phase !== 'active' || !r.sampleMs) {
      reset();
      currentTarget = null;
      continue;
    }
    if (r.breakBefore) {
      reset();
      currentTarget = null;
    }
    const step = extract(r);
    if (!step || step.requestedHz == null) {
      reset();
      currentTarget = null;
      continue;
    }
    if (currentTarget != null && step.requestedHz !== currentTarget) reset();
    currentTarget = step.requestedHz;
    if (step.band === 'gap') {
      reset();
      continue;
    }
    const point = { ...r.point, hz: step.hz, selectedHz: step.selectedHz, thermal: r.thermal ?? null };
    const entry = { point, count: step.count, seconds: step.seconds, stepVerified: step.stepVerified };
    if (step.band === 'onTarget') {
      pendingBelow = [];
      pendingAbove = [];
      streakWindows++;
      streakSeconds += step.seconds;
      if (streakWindows > longestOnTargetStreakWindows) longestOnTargetStreakWindows = streakWindows;
      if (streakSeconds > longestOnTargetStreakSeconds) longestOnTargetStreakSeconds = streakSeconds;
      if (activeMiss) {
        pendingRecovery.push(entry);
        if (pendingRecovery.length === need) {
          const recovery = { first: pendingRecovery[0].point, confirmed: point };
          activeMiss.recovery = recovery;
          recoveries.push({
            direction: activeMiss.direction,
            requestedHz: activeMiss.requestedHz,
            missFirst: activeMiss.first,
            ...recovery,
          });
          activeMiss = null;
          pendingRecovery = [];
        }
      }
      continue;
    }
    streakWindows = 0;
    streakSeconds = 0;
    pendingRecovery = [];
    const dir = step.band;
    if (activeMiss?.direction === dir) {
      activeMiss.windows++;
      activeMiss.seconds += step.seconds;
      activeMiss.count += step.count;
      if (activeMiss.stepGapsVerified != null) activeMiss.stepGapsVerified &&= step.stepVerified;
      pendingBelow = [];
      pendingAbove = [];
      continue;
    }
    const pending = dir === 'below' ? pendingBelow : pendingAbove;
    if (dir === 'below') pendingAbove = [];
    else pendingBelow = [];
    pending.push(entry);
    if (pending.length === need) {
      const episode = {
        direction: dir,
        requestedHz: step.requestedHz,
        first: pending[0].point,
        confirmed: point,
        windows: pending.length,
        seconds: sum(pending, e => e.seconds),
        count: sum(pending, e => e.count),
        stepGapsVerified: pending[0].stepVerified == null ? null : pending.every(e => e.stepVerified),
        recovery: null,
      };
      missedTarget.push(episode);
      activeMiss = episode;
      pendingBelow = [];
      pendingAbove = [];
    }
  }
  return {
    longestOnTargetStreakWindows,
    longestOnTargetStreakSeconds,
    pendingBelowWindows: pendingBelow.length,
    pendingAboveWindows: pendingAbove.length,
    pendingRecoveryWindows: pendingRecovery.length,
    missedTarget: missedTarget.map(finalizeMiss),
    recoveries,
  };
}

function streamStatus(target, stream, { hasGaps, untimedWindows, missingSeconds, stepGapsVerified, knownMeasuredSeconds }) {
  if (target.status === 'unknown') return 'unknown';
  if (target.status === 'mixed') return 'mixed';
  if (!knownMeasuredSeconds) return 'unmeasured';
  if (stream.missedTarget.some(e => !e.recovery)) return 'missedTarget';
  if (stream.missedTarget.length) return 'recovered';
  if (hasGaps) return 'gapped';
  if (target.status === 'partial' || untimedWindows > 0 || missingSeconds > 0 ||
      stream.pendingBelowWindows > 0 || stream.pendingAboveWindows > 0 ||
      stepGapsVerified === false ||
      stream.longestOnTargetStreakWindows < cameraContinuityThresholds.consecutiveWindows) return 'incomplete';
  if (stream.lowCadenceSeconds > 0 || stream.aboveTargetSeconds > 0) return 'transientOffTarget';
  return 'steady';
}

function timestampSummaryFields(ts) {
  return {
    longIntervals: ts.longIntervals, missedFramesEstimate: ts.missedFramesEstimate,
    cadenceCountedSeconds: ts.cadenceCountedSeconds,
    intervals: ts.intervals, observedSeconds: ts.observedSeconds, hz: ts.hz,
    knownTargetObservedSeconds: ts.knownTargetObservedSeconds, knownTargetHz: ts.knownTargetHz,
    unknownTargetObservedSeconds: ts.unknownTargetObservedSeconds,
    coveredSampleSeconds: ts.coveredSampleSeconds, unobservedSeconds: ts.unobservedSeconds,
    unmeasuredSeconds: ts.unmeasuredSeconds, partialUnobservedSeconds: ts.partialUnobservedSeconds,
    coverageFraction: ts.coverageFraction, onTargetSeconds: ts.onTargetSeconds,
    lowCadenceSeconds: ts.lowCadenceSeconds, aboveTargetSeconds: ts.aboveTargetSeconds,
    gapSeconds: ts.gapSeconds,
  };
}

function cameraContinuity(rows, clock) {
  const activeRows = rows.filter(r => r.phase === 'active' && r.sampleMs);
  const nonActiveSeconds = seconds(rows.filter(r => r.phase !== 'active' && r.sampleMs));
  const untimedWindows = rows.filter(r => !r.sampleMs).length;
  const items = activeRows.map(inspectTimestampWindow);
  const itemByIndex = new Map(items.map(item => [item.row.index, item]));
  const activeSeconds = sum(items, i => i.sampleSec);
  const target = summarizeTarget(items);
  const selection = summarizeSelection(items);
  const tsMetrics = summarizeTimestampMetrics(items);
  const delivery = deliveryLoss(activeRows);
  const cbMetrics = summarizeRateStream(items, 'cameraFrames', 'frames');
  const obsMetrics = summarizeRateStream(items, 'poses', 'poses', true);
  const recordingGaps = activeRows.filter(r => r.gap).length;
  const visitBreaks = activeRows.filter(r => r.breakBefore && !r.gap).length;
  const clockBreakList = clock?.breaks ?? [];
  const clockGapSeconds = sum(clockBreakList, b => b.deltaSeconds > 0 ? b.deltaSeconds : 0);
  const clockOverlapBreaks = clockBreakList.filter(b => b.deltaSeconds < 0).length;
  const gapEvents = items.filter(i => i.hasGap).map(i => ({
    line: i.row.point.line,
    elapsedSeconds: i.row.point.elapsedSeconds,
    sampleSeconds: i.row.point.sampleSeconds,
    thermal: i.row.thermal ?? null,
    kind: i.stepGap && i.coverageGap ? 'stepAndCoverageGap' : i.stepGap ? 'stepGap' : 'coverageGap',
    requestedHz: i.requestedHz,
    hz: i.hz,
    excludingMaxHz: i.excludingMaxHz,
    maxMs: i.maxMs,
    observedSeconds: i.observedSeconds,
    windowSeconds: i.sampleSec,
    lowCadenceOutsideGap: i.lowCadenceOutsideGap,
  }));
  const tsState = trackStreamContinuity(rows, r => {
    const item = itemByIndex.get(r.index);
    if (!item?.measured || item.requestedHz == null) return null;
    return {
      requestedHz: item.requestedHz, selectedHz: item.selectedHz, hz: item.hz,
      count: item.intervals, seconds: item.observedSeconds, band: item.band,
      stepVerified: item.stepGap !== null,
    };
  });
  const rateExtract = key => r => {
    const item = itemByIndex.get(r.index);
    if (!item || item.requestedHz == null || !count(r[key])) return null;
    const hz = r[key] / item.sampleSec;
    return {
      requestedHz: item.requestedHz, selectedHz: item.selectedHz, hz,
      count: r[key], seconds: item.sampleSec, band: targetBand(hz, item.requestedHz),
      stepVerified: null,
    };
  };
  const cbState = trackStreamContinuity(rows, rateExtract('cameraFrames'));
  const obsState = trackStreamContinuity(rows, rateExtract('poses'));
  const tsStatus = streamStatus(target, { ...tsMetrics, ...tsState }, {
    hasGaps: recordingGaps > 0 || tsMetrics.stepGapWindows > 0 || tsMetrics.coverageGapWindows > 0,
    untimedWindows,
    missingSeconds: tsMetrics.unmeasuredSeconds,
    stepGapsVerified: tsMetrics.stepGapsVerified,
    knownMeasuredSeconds: tsMetrics.knownTargetObservedSeconds,
  });
  const cbStatus = streamStatus(target, { ...cbMetrics, ...cbState }, {
    hasGaps: recordingGaps > 0 || delivery?.dropped > 0 || delivery?.rejected > 0,
    untimedWindows,
    missingSeconds: cbMetrics.missingSeconds,
    stepGapsVerified: null,
    knownMeasuredSeconds: cbMetrics.knownTargetSeconds,
  });
  const obsStatus = streamStatus(target, { ...obsMetrics, ...obsState }, {
    hasGaps: recordingGaps > 0,
    untimedWindows,
    missingSeconds: obsMetrics.missingSeconds,
    stepGapsVerified: null,
    knownMeasuredSeconds: obsMetrics.knownTargetSeconds,
  });
  const runtimeEvents = [
    ...tsState.missedTarget.filter(e => e.direction === 'below').map(e => ({
      stream: 'timestamps', requestedHz: e.requestedHz, observedHz: e.observedHz,
      ratioToRequested: e.ratioToRequested, halfBand: e.halfBand,
      first: e.first, confirmed: e.confirmed, recovered: e.recovery != null,
    })),
    ...cbState.missedTarget.filter(e => e.direction === 'below').map(e => ({
      stream: 'callbacks', requestedHz: e.requestedHz, observedHz: e.observedHz,
      ratioToRequested: e.ratioToRequested, halfBand: e.halfBand,
      first: e.first, confirmed: e.confirmed, recovered: e.recovery != null,
    })),
  ];
  const negotiated = selection.belowRequestedSeconds > 0;
  const runtimeCadence = runtimeEvents.length > 0;
  const fallback = {
    status: target.status,
    detected: negotiated || runtimeCadence,
    negotiated,
    runtimeCadence,
    mechanism: negotiated && runtimeCadence ? 'negotiatedAndRuntime'
      : negotiated ? 'negotiated'
      : runtimeCadence ? 'runtimeCadence' : null,
    negotiatedSeconds: selection.belowRequestedSeconds,
    negotiatedPairs: selection.mismatches.filter(m => m.direction === 'below'),
    runtimeEvents,
  };
  const status = target.status === 'unknown' ? 'unknown'
    : target.status === 'mixed' ? 'mixed'
    : tsStatus === 'missedTarget' || cbStatus === 'missedTarget' ? 'missedTarget'
    : selection.belowRequestedSeconds > 0 || selection.aboveRequestedSeconds > 0 ? 'selectionMismatch'
    : tsStatus === 'recovered' || cbStatus === 'recovered' ? 'recovered'
    : tsStatus === 'gapped' || cbStatus === 'gapped' ? 'gapped'
    : selection.missingSeconds > 0 || ['unmeasured', 'incomplete'].includes(tsStatus) ||
      ['unmeasured', 'incomplete'].includes(cbStatus) ? 'incomplete'
    : tsStatus === 'transientOffTarget' || cbStatus === 'transientOffTarget' ? 'transientOffTarget'
    : 'steady';
  const byThermal = Object.fromEntries(
    Object.entries(Object.groupBy(items, item => item.row.thermal ?? 'unknown')).map(([state, group]) => {
      const ts = summarizeTimestampMetrics(group);
      return [state, {
        windows: group.length,
        sampleSeconds: sum(group, i => i.sampleSec),
        target: summarizeTarget(group),
        selection: summarizeSelection(group),
        delivery: deliveryLoss(group.map(item => item.row)),
        timestamps: {
          ...timestampSummaryFields(ts),
          stepGapWindows: ts.stepGapWindows, coverageGapWindows: ts.coverageGapWindows,
          unmeasuredWindows: ts.unmeasuredWindows, gapOnlySeconds: ts.gapOnlySeconds,
          gapWithLowCadenceSeconds: ts.gapWithLowCadenceSeconds, maxStepMs: ts.maxStepMs,
        },
        callbacks: summarizeRateStream(group, 'cameraFrames', 'frames'),
        observations: summarizeRateStream(group, 'poses', 'poses', true),
      }];
    }),
  );
  return {
    status,
    steadyConfirmed: status === 'steady',
    delivery,
    activeWindows: items.length,
    activeSeconds,
    nonActiveSeconds,
    untimedWindows,
    target,
    selection,
    gaps: {
      recordingGaps, visitBreaks,
      clockBreaks: clockBreakList.length, clockGapSeconds, clockOverlapBreaks,
      unmeasuredWindows: tsMetrics.unmeasuredWindows, unmeasuredSeconds: tsMetrics.unmeasuredSeconds,
      coverageGapWindows: tsMetrics.coverageGapWindows, coverageGapSeconds: tsMetrics.coverageGapSeconds,
      partialUnobservedSeconds: tsMetrics.partialUnobservedSeconds,
      stepGapWindows: tsMetrics.stepGapWindows, stepGapSeconds: tsMetrics.stepGapSeconds,
      gapOnlyWindows: tsMetrics.gapOnlyWindows, gapOnlySeconds: tsMetrics.gapOnlySeconds,
      gapWithLowCadenceWindows: tsMetrics.gapWithLowCadenceWindows,
      gapWithLowCadenceSeconds: tsMetrics.gapWithLowCadenceSeconds,
      stepGapCheckedSeconds: tsMetrics.stepGapCheckedSeconds,
      stepGapUncheckedSeconds: tsMetrics.stepGapUncheckedSeconds,
      stepGapsVerified: tsMetrics.stepGapsVerified,
      maxStepMs: tsMetrics.maxStepMs,
      events: gapEvents,
    },
    timestamps: { status: tsStatus, steadyConfirmed: tsStatus === 'steady', ...timestampSummaryFields(tsMetrics), ...tsState },
    callbacks: { status: cbStatus, steadyConfirmed: cbStatus === 'steady', ...cbMetrics, ...cbState },
    observations: { status: obsStatus, steadyConfirmed: obsStatus === 'steady', ...obsMetrics, ...obsState },
    fallback,
    byThermal,
  };
}

function attribution(rows, thermal, lastThermal, clock) {
  const callback = halfEvents(rows, r => r.cameraHz);
  const capture = halfEvents(rows, r => r.captureTiming?.hz);
  const half = ({ events, last, baseline, pendingLowWindows }) => {
    const status = events.length ? 'observed' : !last ? 'unmeasured' : baseline ? 'rightCensored' : 'noFullRate';
    return { ...observation(rows, events[0]?.first, last, status, events[0]?.confirmed),
      baseline: baseline ?? null, pendingLowWindows };
  };
  const fair = thermal.find(event => event.state >= 1);
  const windows = rows.filter(r => r.sampleMs);
  const periods = [];
  for (const r of windows) {
    const firstHalf = callback.events[0]?.first;
    const line = r.point.line;
    const prev = rows[r.index - 1];
    const state = {
      thermal: r.thermal ?? null,
      fair: !fair ? lastThermal ? 'notObserved' : 'unknown' : line < fair.line ? 'before'
        : (!prev || prev.point.line < fair.line) ? 'boundary' : 'after',
      callbackHalf: !firstHalf ? 'notObserved' : line < firstHalf.line ? 'before' : 'fromFirstLow',
    };
    const key = JSON.stringify(state);
    if (periods.at(-1)?.key !== key) periods.push({ key, state, samples: [] });
    periods.at(-1).samples.push(r);
  }
  return {
    halfRate: callback.events.map(e => e.first),
    cameraContinuity: cameraContinuity(rows, clock),
    duty: {
      clock, untimedWindows: rows.length - windows.length, total: work(windows),
      fair: observation(rows, fair, lastThermal, !lastThermal ? 'unmeasured' : !fair ? 'rightCensored'
        : fair === thermal[0] ? 'alreadyElevated' : 'observed'),
      callbackHalf: half(callback), captureHalf: half(capture),
      periods: periods.map(({ state, samples }) => ({ ...state, total: work(samples), groups: workGroups(samples) })),
    },
  };
}

function visits() {
  let previous, change;
  return (r, view, phase, point, interrupted) => {
    const scene = r.name ?? (r.sampleMs ? null : previous?.scene ?? null);
    if (!r.sampleMs && view === 'unknown' && previous) view = previous.view;
    const from = previous && { scene: previous.scene, view: previous.view };
    if (interrupted) change = { kind: 'resume', point, since: r.since };
    else if (!previous || scene !== previous.scene || (r.run != null && r.run !== previous.run) ||
             r.since < previous.since || r.requested != null) {
      const kind = !previous ? 'entry' : scene === previous.scene ? 'replay' : 'scene';
      change = { kind, from, point, since: 0 };
    } else if (view !== previous.view) change = { kind: 'view', from, point, since: r.since };
    previous = { scene, view, run: r.run ?? previous?.run, since: r.since ?? previous?.since };
    const label = { scene, view };
    if (phase !== 'active') return { ...label, kind: phase };
    let elapsed = r.since;
    if (change.kind === 'view' || change.kind === 'resume') {
      elapsed = number(point.elapsedSeconds) && number(change.point.elapsedSeconds)
        ? point.elapsedSeconds - change.point.elapsedSeconds : r.since - change.since;
    }
    if (!number(elapsed)) return { ...label, kind: 'unknown' };
    if (!pastWarmup(elapsed, r)) return { ...label, kind: change.kind, from: change.from };
    const kind = r.changing || r.progress < 1 ? 'changing' : pastWarmup(r.since, r) ? 'steady' : 'unknown';
    return { ...label, kind };
  };
}

function recordingBreak(previous, r, line, breaks) {
  if (!r.sampleMs) return true;
  if (!previous) return false;
  if (!previous.sampleMs) return true;
  const sameVisit = r.run != null && previous.run === r.run && previous.name === r.name;
  const clocks = sameVisit ? ['sampledAt', 'now', 'since'] : ['sampledAt', 'now'];
  const source = clocks.find(key => number(r[key]) && number(previous[key]));
  if (!source) return number(previous.now) !== number(r.now) || (r.run != null && !sameVisit);
  const deltaSeconds = r[source] - previous[source] - r.sampleMs / 1000;
  if (Math.abs(deltaSeconds) <= clockTolerance) return false;
  breaks.push({ afterLine: previous.point.line, beforeLine: line, deltaSeconds, source });
  return true;
}

function readLeg({ file, tag, build, camera, order, scale, condition, ok }) {
  const rows = [], thermal = [], hdr = [], pressure = [], breaks = [];
  const visit = visits();
  const high = {};
  let previousCPU, cpuSeconds = 0, measuredSeconds = 0, taskInfoFailures = 0;
  let first, last, paused = false, pauseStart, pausedSeconds = 0, sampleMs = 0, untimedWindows = 0;
  let lastThermal, interrupted = false, completedVisit = false, complete = false, timed = true;
  for (const { row: r, line } of objects(file)) {
    normalize(r, file + ':' + line);
    timed &&= number(r.now);
    if (timed && r.now < last) throw Error(file + ':' + line + ' backwards now');
    first ??= r.now;
    last = r.now;
    const window = ['frames', 'cameraFrames', 'fps', 'gpuTrace', 'cpuTrace', 'sampleMs'].some(key => key in r);
    if (window && r.sampleMs == null) untimedWindows++;
    sampleMs += r.sampleMs ?? 0;
    const point = { line, scene: r.name ?? null, elapsedSeconds: timed ? r.now - first : null, sampleSeconds: sampleMs / 1000 };
    if (r.thermal != null && r.thermal !== thermal.at(-1)?.state) thermal.push({ ...point, state: r.thermal });
    if (r.thermal != null) lastThermal = { ...point, state: r.thermal };
    const capture = r.captureTiming?.selectedHz == null && number(r.gates?.sensor) && r.gates.sensor > 0
      ? { ...r.captureTiming, selectedHz: r.gates.sensor } : r.captureTiming;
    if (capture?.pressure && (capture.pressure !== pressure.at(-1)?.level || capture.factors !== pressure.at(-1)?.factors)) {
      pressure.push({ ...point, level: capture.pressure, factors: capture.factors });
    }
    if (number(r.headroom) && (r.headroom > 1) !== hdr.at(-1)?.available) {
      hdr.push({ ...point, available: r.headroom > 1, current: r.headroom, potential: r.potential ?? null });
    }
    if (r.paused || r.resumed) interrupted = true;
    if (r.complete) completedVisit = true;
    if (r.paused && !paused) {
      paused = true;
      pauseStart = r.now;
    }
    if (r.resumed && paused) {
      if (timed) pausedSeconds += r.now - pauseStart;
      paused = false;
    }
    if (r.taskInfoError != null) taskInfoFailures++;
    for (const key of ['peakPhysicalFootprint', 'peakResidentBytes', 'processCPU']) {
      if (r[key] == null) continue;
      if (r[key] < high[key]) throw Error(file + ':' + line + ' invalid ' + key);
      high[key] = r[key];
    }
    if (r.paused || r.resumed || !number(r.now)) previousCPU = undefined;
    if (!paused && number(r.now) && number(r.processCPU)) {
      if (previousCPU && r.now > previousCPU.now) {
        measuredSeconds += r.now - previousCPU.now;
        cpuSeconds += r.processCPU - previousCPU.value;
      }
      previousCPU = { now: r.now, value: r.processCPU };
    }
    if (r.requested != null || r.start != null) complete = false;
    if (r.complete) complete = true;
    const view = r.inspectRequested == null ? camera ?? 'unknown' : r.inspectRequested ? 'near' : 'far';
    const phase = paused || complete ? 'teardown' : !r.alignment ? 'active'
      : r.cameraFrames == null ? 'idleAlignment' : 'alignment';
    if (!window) {
      if (r.name != null || r.inspectRequested != null) visit(r, view, phase, point, interrupted);
      continue;
    }
    const gap = recordingBreak(rows.at(-1), r, line, breaks) || interrupted;
    const breakBefore = gap || completedVisit;
    const attribution = visit(r, view, phase, point, gap);
    interrupted = completedVisit = false;
    const hz = r.sampleMs && count(r.cameraFrames) ? 1000 * r.cameraFrames / r.sampleMs : null;
    const bridge = r.h34?.webBridge;
    const sample = { index: rows.length, point, attribution, breakBefore, gap, view, phase, cameraHz: hz,
      captureTiming: capture, nativePCMBytes: r.h34?.native?.pcmBytes,
      nativePeakPCMBytes: r.h34?.native?.peakPCMBytes, webCacheBytes: bridge?.replies > 0 ? bridge.outputClock?.retained : null };
    for (const key of ['name', 'run', 'now', 'sampledAt', 'processCPU', 'cpuTrace', 'peak', 'displayHz', 'targetWork', 'ratio',
      'method', 'handPolicy', 'headTravel', 'lowPower', 'pixels', 'layout', 'policy',
      'thermal', 'sampleMs', 'since', 'fps', 'gpuTrace', 'presentTrace', 'gpu', 'headroom',
      'potential', 'limit', 'brightness', 'batteryLevel', 'batteryState', ...Object.values(ageFields), ...counters]) {
      sample[key] = r[key];
    }
    rows.push(sample);
  }
  if (!rows.length) throw Error(file + ' has no metric windows');
  const duration = timed ? last - first : null;
  const clock = timed || breaks.length ? { elapsedSeconds: duration,
    elapsedMinusSampleSeconds: timed ? duration - sampleMs / 1000 : null,
    toleranceSeconds: clockTolerance, breaks } : null;
  return {
    tag, build, camera, scale, order, condition, ok, rows, untimedWindows,
    appProcess: {
      peakPhysicalBytes: high.peakPhysicalFootprint ?? null, peakResidentBytes: high.peakResidentBytes ?? null, taskInfoFailures,
      cpuSeconds: measuredSeconds ? cpuSeconds : null, measuredSeconds,
      cpuMsPerSecond: measuredSeconds ? 1000 * cpuSeconds / measuredSeconds : null,
    },
    elapsedSeconds: duration, pausedSeconds: timed ? pausedSeconds : null,
    teardownSeconds: timed ? (paused ? last - pauseStart : 0) : null,
    thermal, hdr, pressure, summary: summarize(rows), ...attribution(rows, thermal, lastThermal, clock),
  };
}

function sessionTime(entries) {
  const elapsed = (a, b) => {
    const seconds = (Date.parse(b) - Date.parse(a)) / 1000;
    return number(seconds) ? seconds : null;
  };
  const idle = entries.filter(e => e.kind === 'idle').map(e => elapsed(e.start, e.end));
  return { elapsedSeconds: elapsed(entries[0]?.start, entries.at(-1)?.end),
    idleSeconds: idle.every(number) ? sum(idle, s => s) : null };
}

function inputs(path, sessions) {
  const leg = (dir, entry = {}) => {
    const provenance = join(dir, 'provenance.json');
    const meta = existsSync(provenance) ? JSON.parse(readFileSync(provenance, 'utf8')) : {};
    const { camera, order, scale, condition } = { ...entry.spec, ...meta };
    if (entry.build && meta.build && entry.build !== meta.build) throw Error(dir + ' build mismatch');
    for (const key of ['camera', 'scale', 'order', 'condition']) {
      if (entry.spec?.[key] && meta[key] && entry.spec[key] !== meta[key]) throw Error(dir + ' ' + key + ' mismatch');
    }
    return { file: join(dir, 'metrics.jsonl'), tag: basename(dir), build: meta.build ?? entry.build,
      camera, order, scale, condition, ok: entry.ok };
  };
  if (!statSync(path).isDirectory()) {
    return [basename(path) === 'metrics.jsonl' ? leg(dirname(path)) : { file: path, tag: basename(path) }];
  }
  if (existsSync(join(path, 'metrics.jsonl'))) return [leg(path)];
  const ledger = join(path, 'ledger.jsonl');
  if (existsSync(ledger)) {
    const entries = [...objects(ledger)].map(({ row }) => row);
    sessions.push({ name: basename(path), ...sessionTime(entries) });
    return entries.filter(row => row.kind === 'leg').map(row => {
      if (!row.tag || basename(row.tag) !== row.tag || ['.', '..'].includes(row.tag)) throw Error('Invalid leg tag');
      return leg(join(path, row.tag), row);
    });
  }
  return readdirSync(path).sort((a, b) => a.localeCompare(b, 'en', { numeric: true }))
    .filter(name => existsSync(join(path, name, 'metrics.jsonl'))).map(name => leg(join(path, name)));
}

function difference(values, order) {
  if (!values.every(Number.isFinite)) return null;
  const first = values[1] - values[0], second = values[2] - values[3];
  const [forward, reverse] = order === 'fwd' ? [first, second] : [second, first];
  return { forward, reverse, mean: (forward + reverse) / 2 };
}

function pairedDuty(block, scene) {
  const samples = block.map(leg => leg.rows.filter(r => r.name === scene && r.attribution.kind === 'steady'));
  const windows = samples.flat();
  const loads = samples.map(work);
  const pairs = [[loads[0], loads[1]], [loads[3], loads[2]]];
  const durations = loads.map(s => s.sampleSeconds);
  const issues = new Set();
  const [first] = block;
  if (!first.scale || typeof first.condition !== 'string' || !first.condition.trim() ||
      block.some(leg => leg.condition !== first.condition)) issues.add('condition');
  if (block.some(leg => leg.elapsedSeconds == null || leg.rows.some(r => r.gap))) issues.add('recording');
  if (samples.some(group => !group.length) ||
      Math.max(...durations) - Math.min(...durations) > windows.reduce((ms, r) => Math.min(ms, r.sampleMs), Infinity) / 1000) {
    issues.add('duration');
  }
  const required = ['thermal', 'lowPower', 'brightness', 'pixels', 'layout', 'policy', 'peak', 'ratio',
    'targetWork', 'headroom', 'limit'];
  for (const key of [...required, 'batteryState', 'method', 'handPolicy', 'headTravel']) {
    const value = windows[0]?.[key];
    if (windows.some(r => JSON.stringify(r[key]) !== JSON.stringify(value)) ||
        (value == null && required.includes(key))) issues.add(key);
  }
  if (windows.some(r => !r.gpuTrace?.length || r.gpuTrace.length !== r.retired ||
      !r.cpuTrace?.length || r.cpuTrace.length !== r.ordinary || !r.frames || !r.windows ||
      !count(r.late) || !count(r.skipped) || !count(r.faults) || !r.cameraFrames ||
      !r.captureTiming?.intervals || !r.captureTiming.selectedHz)) issues.add('coverage');
  if (windows.some(r => r.captureTiming?.selectedHz !== windows[0].captureTiming?.selectedHz ||
      r.captureTiming?.pressure !== windows[0].captureTiming?.pressure)) issues.add('capture');
  const slower = (x, y, duration) => (x - y) * duration > 1;
  for (const [a, b] of pairs) {
    if (slower(a.render.hz, b.render.hz, b.sampleSeconds) ||
        slower(a.callbackHz, b.callbackHz, b.callbackSeconds) ||
        slower(a.captureHz, b.captureHz, b.captureSeconds)) issues.add('cadence');
    if (b.render.lateFraction > a.render.lateFraction || b.render.faults || a.render.faults ||
        b.render.skipped / b.sampleSeconds > a.render.skipped / a.sampleSeconds) issues.add('presentation');
  }
  const floor = key => {
    const changes = [];
    for (const [a, b] of pairs) {
      for (const metric of ['meanMs', 'msPerSecond']) {
        if (!a[key][metric]) return null;
        changes.push(100 * (a[key][metric] - b[key][metric]) / a[key][metric]);
      }
    }
    return Math.min(...changes);
  };
  const delta = read => difference(loads.map(read), first.order);
  return {
    scene, seconds: durations, issues: [...issues],
    bMinusA: {
      gpuMsPerSecond: delta(s => s.gpu.msPerSecond), gpuMeanMs: delta(s => s.gpu.meanMs),
      cpuMsPerSecond: delta(s => s.cpu.msPerSecond), cpuMeanMs: delta(s => s.cpu.meanMs),
      renderHz: delta(s => s.render.hz), callbackHz: delta(s => s.callbackHz), captureHz: delta(s => s.captureHz),
      lateFraction: delta(s => s.render.lateFraction),
    },
    floorPercent: issues.size ? null : { gpu: floor('gpu'), cpu: floor('cpu') },
  };
}

function pairs(legs) {
  const result = [];
  for (let i = 0; i + 3 < legs.length; i++) {
    const block = legs.slice(i, i + 4);
    const [a, b, c, d] = block;
    if (!a.build || !b.build || a.build === b.build || a.build !== d.build || b.build !== c.build ||
        !['near', 'far'].includes(a.camera) || a.order !== b.order || c.order !== d.order ||
        !['fwd/rev', 'rev/fwd'].includes(a.order + '/' + c.order) ||
        block.some(leg => leg.ok === false || leg.untimedWindows || leg.camera !== a.camera || leg.scale !== a.scale ||
          !leg.rows.length || leg.rows.some(r => r.view !== a.camera || r.phase !== 'active'))) continue;
    const scenes = block.map(leg => leg.rows.map(r => r.name).filter((name, i, names) => i === 0 || name !== names[i - 1]));
    if (scenes[0].some(name => !name) || scenes.some((names, index) =>
      JSON.stringify(names) !== JSON.stringify(index < 2 ? scenes[0] : [...scenes[0]].reverse()))) continue;
    const deltas = (key, read) => [key, difference(block.map(leg => read(leg.summary)), a.order)];
    result.push({
      a: a.build, b: b.build, view: a.camera, legs: block.map(leg => leg.tag),
      steady: [...new Set(scenes[0])].map(scene => pairedDuty(block, scene)),
      bMinusA: Object.fromEntries([
        deltas('cameraHz', s => !s.camera60.missingSeconds ? s.camera60.hz : null),
        deltas('below60Seconds', s => !s.camera60.missingSeconds ? s.camera60.belowTargetSeconds : null),
        deltas('renderHz', s => !s.render120.missingSeconds ? s.render120.hz : null),
        deltas('gpuP95Ms', s => !s.gpuTraceMs.missingWindows ? s.gpuTraceMs.p95 : null),
        deltas('oneXSeconds', s => s.current.n === s.windows ? s.atOneXSeconds : null),
      ]),
    });
    i += 3;
  }
  return result;
}

export function report(paths) {
  const ledgerSessions = [];
  const files = paths.flatMap(path => inputs(path, ledgerSessions));
  if (!files.length) throw Error('Expected capture JSONL, metrics.jsonl, leg or session directory');
  if (new Set(files.map(f => resolve(f.file))).size !== files.length) throw Error('Duplicate leg');
  const legs = files.map(readLeg);
  const rows = legs.flatMap(leg => leg.rows);
  const sceneView = r => (r.name ?? 'unknown') + '/' + r.view;
  const timed = legs.every(leg => leg.elapsedSeconds != null);
  return {
    ledgerSessions, cameraThresholds, cameraContinuityThresholds,
    elapsedLegSeconds: timed ? sum(legs, leg => leg.elapsedSeconds) : null,
    untimedWindows: sum(legs, leg => leg.untimedWindows),
    whole: legs.length === 1 ? legs[0].summary : summarize(rows),
    byPhase: grouped(rows, r => r.phase),
    byThermal: grouped(rows, r => r.thermal ?? 'unknown'),
    byView: grouped(rows, r => r.view),
    bySceneView: grouped(rows, sceneView),
    steadySceneView: grouped(rows.filter(steadyVisit), sceneView),
    legs: legs.map(({ rows, ...leg }) => leg),
    abba: pairs(legs),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const paths = process.argv.slice(2);
    if (paths.length === 1 && paths[0] === '--help') {
      console.log([
        'node scripts/hologram/heat.mjs <capture.jsonl | leg | session> [...]',
        'One file is one leg. Session directories use ledger.jsonl or ordered leg folders with metrics.jsonl.',
        'Elapsed time uses now from the first row. Rates use frame counts / measured sample time, including zeros.',
        'Below-target seconds include counting jitter. Half-rate transitions use the printed camera thresholds.',
        'Each leg.cameraContinuity summarizes original timestamp coverage, gaps, sustained misses and recovery relative to requestedHz.',
        'It separates timestamps, callbacks, accepted poses, thermal states and gaps from low cadence; missing targets stay unknown.',
        'Sensor selection alone cannot certify a target. Frame loss estimates cover only cadenceCountedSeconds.',
        'Camera delivery counts drops and rejected buffers during observedSeconds. These can overlap timestamp losses.',
        'Near and far use inspectRequested or leg metadata. Steady windows begin at least 2 s into a visit.',
        'Each leg.duty partitions sampleMs windows by thermal reading, first fair and first callback halving.',
        'Groups label whole windows by end observations. Entry, scene, replay, view and resume include windows',
        'overlapping the first 2 s. Requested views can lag. Changing, alignment and teardown stay separate.',
        'Fair includes higher states. Boundary is the first window at or following the first elevated reading.',
        'Events give observation endpoints. Right censoring ends at the last reading and cannot rule out gaps.',
        'Lead-ins overlap totals and cover up to 30 sampled active seconds before the event window, stopping at breaks.',
        'Clock breaks flag sample-duration residuals beyond one 120 Hz tick using sampledAt, now or same-run since.',
        'Positive means a possible gap, negative an overlap. Without a clock only record order is known.',
        'Elapsed minus sampled time includes edge offsets and pauses. Never add these residuals to sampled work.',
        'GPU uses raw completion durations. CPU uses ordinary render elapsed times. Each uses its own traced windows.',
        'Totals can overlap and cross boundaries. They cannot establish energy, utilization or thermal cause.',
        'Duty process CPU requires adjacent readings in the group. AR timestamp Hz and callback Hz have separate clocks.',
        'Render Hz uses actual presentations. Peak and targetWork are distinct from the active min(120, peak) ceiling.',
        'Cadence lateness counts intervals longer than 1.5 requested refresh periods. Older captures use min(120, peak) as an estimate. The separate late field retains the historical 12.5 ms threshold.',
        'Late counts use >12.5 ms. Estimated missing slots round each raw interval to ceiling ticks minus one, floored at zero.',
        'HDR seconds tag endpoint headroom or mapped limit above 1x. Neither establishes pixel brightness.',
        'GPU trace p95 is nearest rank. Window fields summarize native aggregates. Null means unavailable.',
        'App process CPU and memory exclude separate WebKit processes. CPU uses timed intervals between readings across active samples.',
        'App peaks are lifetime kernel counters through the latest reading. Physical and resident distributions use sampled bytes.',
        'Native PCM includes the player peak. Web cache reports retained bytes on bridge replies. Neither is process memory.',
        'ABBA reports descriptive B minus A deltas. Use equal scale and a matching condition string in each',
        'provenance.json or ledger spec to attest the same device, environment, power, workload and initial state.',
        'ABBA steady floorPercent takes the smaller reduction across both orders and both per-sample and per-second work.',
        'Issues withhold it for unmatched conditions, gaps, insufficient traces, more than one shortest window of',
        'duration spread, more than one frame of rate loss or worse late/skip rates. Negative means a regression.',
        'Predeclare minimum duration and percent above repeat noise. Check both resources and repeat independent blocks.',
      ].join('\n'));
    } else {
      console.log(JSON.stringify(report(paths), null, 2));
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
