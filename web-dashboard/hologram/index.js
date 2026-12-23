import { measuredEye, measuredSide } from './eye.js';
import { panel } from './panel.js';
import { hourInterval, hourStart, legend } from './guides.js';
import { calibrate } from './calibration.js';
import { createMotion, nativeBridge } from './pose.js';
import { createReadings, heatPeak } from './readings.js';
import { displayRate, frameMeter } from './cadence.js';
import { manipulation } from './direct.js';
import { frameBudget } from './budget.js';
import { displayHighlights } from './highlights.js';
import { quietControls } from './quiet.js';
import { metalOutput, nativeStage } from './swift.js';
import { publishWebK5 } from './k5.js';

publishWebK5();

let soundscape, createStage;

function nativeRenderer() {
  return window.aacNativeHinge?.metal === 1 && nativeBridge();
}

const foldedView = { reference: 'margin' };
const foldedFollow = { viewResponse: 'window', gentle: true, headShare: 0.55 };
const usualIntensity = '80';

export function frameLayout(config, ui, motion, metal, checking, depthAdjusted, raiseCount) {
  const measured = metal && config.mode === 'duo' && measuredEye(config);
  if (checking) return {
    ...config, ...measured && { viewResponse: 'window' }, instrument: true, grid: ui.grid.value, raise: ui.depthRaise.hidden ? 0 : raiseCount,
    manualSide: !motion.running && (depthAdjusted || motion.manualCenter),
    eyeX: motion.running ? config.eyeX : Number(ui.depthSide.value),
  };
  if (!metal) return config;
  const chart = motion.manualCenter ? { ...config, manualSide: true } : config;
  if (config.mode !== 'duo' || !ui.tabletop.checked) return chart;
  return {
    ...chart, ...foldedView, tabletop: true, grid: ui.grid.value,
    ...measured && foldedFollow,
  };
}

export function openOutput(ui, metal, invalidate) {
  ui.brilliance.value = usualIntensity;
  return metal ? metalOutput(ui, invalidate) : displayHighlights(ui, invalidate);
}

export async function prepare(audio, landscapes, scenery) {
  const [mixer, renderer, media] = await Promise.all([
    audio(), ...(nativeRenderer() ? [] : [landscapes(), scenery()]),
  ]);
  if (typeof mixer.soundscape !== 'function') {
    audio.discard?.(mixer);
    throw new Error('Missing scene audio.');
  }
  if (renderer) {
    if (typeof renderer.bindScenery !== 'function') {
      landscapes.discard?.(renderer);
      throw new Error('Missing landscape renderer.');
    }
    try {
      createStage = renderer.bindScenery(media);
    } catch (error) {
      scenery.discard?.(media);
      throw error;
    }
  }
  soundscape = mixer.soundscape;
}

