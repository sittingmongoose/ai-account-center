const tau = 2 * Math.PI;
const doubleTap = 350;
const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
const deadZone = (n, amount) => Math.sign(n) * Math.max(0, Math.abs(n) - amount);
const distance = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);
const mix = (a, b, blend) => a + (b - a) * blend;
const near = (a, b) => Math.abs(a - b) < 0.0002;
const stopAt = (from, to, k) => near(from, to) ? to : mix(from, to, k);

function gestureElapsed(start, end) {
  if (!Number.isFinite(start.capturedAt) || !Number.isFinite(end.capturedAt)) return end.time - start.time;
  return end.capturedAt >= start.capturedAt ? end.capturedAt - start.capturedAt : NaN;
}

function velocity(window, point) {
  const previous = window.at(-1);
  if (previous && (Number.isFinite(previous.capturedAt) !== Number.isFinite(point.capturedAt)
      || point.capturedAt <= previous.capturedAt)) window.length = 0;
  while (window.length && gestureElapsed(window[0], point) > 205) window.shift();
  window.push(point);
  let peak = 0, direction = 0, steps = 0;
  for (let i = window.length - 2; i >= 0; i--) {
    const first = window[i], next = window[i + 1];
    const step = next.x - first.x;
    if (Math.abs(step) > Math.min(0.016, gestureElapsed(first, next) * 0.00032)) {
      if (direction && direction !== Math.sign(step)) break;
      direction = Math.sign(step);
      steps++;
    } else if (!steps && gestureElapsed(first, point) >= 42) break;
    const elapsed = gestureElapsed(first, point);
    const dx = point.x - first.x;
    if (elapsed < 48 || steps < 2 || Math.abs(dx) < 0.115 || Math.abs(dx) < 1.65 * Math.abs(point.y - first.y)) continue;
    const speed = dx * 1000 / elapsed;
    if (Math.abs(speed) > Math.abs(peak)) peak = speed;
  }
  return peak;
}

