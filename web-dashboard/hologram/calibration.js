import { defaults } from './eye.js';
import { clamp, nativeBridge } from './pose.js';

const hingeMeasures = ['angle', 'hinge', 'heightMm'];
const ringsReachMm = 63.42;
const lensSide = { 'landscape-primary': 'below', 'landscape-secondary': 'above' };
const sliders = ['angle', 'hinge', 'stripMm', 'widthMm', 'heightMm', 'cameraMm', 'trim', 'rangeScale', 'eyeX', 'eyeY', 'eyeZ'];
const fromScreen = () => ({
  width: window.innerWidth, height: window.innerHeight,
  angle: screen.orientation?.angle ?? window.orientation ?? 0,
});
const eyes = { both: 'both', auto: 'auto', right: 'only right', left: 'only left' };
const cameraDefaults = { camera: 'top', cameraMm: 33.5, mirror: false, trim: 0, rangeScale: 100, viewingEye: 'both' };
let saved;

function viewport(canvas) {
  return {
    width: canvas.clientWidth, height: canvas.clientHeight,
    screenWidth: screen.width, screenHeight: screen.height,
    ratio: window.devicePixelRatio, zoom: window.visualViewport?.scale ?? 1,
  };
}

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
  const browser = !nativeBridge();
  let tracked, measured;
  if (browser && sameScreen(saved?.size, screenSize) && saved.measured) {
    measured = saved.measured;
    ui.windowWidth.value = measured.widthMm || '';
    ui.windowDistance.value = measured.eyeZ || '';
  }
  let native = window.aacNativeHinge;
  let nativeAngle = native?.angleDegrees;
  const available = () => Number.isFinite(nativeAngle);
  const canFollow = () => available() && nativeAngle >= 90 && nativeAngle <= 150
    && screenSize.width < screenSize.height && calibratedBounds(native, screenSize).hinge != null;
  const config = {
    ...defaults, ...cameraDefaults, auto: Boolean(nativeBridge()),
    ...calibratedBounds(window.aacNativeHinge, screenSize),
    ...sameScreen(saved?.size, screenSize) && saved.config,
    gestures: false,
  };
  const usual = () => ({ ...defaults, ...cameraDefaults, ...calibratedBounds(native, screenSize) });
  const differs = key => !(config.auto ? hingeMeasures.includes(key) : key === 'trim')
    && Math.abs(config[key] - usual()[key]) > 1e-6;
  const obstacle = () => browser || native?.metal !== 1 ? 'Only in the iPhone app'
    : !available() ? 'Only on an iPhone that folds'
      : nativeAngle < 90 ? 'Open the phone halfway to use it'
        : nativeAngle > 150 ? 'Fold the phone halfway to use it'
          : !canFollow() ? 'Turn the phone upright to use it'
            : config.mode === 'duo' ? '' : 'Set Fold to Automatic under Fine tuning';

  function refreshWindow() {
    ui.windowCalibration.hidden = config.mode !== 'flat';
    if (!measured || ui.windowCalibration.hidden) {
      tracked = null;
      return;
    }
    const { widthMm, eyeZ, size } = measured;
    const heightMm = widthMm * size.height / size.width;
    if (!(size.zoom === 1 && widthMm >= 1 && widthMm <= 10000 && heightMm >= 1 && heightMm <= 10000
        && eyeZ >= 180 && eyeZ <= 1500)) {
      tracked = null;
      ui.windowStatus.textContent = size.zoom !== 1 ? 'Return to 100% zoom to measure the view.'
        : 'Flat preview. Enter a valid width and an eye distance of 180–1500 mm.';
      return;
    }
    tracked = Object.assign(tracked ?? {}, config, {
      window: true, auto: true, gentle: true, widthMm, heightMm, eyeY: config.eyeY - defaults.eyeY, eyeZ,
    });
    ui.windowStatus.textContent = `Track uses a ${+widthMm.toFixed(1)} × ${+heightMm.toFixed(1)} mm window. The Distance slider controls manual preview.`;
  }

  function refresh() {
    if (config.auto) {
      config.mode = canFollow() ? 'duo' : 'flat';
      if (canFollow()) Object.assign(config, calibratedBounds(native, screenSize), { angle: clamp(nativeAngle + config.trim, 90, 150) });
    }
    const folded = config.mode === 'duo';
    config.halfBendMm = folded && config.auto && native?.metal === 1 && native.halfBendMm > 0 && native.halfBendMm <= 4
      ? native.halfBendMm : 0;
    dialog.dataset.mode = config.mode;
    dialog.dataset.lens = nativeAngle >= 90 && lensSide[screen.orientation?.type] || '';
    dialog.style.setProperty('--hx-hinge', config.hinge * 100 + '%');
    dialog.style.setProperty('--hx-strip', config.stripMm / config.heightMm * 100 + '%');
    dialog.style.setProperty('--hx-rings', (config.hinge + ringsReachMm / config.heightMm) * 100 + '%');
    const following = config.auto && canFollow();
    dialog.dataset.hinge = String(available());
    ui.foldOptions.hidden = !browser && !available();
    choose(ui.mode, config.auto && available() ? 'auto' : config.mode);
    choose(ui.camera, config.camera);
    ui.nativeLens.hidden = !nativeBridge() || !folded;
    choose(ui.viewingEye, config.viewingEye);
    ui.depthEye.textContent = 'Eyes: ' + eyes[config.viewingEye];
    ui.depthCheck.disabled = Boolean(obstacle());
    ui.ringsHint.textContent = obstacle() || 'Shows whether the 3D depth lines up';
    ui.mirror.checked = config.mirror;
    ui.hingeHint.textContent = !available() ? '' : canFollow() ? 'The hinge is open ' + Math.round(config.angle) + '°.'
      : 'Flat now. Stand the phone upright, opened 90 to 150°, and the scene folds with it.';
    ui.measureHint.textContent = !following ? '' : (config.halfBendMm && Number.isFinite(native.sensorDegrees)
      ? 'Sensor ' + native.sensorDegrees.toFixed(1) + '°, calibrated ' + config.angle.toFixed(1) + '°. ' : '')
      + 'The hinge measures the opening, the crease and the height. Choose Folded at the top to set them by hand.';
    for (const key of sliders) {
      const input = ui[key];
      const value = key === 'hinge' ? config[key] * 100 : config[key];
      input.value = String(value);
      input.disabled = following && hingeMeasures.includes(key) || key === 'trim' && !config.auto;
      input.toggleAttribute('data-changed', differs(key));
      const unit = key === 'angle' || key === 'trim' ? '°' : key === 'hinge' || key === 'rangeScale' ? '%' : ' mm';
      input.nextElementSibling.textContent = +value.toFixed(1) + unit;
    }
    if (browser) refreshWindow();
    saved = { size: screenSize, config: { ...config }, measured };
    invalidate();
  }

  function center(centerSide = true) {
    config.eyeX = defaults.eyeX;
    refresh();
    recenter(centerSide);
  }

  function sizeChanged() {
    const next = fromScreen();
    const same = sameScreen(next, screenSize);
    const size = measured && viewport(ui.canvas);
    const changed = measured && (!same || Object.keys(size).some(key => size[key] !== measured.size[key]));
    if (same && !changed) return;
    if (changed) {
      measured = null;
      ui.windowWidth.value = '';
      ui.windowStatus.textContent = 'View changed. Measure the visible width again to use webcam calibration.';
    }
    const folded = config.mode === 'duo';
    screenSize = next;
    if (!same && folded && !config.auto) {
      config.mode = 'flat';
      notice('Screen changed. Set the fold again under Settings, Fine tuning.');
    }
    refresh();
    recenter(false, false, true);
  }

  ui.privacy.textContent = nativeBridge()
    ? 'ARKit and optional hand recognition run on this device. The dashboard receives relative head movement and, with gestures enabled, commands, pointer positions and hand separation. Camera images stay on this device.'
    : 'The front camera runs locally. Images stay on this device. The camera stops when you leave the scene.';
  ui.center.onclick = () => center();
  if (browser) {
    function watchScale() {
      window.matchMedia?.(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener('change', () => {
        sizeChanged();
        watchScale();
      }, { signal, once: true });
    }
    watchScale();
    screen.addEventListener?.('change', sizeChanged, { signal });
    ui.windowWidth.onchange = ui.windowDistance.onchange = () => {
      measured = {
        widthMm: Number(ui.windowWidth.value), eyeZ: Number(ui.windowDistance.value), size: viewport(ui.canvas),
      };
      refresh();
      recenter();
    };
  }
  ui.reset.onclick = () => {
    if (browser) {
      measured = null;
      ui.windowWidth.value = ui.windowDistance.value = ui.windowStatus.textContent = '';
    }
    Object.assign(config, defaults, calibratedBounds(window.aacNativeHinge, screenSize),
      { ...cameraDefaults, auto: Boolean(nativeBridge()) });
    ui.tabletop.checked = true;
    center(false);
  };
  for (const key of sliders) {
    const input = ui[key];
    const change = value => {
      config[key] = value;
      refresh();
      if (!['stripMm', 'eyeX'].includes(key)) recenter();
    };
    input.oninput = () => change(Number(input.value) / (key === 'hinge' ? 100 : 1));
    input.restore = () => change(usual()[key]);
  }
  ui.mode.onchange = () => {
    config.auto = ui.mode.value === 'auto';
    if (!config.auto) config.mode = ui.mode.value;
    refresh();
    recenter(false, false);
  };
  for (const key of ['camera', 'mirror', 'viewingEye']) {
    ui[key].onchange = () => {
      config[key] = key === 'mirror' ? ui.mirror.checked : ui[key].value;
      refresh();
      recenter(false, key !== 'camera');
    };
  }
  ui.depthEye.onclick = () => {
    const order = Object.keys(eyes);
    ui.viewingEye.value = order[(order.indexOf(config.viewingEye) + 1) % order.length];
    ui.viewingEye.onchange();
  };
  window.addEventListener('aac-native-hinge', e => {
    const previous = config.mode;
    native = e.detail;
    nativeAngle = native?.angleDegrees;
    refresh();
    if (previous !== config.mode) recenter(false, false, true);
  }, { signal });
  refresh();
  return {
    config, sizeChanged, center, obstacle,
    get changed() {
      return (browser ? config.mode === 'duo' : !config.auto) || !ui.tabletop.checked || sliders.some(differs)
        || ['camera', 'mirror', 'viewingEye'].some(key => config[key] !== cameraDefaults[key]);
    },
    view(tracking) { return tracking && tracked ? tracked : config; },
    drag(x, y) {
      const defaultPosition = () => config.eyeY === defaults.eyeY && config.eyeZ === defaults.eyeZ;
      const before = defaultPosition();
      config.eyeX = clamp(x, -70, 70);
      config.eyeY = clamp(y, 180, 380);
      refresh();
      if (defaultPosition() !== before) recenter();
    },
  };
}
