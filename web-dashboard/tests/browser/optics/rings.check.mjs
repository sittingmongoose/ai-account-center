import { defaults } from '../../../hologram/eye.js';
import { ringsModel } from '../../fixtures/rings-on-glass.mjs';
import { openControls } from './control-page.mjs';

const screen = { width: 669, height: 951, safe: [82, 0, 34, 0] };
const angles = [90, 112, 130, 150];
const advice = [[112, 'Tilt the upper half back toward 130–135°'], [130, 'Look toward the upper camera'], [150, 'Bring the upper half up toward 130–135°']];
const around = areas => areas.reduce((a, b) => ({
  left: Math.min(a.left, b.left), right: Math.max(a.right, b.right), top: Math.min(a.top, b.top), bottom: Math.max(a.bottom, b.bottom),
}));

let measured;
function rings() {
  if (measured) return measured;
  const model = ringsModel(), size = { ...screen, bufferWidth: 3 * screen.width, bufferHeight: 3 * screen.height };
  measured = angles.map(angle => {
    const at = (x, y = defaults.eyeY, z = defaults.eyeZ, rise = 1) => model.glass(size,
      { ...defaults, mode: 'duo', auto: true, angle, halfBendMm: 3.1, eyeX: x, eyeY: y, eyeZ: z, instrument: true }, { x, y, z }, rise);
    const usual = around([...[-70, 0, 70].map(x => at(x)), ...[0.2, 0.5, 0.8].map(rise => at(0, undefined, undefined, rise))]);
    const seats = [180, 380].flatMap(y => [240, 490].flatMap(z => [-70, 70].map(x => at(x, y, z))));
    const leaning = [-150, 150].map(x => at(x));
    return { angle, usual, any: around([usual, ...seats, ...leaning]) };
  });
  model.dispose();
  return measured;
}

async function open(t, options) {
  await openControls(t, 'rings', screen);
  await t.page.evaluate(async options => {
    window.menus = await import('/rings.js');
    window.scene = await window.menus.openRings(options);
  }, { fold: 126, safe: screen.safe, ...options });
  await t.visible('.hx[open] [data-ui=depth]', 'The rings page is open');
}
const button = (t, key) => t.page.locator(`.hx[open] [data-ui=${key}]`);
const tap = (t, key) => button(t, key).click();
const settled = t => t.page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));

async function clear(t, state, from) {
  const covered = [];
  for (const { angle, [from]: area } of rings()) {
    await t.page.evaluate(angle => window.menus.bend(angle), angle);
    await settled(t);
    for (const { name, left, right, top, bottom } of await t.page.evaluate(() => window.menus.painted())) {
      if (left < area.right && right > area.left && top < area.bottom && bottom > area.top) {
        covered.push(`${name} at ${angle} degrees by ${Math.round(Math.min(right, area.right) - Math.max(left, area.left))} x ${Math.round(Math.min(bottom, area.bottom) - Math.max(top, area.top))}`);
      }
    }
  }
  await t.equal(`${state}: no control stands on the rings`, covered, []);
  const picture = (await t.page.screenshot({ omitBackground: true })).toString('base64'), whole = around(rings().map(({ [from]: area }) => area));
  await t.equal(`${state}: nothing is painted over the rings`, await t.page.evaluate(([picture, area]) => window.menus.paintedShare(picture, area), [picture, whole]), 0);
  await t.equal(`${state}: safe, big enough and whole`, await t.page.evaluate(safe => window.menus.misplaced(safe), screen.safe), []);
}

async function helps(t, angle, words) {
  await t.page.evaluate(angle => window.menus.bend(angle), angle);
  await t.until(`Without a face at ${angle} degrees the bar says how to find it`, words => document.querySelector('.hx[open] [data-ui=depthHelp]').textContent === words, words);
  await t.equal('It says so for as long as no face is seen', await t.page.evaluate(async () => {
    const said = new Set();
    for (let frame = 0; frame < 20; frame++) {
      await new Promise(requestAnimationFrame);
      said.add(document.querySelector('.hx[open] [data-ui=depthHelp]').textContent);
    }
    return [...said];
  }), [words]);
}

