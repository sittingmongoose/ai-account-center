import { headroom } from './headroom.js';
import { maximum } from './highlight-codes.js';

function bounded(value) {
  return Number.isFinite(value) ? Math.min(maximum, Math.max(1, value)) : 1;
}

export function highlightLimit(peakNits, headroom = 2.2) {
  const peak = Number.isFinite(peakNits) ? Math.max(600, peakNits) : 600;
  return Math.min(peak / 203, bounded(headroom));
}

export function highlightAdaptation() {
  let value = 1, goal = 1, remaining = 0;
  return {
    step(target, deltaMs) {
      const next = bounded(target);
      if (next !== goal) {
        goal = next;
        remaining = goal > value ? 600 : 0;
      }
      const elapsed = Number.isFinite(deltaMs) ? Math.max(0, deltaMs) : 0;
      if (elapsed >= remaining) {
        remaining = 0;
        return value = goal;
      }
      value += (goal - value) * elapsed / remaining;
      remaining -= elapsed;
      return value;
    },
    get changing() { return remaining > 0; },
    reset() {
      value = goal = 1;
      remaining = 0;
    },
  };
}

export function displayHighlights(ui, invalidate) {
  const { canvas, hdr, hdrOptions, hdrStatus, brilliance } = ui;
  const adaptation = highlightAdaptation();
  let ready = false, limit = 1, lastLabel = '';
  const display = headroom(canvas, message => {
    if (!display.active) {
      adaptation.reset();
      limit = 1;
      if (message !== 'SDR') hdr.checked = false;
    }
    hdrOptions.hidden = !hdr.checked;
    lastLabel = hdrStatus.textContent = message === 'SDR' ? 'Standard range' : message;
    if (ready) invalidate();
  });
  function request() {
    hdrOptions.hidden = !hdr.checked;
    if (!ready || !hdr.checked) {
      display.disable();
      return;
    }
    if (!display.active) hdrStatus.textContent = 'Checking HDR support…';
    display.enable();
  }
  hdr.onchange = request;
  function showIntensity() { brilliance.nextElementSibling.textContent = brilliance.value + '%'; }
  showIntensity();
  brilliance.oninput = () => {
    showIntensity();
    if (ready) invalidate();
  };
  return {
    get active() { return display.active; },
    get visible() { return display.visible; },
    get changing() { return adaptation.changing; },
    get limit() { return limit; },
    present() { display.present(limit); },
    adapt(available, delta) {
      if (!display.active) return;
      const ceiling = highlightLimit(1600, available);
      const ratio = Number(brilliance.value) / 100;
      limit = adaptation.step(1 + (ceiling - 1) * ratio, Math.min(100, delta));
      const label = ceiling <= 1 ? 'HDR requested · Standard range available'
        : 'HDR requested · ' + (1 + (ceiling - 1) * ratio).toFixed(2) + '× limit';
      if (label !== lastLabel) lastLabel = hdrStatus.textContent = label;
    },
    resume(supported) {
      ready = !!supported;
      hdr.disabled = !ready;
      if (!ready) {
        hdr.checked = false;
        hdrStatus.textContent = 'HDR unavailable · Standard range';
      }
      request();
    },
    suspend() {
      ready = false;
      display.disable();
    },
    dispose() {
      ready = false;
      display.dispose();
      hdr.onchange = brilliance.oninput = null;
    },
  };
}