export function manipulation({ aim, hit, changed, cue, picked, cancelPick, cancelGestures, stays = false }) {
  let interaction = 0, home = 0;
  let hand, returnFlight, resting, lastTap = -Infinity, cooldown = -Infinity, flash;
  let angle = 0, targetAngle = 0, lift = 0, targetLift = 0, spread = 0, targetSpread = 0;
  const cursor = (data, touch) => touch ? data : {
    x: clamp(0.5 + (data.x - 0.5) * 1.83, 0.005, 0.995),
    y: clamp(0.46 + (data.y - 0.47) * 1.64, 0.005, 0.995),
  };
  const homeFrom = from => home + Math.round((from - home) / tau) * tau;
  function rotate(speed, time) {
    if (returnFlight?.flick) cancelGestures?.();
    const origin = angle;
    const dir = Math.sign(speed);
    const turns = Math.abs(speed) > 2.12 ? 2 : 1;
    const end = homeFrom(origin) + dir * turns * tau;
    const duration = clamp(1000 * Math.abs(end - origin) * 2.5 / (Math.abs(speed) * 9.6), 980, 1790);
    returnFlight = { origin, end, start: time, duration, flick: true };
    targetAngle = origin;
    resting = null;
    cooldown = time + 600;
    cue?.('spin', dir);
    changed();
  }

  function expand(value) {
    setSpread(value ? 1 : 0);
    changed();
  }

  function setSpread(value) {
    const opening = value >= 0.46;
    if (opening !== (targetSpread >= 0.46)) cue?.(opening ? 'expand' : 'collapse');
    targetSpread = value;
  }

  function touchAt(point, time) {
    if (home && time - lastTap < doubleTap) {
      home = 0;
      resting = time;
      return changed();
    }
    if (time - lastTap < 290) return;
    lastTap = time;
    flash = { ...point, time };
    const revision = ++interaction;
    const current = flash;
    const contact = hit(point.x, point.y, point.pressedAt);
    if (contact?.then) {
      contact.then(value => {
        if (revision !== interaction || !value) return;
        if (flash === current) flash.hit = {point: value.point};
        picked?.(value, point.x);
      });
    } else {
      current.hit = contact;
      if (contact) picked?.(contact, point.x);
    }
    changed();
  }

  function release(time, cancelled = false, ending = { time }) {
    const prior = hand;
    hand = null;
    targetLift = 0;
    if (!prior) return;
    if (prior.kind === 'pair') expand(targetSpread >= 0.46);
    if (!cancelled && prior.kind === 'pinch') {
      if (prior.aimed && !prior.moved && gestureElapsed(prior.start, ending) < 395) touchAt(prior.aimed, time);
      if (prior.moved && gestureElapsed(prior.last, ending) < 245 && Math.abs(prior.velocity) >= 0.82) {
        rotate(prior.velocity, time);
      }
    }
    if (stays && !returnFlight && prior.touch && prior.kind === 'pinch') home = targetAngle;
    if (!returnFlight && Math.abs(targetAngle - home) > 0.001) resting = time + (cancelled ? 0 : 620);
    changed();
  }

  function accept(kind, data, touch = false) {
    const { time } = data;
    if (kind === 'release' || kind === 'cancel') return release(time, kind === 'cancel', data);
    const pointer = cursor(data, touch);
    if (kind === 'tap') {
      if (time > cooldown) touchAt(pointer, time);
      return;
    }
    if (hand && time - hand.last.time > 365) release(time, true);
    if (hand?.kind !== kind) {
      const aimed = !touch && kind === 'pinch' && hand?.kind === 'point' && !hand.fired
        && gestureElapsed(hand.start, data) >= 150 && distance(hand.last, data) < 0.13 ? hand.pointer : null;
      if (hand) release(time, hand.kind === 'pair' || kind === 'pair', data);
      if (kind !== 'point') {
        if (returnFlight?.flick) cancelGestures?.();
        resting = returnFlight = null;
        targetAngle = angle;
      }
      if (kind === 'pinch') cue?.('grab');
      hand = {
        kind, start: data, last: data, touch, samples: [], pointer, aimed, moved: false,
        velocity: 0, angle, spread: targetSpread, fired: false,
      };
    }
    hand.last = data;
    hand.velocity = velocity(hand.samples, data);
    hand.pointer = pointer;
    const dx = deadZone(data.x - hand.start.x, 0.021);
    const dy = deadZone(hand.start.y - data.y, 0.026);
    if (kind === 'pair') {
      const gap = deadZone(data.span - hand.start.span, 0.023);
      setSpread(clamp(hand.spread + gap / 0.27));
      targetLift = clamp(dy * 3);
    } else if (kind === 'pinch') {
      hand.moved ||= dx !== 0 || dy !== 0 || distance(hand.start, data) > 0.042;
      targetAngle = hand.angle + dx * 6.3;
      targetLift = clamp(dy * 3.4);
    } else if (kind === 'point' && !hand.fired && time > cooldown && Math.abs(hand.velocity) > 1.13) {
      hand.fired = true;
      rotate(hand.velocity, time);
    }
    if (kind === 'point' && Math.abs(hand.velocity) < 0.09 && time > cooldown) hand.fired = false;
    if (kind === 'point' || kind === 'pinch') aim?.(pointer.x, pointer.y);
    changed();
  }

  function cancel(reset = false) {
    interaction++;
    cancelPick?.();
    cancelGestures?.();
    hand = flash = returnFlight = resting = null;
    targetLift = 0;
    targetAngle = home;
    targetSpread = reset ? 0 : +(targetSpread >= 0.46);
    if (reset) {
      spread = lift = 0;
      angle = home;
    }
    changed();
  }

  function straighten() {
    home = 0;
    cancel(true);
  }

  function sample(time, delta, reduced) {
    if (hand && !hand.touch && time - hand.last.time > 365) release(time, true);
    if (reduced && returnFlight?.flick) cancelGestures?.();
    if (reduced && !hand) {
      angle = targetAngle = home;
      resting = returnFlight = null;
    } else if (resting != null && time >= resting) {
      returnFlight = { origin: angle, end: homeFrom(angle), start: time, duration: 630 };
      resting = null;
    }
    const blend = reduced ? 1 : 1 - Math.exp(-Math.min(delta, 65) / 53);
    if (returnFlight) {
      const { start, duration, origin, end, flick } = returnFlight;
      const f = clamp((time - start) / duration);
      const ease = flick ? 1 - (1 - f) ** 2.5 : f * f * f * (10 - 15 * f + 6 * f * f);
      angle = mix(origin, end, ease);
      if (f >= 1 || reduced) {
        angle = targetAngle = home;
        returnFlight = null;
      }
    } else angle = stopAt(angle, targetAngle, blend);
    lift = stopAt(lift, targetLift, blend);
    spread = stopAt(spread, targetSpread, reduced ? 1 : 1 - Math.exp(-Math.min(delta, 65) / (hand ? 70 : 145)));
    if (flash && (reduced || time - flash.time > 520)) flash = null;
    const pointer = hand && hand.kind !== 'pair' && !hand.touch && !hand.fired ? hand.pointer : null;
    return {
      angle, lift, spread, pointer, flash: flash ? { ...flash, progress: clamp((time - flash.time) / 520) } : null,
      active: !!(hand || flash || returnFlight || resting || angle !== targetAngle || lift !== targetLift || spread !== targetSpread),
      spinning: Boolean(returnFlight?.flick), grabbing: hand?.kind === 'pinch',
    };
  }

  return {
    accept, sample, cancel, straighten, expand, release, tap: touchAt,
    get expanded() { return targetSpread >= 0.46; },
    get engaged() { return Boolean(hand); },
  };
}
