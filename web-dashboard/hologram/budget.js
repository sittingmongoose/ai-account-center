const rates = [60, 72, 75, 80, 90, 100, 120];

function cadence(intervals, target, nativeHz, maximumHz) {
  const hz = 3000 / (intervals[4] + intervals[5] + intervals[6]);
  if (hz < 69) return 60;
  const limit = Number.isFinite(maximumHz) && maximumHz >= 60 ? maximumHz : 120;
  const measured = Math.abs(nativeHz - hz) < hz * 0.04 ? nativeHz : hz;
  if (target <= limit && Math.abs(target - measured) < target * 0.055) return target;
  let best = 60;
  for (const rate of rates) {
    if (rate <= limit && Math.abs(rate - measured) < Math.abs(best - measured)) best = rate;
  }
  return best;
}

export function frameBudget() {
  const intervals = new Float64Array(24);
  let target, quality, slower, pressure, spare, retry, probing;
  let count, cpuBusy, queries, gpuBusy, gpuSpare;

  function clearWindow() {
    count = cpuBusy = queries = gpuBusy = gpuSpare = 0;
  }

  function reset() {
    target = 60;
    quality = 100;
    slower = pressure = spare = 0;
    retry = 4;
    probing = false;
    clearWindow();
  }

  function evaluate(period, nativeHz, maximumHz) {
    intervals.sort();
    const observed = cadence(intervals, target, nativeHz, maximumHz);
    const cpuLimited = cpuBusy >= 3;
    const misses = intervals[21] > period * 1.25;
    const headroom = queries < 2 || gpuSpare * 4 >= queries * 3;
    const lowerLock = observed < target && intervals[2] * observed >= 900 && intervals[21] * observed <= 1100;
    const lowerClock = (nativeHz > 0 && nativeHz <= observed * 1.05)
      || (maximumHz >= 60 && maximumHz < target);
    const canImprove = misses && !cpuLimited && !lowerClock
      && (queries >= 2 ? gpuBusy * 2 >= queries : quality > 72);
    slower = lowerLock && !canImprove ? slower + 1 : 0;
    if (observed > target || slower >= 3) {
      if (slower) quality = 100;
      target = observed;
      slower = pressure = spare = 0;
      retry = 4;
      probing = false;
      return;
    }

    const overloaded = lowerLock ? canImprove : misses && !cpuLimited && (!headroom || queries < 2);
    const confirm = lowerLock && queries < 2 ? 3 : 2;
    pressure = overloaded ? pressure + 1 : 0;
    spare = headroom && (!misses || cpuLimited) ? spare + 1 : 0;
    if (probing && spare >= 4) {
      probing = false;
      retry = 4;
    }
    if (pressure >= confirm && quality > 72) {
      quality -= 4;
      if (probing) retry = Math.min(64, retry * 2);
      probing = false;
      pressure = lowerLock ? confirm - 1 : 0;
    } else if (spare >= retry && quality < 100) {
      quality += 4;
      spare = 0;
      probing = true;
    }
  }

  reset();
  return {
    reset,
    get scale() { return quality / 100; },
    get target() { return target; },
    sample({ interval, cpu, moving, nativeHz, maximumHz, gpu }) {
      if (!moving) return reset();
      if (!(interval > 0 && Number.isFinite(interval) && cpu >= 0 && Number.isFinite(cpu))) return;
      const period = 1000 / target;
      intervals[count++] = interval;
      if (cpu >= period * 0.8) cpuBusy++;
      if (Number.isFinite(gpu) && gpu >= 0) {
        queries++;
        if (gpu >= period * 0.92) gpuBusy++;
        if (gpu <= period * 0.8) gpuSpare++;
      }
      if (count === intervals.length) {
        evaluate(period, nativeHz, maximumHz);
        clearWindow();
      }
    },
  };
}
