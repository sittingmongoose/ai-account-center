import assert from 'node:assert/strict';
import test from 'node:test';
import { defaults } from '../hologram/eye.js';
import { frameLayout } from '../hologram/index.js';
import { createMenus } from '../hologram/menus.js';
import { measures, sideways, upright } from './fixtures/calibration-page.mjs';
import { Part, pageStandIn } from './fixtures/page-parts.mjs';

function sheet(t, chart = () => 'Weekly usage') {
  pageStandIn(t);
  const dialog = new Part('dialog'), scene = new Part(), changes = [];
  scene.className = 'hx-ui';
  const ui = Object.fromEntries(['heading', 'back', 'done', 'curtain', 'sheet', 'fresh'].map(name => [name, new Part('button')]));
  const pages = Object.fromEntries(['more', 'settings', 'tuning', 'readings'].map(name => [name, new Part()]));
  const opener = page => Object.assign(new Part('button'), { dataset: { open: page } });
  const [settings, tuning, more] = [opener('settings'), opener('tuning'), opener('more')];
  scene.append(settings, more);
  pages.settings.append(tuning);
  dialog.append(scene, ui.sheet, ...Object.values(pages));
  const menus = createMenus({ dialog, ui, pages }, { title: page => page === 'readings' ? chart() : '', changed: page => changes.push(page), signal: undefined });
  const shown = () => Object.keys(pages).filter(name => !pages[name].hidden && menus.page);
  return { dialog, scene, ui, menus, settings, tuning, more, changes, shown };
}

test('a menu opens over the scene, leads deeper and back, and returns the keyboard to its button', t => {
  const { dialog, scene, ui, menus, settings, tuning, changes, shown } = sheet(t);
  settings.focus();
  settings.click();
  assert.deepEqual([menus.page, shown(), ui.heading.textContent], ['settings', ['settings'], 'Settings']);
  assert.deepEqual([ui.sheet.hidden, ui.curtain.hidden, ui.back.hidden, scene.inert], [false, false, true, true]);
  assert.equal(document.activeElement, ui.heading);
  tuning.click();
  assert.deepEqual([menus.page, shown(), ui.heading.textContent, ui.back.hidden], ['tuning', ['tuning'], 'Fine tuning', false]);
  ui.back.onclick();
  assert.deepEqual([menus.page, ui.back.hidden, dialog.dataset.sheet], ['settings', true, 'settings']);
  tuning.click();
  ui.done.onclick();
  assert.deepEqual([menus.page, ui.sheet.hidden, ui.curtain.hidden, scene.inert, dialog.dataset.sheet], [undefined, true, true, false, '']);
  assert.equal(document.activeElement, settings);
  assert.deepEqual(changes, ['settings', 'tuning', 'settings', 'tuning', undefined]);
});

test('a tap beside the menu closes it, and closing twice leaves the keyboard alone', t => {
  const { ui, menus, more, settings, changes } = sheet(t);
  more.focus();
  more.click();
  ui.curtain.onclick();
  assert.equal(menus.page, undefined);
  assert.equal(document.activeElement, more);
  settings.focus();
  menus.close();
  assert.equal(document.activeElement, settings);
  assert.equal(changes.length, 2);
});

test('the list carries the name of its chart and says how fresh it is', t => {
  const { ui, menus } = sheet(t);
  menus.open('readings');
  assert.deepEqual([ui.heading.textContent, ui.fresh.hidden], ['Weekly usage', false]);
  menus.close();
  menus.open('more');
  assert.equal(ui.fresh.hidden, true);
});

test('an open page takes the name of what it shows now, and an unchanged name is left alone', t => {
  let chart = 'Weekly usage';
  const { ui, menus } = sheet(t, () => chart);
  menus.open('readings');
  const { nodes } = ui.heading;
  menus.refresh();
  assert.equal(ui.heading.nodes, nodes);
  chart = '5-hour usage';
  menus.refresh();
  assert.equal(ui.heading.textContent, '5-hour usage');
  menus.close();
  menus.refresh();
  assert.equal(ui.heading.textContent, '');
});

test('the keyboard goes to the next button in reach when the one that opened the menu has left', t => {
  const { menus, settings, more } = sheet(t);
  settings.focus();
  settings.click();
  settings.hidden = true;
  menus.close();
  assert.ok(document.activeElement === more);
});

test('the keyboard mark appears with the first key and leaves with the first touch', t => {
  const { dialog, more } = sheet(t);
  more.send('keydown');
  assert.equal(dialog.dataset.keys, 'true');
  more.send('pointerdown');
  assert.equal(dialog.dataset.keys, 'false');
});

const ready = [false, 'Shows whether the 3D depth lines up', ''];
const resting = why => [true, why, why];

test('the calibration rings follow the real hinge and always say what they need', t => {
  const { bend, fold, rings } = measures(t, { hinge: 180 });
  for (const chosen of ['auto', 'duo']) {
    fold(chosen);
    for (const [angle, expected] of [
      [0, resting('Open the phone halfway to use it')], [89, resting('Open the phone halfway to use it')],
      [90, ready], [126, ready], [150, ready],
      [151, resting('Fold the phone halfway to use it')], [180, resting('Fold the phone halfway to use it')],
      [null, resting('Only on an iPhone that folds')],
    ]) {
      bend(angle);
      assert.deepEqual(rings(), expected, `${chosen}, ${angle} degrees`);
    }
  }
  bend(126);
  fold('flat');
  assert.deepEqual(rings(), resting('Set Fold to Automatic under Fine tuning'));
  fold('auto');
  assert.deepEqual(rings(), ready);
});

