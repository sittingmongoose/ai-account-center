import { homeAccounts, homeProfiles } from '../home-fixture.mjs';
import { scanningEverywhere } from './analytics-page.check.mjs';
import {
  fixture, enter, select, field, canvas, wake, text, chosen, press, pick, openPage, onPage,
} from './hologram.check.mjs';

const phone = { width: 402, height: 874 };
const control = (t, key) => t.page.locator(field(key));
const tap = async (t, key) => {
  await wake(t);
  await control(t, key).tap();
};
const emit = (t, detail) => t.page.evaluate(data => window.metalTest.emit(data), detail);

export function installBridge(folded) {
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

export async function waitPlan(t, label, expected) {
  await t.until(label, fields => {
    const plan = window.metalTest.last('plan');
    return plan && Object.entries(fields).every(([k, v]) => plan[k] === v);
  }, expected, { hard: true, timeout: 6000 });
  return t.page.evaluate(() => window.metalTest.last('plan'));
}

const signTurns = () => document.getAnimations()
  .some(a => a.playState === 'running' && a.effect.getTiming().iterations === Infinity);
const watchPage = () => {
  const glides = el => getComputedStyle(el).transitionDuration.split(', ').some(time => parseFloat(time));
  const gliding = [...document.querySelectorAll('body *')].filter(el => !el.closest('.hx') && glides(el));
  window.pageBehind = () => ({
    turning: document.getAnimations().filter(a => a.playState === 'running' && !a.effect.target.closest('.hx')
      && a.effect.getTiming().iterations === Infinity).map(a => a.animationName).join(', '),
    restyled: gliding.filter(el => el.isConnected && !glides(el)).length,
  });
};
const behind = t => t.page.evaluate(() => window.pageBehind());
const still = { turning: '', restyled: 0 };
const finished = () => document.getAnimations().every(a => a.playState === 'finished' || a.effect.target.closest('.hx'));

const roomOnGlass = assistive => {
  const { size } = JSON.parse(window.metalTest.last('plan').layout);
  const rect = name => document.querySelector('.hx ' + name).getBoundingClientRect();
  const canvas = rect('canvas');
  if (size.width !== canvas.width || size.height !== canvas.height) return false;
  return assistive
    ? size.top >= rect('.hx-top').bottom - canvas.top && size.bottom <= rect('.hx-dock').top - canvas.top
    : size.top === undefined && size.bottom === undefined;
};

async function openScene(t, folded = false) {
  await fixture(t, 'home', folded ? { width: 669, height: 869 } : phone);
  await t.page.evaluate(installBridge, folded);
  await enter(t);
  const plan = await waitPlan(t, 'Metal opens with a live cinematic plan', {
    version: 1, live: true, effects: true, fast: true, reduced: false, tracking: false,
    cinematic: true, hdr: true, intensity: 0.8, resolution: 'auto',
  });
  await t.check('Metal opens without importing WebGL landscapes or a second copy of native artwork',
    await t.page.evaluate(() => window.__THREE__ === undefined && !performance.getEntriesByType('resource')
      .some(r => r.initiatorType === 'script' && /\/(landscapes|scenery)\.mjs$/.test(new URL(r.name).pathname))));
  const { config, size } = JSON.parse(plan.layout);
  await t.check('The first plan leaves the room to the renderer, because the controls fade',
    await t.page.evaluate(roomOnGlass, false), JSON.stringify(size));
  await t.equal('Only a calibrated hinge starts folded', config.mode, folded ? 'duo' : 'flat');
  await t.check('The modal and backdrop expose Metal while the dashboard is hidden', await t.page.evaluate(() => {
    const modal = document.querySelector('dialog.hx[open][data-metal=true]');
    const clear = (el, pseudo) => getComputedStyle(el, pseudo).backgroundColor === 'rgba(0, 0, 0, 0)';
    return modal?.matches(':modal') && clear(modal) && clear(modal, '::backdrop')
      && clear(document.documentElement) && clear(document.body) && clear(modal.querySelector('canvas'))
      && getComputedStyle(document.querySelector('.shell')).visibility === 'hidden'
      && getComputedStyle(modal).visibility === 'visible';
  }));
  return plan;
}

async function start(t, folded = false) {
  const plan = await openScene(t, folded);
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
  await t.visible('.holo-entry:visible', 'The dashboard returns after Metal teardown');
  const result = await t.page.evaluate(() => {
    const { calls, gpu } = window.metalTest;
    const versions = new Map();
    let latest = 0, covered = 'false';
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
      if (operation === 'press') {
        const {id, x, y, pressedAt} = JSON.parse(payload);
        if (!Number.isSafeInteger(id) || id <= 0 || !Number.isFinite(pressedAt) || pressedAt <= 0
          || ![x,y].every(v => Number.isFinite(v) && v >= 0 && v <= 1)) errors.push('invalid press');
      }
      if (operation === 'cover') {
        if (!['true', 'false', 'alone'].includes(payload)) errors.push('unclear cover');
        if (payload === 'alone' && covered !== 'true') errors.push('scene in front of ' + covered);
        covered = payload;
      }
      if (!['open', 'cover', 'set', 'control', 'plan', 'restart', 'press', 'point', 'pause', 'stop'].includes(operation)) errors.push(operation);
      if (operation === 'stop') versions.delete(generation);
    }
    return { gpu, errors, active: versions.size, session: window.aacMetalSession };
  });
  await t.check('Every plan matched its scene and every session stopped', !result.errors.length && !result.active
    && result.session === undefined, JSON.stringify(result));
  await t.equal('WebKit requested no WebGL context, WebGPU surface or adapter', result.gpu.length, 0);
}

