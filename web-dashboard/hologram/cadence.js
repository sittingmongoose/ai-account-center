let generation = 0;

export function displayRate(bridge, target, signal, onHeadroomChange) {
  let request, measured, fast, expiry;
  let ratio = 1;
  function setHeadroom(next) {
    clearTimeout(expiry);
    if (next > 1) expiry = setTimeout(() => setHeadroom(1), 3000);
    if (next === ratio) return;
    ratio = next;
    onHeadroomChange?.(ratio);
  }
  function clear() {
    if (target.aacHologramDisplay === request) delete target.aacHologramDisplay;
    request = measured = undefined;
    setHeadroom(1);
  }
  function post(active) {
    const message = { action: 'display', active, generation: request };
    if (active && !fast) message.fast = false;
    try {
      bridge.postMessage(message);
    } catch {
      clear();
    }
  }
  function release() {
    if (!request) return;
    post(false);
    clear();
  }
  target.addEventListener('aac-native-display', ({ detail }) => {
    if (!request || detail?.generation !== request || target.aacHologramDisplay !== request) return;
    const { hz, currentEDRHeadroom: current, potentialEDRHeadroom: potential } = detail;
    if (fast && Number.isFinite(hz) && hz > 0 && hz <= 240) measured = hz;
    setHeadroom(Number.isFinite(current) && Number.isFinite(potential)
      ? Math.max(1, Math.min(current, potential)) : 1);
  }, { signal });
  signal.addEventListener('abort', release, { once: true });
  return {
    get nativeHz() { return measured; },
    get headroom() { return bridge || target.aacNativeHinge ? ratio : undefined; },
    preferFast(moving, watchHdr = false) {
      if (!bridge || signal.aborted) return;
      const limit = target.aacNativeHinge?.maximumFramesPerSecond;
      const next = Boolean(moving && Number.isFinite(limit) && limit > 60);
      if (!next && !watchHdr) return release();
      if (request && fast === next) return;
      fast = next;
      measured = undefined;
      request = target.aacHologramDisplay = ++generation;
      post(true);
    },
    release,
  };
}

export function frameMeter() {
  const intervals = [];
  let duration = 0, cpu = 0;
  function reset() {
    intervals.length = duration = cpu = 0;
  }
  return {
    reset,
    add(interval, cost) {
      if (!(interval > 0 && Number.isFinite(interval) && cost >= 0 && Number.isFinite(cost))) return;
      intervals.push(interval);
      duration += interval;
      cpu += cost;
    },
    read(flush = false) {
      const count = intervals.length;
      if (!count || (!flush && duration < 650 && count < 200)) return;
      const sorted = intervals.sort((a, b) => a - b);
      const report = {
        fps: 1000 * count / duration,
        p95: sorted[Math.ceil(count * 0.95) - 1],
        cpu: cpu / count,
      };
      reset();
      return report;
    },
  };
}
