import { homeAccounts, homeProfiles } from '../home-fixture.mjs';
import { fixture, enter, select, field, canvas } from './hologram.check.mjs';

const phone = { width: 402, height: 874 };
const control = (t, key) => t.page.locator(field(key));
const tap = (t, key) => control(t, key).tap();
const emit = (t, detail) => t.page.evaluate(data => window.metalTest.emit(data), detail);

function installBridge(folded) {
  const calls = [], gpu = [];
  for (const surface of [HTMLCanvasElement, OffscreenCanvas]) {
    const original = surface.prototype.getContext;
    surface.prototype.getContext = function (type, ...args) {
      if (/webgl|webgpu/i.test(type)) gpu.push(type);
      return original.call(this, type, ...args);
    };
  }
  if (navigator.gpu) {
    const request = navigator.gpu.requestAdapter.bind(navigator.gpu);
    navigator.gpu.requestAdapter = (...args) => {
      gpu.push('requestAdapter');
      return request(...args);
    };
  }
  if (navigator.mediaDevices) {
    navigator.mediaDevices.getUserMedia = async () => {
      calls.push({ action: 'browser-camera' });
      throw new Error('Only synthetic native poses are available');
    };
  }
  window.aacNativeHinge = {
    metal: 1, maximumFramesPerSecond: 120, nativeScale: 3, angleDegrees: null,
    ...folded && { angleDegrees: 110, aspect: innerWidth / innerHeight, heightFraction: 0.95, crease: 0.51 },
  };
  window.webkit = { messageHandlers: { aacHologram: { postMessage(message) {
    calls.push(structuredClone(message));
  } } } };
  window.metalTest = {
    calls, gpu,
    messages(operation) {
      return calls.filter(m => m.action === 'metal' && m.operation === operation);
    },
    last(operation) {
      const payload = this.messages(operation).at(-1)?.payload;
      return payload && JSON.parse(payload);
    },
    emit(data) {
      const detail = { generation: this.messages('open').at(-1).generation, epoch:this.last('plan')?.epoch, ...data };
      window.dispatchEvent(new CustomEvent('aac-metal', { detail }));
    },
  };
}

async function waitPlan(t, label, expected) {
  await t.until(label, fields => {
    const plan = window.metalTest.last('plan');
    return plan && Object.entries(fields).every(([k, v]) => plan[k] === v);
  }, expected, { hard: true, timeout: 6000 });
  return t.page.evaluate(() => window.metalTest.last('plan'));
}

async function start(t, folded = false) {
  await fixture(t, 'home', folded ? { width: 669, height: 869 } : phone);
  await t.page.evaluate(installBridge, folded);
  await enter(t);
  const plan = await waitPlan(t, 'Metal opens with a live cinematic plan', {
    version: 1, live: true, effects: true, fast: true, reduced: false, tracking: false,
    cinematic: true, hdr: true, intensity: 1, resolution: 'auto',
  });
  await t.check('Metal opens without importing WebGL landscapes or a second copy of native artwork',
    await t.page.evaluate(() => window.__THREE__ === undefined && !performance.getEntriesByType('resource')
      .some(r => r.initiatorType === 'script' && /\/(landscapes|scenery)\.mjs$/.test(new URL(r.name).pathname))));
  const { config, size } = JSON.parse(plan.layout);
  await t.check('The first plan measures the canvas between the title and dock', await t.page.evaluate(bounds => {
    const rect = document.querySelector('.hx canvas').getBoundingClientRect();
    return bounds.width === rect.width && bounds.height === rect.height
      && bounds.top > 0 && bounds.bottom > bounds.top && bounds.bottom < rect.height;
  }, size), JSON.stringify(size));
  await t.equal('Only a calibrated hinge starts folded', config.mode, folded ? 'duo' : 'flat');
  await t.check('The modal and backdrop expose Metal while the dashboard is hidden', await t.page.evaluate(() => {
    const modal = document.querySelector('dialog.hx[open][data-metal=true]');
    const clear = (el, pseudo) => getComputedStyle(el, pseudo).backgroundColor === 'rgba(0, 0, 0, 0)';
    return modal?.matches(':modal') && clear(modal) && clear(modal, '::backdrop')
      && clear(document.documentElement) && clear(document.body) && clear(modal.querySelector('canvas'))
      && getComputedStyle(document.querySelector('.shell')).visibility === 'hidden'
      && getComputedStyle(modal).visibility === 'visible';
  }));
  await emit(t, { ...sample, version: 0, replay: plan.replay });
  await t.check('An old frame cannot dismiss the loading indicator', await control(t, 'metalLoading').isVisible());
  await emit(t, { ...sample, version: 1, replay: plan.replay });
  await t.check('Submitting a draw does not imply presentation', await control(t, 'metalLoading').isVisible());
  await emit(t, { presented: true, version: 0, replay: plan.replay });
  await t.check('Late presentation from a previous scene cannot clear loading', await control(t, 'metalLoading').isVisible());
  await emit(t, { presented: true, version: 1, epoch: plan.epoch, replay: plan.replay });
  await t.equal('The first presented current frame clears loading', await control(t, 'metalLoading').isVisible(), false);
  return plan;
}

