import { sameReadings } from './selection.js';
import { layoutBounds } from './layout.js';
import { controlsFade } from './quiet.js';

let generation = 0;

export function metalOutput(ui, invalidate) {
  const { hdr, hdrOptions, hdrStatus, brilliance, resolve, nativeOptions } = ui;
  const change = () => {
    hdrOptions.hidden = !hdr.checked;
    hdrStatus.textContent = hdr.checked ? 'Reading display headroom…' : 'Standard range';
    brilliance.nextElementSibling.textContent = brilliance.value + '%';
    invalidate();
  };
  nativeOptions.hidden = false;
  hdr.checked = true;
  hdr.onchange = brilliance.oninput = change;
  resolve.onchange = invalidate;
  return {
    get active() { return hdr.checked; },
    adapt() {},
    resume() { change(); },
    suspend() {},
    dispose() {
      hdr.onchange = brilliance.oninput = resolve.onchange = null;
      nativeOptions.hidden = true;
    },
  };
}

function telemetry(ui, detail) {
  const { method, limit, ratio, fps, gpu, cpu, interval, submitted, skipped, busy } = detail;
  if (ui.hdr.checked && Number.isFinite(limit)) {
    ui.hdrStatus.textContent = limit > 1
      ? 'Metal HDR · ' + limit.toFixed(2) + '× highlight limit'
      : 'Metal HDR · Standard range available';
  }
  if (!method) return;
  const technique = {native: ratio === 1 ? 'Native' : 'Adaptive', spatial: 'MetalFX Spatial', temporal: 'MetalFX Temporal'}[method];
  ui.nativeStatus.textContent = 'Metal 4 · ' + technique + ' · ' + Math.round(ratio * 100) + '%';
  if (!Number.isFinite(fps)) return;
  const number = v => Number.isFinite(v) ? v.toFixed(1) : '–';
  const cadence = fps.toFixed(0) + ' fps presented';
  const p95 = Number.isFinite(interval) ? number(interval) + ' ms p95' : '';
  const values = [cadence, p95, number(submitted) + ' fps submitted', number(gpu) + ' ms GPU p95',
    number(cpu) + ' ms CPU p95', skipped + ' skipped', busy + ' busy', detail.draws + ' draws'];
  if (Number.isFinite(detail.render)) values.splice(3, 0, number(detail.render) + ' ms draw to GPU finish p95');
  ui.cadence.textContent = [cadence, p95].filter(Boolean).join(' · ');
  ui.stats.textContent = 'Last sample · ' + values.filter(Boolean).join(' · ');
}