export const tests = {
  'The rings stand free at rest, whatever the angle and the seat': async t => {
    await open(t);
    await clear(t, 'At rest', 'any');
    await t.shot('rings-rest', 'the bar of the calibration rings at rest');
  },
  'The rings stand free with the further buttons, with the camera and with its longest message': async t => {
    await open(t);
    await tap(t, 'depthMore');
    await clear(t, 'Further buttons', 'any');
    await t.shot('rings-more', 'the further buttons of the calibration rings');
    await tap(t, 'depthLess');
    await tap(t, 'depthTrack');
    await t.page.evaluate(() => window.scene.face(20));
    await t.until('The bar says what to look for', () => document.querySelector('.hx[open] [data-ui=depthHelp]').textContent.startsWith('Lean'));
    await clear(t, 'Camera on', 'any');
    await t.shot('rings-track', 'the calibration rings while the camera follows');
    await t.page.evaluate(() => window.scene.lose());
    for (const [angle, words] of advice) await helps(t, angle, words);
    await clear(t, 'No face', 'any');
    await t.page.evaluate(() => window.scene.fail('The camera stopped producing frames. Try tracking again or use manual controls.'));
    await t.until('The message of the app stands in the bar', () => document.querySelector('.hx[open] [data-ui=depthHelp]').textContent.startsWith('The camera stopped'));
    await clear(t, 'Camera failed', 'any');
    await t.shot('rings-message', 'the longest message of the app on the calibration page');
  },
  'The shown frame rate stays beside the rings': async t => {
    await open(t);
    await t.page.evaluate(() => {
      const { diagnostics, cadence } = Object.fromEntries(['diagnostics', 'cadence'].map(key => [key, document.querySelector(`.hx[open] [data-ui=${key}]`)]));
      diagnostics.click();
      cadence.hidden = false;
      cadence.textContent = '120 fps';
    });
    await clear(t, 'Frame rate', 'usual');
  },
  'Every function of the rings page is one or two taps away': async t => {
    await open(t);
    await t.check('Nothing of the scene stands beside the bar', !await button(t, 'settingsOpen').isVisible() && !await button(t, 'readingOpen').isVisible());
    await button(t, 'depthSide').fill('70');
    await t.until('The slider moves the view', () => window.scene.layout().eyeX === 70);
    await tap(t, 'depthMore');
    await tap(t, 'depthCenter');
    await t.until('Recenter returns to the middle', () => window.scene.layout().eyeX === 0);
    const raised = await t.page.evaluate(() => window.scene.layout().raise);
    await tap(t, 'depthRaise');
    await t.until('The rings rise once more', raised => window.scene.layout().raise === raised + 1, raised);
    await tap(t, 'depthGrid');
    await t.until('The grid changes', () => window.scene.layout().grid === 'dots');
    await t.check('Swapping the sides waits for the camera', await button(t, 'depthMirror').isDisabled());
    const names = new Set();
    for (const eye of ['auto', 'right', 'left', 'both']) {
      await tap(t, 'depthEye');
      names.add(await button(t, 'depthEye').textContent());
      await t.equal('The next eye', await t.page.evaluate(() => document.querySelector('.hx[open] [data-ui=viewingEye]').value), eye);
    }
    await t.equal('Each eye has its own word on the button', names.size, 4);
    await tap(t, 'depthLess');
    await tap(t, 'depthTrack');
    await t.equal('Track asks for the camera', await t.page.evaluate(() => window.scene.camera()), 'start');
    await t.equal('Its button ends it again', await button(t, 'depthTrack').textContent(), 'Stop');
    await tap(t, 'depthMore');
    await tap(t, 'depthMirror');
    await t.until('The sides are swapped', () => window.scene.layout().mirror === true);
    await tap(t, 'depthLess');
    await tap(t, 'depthTrack');
    await t.equal('Stop ends the camera', await t.page.evaluate(() => window.scene.camera()), 'stop');
    await tap(t, 'depthReturn');
    await t.until('The way back leads to the scene', () => !window.scene.layout().instrument);
    await t.check('Its buttons are back', await button(t, 'settingsOpen').isVisible() && await button(t, 'readingOpen').isVisible() && !await button(t, 'depth').isVisible());
  },
  'Every word on the rings page can be read in each style, light and dark': async t => {
    await open(t);
    for (const theme of ['light', 'dark']) for (const style of ['cinematic', 'sculpted', 'mechanical', 'holographic']) {
      await t.page.evaluate(([theme, style]) => window.menus.dress(theme, style), [theme, style]);
      const found = await t.page.evaluate(() => window.menus.unreadable());
      await tap(t, 'depthMore');
      found.push(...await t.page.evaluate(() => window.menus.unreadable()));
      await tap(t, 'depthLess');
      await t.equal(`${style}, ${theme} page: contrast below 4.5`, found, []);
    }
  },
};