for (const [place, options, why] of [
  ['a phone held sideways', { size: sideways, hinge: 126 }, 'Turn the phone upright to use it'],
  ['a phone without a hinge', {}, 'Only on an iPhone that folds'],
  ['a browser', { app: false }, 'Only in the iPhone app'],
]) test(`${place} says why there are no rings`, t => assert.deepEqual(measures(t, options).rings(), resting(why)));

test('only a chosen Fold ends following the hinge, a moved slider never does', t => {
  const { ui, config, chosen, bend, fold, slide } = measures(t, { hinge: 126 });
  assert.deepEqual([config.auto, config.mode, config.angle, chosen.fold], [true, 'duo', 126, 'auto']);
  for (const [key, value] of [['widthMm', 130], ['stripMm', 4], ['cameraMm', 30], ['trim', 1.5], ['rangeScale', 105], ['eyeY', 280]]) {
    slide(key, value);
    assert.equal(config.auto, true, key);
  }
  assert.equal(config.angle, 127.5);
  assert.deepEqual(['angle', 'hinge', 'heightMm'].map(key => ui[key].disabled), [true, true, true]);
  bend(180);
  assert.deepEqual([config.mode, ui.angle.disabled], ['flat', false]);
  fold('duo');
  assert.deepEqual([config.auto, config.mode, chosen.fold], [false, 'duo', 'duo']);
  slide('angle', 110);
  bend(126);
  assert.equal(config.angle, 110);
  fold('auto');
  assert.deepEqual([config.auto, config.mode, config.angle, chosen.fold], [true, 'duo', 127.5, 'auto']);
});

test('a changed value is marked, returns alone or with all others, and hand gestures stay as they are', t => {
  const { ui, config, calibration, fold, slide } = measures(t, { hinge: 126 });
  assert.equal(calibration.changed, false);
  slide('eyeY', 280);
  slide('eyeZ', 420);
  assert.deepEqual([calibration.changed, ui.eyeY['data-changed'], ui.eyeZ['data-changed'], ui.widthMm['data-changed']], [true, true, true, false]);
  ui.eyeY.restore();
  assert.deepEqual([config.eyeY, config.eyeZ, ui.eyeY['data-changed'], calibration.changed], [defaults.eyeY, 420, false, true]);
  config.gestures = true;
  ui.viewingEye.value = 'left';
  ui.viewingEye.onchange();
  ui.tabletop.checked = false;
  fold('flat');
  ui.reset.onclick();
  assert.equal(calibration.changed, false);
  assert.deepEqual([config.auto, config.mode, config.eyeZ, config.viewingEye, ui.tabletop.checked, config.gestures], [true, 'duo', defaults.eyeZ, 'both', true, true]);
});

test('in a browser the folded preview counts as a change, the flat picture does not', t => {
  const { calibration, fold } = measures(t, { app: false });
  assert.equal(calibration.changed, false);
  fold('duo');
  assert.equal(calibration.changed, true);
  fold('flat');
  assert.equal(calibration.changed, false);
});

test('the chosen grid reaches the scene in every position and in a browser, the rings keep their own', () => {
  const ui = { grid: { value: 'dots' }, depthGrid: { value: 'lines' }, tabletop: { checked: true }, depthRaise: {}, depthSide: { value: '0' } };
  const layout = (config, metal = true, checking = false) => frameLayout({ ...defaults, ...config }, ui, { running: false }, metal, checking, false, 0);
  for (const config of [{ mode: 'flat' }, { mode: 'duo', auto: true }, { mode: 'duo', auto: false }]) assert.equal(layout(config).grid, 'dots');
  ui.tabletop.checked = false;
  assert.equal(layout({ mode: 'duo', auto: true }).grid, 'dots');
  assert.equal(layout({ mode: 'duo', auto: true }, true, true).grid, 'lines');
  assert.equal(layout({ mode: 'flat' }, false).grid, 'dots');
});

for (const [place, options, side] of [
  ['an open phone turned left', { size: sideways, hinge: 180, lying: 'landscape-primary' }, 'below'],
  ['an open phone turned right', { size: sideways, hinge: 180, lying: 'landscape-secondary' }, 'above'],
  ['an open phone that does not say how it lies', { size: sideways, hinge: 180, lying: null }, ''],
  ['an open phone held upright', { size: upright, hinge: 180 }, ''],
  ['a closed phone on its side', { size: { width: 678, height: 466 }, hinge: 0, lying: 'landscape-primary' }, ''],
  ['a phone without a hinge on its side', { size: { width: 874, height: 402 }, lying: 'landscape-primary' }, ''],
  ['a browser', { size: { width: 1440, height: 900 }, app: false, lying: 'landscape-primary' }, ''],
]) test(`${place} ${side ? `keeps the lens ${side} the scene free` : 'has no lens in the scene'}`, t => assert.equal(measures(t, options).dialog.dataset.lens, side));

test('the free place for the lens follows a half turn that keeps the size of the page', t => {
  const { dialog, calibration } = measures(t, { size: sideways, hinge: 180, lying: 'landscape-primary' });
  screen.orientation = { angle: screen.orientation.angle + 180, type: 'landscape-secondary' };
  calibration.sizeChanged();
  assert.equal(dialog.dataset.lens, 'above');
});