export function nativeStage({dialog, ui}, bridge, invalidate, failed, timing) {
  const id = ++generation;
  let disposed = false, lastPlan, lastInput, lastLayout, bounds, fading, busy = false;
  let version = 0, chart, ticket = 0, suspended = false, pending, timeout;
  let accepted, signature, replay, epoch = 0;
  let canPrepare = false, canRestyle = false, preparing, serial = 0, press;
  window.aacMetalSession = id;
  dialog.dataset.metal = 'true';
  ui.metalLoading.hidden = false;
  ui.nativeStatus.textContent = 'Preparing Metal…';
  function post(operation, payload = '') {
    if (disposed) return;
    bridge.postMessage({action: 'metal', generation: id, operation, payload});
  }
  function releasePreparation() {
    if (!preparing) return;
    clearTimeout(preparing.timer);
    preparing.resolve();
    preparing = undefined;
  }
  function readyPreparation() {
    if (!preparing || preparing.ready) return;
    if (!pending) return releasePreparation();
    clearTimeout(preparing.timer);
    preparing.ready = true;
    preparing.timer = setTimeout(releasePreparation, 750);
  }
  function settlePick(result, replace = false) {
    if (!pending) return;
    pending.resolve(result);
    pending = undefined;
    if (!replace && preparing?.ready) releasePreparation();
  }
  function cancelPick() {
    press = undefined;
    settlePick(null);
  }
  function enableScalers(capabilities = {}) {
    for (const option of ui.resolve.options) {
      if (option.value === 'spatial') option.disabled = !capabilities.metal4Spatial;
      if (option.value === 'temporal') option.disabled = !capabilities.metal4Temporal;
      if (option.value === 'adaptiveTemporal') option.disabled = !capabilities.metal4AdaptiveTemporal;
      if (option.disabled && ui.resolve.value === option.value) ui.resolve.value = 'auto';
    }
  }
  enableScalers();
  function received({detail}) {
    if (detail?.generation !== id || disposed || window.aacMetalSession !== id) return;
    if (detail.error) return failed();
    if (detail.capabilities) {
      canPrepare = detail.capabilities.refresh === true;
      canRestyle = detail.capabilities.restyle === true;
      enableScalers(detail.capabilities);
      invalidate();
      return;
    }
    if (detail.prepared != null) {
      if (preparing?.serial === detail.prepared) readyPreparation();
      return;
    }
    if (detail.id != null) {
      if (pending?.id !== detail.id) return;
      let hit;
      try { hit = JSON.parse(detail.point); } catch {}
      const item = hit && chart?.items.find(v => v.id === hit.id);
      settlePick(item ? {item, point: hit.point} : null);
      return;
    }
    if (suspended || detail.version !== version || (detail.epoch ?? 0) !== epoch ||
        replay === undefined || detail.replay !== replay) return;
    if (Number.isFinite(detail.audioClock)) {
      timing(detail);
      return;
    }
    if (detail.presented === true) {
      delete dialog.dataset.filtering;
      ui.metalLoading.hidden = true;
      clearTimeout(timeout);
      invalidate();
      return;
    }
    if (detail.method) accepted = signature;
    busy = !!detail.changing;
    telemetry(ui, detail);
    timing(detail);
    invalidate();
  }
  function pause() {
    if (suspended || disposed) return;
    suspended = true;
    releasePreparation();
    epoch++;
    lastPlan = null;
    cancelPick();
    clearTimeout(timeout);
    post('pause');
  }
  function deadline() {
    clearTimeout(timeout);
    timeout = setTimeout(() => {
      if (!disposed && !suspended) failed();
    }, 20000);
  }
  window.addEventListener('aac-metal', received);
  post('open');
  deadline();
  return {
    get changing() { return busy; },
    supportsExtended: true,
    resolution() {},
    resetTiming() {},
    pause,
    cover(on) { post('cover', String(on)); },
    cancelPick,
    resize() { cancelPick(); bounds = null; },
    prepare(exhibit, selected, finish, dark) {
      if (!canPrepare || !accepted || disposed || suspended) return;
      const payload = JSON.stringify({chart:exhibit, selected, finish, dark, reason:'refresh', direction:1});
      if (new TextEncoder().encode(payload).length > 6_291_456) return;
      if (preparing?.payload === payload) return preparing.promise;
      releasePreparation();
      let resolve;
      const promise = new Promise(done => { resolve = done; });
      preparing = {serial:++serial, payload, promise, resolve, timer:setTimeout(readyPreparation, 1500)};
      try {
        bridge.postMessage({action:'metal', generation:id, operation:'prepare', serial, payload});
      } catch {
        readyPreparation();
      }
      return promise;
    },
    set(exhibit, selected, finish, dark, reason, direction = 1) {
      releasePreparation();
      cancelPick();
      chart = exhibit;
      version++;
      replay = undefined;
      bounds = null;
      busy = true;
      const restyled = reason === 'style' && canRestyle && accepted?.selected === selected;
      const supplied = (restyled || reason === 'selection' && accepted?.finish === finish)
        && accepted.dark === dark && sameReadings(accepted.chart,chart);
      accepted = supplied ? {...accepted, finish, selected} : undefined;
      if (!supplied && dialog.dataset.filtering === 'true') reason = 'filter';
      if (reason === 'filter') {
        dialog.dataset.filtering = 'true';
        ui.metalLoading.hidden = false;
      }
      signature = chart && {chart, selected, finish, dark};
      const data = JSON.stringify(supplied ? {selected,reason,direction,...restyled && {finish}} : {chart, selected, finish, dark, reason, direction});
      if (new TextEncoder().encode(data).length > 6_291_456) throw Error('Scene exceeds native transport size');
      post('set', data);
      if (!suspended) deadline();
      return supplied;
    },
    press(x,y,stamp) {
      if (!chart || disposed || suspended) return;
      const pressedAt = press = (Date.now() - Math.max(0,performance.now()-stamp))/1000;
      post('press', JSON.stringify({x,y,id:++ticket,pressedAt}));
      return pressedAt;
    },
    point(x,y,pressedAt) {
      if (!chart || disposed || suspended || (pressedAt != null && pressedAt !== press)) return null;
      press = undefined;
      settlePick(null, true);
      return new Promise(resolve => {
        pending = {id: ++ticket, resolve};
        post('point', JSON.stringify({x, y, id: ticket, pressedAt}));
      });
    },
    restart() {
      busy = true;
      cancelPick();
      replay = undefined;
      post('restart');
    },
    frame(config, eye, progress, clock, enabled, delta, control, output, options) {
      const fade = controlsFade();
      if (fading !== fade) {
        fading = fade;
        bounds = null;
      }
      bounds ??= layoutBounds(ui.canvas, fading);
      if (!bounds) return false;
      const folded = config.mode === 'duo';
      const gap = folded ? config.stripMm / config.heightMm : 0;
      if (folded && (!(config.angle > 0 && config.angle <= 180) || !Number.isFinite(gap)
          || config.hinge < 0.1 || config.hinge > 0.9 || gap < 0 || gap > 0.1)) return false;
      if (suspended) {
        suspended = false;
        busy = true;
        deadline();
      }
      const layout = JSON.stringify({config, size: bounds});
      if (layout !== lastLayout) {
        cancelPick();
        lastLayout = layout;
      }
      const input = JSON.stringify(control);
      if (input !== lastInput) post('control', lastInput = input);
      replay = options.replay;
      const plan = JSON.stringify({
        ...options, layout, version, epoch, resolution: ui.resolve.value,
        cinematic: ui.style.value === 'cinematic', hdr: ui.hdr.checked,
        intensity: Number(ui.brilliance.value) / 100, effects: enabled,
      });
      if (lastPlan !== plan) post('plan', lastPlan = plan);
      return true;
    },
    dispose() {
      if (disposed) return;
      clearTimeout(timeout);
      releasePreparation();
      cancelPick();
      window.removeEventListener('aac-metal', received);
      if (window.aacMetalSession === id) {
        delete window.aacMetalSession;
        post('stop');
      }
      disposed = true;
      delete dialog.dataset.filtering;
      delete dialog.dataset.metal;
      ui.metalLoading.hidden = true;
    },
  };
}
