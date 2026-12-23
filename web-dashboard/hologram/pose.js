import { createTracker } from './tracker.js';
import { cameraDistance, displayWindow, eyeFilter, defaults } from './eye.js';
import { windowEye } from './window-eye.js';

export { clamp, cameraDistance, applyMotion } from './eye.js';

const patienceMs = 1000;
let generation = 0;

export function nativeBridge() {
  return globalThis.webkit?.messageHandlers?.aacHologram;
}

function nativeTracker({ onStatus, onPose, onError, onGesture }, config) {
  let revision = 0;
  let tracking = false;
  let lostAt, lastHint;
  let lastFace = -Infinity;
  let lastHand = -Infinity;
  const own = ++generation;
  const bridge = nativeBridge();
  const send = (action, handsOnly = false, centerSide = false, viewpointOnly = false) => {
    const { angle = defaults.angle, mode = defaults.mode, camera = 'top', auto = false, cameraMm = 33.5,
      trim = 0, rangeScale = 100, viewingEye = 'auto', mirror = false } = config;
    const manualEye = (config.eyeY ?? defaults.eyeY) !== defaults.eyeY || (config.eyeZ ?? defaults.eyeZ) !== defaults.eyeZ;
    bridge.postMessage({action, generation: own, revision, angle, mode, camera, auto, cameraMm, trim, rangeScale, viewingEye, mirror,
      gestures: !!config.gestures, ...(handsOnly && {handsOnly}), ...(centerSide && {centerSide}), ...(viewpointOnly && {viewpointOnly}), ...(manualEye && {manualEye})});
  };
  function receive({detail}) {
    if (detail?.generation !== own) return;
    if (detail.error) return onError(new Error(detail.error));
    if (detail.status === 'suspended' || detail.status === 'stopped') {
      return onError(new Error('Camera stopped. Tap Track to resume.'));
    }
    if (detail.revision !== revision) return;
    const { ageMs, sentAt, x, y, z } = detail;
    const age = ageMs + Math.max(0, Date.now() - sentAt);
    if (config.gestures && (detail.gesture || detail.gestureError)) {
      if (typeof detail.gestureError === 'string') return onGesture(null, detail.gestureError);
      if (![ageMs, sentAt].every(Number.isFinite) || ageMs < 0 || age >= 420) return;
      const { gesture, span } = detail;
      const time = performance.now() - age;
      if (time < lastHand) return;
      const ending = gesture === 'release' || gesture === 'cancel';
      if (!ending && (!tracking || performance.now() - lastFace >= 420)) return;
      if (['next', 'previous', 'replay'].includes(gesture)) {
        lastHand = time;
        onGesture(gesture);
      } else if (ending || age < 280
          && ['point', 'pinch', 'pair', 'tap'].includes(gesture)
          && [x, y].every(v => Number.isFinite(v) && v >= 0 && v <= 1)
          && (gesture !== 'pair' || Number.isFinite(span) && span >= 0 && span <= 1.8)) {
        lastHand = time;
        onGesture(gesture, null, { x, y, span, time, capturedAt: detail.capturedAt });
      }
      return;
    }
    if (detail.status && !tracking) onStatus('Finding the middle');
    if (typeof detail.valid !== 'boolean') return;
    const valid = detail.valid && [ageMs, sentAt, x, y, z].every(Number.isFinite) && ageMs >= 0 && age < 420;
    const now = performance.now();
    if (valid) {
      lastFace = now - age;
      if (!tracking && lastHint !== 'tracking') onStatus('Following your head');
      lastHint = 'tracking';
      lostAt = undefined;
    } else {
      if (tracking) {
        lastHint = 'Looking for a face';
        onStatus(lastHint);
      }
      lostAt ??= now;
      if (now-lostAt >= 380) {
        const hint = config.auto && config.mode==='duo' && config.camera!=='floor'
          ? config.angle<126 ? 'Tilt the upper half back toward 130–135°'
            : config.angle>139 ? 'Bring the upper half up toward 130–135°' : 'Look toward the upper camera'
          : 'Looking for a face';
        if (lastHint !== hint) onStatus(hint);
        lastHint = hint;
      }
    }
    tracking = valid;
    onPose({ valid, time: performance.now() - age, x, y, z, world: true });
  }
  return {
    start() {
      window.addEventListener('aac-native-pose', receive);
      send('start');
    },
    hands() {
      lastHand = -Infinity;
      revision++;
      send('recenter', true);
    },
    recenter(centerSide, viewpointOnly) {
      if (viewpointOnly) {
        revision++;
        return send('recenter', false, false, true);
      }
      tracking = false;
      lastHint = lostAt = undefined;
      lastFace = -Infinity;
      lastHand = -Infinity;
      onStatus('Finding the middle');
      revision++;
      send('recenter', false, centerSide);
    },
    stop() {
      window.removeEventListener('aac-native-pose', receive);
      send('stop');
    },
  };
}