const sample = {
  method: 'native', ratio: 1, limit: 2.75, fps: 113, submitted: 117.5, interval: 9.3,
  gpu: 5.4, cpu: 2.1, skipped: 3, busy: 4, draws: 432, changing: false, progress: 1, clock: 2.4,
};

async function exit(t) {
  await tap(t, 'exit');
  await t.page.locator('.hx').waitFor({ state: 'detached' });
  await t.visible('.holo-entry:visible', 'Home returns after Metal teardown');
  const result = await t.page.evaluate(() => {
    const { calls, gpu } = window.metalTest;
    const versions = new Map();
    let latest = 0;
    const errors = [];
    for (const { action, generation, operation, payload } of calls) {
      if (action !== 'metal') {
        if (action === 'display') errors.push('duplicate display clock');
        continue;
      }
      if (operation === 'open') {
        if (!Number.isSafeInteger(generation) || generation <= latest || versions.size) errors.push('overlapping sessions');
        latest = generation;
        versions.set(generation, 0);
      }
      if (!versions.has(generation) || typeof payload !== 'string') errors.push(operation);
      if (operation === 'set') versions.set(generation, versions.get(generation) + 1);
      if (operation === 'plan') {
        const plan = JSON.parse(payload);
        const layout = JSON.parse(plan.layout);
        if (!layout.config || !layout.size || plan.version !== versions.get(generation)) errors.push('split plan');
      }
      if (!['open', 'set', 'control', 'plan', 'restart', 'point', 'pause', 'stop'].includes(operation)) errors.push(operation);
      if (operation === 'stop') versions.delete(generation);
    }
    return { gpu, errors, active: versions.size, session: window.aacMetalSession };
  });
  await t.check('Every plan matched its scene and every session stopped', !result.errors.length && !result.active
    && result.session === undefined, JSON.stringify(result));
  await t.equal('WebKit requested no WebGL context, WebGPU surface or adapter', result.gpu.length, 0);
}

async function refreshHome(t) {
  const dashboard = { ...homeAccounts(), server: { version: '', commit: null, views: ['home'] } };
  for (const account of dashboard.accounts) {
    for (const meter of account.windows) {
      if (Number.isFinite(meter.usedPercent)) Object.assign(meter, { usedPercent: 73, remainingPercent: 27 });
    }
  }
  await t.page.route(url => url.pathname === '/api/views/home', async route => {
    const request = route.request();
    const json = await t.app.homeView({
      dashboard, profiles: homeProfiles().profiles,
      antigravity: { schemaVersion: 1, hostId: 'ubuntu', profiles: [] },
      contextHeader: request.headers()['x-aac-home-context'],
      platform: new URL(request.url()).searchParams.get('platform') ?? 'mac',
    });
    await route.fulfill({ json });
  });
  await t.page.locator('.refresh-btn:visible').tap();
  await t.until('Home forwards the accepted change while the display is paused', () => {
    const scene = window.metalTest.last('set');
    return scene.reason === 'refresh' && scene.chart.items.some(i => i.value === 73);
  }, null, { hard: true, timeout: 15000 });
}

