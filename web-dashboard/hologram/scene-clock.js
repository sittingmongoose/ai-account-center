import { MathUtils } from 'three';

const exactSeconds = 2 ** 14;
const restMs = 1000;
const softFocusMs = 500;

export function sceneClock() {
  let began = 0, seconds = 0, rested = 0, renewal;
  return {
    advance(clock, delta, shown, atRest) {
      if (clock < began) began = 0;
      const stopped = clock - began === seconds;
      seconds = clock - began;
      rested = shown && atRest ? rested + delta : 0;
      if (!shown || stopped && delta > 0) renewal = undefined;
      else if (renewal !== undefined) {
        const next = renewal + delta / softFocusMs;
        if (renewal < 0 && next >= 0) {
          began = clock;
          seconds = renewal = 0;
        } else renewal = next < 1 ? next : undefined;
      } else if (seconds >= exactSeconds && rested >= restMs && !stopped) renewal = -1;
      return seconds;
    },
    get renewing() { return renewal !== undefined; },
    get dissolve() { return renewal < 0 ? -1 : 1 - renewal; },
    get defocus() { return renewal < 0 ? MathUtils.smootherstep(renewal, -1, 0) : 0; },
    get state() { return { began, rested, renewal }; },
    set state(saved) { ({ began, rested, renewal } = saved); },
  };
}