export function createMotion(changed, message, gesture = () => {}) {
  let session, tracker, calibration, centered = false;
  const filter = eyeFilter();
  let observer, inferenceMs, faceSeen, waiting = null;

  function configure(config) {
    calibration = config;
    if (displayWindow(config) && !nativeBridge()) observer ??= windowEye();
    else observer = null;
  }

  function notice(reading, now) {
    const follows = reading.fresh ?? reading.valid;
    waiting = tracker?.due && !follows ? waiting ?? now : null;
    if (waiting === null) return faceSeen && reading.age != null && !reading.valid ? 'Looking for a face' : null;
    return now - waiting < patienceMs ? null : 'Tracking is too slow to follow you. Try manual view.';
  }

  function stop(hold = true) {
    observer = null;
    filter.stop(hold && calibration);
    session = null;
    if (!hold) {
      centered = false;
      calibration = null;
    }
    const running = tracker;
    tracker = null;
    running?.stop();
  }

  function start(config) {
    if (tracker) stop();
    centered = false;
    configure(config);
    const token = session = {};
    const handlers = {
      onGesture(name, error, data) {
        if (token === session) gesture(name, error, data);
      },
      onPose(sample) {
        if (token !== session) return;
        const now = performance.now();
        faceSeen = sample.valid;
        if (observer) {
          observer.receive(sample, now, calibration);
          inferenceMs = sample.inferenceMs;
        } else filter.receive(sample, now);
        changed();
      },
      onStatus(text) {
        if (session === token) message(text);
      },
      onError(error) {
        if (session !== token) return;
        stop();
        message(error.message || 'Tracking stopped. Try manual view.');
        changed();
      },
    };
    try {
      message('Starting camera…');
      tracker = nativeBridge() ? nativeTracker(handlers, config) : createTracker({
        ...handlers, distanceMm: () => cameraDistance(calibration), calibrated: () => !!observer,
      });
      Promise.resolve(tracker.start()).catch(handlers.onError);
      changed();
    } catch (error) {
      handlers.onError(error);
    }
  }

  return {
    start, stop,
    get running() { return Boolean(tracker); },
    get manualCenter() { return centered; },
    hands() { tracker?.hands?.(); },
    recenter(centerSide = false, viewpointOnly = false, config = calibration) {
      if (!tracker) {
        centered ||= centerSide;
        filter.stop(calibration, centerSide);
      } else {
        configure(config);
        if (!viewpointOnly) {
          filter.reset(calibration);
          observer?.reset();
        }
        if (!viewpointOnly || nativeBridge()) tracker.recenter(centerSide, viewpointOnly);
      }
      changed();
    },
    sample(now, delta, config) {
      const reading = (observer ?? filter).sample(now, delta, config);
      if (observer) reading.inferenceMs = reading.valid ? inferenceMs : null;
      reading.notice = notice(reading, now);
      return reading;
    },
  };
}
