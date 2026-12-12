import { createTracker } from './tracker.js';
import { cameraDistance, eyeFilter } from './eye.js';

export { clamp, cameraDistance, applyMotion } from './eye.js';

let generation = 0;

export function nativeBridge() {
  return globalThis.webkit?.messageHandlers?.aacHologram;
}

function nativeTracker({ onStatus, onPose, onError, onGesture }, config) {
  let revision = 0;
  let tracking = false;
  let lastFace = -Infinity;
  let lastHand = -Infinity;
  const own = ++generation;
  const bridge = nativeBridge();
  const send = action => {
    const { angle, mode, camera, auto, cameraMm } = config;
    bridge.postMessage({action, generation: own, revision, angle, mode, camera, auto, cameraMm, gestures: !!config.gestures});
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
        onGesture(gesture, null, { x, y, span, time });
      }
      return;
    }
    if (detail.status && !tracking) onStatus('ARKit · centering');
    if (typeof detail.valid !== 'boolean') return;
    const valid = detail.valid && [ageMs, sentAt, x, y, z].every(Number.isFinite) && ageMs >= 0 && age < 420;
    if (valid) lastFace = performance.now() - age;
    if (tracking !== valid) {
      tracking = valid;
      onStatus(valid ? 'ARKit · tracking' : 'Looking for a face');
    }
    onPose({ valid, time: performance.now() - age, x, y, z, world: true });
  }
  return {
    start() {
      window.addEventListener('aac-native-pose', receive);
      send('start');
    },
    recenter() {
      tracking = false;
      lastFace = -Infinity;
      lastHand = -Infinity;
      onStatus('ARKit · centering');
      revision++;
      send('recenter');
    },
    stop() {
      window.removeEventListener('aac-native-pose', receive);
      send('stop');
    },
  };
}

export function createMotion(changed, message, gesture = () => {}) {
  let session, tracker;
  const filter = eyeFilter();

  function stop() {
    session = null;
    const running = tracker;
    tracker = null;
    filter.reset();
    running?.stop();
  }

  function start(config) {
    stop();
    const token = session = {};
    const handlers = {
      onGesture(name, error, data) {
        if (token === session) gesture(name, error, data);
      },
      onPose(sample) {
        if (token !== session) return;
        const now = performance.now();
        filter.receive(sample,now);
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
      tracker = nativeBridge() ? nativeTracker(handlers, config) : createTracker({ ...handlers, distanceMm: () => cameraDistance(config) });
      Promise.resolve(tracker.start()).catch(handlers.onError);
      changed();
    } catch (error) {
      handlers.onError(error);
    }
  }

  return {
    start, stop,
    get running() { return Boolean(tracker); },
    recenter() {
      filter.reset();
      tracker?.recenter();
      changed();
    },
    sample: filter.sample,
  };
}