export function open(page, action) {
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const noMotion = () => reduced.matches;
  const controls = panel(page);
  const { dialog, ui } = controls;
  const { canvas } = ui;
  const events = new AbortController();
  const { signal } = events;
  const dark = () => ui.style.value === 'cinematic' || getComputedStyle(document.documentElement).colorScheme === 'dark';
  let inspecting=false, checking=false, raiseCount=0;
  let stage, animation, idleTimer, lastTime, pointer, signature, chart, selected, failed;
  let elapsed = 0, duration = 1600;
  let status = '', target, suspended = false;
  let clock = 0, soundAngle = 0, lastAmbient = 0, lastAction = 0;
  let tourTimer, tourStep = false, cameraManipulating = false, inMotion = false;
  const fingers = new Map();
  const metal = nativeRenderer();
  let playID = 0;
  const output = openOutput(ui, metal, invalidate);
  const rate = displayRate(metal ? null : nativeBridge(), window, signal, () => {
    if (output.active) invalidate();
  });
  const meter = frameMeter();
  const budget = frameBudget();
  let gpuMs = 0, gpuSamples = 0;
  const showLegend = legend(ui, id => readings.select(id));
  let heatView = 'dial';
  const weekdays = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  function resetMeter() {
    meter.reset();
    stage?.resetTiming();
    gpuMs = gpuSamples = 0;
  }
  const active = () => !signal.aborted && dialog.open && !document.hidden && !suspended;
  const magnified = () => Math.abs((window.visualViewport?.scale ?? 1) - 1) > 0.01;
  const aligned = () => (!metal && dialog.dataset.mode !== 'duo') || !magnified();
  const zoomMessage = metal ? 'Return to 100% zoom to align the 3D view.' : 'Return to 100% zoom to align the fold.';
  const on = (element, key, fn) => element?.addEventListener(key, fn, { signal });
  const say = message => { ui.notice.textContent = aligned() ? message : zoomMessage; };
  const scoreFor = show => show?.id === 'models' && show.kind === 'stack' ? 'beams' : show?.kind;
  const sound = soundscape(controls, active, invalidate);
  const direct = manipulation({
    stays: !!metal,
    cue: sound.cue,
    cancelGestures: sound.cancelGestures,
    hit(x, y, pressedAt) {
      if (inspecting) return setCloseup(false);
      return stage?.point(x, y, pressedAt, true);
    },
    cancelPick: () => stage?.cancelPick?.(),
    picked(hit, x) {
      if (checking || !hit?.item || !active() || !aligned() || !ui.sheet.hidden) return;
      if (hit.item.id === selected) sound.cue('tap', x - 0.5);
      readings.select(hit.item.id);
    },
    changed: invalidate,
  });
  const motion = createMotion(invalidate, text => {
    status = text;
    say(text);
    if (metal) trackingButton();
  }, hand);
  const quiet = metal && quietControls(controls, () => active() && aligned() && !checking && !awaitingAlignment
    && ui.metalLoading.hidden && ui.sheet.hidden && ui.empty.hidden && window.aacNativeHinge?.assistive !== true, coverGlass, signal);
  const calibration = calibrate(controls, signal, invalidate, (centerSide, viewpointOnly) => {
    if (centerSide) direct.straighten();
    else direct.cancel(true);
    motion.recenter(centerSide, viewpointOnly, calibration.view(true));
  }, say);
  const { config } = calibration;
  if (noMotion()) controls.choose(ui.fx, 'intro');
  const observer = new ResizeObserver(resize);

  function stopTour() {
    clearTimeout(tourTimer);
    tourTimer = null;
    controls.toggle('tour', false);
  }

  function playTour() {
    if (!active() || !aligned() || ui.after.disabled) return stopTour();
    controls.toggle('tour', true);
    tourTimer = setTimeout(() => {
      if (!active() || !ui.sheet.hidden || !aligned()) return stopTour();
      tourStep = true;
      try {
        readings.travel(1);
      } finally {
        tourStep = false;
      }
      playTour();
    }, 5900);
  }

  function hand(gesture, error, data) {
    if (error) {
      ui.gestures.checked = config.gestures = false;
      ui.handError.hidden = false;
      ui.handError.textContent = error;
      direct.cancel();
      motion.hands();
      return;
    }
    if (checking || !active() || !aligned() || !ui.sheet.hidden || pointer || !config.gestures) return;
    if (data) {
      if (gesture !== 'release' && gesture !== 'cancel') stopTour();
      cameraManipulating = true;
      direct.accept(gesture, data);
    } else if (gesture === 'replay') restart();
    else readings.travel(gesture === 'next' ? 1 : -1);
  }

  function dispatch(key, value = '') {
    if (!signal.aborted) action(key, value);
  }

  function clearInput(reset) {
    pointer = null;
    for (const id of fingers.keys()) {
      if (canvas.hasPointerCapture(id)) canvas.releasePointerCapture(id);
    }
    fingers.clear();
    ui.position.style.transform = '';
    wheelAt = switchedAt = -Infinity;
    wheelDelta = 0;
    cameraManipulating = inMotion = false;
    direct.cancel(reset);
  }

  function halt() {
    stage?.pause?.();
    sound.stop();
    stopTour();
    clearInput(true);
    output.suspend();
    rate.release();
    resetMeter();
    budget.reset();
    clearTimeout(idleTimer);
    if (animation != null) cancelAnimationFrame(animation);
    animation = lastTime = null;
    motion.stop(false);
    trackingButton();
  }

  function dispose() {
    if (signal.aborted) return;
    events.abort();
    observer.disconnect();
    output.dispose();
    halt();
    dialog.close();
    dialog.remove();
    stage?.dispose();
    stage = null;
  }

  function fail() {
    if (signal.aborted || failed) return;
    failed = true;
    dispatch('failed');
    dispose();
  }

  function invalidate() {
    if (!active()) return;
    if (quiet) quiet.check();
    if (!aligned()) {
      if (dialog.dataset.aligned !== 'false') {
        dialog.dataset.aligned = 'false';
        halt();
        ui.track.disabled = true;
        say(zoomMessage);
      }
      return;
    }
    if (dialog.dataset.aligned === 'false') {
      dialog.dataset.aligned = 'true';
      ui.track.disabled = false;
      say('');
      stage?.resize();
      output.resume(stage?.supportsExtended);
    }
    if (animation == null) animation = requestAnimationFrame(draw);
  }

  function resize() {
    if (!active()) return;
    calibration.sizeChanged();
    const vv = window.visualViewport;
    if (!aligned()) return invalidate();
    if (vv && !magnified()) {
      dialog.style.setProperty('--hx-h', vv.height + 'px');
      dialog.style.setProperty('--hx-top', vv.offsetTop + 'px');
    }
    controls.amount();
    stage?.resize();
    invalidate();
  }

  let depthAdjusted = false;
  function depthMode(on) {
    if (on === checking || on && (!metal || !aligned() || config.mode !== 'duo')) return;
    if (on) sheet();
    stopTour();
    clearInput(false);
    checking = on;
    if (on) ++raiseCount;
    dialog.dataset.depth = String(on);
    ui.depth.hidden = !on;
    ui.depthSide.value = String(config.eyeX);
    depthAdjusted = false;
    if (on) sound.pause();
    trackingButton();
    stage?.resize();
    invalidate();
    (on ? ui.depthReturn : ui.calibrate).focus({preventScroll:true});
  }

  function trackingButton() {
    if (checking) {
      ui.depthSide.hidden = motion.running;
      ui.depthTrace.hidden = !motion.running;
      ui.depthMirror.disabled = !motion.running;
      ui.depthMirror.setAttribute('aria-pressed', String(config.mirror));
      const help = motion.running
        ? 'Sit at your usual height and lean slowly. The base should stay still as the globe passes the stars.'
        : 'Open the Duo to about 130° and tap Track, or use the slider to preview each side.';
      if (ui.depthHelp.textContent !== help) ui.depthHelp.textContent = help;
    }
    const label = motion.running ? 'Stop' : 'Track';
    const flipped = ui.track.getAttribute('aria-label') !== label;
    ui.track.querySelector('span').textContent = label;
    ui.track.setAttribute('aria-label', label);
    ui.track.setAttribute('aria-pressed', String(motion.running));
    if (quiet && flipped) quiet.update();
  }

  let awaitingAlignment = false;
  function draw(now) {
    animation = null;
    if (!active() || !stage) return;
    if (!aligned()) return invalidate();
    if (checking && config.mode !== 'duo') depthMode(false);
    const live = !checking && !!chart && ui.fx.value === 'live' && !noMotion() && ui.sheet.hidden;
    const ambientFast = live && (ui.sustain.checked || now - lastAction < 3200);
    const responsive = motion.running || !!pointer || stage.changing || ambientFast;
    const fast = responsive || inMotion || elapsed < duration;
    rate.preferFast(fast, output.active);
    if (!metal && live && !fast && now - lastAmbient < 31) return invalidate();
    lastAmbient = now;
    const begin = performance.now();
    const delta = lastTime == null ? 0 : Math.max(0, now - lastTime);
    lastTime = now;
    elapsed = noMotion() ? duration : Math.min(duration, elapsed + Math.min(delta, 65));
    if (!metal && (live || (ui.fx.value === 'intro' && elapsed < duration))) clock += Math.min(delta, 65) / 1000;
    const view = calibration.view(motion.running);
    const reading = motion.sample(begin, delta || 16, view);
    if (checking && motion.running) {
      ui.headDot.hidden = !reading.valid;
      if (reading.valid) ui.depthSide.value = String(reading.eye.x);
      const position = 50 + reading.eye.x * 50 / (config.auto ? measuredSide : 70);
      ui.headDot.style.left = `clamp(7px, ${position}%, 100% - 7px)`;
    }
    if (cameraManipulating && (!motion.running || !reading.valid || !config.gestures)) {
      direct.cancel();
      cameraManipulating = false;
    }
    const manipulation = direct.sample(begin, delta, noMotion());
    if (inspecting && direct.expanded) setCloseup(false);
    manipulation.inspect=inspecting;
    soundAngle=manipulation.angle*(1-manipulation.spread);
    inMotion = manipulation.active;
    controls.toggle('expand', direct.expanded);
    try {
      stage.resolution(budget.scale);
      output.adapt(rate.headroom, delta);
      const plan = metal && {duration, replay: playID, fast: responsive || inMotion || elapsed < duration, live, ambience: !checking && ui.ambience.checked, intro: !checking && ui.fx.value === 'intro',
        reduced: noMotion(), tracking: motion.running, poseStatusOnly: !checking, dark: dark()};
      if (checking) ui.depthRaise.hidden = noMotion() || ui.fx.value === 'off';
      const layout = frameLayout(view, ui, motion, metal, checking, depthAdjusted, raiseCount);
      if (!stage.frame(layout, reading.eye, elapsed / duration, clock, ui.fx.value !== 'off', noMotion() ? 500 : delta, manipulation, output, plan)) {
        stage.pause?.();
        output.suspend();
        rate.release();
        awaitingAlignment = true;
        say('Recalibrate to align both displays.');
        if (quiet) quiet.check();
        return;
      }
    } catch {
      fail();
      return;
    }
    if (awaitingAlignment) {
      awaitingAlignment = false;
      output.resume(stage.supportsExtended);
      if (ui.notice.textContent === 'Recalibrate to align both displays.') say('');
    }
    if (!metal) sound.frame(stage.soundTime ?? clock, live || (!noMotion() && ui.fx.value === 'intro' && elapsed < duration), inspecting, soundAngle, stage.soundPan, stage.soundLevels, stage.soundKind);
    const moving = elapsed < duration;
    const state = moving ? 'revealing' : stage.changing ? 'moving' : 'still';
    if (dialog.dataset.motion !== state) dialog.dataset.motion = state;
    if (motion.running) {
      const text = reading.valid ? status : reading.age == null ? status : 'Looking for a face';
      if (ui.notice.textContent !== text) say(text);
    }
    if (metal) {
      clearTimeout(idleTimer);
      if (moving || pointer || manipulation.active || (checking && motion.running)) return invalidate();
      lastTime = null;
      if (!motion.running && !stage.changing && !ui.sustain.checked && ambientFast) {
        idleTimer = setTimeout(invalidate, Math.max(0, lastAction + 3200 - now));
      }
      return;
    }
    const running = moving || stage.changing || motion.running || live || pointer || manipulation.active || output.changing;
    const cpu = performance.now() - begin;
    meter.add(delta, cpu);
    if (Number.isFinite(stage.gpu)) {
      gpuMs += stage.gpu;
      gpuSamples++;
    }
    budget.sample({ interval: delta, cpu, gpu: stage.gpu, moving: fast,
      maximumHz: window.aacNativeHinge?.maximumFramesPerSecond, nativeHz: rate.nativeHz });
    const report = meter.read(!running);
    if (report) {
      const stats = [
        report.fps.toFixed(0) + ' fps submitted',
        report.p95.toFixed(1) + ' ms p95 interval',
        report.cpu.toFixed(1) + ' ms CPU/frame',
        gpuSamples > 0 && (gpuMs / gpuSamples).toFixed(1) + ' ms GPU/frame',
        Math.round(budget.scale * 100) + '% resolution',
        rate.nativeHz && rate.nativeHz.toFixed(0) + ' Hz native clock',
        Number.isFinite(reading.inferenceMs) && reading.inferenceMs.toFixed(0) + ' ms inference',
        reading.valid && reading.age.toFixed(0) + ' ms pose age',
      ];
      ui.stats.textContent = 'Last sample · ' + stats.filter(Boolean).join(' · ');
      gpuMs = gpuSamples = 0;
      ui.cadence.textContent = report.fps.toFixed(0) + ' fps · ' + report.p95.toFixed(1) + ' ms p95';
    }
    if (report || !running) trackingButton();
    if (running) invalidate();
    else {
      lastTime = null;
      rate.preferFast(false, output.active);
    }
  }

  function replay(ms = 1960) {
    if (!aligned()) return;
    duration = ms;
    playID++;
    dialog.dataset.motion='revealing';
    clock = 0;
    if (metal) sound.pause(true);
    elapsed = 0;
    lastTime = null;
    lastAction = performance.now();
    resetMeter();
    invalidate();
  }

  function heatBar(next, item) {
    ui.hourSummary.hidden = ui.heatBar.hidden = next?.kind !== 'heat';
    if (ui.heatBar.hidden) {
      ui.weekStrip.hidden=true;
      dialog.dataset.hourDetails='false';
      ui.hourSummary.setAttribute('aria-expanded','false');
      return next;
    }
    const peak = heatPeak(next);
    const hour = next.items.find(i => i.id === item);
    for (const key of ['day', 'dial', 'map', 'city']) ui[key].setAttribute('aria-pressed', String(key === heatView));
    ui.weekday.parentElement.hidden = heatView === 'map';
    ui.hour.parentElement.hidden = heatView === 'map';
    ui.heatBar.dataset.view = heatView;
    const amount = hour.value == null ? hour.text : hour.text + (next.unit === 'tokens' ? ' tokens' : '') + ' total';
    ui.hourInterval.textContent=hourInterval(hour);
    ui.hourCost.textContent=hour.text;
    ui.hourMetric.textContent=(next.unit==='tokens'?'Total tokens':'Estimated cost')+
      (hour.state==='partial'?' · partial':hour.cached||hour.state==='cached'?' · cached':'');
    ui.hourSummary.title=hourInterval(hour)+' · '+amount;
    ui.hourSummary.setAttribute('aria-label',ui.hourSummary.title+' · Reading details');
    dialog.dataset.hourView=heatView;
    ui.weekStrip.hidden = heatView === 'map';
    for (const day of ui.weekStrip.children) {
      const row = Number(day.dataset.row);
      day.disabled = !next.items.some(i => i.row === row);
      day.setAttribute('aria-pressed',String(hour.row === row));
    }
    controls.choose(ui.hour, hour.id, next.items.filter(i => i.row === hour.row)
      .sort((a,b) => a.col - b.col).map(i => [i.id, hourStart(i)]));
    controls.choose(ui.weekday, String(hour.row), weekdays.flatMap((day, row) =>
      next.items.some(i => i.row === row) ? [[String(row), day]] : []));
    ui.peak.disabled = !peak;
    ui.peak.querySelector('span').textContent = peak ? 'Peak ' + peak.text : 'No readings';
    ui.peak.title = peak ? 'Highest weekday and hour total in this range · ' + peak.label + ' · ' + peak.text : 'No recorded hours';
    ui.peak.setAttribute('aria-label', ui.peak.title);
    return { ...next, heatView };
  }

  function renderKey(next, item) {
    return JSON.stringify([ui.style.value, dark(), next?.id, next?.max, next?.unit, next?.kind, next?.heatView, item,
      next?.items.map(i => [i.id, i.value, i.text, i.label, i.state, i.cached, i.owner, i.provider, i.share, i.at, i.end, i.series, i.row, i.col, i.color, i.stackTotal, i.exact])]);
  }

  function prepare(next, item) {
    if (!stage?.prepare || !active() || !aligned()) return;
    const candidate = next.kind === 'heat' ? { ...next, heatView } : next;
    if (signature !== renderKey(candidate, item)) {
      return stage.prepare(candidate, item, ui.style.value, dark());
    }
  }

  function render(next, item, reason, direction) {
    dialog.dataset.style = ui.style.value;
    if (!next || ui.after.disabled || (reason !== 'refresh' && !tourStep)) stopTour();
    if (reason === 'exhibit') direct.straighten();
    else if (reason === 'entry' || reason === 'filter') direct.cancel(true);
    sound.place(scoreFor(next));
    ui.tour.disabled = !next || ui.after.disabled;
    ui.expand.disabled = !next;
    ui.closeup.hidden = !next;
    if (reason!=='refresh' || !next) setCloseup(false);
    if (reason === 'selection') {
      lastAction = performance.now();
      sound.cue('tap', direction);
    } else if (reason === 'exhibit' || reason === 'filter') sound.cue('chart', direction);
    else if (reason === 'style') sound.cue('style');
    showLegend(next, item, dark());
    chart = heatBar(next, item);
    selected = item;
    const key = renderKey(chart, item);
    if (stage && signature !== key) {
      try {
        stage.set(chart, item, ui.style.value, dark(), reason, direction);
        if (stage.changing) dialog.dataset.motion='moving';
        signature = key;
      } catch {
        fail();
        return;
      }
    }
    dialog.dataset.kind = chart?.kind || 'empty';
    if (['entry', 'exhibit', 'style', 'filter'].includes(reason)) {
      if (!ui.detail.hidden) ui.heading.textContent = chart?.label || 'Details';
      replay(reason === 'filter' ? 920 : reason === 'entry' ? 2150 : 1800);
    }
    else invalidate();
  }

  function sheet(kind) {
    const visible = !!kind;
    if (visible) {
      stopTour();
      clearInput(false);
    } else if (dialog.dataset.sheet === 'settings' && ui.notice.textContent.startsWith('Screen changed.')) say('');
    ui.sheet.hidden = ui.curtain.hidden = !visible;
    ui.sheet.scrollTop = 0;
    ui.settings.hidden = kind !== 'settings';
    ui.detail.hidden = kind !== 'detail';
    ui.heading.textContent = kind === 'settings' ? 'Calibration' : chart?.label || 'Details';
    dialog.dataset.sheet = kind || '';
    invalidate();
    dialog.querySelector('.hx-ui').inert = visible;
    if (visible) {
      target = document.activeElement;
      ui.done.focus({ preventScroll: true });
    } else {
      target?.focus({ preventScroll: true });
      target = null;
    }
  }

  function coverGlass() {
    stage?.cover?.(dialog.open && (quiet?.alone ? 'alone' : true));
  }

  function inspect(account) {
    sheet();
    halt();
    dialog.close();
    if (quiet) quiet.update();
    coverGlass();
    dispatch(account ? 'details' : 'inspect', account);
  }

  const readings = createReadings(page, controls, {
    render, action: dispatch, inspect, detail: () => sheet('detail'), dark, prepare, signal,
  });
  function show() {
    if (signal.aborted || dialog.open) return;
    try {
      if (!dialog.isConnected) document.body.append(dialog);
      dialog.showModal();
      if (!stage) {
        stage = metal ? nativeStage(controls, metal, invalidate, fail, data => {
          if (data.replay !== playID) return;
          if (Number.isFinite(data.audioClock)) {
            if (data.audioClock < clock || !active()) return;
            clock = data.audioClock;
            sound.frame(Number.isFinite(data.soundTime) ? data.soundTime : clock, !checking && data.playing === true && !noMotion() && ui.sheet.hidden, inspecting, soundAngle, data.soundPan, data.soundLevels, data.soundKind);
            return;
          }
          if (Number.isFinite(data.progress)) elapsed = Math.max(elapsed, data.progress * duration);
        }) : createStage(canvas, invalidate, fail);
        observer.observe(canvas);
        for (const el of dialog.querySelectorAll('.hx-title, .hx-notice, .hx-heat, .hx-week, .hx-keys, .hx-dock')) observer.observe(el);
      }
      coverGlass();
      readings.refresh('resume');
      resize();
      if (active() && aligned()) output.resume(stage.supportsExtended);
      ui.exit.focus({preventScroll: true});
      if (quiet) quiet.update();
    } catch {
      fail();
    }
  }

  function suspend() {
    if (!dialog.open || suspended) return;
    suspended = true;
    if (motion.running) say('Camera paused. Tap Track to resume.');
    halt();
  }

  function resume() {
    if (!suspended || document.hidden) return;
    suspended = false;
    lastTime = null;
    resize();
    if (active() && aligned()) output.resume(stage?.supportsExtended);
    if (quiet) quiet.release();
  }

  on(window, 'resize', resize);
  on(window.visualViewport, 'resize', resize);
  on(window.visualViewport, 'scroll', resize);
  on(window, 'orientationchange', resize);
  on(window, 'pagehide', suspend);
  on(window, 'pageshow', resume);
  on(document, 'visibilitychange', () => document.hidden ? suspend() : resume());
  on(matchMedia('(prefers-color-scheme: dark)'), 'change', () => readings.refresh('theme'));
  on(reduced, 'change', invalidate);
  on(canvas, 'webglcontextlost', event => {
    event.preventDefault();
    fail();
  });
  on(dialog, 'cancel', e => {
    e.preventDefault();
    if (checking) depthMode(false);
    else if (ui.sheet.hidden && inspecting) setCloseup(false);
    else if (ui.sheet.hidden) dispatch('exit');
    else sheet();
  });
  on(dialog, 'keydown', e => {
    if (checking || !ui.sheet.hidden || e.target.tagName === 'SELECT') return;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault();
      readings.step(e.key === 'ArrowLeft' ? -1 : 1);
    } else if (['PageUp', 'PageDown', 'ArrowUp', 'ArrowDown'].includes(e.key)) {
      e.preventDefault();
      if (!e.repeat) readings.travel(e.key.endsWith('Up') ? -1 : 1);
    }
  });
  let wheelDelta = 0, wheelAt = -Infinity, switchedAt = -Infinity;
  dialog.addEventListener('wheel', e => {
    if (checking || !ui.sheet.hidden || e.ctrlKey || e.metaKey || !active() || !aligned()) return;
    e.preventDefault();
    const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
    if (e.timeStamp - wheelAt > 150 || delta * wheelDelta < 0) wheelDelta = 0;
    wheelAt = e.timeStamp;
    if (wheelAt - switchedAt < 520) return;
    wheelDelta += delta * (e.deltaMode === 0 ? 1 : e.deltaMode === 1 ? 16 : 100);
    if (Math.abs(wheelDelta) >= 60) {
      readings.travel(Math.sign(wheelDelta));
      wheelDelta = 0;
      switchedAt = wheelAt;
    }
  }, { signal, passive: false });
  function finger(e) {
    const rect = canvas.getBoundingClientRect();
    return {
      x: (e.clientX - rect.left) / rect.width, y: (e.clientY - rect.top) / rect.height, time: performance.now(),
    };
  }
  function pair() {
    const [a, b] = fingers.values();
    const span = Math.hypot(a.x - b.x, (a.y - b.y) * canvas.clientHeight / canvas.clientWidth);
    direct.accept('pair', { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, span, time: performance.now() }, true);
  }
  on(canvas, 'pointerdown', e => {
    if (checking || e.button !== 0 || !active() || !aligned() || !ui.sheet.hidden || fingers.size >= 2) return;
    if (!e.isPrimary && (e.pointerType !== 'touch' || fingers.size !== 1)) return;
    stopTour();
    cameraManipulating = false;
    direct.release(performance.now(), true);
    canvas.setPointerCapture(e.pointerId);
    const start = finger(e);
    fingers.set(e.pointerId, start);
    if (fingers.size === 2) {
      pointer = { drag: 'pair' };
      return pair();
    }
    pointer = {id: e.pointerId, x: e.clientX, y: e.clientY, since: e.timeStamp, start, eyeX: config.eyeX, eyeY: config.eyeY};
    if (!inspecting) start.pressedAt = stage?.press?.(start.x, start.y, e.timeStamp);
    invalidate();
  });
  on(canvas, 'pointermove', e => {
    if (fingers.has(e.pointerId)) fingers.set(e.pointerId, finger(e));
    if (pointer?.drag === 'pair' && fingers.size === 2) return pair();
    if (pointer?.id !== e.pointerId) return;
    lastAction = performance.now();
    const dx = e.clientX - pointer.x, dy = e.clientY - pointer.y;
    if (!pointer.drag && Math.hypot(dx, dy) > 7) {
      pointer.drag = e.timeStamp - pointer.since >= 260 ? 'look'
        : Math.abs(dy) > Math.abs(dx) * 1.4 ? 'slide' : 'spin';
      if (pointer.drag === 'spin') direct.accept('pinch', pointer.start, true);
    }
    if (pointer.drag === 'spin') direct.accept('pinch', fingers.get(e.pointerId), true);
    if (pointer.drag === 'look') calibration.drag(pointer.eyeX + dx * 210 / canvas.clientWidth, pointer.eyeY - dy * 280 / canvas.clientHeight);
    if (pointer.drag === 'slide') ui.position.style.transform = 'translateY(' + Math.tanh(dy / 90) * 6 + 'px)';
  });
  on(canvas, 'pointerup', e => {
    if (!fingers.delete(e.pointerId)) return;
    ui.position.style.transform = '';
    if (pointer?.drag === 'pair') {
      direct.release(performance.now());
      pointer = null;
      return;
    }
    if (pointer?.id !== e.pointerId || !aligned() || !active()) return;
    const dy = e.clientY - pointer.y;
    if (pointer.drag === 'slide' && Math.abs(dy) > 40) readings.travel(dy < 0 ? 1 : -1);
    else if (pointer.drag === 'spin') direct.release(performance.now());
    else if (!pointer.drag) direct.tap(pointer.start.pressedAt == null ? finger(e) : pointer.start, performance.now());
    pointer = null;
  });
  on(canvas, 'lostpointercapture', e => {
    if (!fingers.delete(e.pointerId)) return;
    if (pointer?.drag === 'pair' || pointer?.id === e.pointerId) {
      direct.release(performance.now(), true);
      pointer = null;
    }
    ui.position.style.transform = '';
  });

  ui.handOptions.hidden = !nativeBridge();
  ui.gestures.onchange = () => {
    ui.handError.hidden = true;
    config.gestures = ui.gestures.checked;
    direct.cancel();
    motion.hands();
  };
  ui.track.onclick = () => {
    if (!active() || !aligned()) return;
    if (motion.running) {
      depthAdjusted = false;
      motion.stop();
      status = '';
      say(checking ? '' : 'Manual view · drag to look around');
    } else {
      motion.start(calibration.view(true));
    }
    trackingButton();
    invalidate();
  };
  ui.exit.onclick = () => dispatch('exit');
  ui.depthCheck.onclick = () => depthMode(true);
  ui.depthRaise.onclick = () => { ++raiseCount; invalidate(); };
  ui.tabletop.onchange = invalidate;
  ui.depthReturn.onclick = () => depthMode(false);
  ui.depthCenter.onclick = () => {
    depthAdjusted = true;
    ui.depthSide.value = '0';
    calibration.center();
  };
  ui.depthMirror.onclick = () => {
    ui.mirror.checked = !ui.mirror.checked;
    ui.mirror.onchange();
    trackingButton();
  };
  ui.depthSide.oninput = () => { depthAdjusted = true; invalidate(); };
  ui.calibrate.onclick = () => {
    depthMode(false);
    sheet('settings');
  };
  ui.done.onclick = ui.curtain.onclick = () => sheet();
  function setCloseup(on) {
    if (on===inspecting) return;
    inspecting=on;
    sound.focus(on);
    ui.closeup.setAttribute('aria-pressed',String(on));
    ui.closeup.title=on ? 'Return to overview' : 'Close-up';
    ui.closeup.setAttribute('aria-label',ui.closeup.title);
    ui.closeup.querySelector('span').textContent=on?'Overview':'Close-up';
    ui.closeup.querySelector('path').setAttribute('d',on
      ? 'M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10M15 15L21 21 M7 10H13'
      : 'M17 10A7 7 0 1 1 3 10A7 7 0 0 1 17 10M15 15L21 21 M7 10H13 M10 7V13');
    dialog.dataset.inspect=String(on);
    dialog.dataset.motion='moving';
    lastAction=performance.now();
    invalidate();
  }
  ui.closeup.onclick=()=>{
    stopTour();
    direct.cancel(true);
    setCloseup(!inspecting);
    sound.cue('tap');
  };
  function restart() {
    setCloseup(false);
    if (!aligned()) return;
    sound.cue('replay');
    stopTour();
    direct.cancel(true);
    stage?.restart();
    replay();
  }
  ui.replay.onclick = restart;
  ui.expand.onclick = () => {
    setCloseup(false);
    stopTour();
    direct.expand(!direct.expanded);
    lastAction = performance.now();
  };
  ui.tour.onclick = () => {
    if (tourTimer != null) return stopTour();
    restart();
    playTour();
  };
  ui.style.onchange = () => readings.refresh('style');
  for (const view of ['day', 'dial', 'map', 'city']) ui[view].onclick = () => {
    if (heatView === view || chart?.kind !== 'heat') return;
    heatView = view;
    direct.straighten();
    readings.refresh('style');
  };
  ui.peak.onclick = () => {
    const peak = heatPeak(chart);
    if (peak) readings.select(peak.id);
  };

  ui.hour.onchange = () => { if (chart?.kind === 'heat') readings.select(ui.hour.value); };
  ui.hourSummary.onclick=()=>{
    const expanded=dialog.dataset.hourDetails!=='true';
    dialog.dataset.hourDetails=String(expanded);
    ui.hourSummary.setAttribute('aria-expanded',String(expanded));
    stage?.resize();
    invalidate();
  };
  ui.weekStrip.onclick = event => {
    const choice=event.target.closest('[data-row]');
    if (!choice || choice.disabled) return;
    ui.weekday.value = choice.dataset.row;
    ui.weekday.onchange();
  };
  ui.weekday.onchange = () => {
    if (chart?.kind !== 'heat') return;
    const options = chart.items.filter(i => i.row === Number(ui.weekday.value));
    const hour = chart.items.find(i => i.id === selected)?.col;
    const next = options.find(i => i.col === hour) ?? options[0];
    if (next) readings.select(next.id);
  };
  ui.fx.onchange = invalidate;
  ui.sustain.onchange = invalidate;
  ui.diagnostics.onchange = () => {
    ui.cadence.hidden = !ui.diagnostics.checked;
    invalidate();
  };
  ui.grid.onchange = () => { dialog.dataset.grid = ui.grid.value; invalidate(); };
  dialog.dataset.grid = 'lines';
  return { update: readings.update, health: readings.health, show, dispose };
}
