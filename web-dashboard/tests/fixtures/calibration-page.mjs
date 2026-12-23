import { calibrate } from '../../hologram/calibration.js';

export const upright = { width: 669, height: 951 }, sideways = { width: 951, height: 669 };
let turns = 0;

export function put(t, name, value) {
  const before = Object.getOwnPropertyDescriptor(globalThis, name);
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  t.after(() => before ? Object.defineProperty(globalThis, name, before) : delete globalThis[name]);
}

export function measures(t, { size = upright, app = true, hinge, crease = 0.5, heightFraction = 1, lying = 'portrait-primary' } = {}) {
  const native = angleDegrees => ({ metal: 1, heightFraction, crease, aspect: size.width / size.height, angleDegrees });
  put(t, 'screen', { orientation: { angle: ++turns, type: lying } });
  put(t, 'window', Object.assign(new EventTarget(), { innerWidth: size.width, innerHeight: size.height }));
  if (app) put(t, 'webkit', { messageHandlers: { aacHologram: { postMessage() {} } } });
  if (app) window.aacNativeHinge = native(hinge);
  const ui = new Proxy({ canvas: { clientWidth: size.width, clientHeight: size.height } }, { get: (target, key) => target[key] ??= {
    parentElement: {}, nextElementSibling: {}, value: '', toggleAttribute(name, on) { this[name] = on; },
  } });
  ui.tabletop.checked = true;
  const chosen = {}, styles = {}, dialog = { dataset: {}, style: { setProperty(name, value) { styles[name] = value; } } };
  const calibration = calibrate({
    dialog, ui,
    choose(el, value) { chosen.fold = el === ui.mode ? value : chosen.fold; },
  }, new AbortController().signal, () => {}, () => {}, () => {});
  return {
    ui, dialog, calibration, config: calibration.config, chosen, styles,
    bend(angle) { window.dispatchEvent(Object.assign(new Event('aac-native-hinge'), { detail: native(angle) })); },
    fold(mode) { ui.mode.value = mode; ui.mode.onchange(); },
    slide(key, value) { ui[key].value = String(value); ui[key].oninput(); },
    rings: () => [ui.depthCheck.disabled, ui.ringsHint.textContent, calibration.obstacle()],
  };
}
