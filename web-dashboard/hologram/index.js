import { measuredEye, measuredSide } from './eye.js';
import { panel } from './panel.js';
import { hourStart, weekdays } from './guides.js';
import { calibrate } from './calibration.js';
import { createMotion, nativeBridge } from './pose.js';
import { createReadings, heatPeak } from './readings.js';
import { displayRate, frameMeter } from './cadence.js';
import { manipulation } from './direct.js';
import { createMenus } from './menus.js';
import { frameBudget } from './budget.js';
import { displayHighlights } from './highlights.js';
import { controlsFade, quietControls } from './quiet.js';
import { metalOutput, nativeStage } from './swift.js';

let soundscape, createStage;

function nativeRenderer() {
  return window.aacNativeHinge?.metal === 1 && nativeBridge();
}

const foldedView = { reference: 'margin' };
const foldedFollow = { viewResponse: 'window', gentle: true, headShare: 0.55 };
const usualIntensity = '80';
const grids = ['lines', 'dots', 'off'];
const misaligned = 'Go back to the recommended values in Fine tuning to align both displays.';
const leaning = 'Lean left and right. The base should stay still while the rings move.';
const preview = 'Open to about 130° and tap Track, or move the slider.';

export function frameLayout(config, ui, motion, metal, checking, depthAdjusted, raiseCount) {
  const measured = metal && config.mode === 'duo' && measuredEye(config);
  if (checking) return {
    ...config, ...measured && { viewResponse: 'window' }, instrument: true, grid: ui.depthGrid.value, raise: ui.depthRaise.hidden ? 0 : raiseCount,
    manualSide: !motion.running && (depthAdjusted || motion.manualCenter),
    eyeX: motion.running ? config.eyeX : Number(ui.depthSide.value),
  };
  if (!metal) return { ...config, grid: ui.grid.value };
  const chart = { ...config, grid: ui.grid.value, ...motion.manualCenter && { manualSide: true } };
  if (config.mode !== 'duo' || !ui.tabletop.checked) return chart;
  return {
    ...chart, ...foldedView, tabletop: true,
    ...measured && foldedFollow,
  };
}