async function touches(t, moves) {
  const cdp = await t.page.context().newCDPSession(t.page);
  try {
    await moves((type, ...touchPoints) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints }));
  } finally {
    await cdp.detach();
  }
}

async function turnScene(t, distance) {
  const steps = 9, hold = 3;
  await wake(t);
  await touches(t, async touch => {
    const move = step => touch('touchMove', { x: 201 + distance * Math.min(1, step / steps), y: 420 });
    await Promise.all([touch('touchStart', { x: 201, y: 420 }), move(1)]);
    for (let step = 2; step <= steps + hold; step++) {
      await t.page.waitForTimeout(40);
      await move(step);
    }
    await t.page.waitForTimeout(40);
    await touch('touchEnd');
  });
  await t.until('The finger turns the scene', side => {
    const control = window.metalTest.last('control');
    if (!control || control.angle * side < 0.8 || control.angle !== window.turned) {
      window.turned = control?.angle;
      return false;
    }
    return true;
  }, Math.sign(distance), { hard: true });
  return angle(t);
}

const doubleTap = (t, point) => touches(t, touch => Promise.all([
  touch('touchStart', point), touch('touchEnd'), touch('touchStart', point), touch('touchEnd'),
]));
const angle = t => t.page.evaluate(() => window.metalTest.last('control').angle);
const straight = (t, label) => t.until(label, () => window.metalTest.last('control').angle === 0, null, { hard: true });
const inFront = (t, label, covers) => t.until(label, wanted =>
  String(window.metalTest.messages('cover').map(m => m.payload)) === wanted, covers, { hard: true });
const operations = (t, operation) => t.page.evaluate(name => window.metalTest.messages(name).map(m => m.payload), operation);
const faded = (t, label) => t.until(label, () =>
  getComputedStyle(document.querySelector('.hx[open] .hx-ui')).opacity === '0', null, { hard: true, timeout: 9000 });