export const tests = {
  async 'Hologram native iPhone keeps Metal controls, HDR and presented frame counters in the dialog'(t) {
    const plan = await start(t);
    await emit(t, { capabilities: { metal4Spatial: true, metal4Temporal: false } });
    await tap(t, 'calibrate');
    await t.visible('.hx [data-choice=resolve]', 'Metal controls are available on an iPhone without a hinge');
    await t.check('Only supported MetalFX methods are enabled', await control(t, 'resolve').evaluate(el =>
      [...el.options].filter(option => !option.disabled).map(option => option.value).join() === 'auto,native,spatial'));
    await t.check('Camera gestures are available without a physical hinge', await control(t, 'gestures').isVisible()
      && await control(t, 'auto').isDisabled());
    await t.equal('The highlight limit comes from Swift', await control(t, 'hdrStatus').textContent(), 'Metal HDR · 2.75× highlight limit');
    await select(t, 'resolve', 'spatial');
    await control(t, 'brilliance').evaluate(input => {
      input.value = '42';
      input.dispatchEvent(new Event('input'));
    });
    await waitPlan(t, 'Resolution and HDR changes retain the chart and timeline', {
      resolution: 'spatial', intensity: 0.42, version: 1, replay: plan.replay, live: false, fast: false,
    });
    await emit(t, { ...sample, version: 1, replay: plan.replay, method: 'spatial', ratio: 0.75, limit: 1 });
    await t.equal('Actual reconstruction mode is shown', await control(t, 'nativeStatus').textContent(), 'Metal 4 · MetalFX Spatial · 75%');
    await t.equal('No headroom reports standard range', await control(t, 'hdrStatus').textContent(), 'Metal HDR · Standard range available');
    await control(t, 'hdr').uncheck();
    await waitPlan(t, 'Disabling highlights disables native EDR', { hdr: false });
    await t.equal('Intensity is hidden in SDR', await control(t, 'hdrOptions').isVisible(), false);
    await t.page.locator('.hx summary').filter({ hasText: 'Frame pacing' }).tap();
    await control(t, 'diagnostics').check();
    await tap(t, 'done');
    await t.check('Frame pacing is visible above the model', await control(t, 'cadence').isVisible());
    await t.equal('Presented cadence is distinct from submissions', await control(t, 'cadence').textContent(), '113 fps presented · 9.3 ms p95');
    const stats = await control(t, 'stats').textContent();
    await t.check('Native timing and workload counters survive control redraws', ['117.5 fps submitted', '5.4 ms GPU p95',
      '2.1 ms CPU p95', '3 skipped', '4 busy', '432 draws'].every(v => stats.includes(v)), stats);
    await tap(t, 'track');
    await waitPlan(t, 'The iPhone tracking button requests native tracking', { tracking: true, fast: true });
    await t.page.evaluate(() => {
      const { generation, revision } = window.metalTest.calls.find(m => m.action === 'start');
      const detail = { generation, revision, valid: true, ageMs: 5, sentAt: Date.now(), x: 1, y: 2, z: 0 };
      window.dispatchEvent(new CustomEvent('aac-native-pose', { detail }));
    });
    await t.equal('The controls acknowledge a native pose', await control(t, 'notice').textContent(), 'ARKit · tracking');
    await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide')));
    await t.check('Leaving the page pauses Metal and releases tracking', await t.page.evaluate(() =>
      window.metalTest.messages('pause').length === 1 && window.metalTest.calls.at(-1).action === 'stop'));
    await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pageshow')));
    await waitPlan(t, 'Return resumes rendering with the camera off', { tracking: false, live: true, version: 1 });
    await emit(t, { ...sample, version: 1, replay: plan.replay });
    await select(t, 'fx', 'intro');
    await tap(t, 'replay');
    const intro = await waitPlan(t, 'Replay advances the intro timeline without replacing the scene', {
      replay: plan.replay + 1, intro: true, live: false, tracking: false, version: 1, duration: 1960,
    });
    await emit(t, { ...sample, version: 1, replay: intro.replay });
    await t.until('Swift can complete the intro', () => document.querySelector('.hx').dataset.motion === 'still', null, { hard: true });
    await emit(t, { ...sample, version: 1, replay: plan.replay, progress: 0 });
    await t.page.evaluate(() => new Promise(requestAnimationFrame));
    await t.equal('An older replay cannot rewind the current intro', await t.page.locator('.hx').getAttribute('data-motion'), 'still');
    await tap(t, 'closeup');
    await t.until('Close-up sends a persistent inspection control', () => window.metalTest.last('control').inspect, null, { hard: true });
    await tap(t, 'expand');
    await t.until('Expansion replaces inspection with spread', () => {
      const input = window.metalTest.last('control');
      return !input.inspect && input.spread > 0.5;
    }, null, { hard: true });
    await t.check('One replay, one tracking session and no extra scene uploads', await t.page.evaluate(() => {
      const test = window.metalTest;
      return test.messages('restart').length === 1 && test.messages('set').length === 1
        && test.calls.filter(m => m.action !== 'metal').map(m => m.action).join() === 'start,stop';
    }));
    await exit(t);
  },

  async 'Hologram native Duo applies calibrated plans, asynchronous picks and paused refreshes'(t) {
    const plan = await start(t, true);
    await t.page.evaluate(() => {
      const detail = window.aacNativeHinge = { ...window.aacNativeHinge, angleDegrees: 127, crease: 0.48 };
      window.dispatchEvent(new CustomEvent('aac-native-hinge', { detail }));
    });
    await t.until('Hinge angle and crease move together on the same scene', () => {
      const plan = window.metalTest.last('plan');
      const { config } = JSON.parse(plan.layout);
      return plan.version === 1 && config.angle === 127 && config.hinge === 0.48 && config.auto;
    }, null, { hard: true });
    await tap(t, 'calibrate');
    await waitPlan(t, 'Settings pause live effects', { live: false });
    const beforeCalibration = await t.page.evaluate(() => {
      const count = window.metalTest.messages('plan').length;
      for (const [key, value] of [['angle', 119], ['hinge', 52], ['stripMm', 2.5]]) {
        const input = document.querySelector('.hx [data-ui=' + key + ']');
        input.value = String(value);
        input.dispatchEvent(new Event('input'));
      }
      return count;
    });
    await t.until('Manual calibration replaces automatic tracking in one layout', () => {
      const { config } = JSON.parse(window.metalTest.last('plan').layout);
      return !config.auto && config.angle === 119 && config.hinge === 0.52 && config.stripMm === 2.5;
    }, null, { hard: true });
    await t.equal('One plan carries all three manual adjustments',
      await t.page.evaluate(() => window.metalTest.messages('plan').length), beforeCalibration + 1);
    await tap(t, 'done');
    await waitPlan(t, 'Calibration preserves scene and timeline', { version: 1, live: true, replay: plan.replay });
    const original = await t.page.evaluate(() => window.metalTest.last('set'));
    const target = original.chart.items.find(i => i.id !== original.selected && i.value > 0);
    const item = () => control(t, 'item').inputValue();
    await t.equal('The dialog and native scene use the same initial reading', await item(), original.selected);
    await t.page.locator(canvas).tap({ position: { x: 201, y: 345 } });
    const request = await t.page.evaluate(() => window.metalTest.last('point'));
    await t.check('A tap requests a normalized native pick', request?.id > 0 && Math.abs(request.x - 201 / 669) < 0.005
      && Math.abs(request.y - 345 / 869) < 0.005, JSON.stringify(request), { hard: true });
    const point = JSON.stringify({ id: target.id, point: { x: 2, y: 16, z: 4 } });
    await emit(t, { id: request.id + 1, point });
    await emit(t, { generation: 0, id: request.id, point });
    await t.equal('Stale tickets and generations leave the choice pending', await item(), original.selected);
    await emit(t, { id: request.id, point });
    await waitPlan(t, 'The matching hit advances the scene without replay', { version: 2, replay: plan.replay });
    await t.equal('The selected reading follows the native answer', await item(), target.id);
    const selection = await t.page.evaluate(() => window.metalTest.last('set'));
    await t.check('Selection replaces the scene with the hit reading', selection.reason === 'selection' && selection.selected === target.id);
    await emit(t, { ...sample, version: 1, replay: plan.replay, fps: 17 });
    await t.check('Previous scene timing cannot replace current counters', (await control(t, 'stats').textContent()).includes('113 fps presented'));
    await emit(t, { ...sample, version: 2, replay: plan.replay });
    await tap(t, 'after');
    const next = await waitPlan(t, 'A new chart starts its own timeline', { version: 3, replay: plan.replay + 1 });
    const chart = await t.page.evaluate(() => window.metalTest.last('set'));
    await t.check('Chart navigation keeps the reading and sends the new exhibit', chart.reason === 'exhibit'
      && chart.chart.kind === 'columns' && chart.selected === target.id && chart.direction === 1);
    await emit(t, { ...sample, version: 3, replay: next.replay });
    await tap(t, 'inspect');
    await t.visible('.holo-entry.active:visible', 'Inspect returns to Home with the same scene paused');
    await refreshHome(t);
    await t.check('No frame plan or second session while Home is open', await t.page.evaluate(() => {
      const test = window.metalTest;
      return test.messages('pause').length === 1 && test.messages('open').length === 1
        && test.messages('set').length === 4 && test.calls.at(-1).operation === 'set' && test.last('plan').version === 3;
    }));
    await enter(t);
    await waitPlan(t, 'Resume uses the refreshed scene on the same timeline', { version: 4, replay: next.replay });
    await t.equal('Refresh keeps the selected account', await item(), target.id);
    await t.equal('Refreshed meter appears in the dialog', await control(t, 'value').textContent(), '73%');
    await exit(t);
  },

  async 'Hologram native error restores Home and an old failure cannot close the next session'(t) {
    await start(t);
    const generation = await t.page.evaluate(() => window.aacMetalSession);
    await emit(t, { error: true });
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    const toast = t.page.locator('.toast').filter({ hasText: 'Hologram unavailable' });
    await toast.getByRole('button', { name: 'Dismiss' }).tap();
    await t.check('Failure stops Metal and releases its session', await t.page.evaluate(() =>
      window.aacMetalSession === undefined && window.metalTest.messages('stop').length === 1));
    await enter(t);
    await emit(t, { generation, error: true });
    await t.check('The new session survives the old error', await t.page.evaluate(previous =>
      window.aacMetalSession > previous && !!document.querySelector('.hx[open][data-metal=true]'), generation));
    await exit(t);
  },

  async 'Hologram native requires both numeric Metal support and the WebKit handler'(t) {
    await fixture(t, 'home', { ...phone, reducedMotion: 'reduce' });
    await t.page.evaluate(installBridge, false);
    for (const metal of [0, '1', 1]) {
      await t.page.evaluate(value => {
        window.aacNativeHinge.metal = value;
        if (value === 1) delete window.webkit.messageHandlers.aacHologram;
        window.metalTest.gpu.length = 0;
      }, metal);
      await enter(t);
      await t.check('Browser output for ' + (metal === 1 ? 'missing handler' : 'metal=' + JSON.stringify(metal)),
        await t.page.evaluate(() => window.metalTest.gpu.includes('webgl2') && !window.metalTest.messages('open').length
          && !window.aacMetalSession && !document.querySelector('.hx[data-metal]')
          && document.querySelector('.hx [data-ui=nativeOptions]').hidden && !document.querySelector('.hx [data-ui=hdr]').checked));
      await tap(t, 'exit');
      await t.page.locator('.hx').waitFor({ state: 'detached' });
    }
  },
};