export function openOutput(ui, metal, invalidate) {
  const { brilliance } = ui;
  const mark = () => brilliance.toggleAttribute('data-changed', brilliance.value !== usualIntensity);
  brilliance.value = usualIntensity;
  brilliance.restore = () => {
    brilliance.value = usualIntensity;
    brilliance.oninput();
    mark();
  };
  brilliance.addEventListener('input', mark);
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
  let inspecting=false, checking=false, followed=false, raiseCount=0;
  let stage, animation, idleTimer, lastTime, pointer, signature, chart, selected, failed;
  let elapsed = 0, duration = 1600;
  let status = '', suspended = false;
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
  let heatView = 'dial';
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
  const say = message => {
    const text = aligned() ? message : zoomMessage;
    if (ui.notice.textContent !== text) ui.notice.hidden = false;
    ui.notice.textContent = text;
    if (checking) guide();
  };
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
    && ui.metalLoading.hidden && ui.sheet.hidden && ui.empty.hidden && controlsFade(), coverGlass, signal);
  const calibration = calibrate(controls, signal, invalidate, (centerSide, viewpointOnly, reshaped) => {
    if (reshaped) clearInput(true);
    else if (centerSide) direct.straighten();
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
        ui.track.disabled = ui.depthTrack.disabled = true;
        say(zoomMessage);
      }
      return;
    }
    if (dialog.dataset.aligned === 'false') {
      dialog.dataset.aligned = 'true';
      ui.track.disabled = ui.depthTrack.disabled = false;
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
    if (on === checking || on && (calibration.obstacle() || !aligned())) return;
    if (on) menus.close();
    stopTour();
    clearInput(false);
    checking = on;
    if (on) ++raiseCount;
    dialog.dataset.depth = String(on);
    ui.depth.hidden = !on;
    further(false);
    if (on && !motion.running) say('');
    ui.depthSide.value = String(config.eyeX);
    depthAdjusted = false;
    if (on) sound.pause();
    trackingButton();
    stage?.resize();
    invalidate();
    (on ? ui.depthReturn : ui.settingsOpen).focus({preventScroll:true});
  }

  function trackingButton() {
    if (checking) {
      ui.depthSide.hidden = motion.running;
      ui.depthTrace.hidden = !motion.running;
      ui.depthMirror.disabled = !motion.running;
      ui.depthMirror.setAttribute('aria-pressed', String(config.mirror));
      guide();
    }
    const label = motion.running ? 'Stop' : 'Track';
    const flipped = ui.track.getAttribute('aria-label') !== label;
    for (const button of [ui.track, ui.depthTrack]) {
      button.querySelector('span').textContent = label;
      button.setAttribute('aria-label', label);
      button.setAttribute('aria-pressed', String(motion.running));
    }
    if (quiet && flipped) quiet.update();
  }

  function guide() {
    const { textContent: notice } = ui.notice;
    const help = !motion.running ? notice || preview : followed && !awaitingAlignment ? leaning : notice;
    if (ui.depthHelp.textContent !== help) ui.depthHelp.textContent = help;
  }

  function further(on) {
    ui.depthMain.hidden = on;
    ui.depthTools.hidden = !on;
  }

  let awaitingAlignment = false, shown = false;
  function draw(now) {
    animation = null;
    if (!active() || !stage) return;
    if (!aligned()) return invalidate();
    if (checking && calibration.obstacle()) depthMode(false);
    const live = !checking && !!chart && ui.fx.value === 'live' && !noMotion();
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
    followed = motion.running && reading.valid;
    if (checking) guide();
    if (checking && motion.running) {
      ui.headDot.hidden = !followed;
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
        say(misaligned);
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
      if (ui.notice.textContent === misaligned) say('');
    }
    if (!shown) {
      shown = true;
      window.aacKeepScenes?.(true);
    }
    if (!metal) sound.frame(stage.soundTime ?? clock, live || (!noMotion() && ui.fx.value === 'intro' && elapsed < duration), inspecting, soundAngle, stage.soundPan, stage.soundLevels, stage.soundKind);
    const moving = elapsed < duration;
    const state = moving ? 'revealing' : stage.changing ? 'moving' : 'still';
    if (dialog.dataset.motion !== state) dialog.dataset.motion = state;
    if (motion.running) {
      const text = reading.notice ?? status;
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
    ui.heatBar.hidden = next?.kind !== 'heat';
    if (ui.heatBar.hidden) return next;
    const hour = next.items.find(i => i.id === item);
    for (const choice of [ui.weekday, ui.hour]) choice.parentElement.hidden = heatView === 'map';
    controls.choose(ui.heatView, heatView);
    controls.choose(ui.hour, hour.id, next.items.filter(i => i.row === hour.row)
      .sort((a,b) => a.col - b.col).map(i => [i.id, hourStart(i)]));
    controls.choose(ui.weekday, String(hour.row), weekdays.flatMap((day, row) =>
      next.items.some(i => i.row === row) ? [[String(row), day]] : []));
    const peak = heatPeak(next);
    ui.peak.disabled = !peak;
    ui.peak.title = peak ? 'Highest weekday and hour total in this range · ' + peak.label + ' · ' + peak.text : 'No recorded hours';
    ui.peak.setAttribute('aria-label', ui.peak.title);
    return { ...next, heatView };
  }

  function renderKey(next, item) {
    return JSON.stringify([ui.style.value, dark(), next?.id, next?.max, next?.unit, next?.kind, next?.heatView, item,
      next?.items.map(i => [i.id, i.value, i.text, i.label, i.state, i.cached, i.owner, i.provider, i.share, i.at, i.end, i.series, i.row, i.col, i.color, i.ink, i.stackTotal, i.exact])]);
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
    controls.offer(!!next);
    if (reason === 'selection') {
      lastAction = performance.now();
      sound.cue('tap', direction);
    } else if (reason === 'exhibit' || reason === 'filter') sound.cue('chart', direction);
    else if (reason === 'style') sound.cue('style');
    chart = heatBar(next, item);
    selected = item;
    const key = renderKey(chart, item);
    let stays = false;
    if (stage && signature !== key) {
      try {
        stays = stage.set(chart, item, ui.style.value, dark(), reason, direction) === true && reason === 'style';
        if (stage.changing) dialog.dataset.motion='moving';
        signature = key;
      } catch {
        fail();
        return;
      }
    }
    if (!stays && (reason !== 'refresh' || !next)) setCloseup(false);
    dialog.dataset.kind = chart?.kind || 'empty';
    const renewed = ['entry', 'exhibit', 'style', 'filter'].includes(reason);
    menus.refresh();
    if (renewed && !stays) replay(reason === 'filter' ? 920 : reason === 'entry' ? 2150 : 1800);
    else invalidate();
  }

  const switched = key => ui[key].checked;
  function summarize() {
    ui.styleSummary.textContent = ui.style.value.replace(/^./, letter => letter.toUpperCase());
    ui.audioSummary.textContent = ['music', 'ambience', 'sounds'].some(switched) ? 'On' : 'Off';
    ui.tuningSummary.textContent = calibration.changed ? 'Changed' : '';
  }

  const menus = createMenus(controls, {
    signal,
    title: page => page === 'readings' && chart?.label,
    changed(page) {
      if (page) {
        stopTour();
        clearInput(false);
        summarize();
        readings.reveal(page);
      } else if (ui.notice.textContent.startsWith('Screen changed.')) say('');
      invalidate();
    },
  });

  function coverGlass() {
    stage?.cover?.(dialog.open && (quiet?.alone && !ui.diagnostics.checked ? 'alone' : true));
  }

  function inspect(account) {
    menus.close();
    halt();
    dialog.close();
    if (quiet) quiet.update();
    coverGlass();
    dispatch(account ? 'details' : 'inspect', account);
  }

  const readings = createReadings(page, controls, {
    render, action: dispatch, inspect, dark, prepare, signal,
  });
  function show() {
    if (signal.aborted || dialog.open) return;
    try {
      dialog.dataset.keys = String(!!document.activeElement?.matches(':focus-visible'));
      if (!dialog.isConnected) document.body.append(dialog);
      const root = document.documentElement;
      root.style.setProperty('--hx-scrollbar', innerWidth - root.clientWidth + 'px');
      dialog.showModal();
      if (!stage) {
        stage = metal ? nativeStage(controls, metal, invalidate, fail, data => {
          if (data.replay !== playID) return;
          if (Number.isFinite(data.audioClock)) {
            if (data.audioClock < clock || !active()) return;
            clock = data.audioClock;
            sound.frame(Number.isFinite(data.soundTime) ? data.soundTime : clock, !checking && data.playing === true && !noMotion(), inspecting, soundAngle, data.soundPan, data.soundLevels, data.soundKind);
            return;
          }
          if (Number.isFinite(data.progress)) elapsed = Math.max(elapsed, data.progress * duration);
        }) : createStage(canvas, invalidate, fail);
        observer.observe(canvas);
        for (const el of dialog.querySelectorAll('.hx-notice, .hx-dock')) observer.observe(el);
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
    else menus.close();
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
  });
  on(canvas, 'pointerup', e => {
    if (!fingers.delete(e.pointerId)) return;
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
  });

  ui.handOptions.hidden = ui.handHelp.hidden = !nativeBridge();
  ui.gestures.onchange = () => {
    ui.handError.hidden = true;
    config.gestures = ui.gestures.checked;
    direct.cancel();
    motion.hands();
  };
  ui.track.onclick = ui.depthTrack.onclick = () => {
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
  ui.depthMore.onclick = () => {
    further(true);
    ui.depthTools.querySelector('button:not([hidden])').focus({preventScroll:true});
  };
  ui.depthLess.onclick = () => {
    further(false);
    ui.depthMore.focus({preventScroll:true});
  };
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
  ui.depthGrid.onclick = () => {
    const { depthGrid } = ui;
    depthGrid.value = grids[(grids.indexOf(depthGrid.value) + 1) % grids.length];
    depthGrid.textContent = 'Grid: ' + depthGrid.value;
    invalidate();
  };
  ui.settingsOpen.onclick = () => {
    depthMode(false);
    menus.open('settings');
  };
  ui.chartOpen.onclick = () => menus.open('charts');
  ui.readingOpen.onclick = () => menus.open('readings');
  ui.moreOpen.onclick = () => menus.open('more');
  function setCloseup(on) {
    if (on===inspecting) return;
    inspecting=on;
    sound.focus(on);
    controls.toggle('closeup', on);
    dialog.dataset.motion='moving';
    lastAction=performance.now();
    invalidate();
  }
  ui.closeup.onclick=()=>{
    menus.close();
    stopTour();
    direct.cancel(true);
    setCloseup(!inspecting);
    sound.cue('tap');
  };
  function restart() {
    menus.close();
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
    menus.close();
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
  ui.heatView.onchange = () => {
    if (chart?.kind !== 'heat') return;
    heatView = ui.heatView.value;
    direct.straighten();
    readings.refresh('style');
  };
  ui.peak.onclick = () => {
    const peak = heatPeak(chart);
    if (peak) readings.select(peak.id);
  };

  ui.hour.onchange = () => { if (chart?.kind === 'heat') readings.select(ui.hour.value); };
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
    ui.cadence.hidden = ui.stats.hidden = !ui.diagnostics.checked;
    coverGlass();
    invalidate();
  };
  ui.grid.onchange = () => {
    dialog.dataset.grid = ui.grid.value;
    invalidate();
  };
  ui.grid.onchange();
  return { update: readings.update, health: readings.health, show, dispose };
}