const back = (t, label) => t.until(label, () =>
  getComputedStyle(document.querySelector('.hx[open] .hx-ui')).opacity === '1', null, { hard: true });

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
  async 'Folded calibration offers a tracked depth check without changing readings'(t) {
    const first = await start(t, true);
    const saved = await t.page.evaluate(() => window.metalTest.last('set').selected);
    await t.check('Folded Metal starts with a framed scene and without a grid', (() => {
      const config=JSON.parse(first.layout).config;
      return config.tabletop && config.grid==='off';
    })());
    for (const grid of ['lines','dots','off']) {
      await select(t,'grid',grid);
      await t.until('The native scene draws grid ' + grid, wanted =>
        JSON.parse(window.metalTest.last('plan').layout).config.grid===wanted, grid);
    }
    await tap(t, 'track');
    await waitPlan(t,'The chart leaves pose rendering to Metal',{tracking:true,poseStatusOnly:true,fast:true});
    await emit(t, { ...sample, version: 1, replay: first.replay });
    await t.until('The native scene finished entering', () => document.querySelector('dialog.hx[open]')?.dataset.motion === 'still', null, { hard: true });
    const submissions = await t.page.evaluate(async () => {
      const stringify = JSON.stringify;
      let count = 0;
      JSON.stringify = function (value, ...args) {
        if (value?.layout && value.resolution && value.replay != null) count++;
        return stringify.call(this, value, ...args);
      };
      try {
        for (let i=0;i<12;i++) await new Promise(requestAnimationFrame);
        return count;
      } finally {
        JSON.stringify = stringify;
      }
    });
    await t.check('A steady tracked landscape does not serialize plans at display cadence', submissions <= 1);
    await tap(t,'track');
    await waitPlan(t,'The stopped chart parks the last native viewpoint',{tracking:false});
    await openPage(t, 'settings');
    await tap(t, 'center');
    await t.until('Recenter overrides the parked side without changing the height', ()=>{
      const c=JSON.parse(window.metalTest.last('plan').layout).config;
      return c.manualSide && c.eyeX===0 && c.tabletop && !c.instrument;
    });
    await t.page.locator('.hx[open] [data-open=tuning]').tap();
    await tap(t, 'tabletop');
    await t.until('The border can be removed from the live view', () => !JSON.parse(window.metalTest.last('plan').layout).config.tabletop);
    await tap(t,'tabletop');
    await tap(t, 'back');
    await tap(t, 'depthCheck');
    await t.until('Calibration uses the native instrument and keeps the camera opt-in', () => {
      const p = window.metalTest.last('plan');
      return JSON.parse(p.layout).config.instrument && !p.live && !p.ambience && !p.tracking;
    });
    await t.check('Chart controls are out of the way', !await control(t,'after').isVisible()
      && !await control(t,'moreOpen').isVisible() && !await control(t,'settingsOpen').isVisible()
      && await control(t,'depthReturn').isVisible() && await control(t,'depthTrack').isVisible());
    await tap(t,'depthMore');
    await tap(t,'depthRaise');
    await t.until('Raise replays the instrument without restarting the chart', () =>
      JSON.parse(window.metalTest.last('plan').layout).config.raise===2);
    await tap(t,'depthLess');
    await control(t,'depthSide').fill('70');
    await t.until('The manual eye slider changes only the preview', () =>
      JSON.parse(window.metalTest.last('plan').layout).config.eyeX === 70);
    await t.page.keyboard.press('PageDown');
    await tap(t,'depthReturn');
    await t.until('Returning restores the live chart and its original viewpoint', () => {
      const plan = window.metalTest.last('plan'), c=JSON.parse(plan.layout).config;
      return plan.live && !c.instrument && c.eyeX === 0;
    });
    await press(t,'depthCheck');
    await tap(t,'depthTrack');
    await waitPlan(t,'The instrument receives every tracked pose',{tracking:true,poseStatusOnly:false,live:false});
    for (const direction of [1,-1]) {
      await t.until('The whole live dot stays inside a narrow rail at ' + direction*115 + ' mm', sign => {
        const {generation,revision}=window.metalTest.calls.findLast(m=>m.action==='start'||m.action==='recenter');
        const track=document.querySelector('[data-ui=depthTrace]'), marker=track.firstElementChild;
        track.style.width='260px';
        window.dispatchEvent(new CustomEvent('aac-native-pose',{detail:{
          generation,revision,valid:true,x:sign*115,y:0,z:0,ageMs:0,sentAt:Date.now()
        }}));
        const dot=marker.getBoundingClientRect(),rail=track.getBoundingClientRect();
        const gap=sign>0?rail.right-dot.right:dot.left-rail.left;
        return dot.width===14 && gap>=0 && gap<=.5;
      }, direction);
    }
    await t.equal('The same button stops tracking',await control(t,'depthTrack').innerText(),'Stop');
    await tap(t,'depthMore');
    await t.check('Both eyes is the initial viewpoint',await chosen(t,'viewingEye')==='both');
    for (const side of ['auto','right','left','both']) {
      await tap(t,'depthEye');
      await t.until('Eye selection updates the native pose for ' + side, () => {
        const event = window.metalTest.calls.findLast(m => m.action === 'recenter');
        return event?.viewingEye === document.querySelector('[data-ui=viewingEye] input:checked').value;
      });
      await t.check('Viewing eye matches ' + side, await chosen(t,'viewingEye') === side);
    }
    await tap(t,'depthMirror');
    await t.until('Reversal changes the viewpoint and remains checked in calibration', () => {
      const c=JSON.parse(window.metalTest.last('plan').layout).config;
      return c.instrument && c.mirror && document.querySelector('[data-ui=mirror]').checked;
    });
    await tap(t,'depthCenter');
    await tap(t,'depthLess');
    await tap(t,'depthTrack');
    await t.page.evaluate(() => {
      const detail=window.aacNativeHinge={...window.aacNativeHinge,angleDegrees:173};
      window.dispatchEvent(new CustomEvent('aac-native-hinge',{detail}));
    });
    await t.until('Unfolding returns to the chart and stops the depth check', () => {
      const c=JSON.parse(window.metalTest.last('plan').layout).config;
      return c.mode==='flat' && !c.instrument && c.mirror && document.querySelector('[data-ui=depth]').hidden;
    });
    await t.check('No preview created a different scene or selected another reading',
      await t.page.evaluate(([version,id]) => window.metalTest.last('plan').version === version
        && window.metalTest.last('set').selected === id,[first.version,saved]));
    await exit(t);
  },

  async 'Hologram native iPhone keeps Metal controls, HDR and presented frame counters in the dialog'(t) {
    const plan = await start(t);
    await emit(t, { capabilities: { metal4Spatial: true, metal4Temporal: false } });
    await openPage(t, 'settings', 'tuning');
    await t.check('Camera gestures are available without a physical hinge', await control(t, 'gestures').isVisible()
      && !await control(t, 'foldOptions').isVisible());
    await tap(t, 'back');
    await t.page.locator('.hx[open] [data-open=picture]').tap();
    await t.visible('.hx .hx-choice:has([data-ui=resolve])', 'Metal controls are available on an iPhone without a hinge');
    await t.check('Only supported MetalFX methods are enabled', await control(t, 'resolve').evaluate(el =>
      [...el.options].filter(option => !option.disabled).map(option => option.value).join() === 'auto,native,spatial'));
    await t.equal('The highlight limit comes from Swift', await control(t, 'hdrStatus').textContent(), 'Metal HDR · 2.75× highlight limit');
    await pick(t, 'resolve', 'spatial');
    await control(t, 'brilliance').evaluate(input => {
      input.value = '42';
      input.dispatchEvent(new Event('input'));
    });
    await waitPlan(t, 'Resolution and HDR changes retain the chart and timeline', {
      resolution: 'spatial', intensity: 0.42, version: 1, replay: plan.replay, live: true, fast: true,
    });
    await emit(t, { ...sample, version: 1, replay: plan.replay, method: 'spatial', ratio: 0.75, limit: 1 });
    await t.equal('Actual reconstruction mode is shown', await control(t, 'nativeStatus').textContent(), 'Metal 4 · MetalFX Spatial · 75%');
    await t.equal('No headroom reports standard range', await control(t, 'hdrStatus').textContent(), 'Metal HDR · Standard range available');
    await emit(t, { capabilities: { metal4Spatial: true, metal4Temporal: true, metal4AdaptiveTemporal: true } });
    await pick(t, 'resolve', 'adaptiveTemporal');
    await waitPlan(t, 'Adaptive temporal retains the current replay', {
      resolution: 'adaptiveTemporal', intensity: 0.42, version: 1, replay: plan.replay,
    });
    for (const ratio of [0.68,0.92]) {
      await emit(t, { ...sample, version: 1, replay: plan.replay, method: 'temporal', ratio, limit: 1 });
      await t.equal('Tracked temporal input at ' + ratio, await control(t, 'nativeStatus').textContent(),
        'Metal 4 · MetalFX Temporal · ' + Math.round(ratio*100) + '%');
    }
    await control(t, 'hdr').uncheck();
    await waitPlan(t, 'Disabling highlights disables native EDR', { hdr: false });
    await t.equal('Intensity is hidden in SDR', await control(t, 'hdrOptions').isVisible(), false);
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
    await t.equal('The controls acknowledge a native pose', await control(t, 'notice').textContent(), 'Following your head');
    await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide')));
    await t.check('Leaving the page pauses Metal and releases tracking', await t.page.evaluate(() =>
      window.metalTest.messages('pause').length === 1 && window.metalTest.calls.at(-1).action === 'stop'));
    await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pageshow')));
    await waitPlan(t, 'Return resumes rendering with the camera off', { tracking: false, live: true, version: 1 });
    await emit(t, { ...sample, version: 1, replay: plan.replay });
    await select(t, 'fx', 'intro');
    await press(t, 'replay');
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
    await press(t, 'expand');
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

  async 'Hologram native scene stays where a finger leaves it until a double tap, Recenter or the next chart'(t) {
    const plan = await start(t);
    const left = await turnScene(t, 110);
    await t.page.waitForTimeout(2600);
    await t.equal('The turned scene does not swing back', await angle(t), left);
    await openPage(t, 'settings', 'tuning');
    await tap(t, 'done');
    await press(t, 'replay');
    await waitPlan(t, 'Replay starts from the turned view', { replay: plan.replay + 1 });
    await t.equal('A sheet and a replay keep the turned view', await angle(t), left);
    await wake(t);
    await doubleTap(t, { x: 201, y: 420 });
    await straight(t, 'A double tap brings the usual view back');
    await turnScene(t, -110);
    await onPage(t, ['settings'], () => tap(t, 'center'));
    await straight(t, 'Recenter brings the usual view back');
    await turnScene(t, 110);
    await tap(t, 'after');
    await waitPlan(t, 'The next chart opens', { replay: plan.replay + 2 });
    await t.equal('The next chart starts from its usual view', await angle(t), 0);
    await exit(t);
  },

  async 'Hologram native controls rest and the first touch only brings them back'(t) {
    const plan = await start(t);
    await emit(t, { ...sample, version: 1, replay: plan.replay });
    await faded(t, 'Untouched controls leave the scene');
    await inFront(t, 'Then the scene comes to the front', 'true,alone');
    await t.equal('Nothing of the page is left above it', await t.page.evaluate(() =>
      getComputedStyle(document.querySelector('.hx[open] .hx-grid')).opacity), '0');
    await emit(t, { ...sample, version: 1, replay: plan.replay, fps: 119 });
    await t.page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
    await t.check('News from the renderer does not bring them back', await t.page.evaluate(() =>
      document.querySelector('.hx[open]').dataset.quiet === 'true'));
    const button = await control(t, 'exit').boundingBox();
    await t.page.touchscreen.tap(button.x + button.width / 2, button.y + button.height / 2);
    await back(t, 'A touch brings the controls back');
    await inFront(t, 'The page is in front again', 'true,alone,true');
    await t.check('The waking touch presses no button and reaches no reading',
      await t.page.locator('.hx[open]').count() === 1 && !(await operations(t, 'press')).length);
    await t.page.touchscreen.tap(201, 420);
    await t.equal('The next touch reaches the scene', (await operations(t, 'press')).length, 1);
    await tap(t, 'settingsOpen');
    await t.page.waitForTimeout(5200);
    await t.equal('Open settings keep the controls', await t.page.locator('.hx').getAttribute('data-quiet'), 'false');
    await tap(t, 'done');
    await faded(t, 'Closed settings let the controls rest again');
    const assist = value => t.page.evaluate(assistive => {
      const detail = window.aacNativeHinge = { ...window.aacNativeHinge, assistive };
      window.dispatchEvent(new CustomEvent('aac-native-hinge', { detail }));
    }, value);
    await assist(true);
    await back(t, 'VoiceOver or Switch Control brings the controls back');
    await inFront(t, 'The assistance finds the page in front', 'true,alone,true,alone,true');
    await t.until('The scene keeps clear of controls that stay', roomOnGlass, true);
    await t.page.waitForTimeout(5200);
    await t.equal('They stay as long as the assistance runs', await t.page.locator('.hx').getAttribute('data-quiet'), 'false');
    await assist(false);
    await faded(t, 'They rest again afterwards');
    await t.until('The renderer decides about the room again', roomOnGlass, false);
    await t.page.touchscreen.tap(201, 420);
    await back(t, 'The controls can be used again');
    await exit(t);
  },

  async 'Hologram native controls wait for the first picture before they rest'(t) {
    const plan = await openScene(t);
    await emit(t, { ...sample, version: 1, replay: plan.replay });
    await t.page.waitForTimeout(5200);
    await t.check('A long preparation stays announced', await control(t, 'metalLoading').isVisible());
    await t.equal('The controls stay until the scene is there', await t.page.locator('.hx').getAttribute('data-quiet'), 'false');
    await t.equal('The page stays in front until then', String(await operations(t, 'cover')), 'true');
    await emit(t, { presented: true, version: 1, epoch: plan.epoch, replay: plan.replay });
    await faded(t, 'They rest once it is there');
    await exit(t);
  },

  async 'Hologram native covers the whole glass only while its dialog is open'(t) {
    await start(t);
    await t.equal('Opening takes the glass', String(await operations(t, 'cover')), 'true');
    await press(t, 'inspect');
    await t.visible('.holo-entry.active:visible', 'The dashboard is back with the scene paused');
    await t.page.waitForTimeout(5200);
    await t.equal('The dashboard gets and keeps its frame', String(await operations(t, 'cover')), 'true,false');
    await enter(t);
    await t.equal('Returning takes the glass again', String(await operations(t, 'cover')), 'true,false,true');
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
    await openPage(t, 'settings', 'tuning');
    await waitPlan(t, 'The scene stays alive behind the settings', { live: true, version: 1, replay: plan.replay });
    const measures = ['angle', 'hinge', 'heightMm'];
    const locked = () => t.page.evaluate(keys => keys.map(key =>
      document.querySelector('.hx [data-ui=' + key + ']').disabled).join(), measures);
    await t.equal('The hinge sets angle, crease and height while it is followed', await locked(), 'true,true,true');
    await pick(t, 'mode', 'duo');
    await t.until('Folded stops following the hinge', () => !JSON.parse(window.metalTest.last('plan').layout).config.auto, null, { hard: true });
    await t.equal('Now they can be set by hand', await locked(), 'false,false,false');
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
    const item = async () => {
      const [label, value] = [await text(t, 'fullLabel'), await text(t, 'value')];
      return original.chart.items.find(i => i.label === label && i.text === value)?.id;
    };
    await t.equal('Every reading of the scene has its own name', new Set(original.chart.items.map(i => i.label)).size, original.chart.items.length);
    await t.equal('The dialog and native scene use the same initial reading', await item(), original.selected);
    await wake(t);
    await t.page.locator(canvas).tap({ position: { x: 201, y: 345 } });
    const [touch,request] = await t.page.evaluate(() => ['press','point'].map(op => window.metalTest.last(op)));
    await t.check('The pick uses the position and time of the original touch', touch?.id > 0 && touch.id < request?.id
      && Number.isFinite(touch.pressedAt) && request.pressedAt === touch.pressedAt
      && request.x === touch.x && request.y === touch.y, JSON.stringify({touch,request}), { hard: true });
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
    await press(t, 'inspect');
    await t.visible('.holo-entry.active:visible', 'Inspect returns to Home with the same scene paused');
    await refreshHome(t);
    await t.check('No frame plan or second session while Home is open', await t.page.evaluate(() => {
      const test = window.metalTest;
      return test.messages('pause').length === 1 && test.messages('open').length === 1
        && test.messages('set').length === 4 && test.calls.at(-1).operation === 'set' && test.last('plan').version === 3;
    }));
    await enter(t);
    await waitPlan(t, 'Resume uses the refreshed scene on the same timeline', { version: 4, replay: next.replay });
    await t.equal('Refresh keeps the selected account', await text(t, 'fullLabel'), target.label);
    await t.equal('Refreshed meter appears in the dialog', await control(t, 'value').textContent(), '73%');
    await exit(t);
  },

  async 'Hologram native Analytics masks a previous filter until the new scene presents'(t) {
    await fixture(t, 'analytics', phone);
    await t.page.evaluate(installBridge, true);
    await enter(t);
    const initial = await waitPlan(t, 'The first Analytics plan is ready', { version: 1 });
    const presented = ({version, replay}) => emit(t, { version, replay, presented: true });
    const clear = () => t.page.evaluate(() =>
      getComputedStyle(document.querySelector('dialog.hx[open]')).backgroundColor === 'rgba(0, 0, 0, 0)');
    await presented(initial);
    await t.check('The first scene can be seen', await clear());
    await openPage(t, 'more', 'filters');
    await pick(t, 'range', '30d');
    await t.until('Changing the date range sends a filter and a matching plan', () => {
      const test = window.metalTest;
      return test.last('set')?.reason === 'filter' && test.last('plan').version === test.messages('set').length;
    }, null, { hard: true, timeout: 15000 });
    await tap(t, 'done');
    const plan = await t.page.evaluate(() => window.metalTest.last('plan'));
    await presented(initial);
    await emit(t, { ...sample, version: plan.version, replay: plan.replay });
    await t.check('Old and unpresented frames remain covered by an opaque dialog', await t.page.evaluate(() =>
      getComputedStyle(document.querySelector('dialog.hx[open]')).backgroundColor.startsWith('rgb(')));
    await t.check('Loading remains visible after submission', await control(t, 'metalLoading').isVisible());
    await presented(plan);
    await t.check('The matching presentation uncovers the new scene', await clear() && !await control(t, 'metalLoading').isVisible());
    await exit(t);
  },

  async 'Hologram native Analytics stands still behind its scene and is whole when it closes'(t) {
    await fixture(t, 'analytics', { ...phone, usage: scanningEverywhere });
    await t.until('The sign for numbers still being read turns on the page', signTurns, null, { hard: true });
    await t.page.evaluate(installBridge, false);
    for (const metal of [1, 0]) {
      const scene = metal ? 'the native scene' : 'the scene of the web page';
      await t.page.evaluate(value => { window.aacNativeHinge.metal = value; }, metal);
      const began = await t.page.evaluate(() => {
        const entrances = document.getAnimations().filter(a => a.playState === 'finished');
        for (const entrance of entrances) entrance.currentTime = entrance.effect.getComputedTiming().endTime / 2;
        return { entrances: entrances.length > 0, signs: document.getAnimations()
          .filter(a => a.effect.getTiming().iterations === Infinity).map(a => a.startTime) };
      });
      await t.page.evaluate(watchPage);
      await t.check('Entrances of the page are half way when ' + scene + ' opens', began.entrances);
      await enter(t);
      await t.equal('No sign turns behind ' + scene + ', and nothing else there is restyled', await behind(t), still);
      await t.until('What was half way when ' + scene + ' opened has finished behind it', finished);
      await openPage(t, 'more');
      await t.equal('No sign turns behind a menu of ' + scene, await behind(t), still);
      await t.check('A sign in ' + scene + ' itself turns', await t.page.evaluate(() => {
        const sign = document.querySelector('.hx').appendChild(document.createElement('i'));
        sign.className = 'spin';
        const [turn] = sign.getAnimations();
        const turns = turn.playState === 'running';
        sign.remove();
        return turns;
      }));
      await tap(t, 'done');
      await tap(t, 'exit');
      await t.page.locator('.hx').waitFor({ state: 'detached' });
      await t.equal('The page is whole and its signs kept their rhythm once ' + scene + ' is closed', await t.page.evaluate(() => {
        const signs = document.getAnimations().filter(a => a.effect.getTiming().iterations === Infinity);
        return {
          unfinished: document.getAnimations().filter(a => a.playState !== 'finished' && !signs.includes(a)).map(a => a.animationName),
          signs: signs.filter(a => a.playState === 'running').map(a => a.startTime),
        };
      }), { unfinished: [], signs: began.signs });
    }
  },

  async 'Hologram native Home holds its refresh sign behind the scene under reduced motion'(t) {
    await fixture(t, 'home', { ...phone, reducedMotion: 'reduce' });
    let answer;
    const held = new Promise(resolve => { answer = resolve; });
    await t.page.route(url => url.pathname === '/api/views/home', route => held.then(() => route.fallback()));
    await t.page.locator('.refresh-btn:visible').tap();
    await t.until('The refresh sign pulses while Home waits for its answer', signTurns, null, { hard: true });
    await t.page.evaluate(installBridge, false);
    await t.page.evaluate(watchPage);
    await enter(t);
    await t.equal('No sign turns behind the native scene under reduced motion', await behind(t), still);
    await tap(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.until('The refresh sign pulses again once the scene is closed', signTurns, null, { hard: true });
    answer();
  },

  async 'Hologram native Home shows a refresh that began behind the scene once the scene is closed'(t) {
    await fixture(t, 'home', phone);
    await t.page.evaluate(installBridge, false);
    await enter(t);
    await t.page.evaluate(watchPage);
    let answer;
    const held = new Promise(resolve => { answer = resolve; });
    await t.page.route(url => url.pathname === '/api/views/home', route => held.then(() => route.fallback()));
    await t.page.evaluate(() => [...document.querySelectorAll('.refresh-btn')].find(button => button.offsetParent).click());
    await t.page.locator('.refresh-btn.refreshing').first().waitFor({ state: 'attached' });
    await t.equal('The sign of a refresh that begins behind the scene does not turn there', await behind(t), still);
    await tap(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.until('It turns once the scene is closed', signTurns, null, { hard: true });
    answer();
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
