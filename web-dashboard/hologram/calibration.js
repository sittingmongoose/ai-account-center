import { defaults } from './eye.js';
import { clamp, nativeBridge } from './pose.js';

const sliders = ['angle', 'hinge', 'stripMm', 'widthMm', 'heightMm', 'cameraMm', 'trim', 'rangeScale', 'eyeX', 'eyeY', 'eyeZ'];
const fromScreen = () => ({
  width: window.innerWidth, height: window.innerHeight,
  angle: screen.orientation?.angle ?? window.orientation ?? 0,
});
const cameraDefaults = { camera: 'top', cameraMm: 33.5, mirror: false, trim: 0, rangeScale: 100, viewingEye: 'both' };
let saved;

export function sameScreen(a, b) {
  return a && b && a.width === b.width && a.height === b.height && a.angle === b.angle;
}

export function calibratedBounds(detail, screen) {
  if (!detail || !Number.isFinite(detail.angleDegrees)) return {};
  const { heightFraction, crease, aspect } = detail;
  if (![heightFraction, crease, aspect].every(Number.isFinite)
      || Math.abs(aspect - screen.width / screen.height) > 0.005 || screen.width > screen.height
      || heightFraction < 0.65 || heightFraction > 1 || crease < 0.4 || crease > 0.6) return {};
  return { heightMm: defaults.heightMm * heightFraction, hinge: crease };
}

export function calibrate({ dialog, ui, choose }, signal, invalidate, recenter, notice) {
  let screenSize = fromScreen();
  let native = window.aacNativeHinge;
  let nativeAngle = native?.angleDegrees;
  const canFollow = () => Number.isFinite(nativeAngle) && nativeAngle >= 90 && nativeAngle <= 150
    && screenSize.width < screenSize.height && calibratedBounds(native, screenSize).hinge != null;
  const config = {
    ...defaults, ...cameraDefaults, auto: Boolean(nativeBridge()),
    ...calibratedBounds(window.aacNativeHinge, screenSize),
    ...sameScreen(saved?.size, screenSize) && saved.config,
    gestures: false,
  };
  const available = () => Number.isFinite(nativeAngle);

  function refresh() {
    if (config.auto) {
      config.mode = canFollow() ? 'duo' : 'flat';
      if (canFollow()) Object.assign(config, calibratedBounds(native, screenSize), { angle: clamp(nativeAngle + config.trim, 90, 150) });
    }
    const folded = config.mode === 'duo';
    config.halfBendMm = folded && config.auto && native?.metal === 1 && native.halfBendMm > 0 && native.halfBendMm <= 4
      ? native.halfBendMm : 0;
    dialog.dataset.mode = config.mode;
    dialog.style.setProperty('--hx-hinge', config.hinge * 100 + '%');
    dialog.style.setProperty('--hx-strip', config.stripMm / config.heightMm * 100 + '%');
    ui.modeLabel.textContent = folded ? 'Duo · ' + Math.round(config.angle) + '°' : 'Flat preview';
    choose(ui.mode, config.mode);
    choose(ui.camera, config.camera);
    ui.nativeLens.hidden = !nativeBridge() || !folded;
    ui.trim.disabled = !config.auto;
    choose(ui.viewingEye, config.viewingEye);
    ui.depthEye.textContent = ui.viewingEye.selectedOptions?.[0]?.textContent ?? 'Both eyes';
    ui.auto.parentElement.hidden = !nativeBridge();
    ui.auto.disabled = !available();
    ui.auto.checked = config.auto && available();
    ui.mirror.checked = config.mirror;
    ui.hingeHint.textContent = !available() ? 'Manual fold calibration'
      : canFollow() && config.halfBendMm && Number.isFinite(native.sensorDegrees)
        ? 'Sensor ' + native.sensorDegrees.toFixed(1) + '° · Calibrated ' + config.angle.toFixed(1) + '°'
        : 'Hinge · ' + Math.round(nativeAngle) + '°' + (canFollow() ? '' : ' · Use portrait at 90–150° to follow.');
    for (const key of sliders) {
      const input = ui[key];
      const value = key === 'hinge' ? config[key] * 100 : config[key];
      input.value = String(value);
      const unit = key === 'angle' || key === 'trim' ? '°' : key === 'hinge' || key === 'rangeScale' ? '%' : ' mm';
      input.nextElementSibling.textContent = +value.toFixed(1) + unit;
    }
    saved = { size: screenSize, config: { ...config } };
    invalidate();
  }

  function center(centerSide = true) {
    config.eyeX = defaults.eyeX;
    refresh();
    recenter(centerSide);
  }

  function sizeChanged() {
    const next = fromScreen();
    if (sameScreen(next, screenSize)) return;
    const folded = config.mode === 'duo';
    screenSize = next;
    if (folded && !config.auto) {
      config.mode = 'flat';
      notice('Screen changed. Recalibrate the fold before continuing.');
    }
    refresh();
    recenter();
  }

  ui.privacy.textContent = nativeBridge()
    ? 'ARKit and optional hand recognition run on this device. The dashboard receives relative head movement and, with gestures enabled, commands, pointer positions and hand separation. Camera images stay on this device.'
    : 'The front camera runs locally. Images stay on this device. The camera stops when you leave the scene.';
  ui.center.onclick = () => center();
  ui.reset.onclick = () => {
    Object.assign(config, defaults, calibratedBounds(window.aacNativeHinge, screenSize),
      { ...cameraDefaults, auto: Boolean(nativeBridge()) });
    center(false);
  };
  for (const key of sliders) {
    const input = ui[key];
    input.oninput = () => {
      config[key] = Number(input.value) / (key === 'hinge' ? 100 : 1);
      if (['angle', 'hinge', 'heightMm', 'widthMm'].includes(key)) {
        config.auto = false;
        config.mode = 'duo';
      }
      refresh();
      if (!['stripMm', 'eyeX'].includes(key)) recenter();
    };
  }
  for (const key of ['mode', 'camera', 'auto', 'mirror', 'viewingEye']) {
    ui[key].onchange = () => {
      config[key] = ui[key].type === 'checkbox' ? ui[key].checked : ui[key].value;
      if (key === 'mode') config.auto = false;
      refresh();
      recenter(false, key === 'viewingEye' || key === 'mirror');
    };
  }
  ui.depthEye.onclick = () => {
    const eye = ui.viewingEye;
    eye.selectedIndex = (eye.selectedIndex + 1) % eye.options.length;
    eye.onchange();
  };
  window.addEventListener('aac-native-hinge', e => {
    const previous = config.mode;
    native = e.detail;
    nativeAngle = native?.angleDegrees;
    refresh();
    if (previous !== config.mode) recenter();
  }, { signal });
  refresh();
  return {
    config, sizeChanged, center,
    drag(x, y) {
      const measured = () => config.eyeY === defaults.eyeY && config.eyeZ === defaults.eyeZ;
      const before = measured();
      config.eyeX = clamp(x, -70, 70);
      config.eyeY = clamp(y, 180, 380);
      refresh();
      if (measured() !== before) recenter();
    },
  };
}
