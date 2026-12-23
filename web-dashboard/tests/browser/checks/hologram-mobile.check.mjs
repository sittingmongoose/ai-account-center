import {
  fixture, enter, settled, select, field, click, canvas, card, text, chosen, press, openPage, onPage, nextReading,
} from './hologram.check.mjs';
import { allowRecordedRequestFailures, recordRequestFailures } from '../request-failures.mjs';

export const audio = true;

const portrait = { width: 390, height: 844 };
const tap = (t, key) => t.page.locator(field(key)).tap();
const cutOff = (request, { error }) => request.url().endsWith('.mp3') && error === 'net::ERR_ABORTED';

async function sceneRegion(t) {
  const bounds = await t.page.locator(canvas).boundingBox();
  const title = await t.page.locator('.hx[open] .hx-top').boundingBox();
  const dock = await t.page.locator('.hx[open] .hx-dock').boundingBox();
  const y = Math.ceil(title.y + title.height) + 24;
  return { x: bounds.x, y, width: bounds.width, height: Math.floor(dock.y) - 24 - y };
}

async function checkControls(t, width, height) {
  await t.until(`Scene fills ${width}x${height}`, size => {
    const box = document.querySelector('.hx[open]')?.getBoundingClientRect();
    return box && Math.abs(box.width - size.width) <= 1 && Math.abs(box.height - size.height) <= 1;
  }, { width, height }, { timeout: 10000, hard: true });
  await settled(t, 'skyline');
  const issues = [];
  const probe = async (page, keys) => issues.push(...await t.page.evaluate(({ page, keys }) => {
    const problems = [];
    const room = document.querySelector('.hx[open] ' + (page ? '.hx-sheet' : '.hx-ui')).getBoundingClientRect();
    if (page && (room.left < -1 || room.right > innerWidth + 1 || room.top < -1 || room.bottom > innerHeight - 34 + 1)) {
      problems.push(page + ' outside safe area');
    }
    for (const key of keys) {
      const control = document.querySelector(`.hx[open] [data-ui="${key}"], .hx[open] [data-page="${page}"] [data-open="${key}"]`);
      if (!control || control.disabled) {
        problems.push(key + ' unavailable');
        continue;
      }
      if (page) control.scrollIntoView({ block: 'center' });
      const box = control.getBoundingClientRect();
      if (box.left < -1 || box.right > innerWidth + 1 || box.top < -1 || box.bottom > innerHeight - 34 + 1) {
        problems.push(key + ' outside safe area');
      }
      if (box.height < 44 || box.width < 44) problems.push(`${key} is only ${box.width}x${box.height}`);
      const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      if (!control.contains(hit)) problems.push(key + ' covered or hidden');
      if (control.matches('button') && !control.innerText.trim() && !control.querySelector('svg')?.getClientRects().length) {
        problems.push(key + ' has no visible icon or text');
      }
    }
    return problems;
  }, { page, keys }));
  await probe('', [...card, 'closeup']);
  for (const [pages, keys] of [
    [['more'], ['tour', 'replay', 'expand', 'detail', 'style', 'inspect', 'done']],
    [['more', 'style'], ['style', 'grid', 'back', 'done']],
    [['settings'], ['center', 'fx', 'audio', 'picture', 'tuning', 'done']],
  ]) {
    await onPage(t, pages, () => probe(pages.at(-1), keys));
  }
  await t.check(`${width}x${height} controls fit above the home indicator and accept taps`, !issues.length, issues.join(', '));
  await t.visible(field('sound'), 'Speaker is reachable without scrolling', { scroll: false });
}

export const tests = {
  async 'Hologram mobile portrait keeps sound and navigation usable from 320 to 390 px'(t) {
    allowRecordedRequestFailures(t);
    await fixture(t, 'home', { width: 320, height: 568 });
    await enter(t);
    for (const [width, height] of [[320, 568], [365, 740], [390, 844]]) {
      if (width !== 320) await t.viewport(width, height);
      await checkControls(t, width, height);
      const sound = t.page.locator(field('sound'));
      await tap(t, 'sound');
      await t.equal(`${width} px speaker offers mute after a tap`, await sound.getAttribute('aria-label'), 'Mute sound');
      await recordRequestFailures(t, async () => {
        await tap(t, 'sound');
        await t.equal(`${width} px speaker returns to muted`, await sound.getAttribute('aria-pressed'), 'false');
      }, cutOff);
      if (t.args.shots && width !== 365) {
        await t.shot('hologram-mobile-' + width, 'Judge icon separation, scene clearance and reading legibility above the home indicator');
      }
    }
  },

  async 'Hologram mobile landscape toolbar, reading navigation and settings at 844x390'(t) {
    await fixture(t, 'home', { width: 844, height: 390, theme: 'dark' });
    await enter(t);
    await checkControls(t, 844, 390);
    await select(t, 'grid', 'dots');
    await t.equal('Grid control shows the selected background', await chosen(t, 'grid'), 'dots');
    await t.equal('The scene has the selected background', await t.page.locator('.hx').getAttribute('data-grid'), 'dots');
    if (t.args.shots) await t.shot('hologram-mobile-landscape', 'Judge the horizontal toolbar and reading against the short dark scene');
    await nextReading(t);
    await openPage(t, 'settings', 'tuning');
    await t.visible(field('done'), 'Calibration can be dismissed on a short screen');
    await tap(t, 'done');
    await t.visible(field('moreOpen'), 'Toolbar is accessible after closing calibration');
    await tap(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.visible('.holo-entry:visible', 'Home is accessible again');
  },

  async 'Hologram mobile reduced motion keeps the scene still and Replay resets expansion'(t) {
    await fixture(t, 'home', { ...portrait, reducedMotion: 'reduce' });
    await enter(t);
    await settled(t, 'skyline');
    await select(t, 'grid', 'off');
    const scene = await sceneRegion(t);
    await t.painted(scene, 'The model is visible without the grid or toolbar', { minColors: 16 });
    await t.still(scene, 'The model has no ambient motion');
    const reading = await text(t, 'fullLabel');
    await press(t, 'expand');
    const expanded = value => t.page.locator(field('expand') + '[aria-pressed=' + value + ']').waitFor({ state: 'attached', timeout: 10000 });
    await expanded(true);
    await t.visible(field('leave'), 'The card offers to close the reading');
    await press(t, 'replay');
    await expanded(false);
    await t.visible(field('closeup'), 'The card is back to its usual actions');
    await t.still(scene, 'Replay leaves a stable model under reduced motion');
    await t.painted(scene, 'Replay leaves the model visible', { minColors: 16 });
    await t.equal('Replay preserves the chosen reading', await text(t, 'fullLabel'), reading);
  },

  async 'Hologram mobile Tour advances and stays stopped after manual chart navigation'(t) {
    await fixture(t, 'home', portrait);
    await enter(t);
    await settled(t, 'skyline');
    const first = await text(t, 'chartName');
    await tap(t, 'after');
    const next = await text(t, 'chartName');
    await tap(t, 'before');
    await t.check('The charts have different names', first !== next && await text(t, 'chartName') === first, first + ' | ' + next);
    await settled(t, 'skyline');
    await press(t, 'tour');
    await t.until('Tour advances to the next chart without input', title =>
      document.querySelector('.hx[open] [data-ui=chartName]')?.textContent === title,
    next, { timeout: 20000, hard: true });
    await t.equal('The card still offers Stop tour after advancing', await t.page.locator(field('leave')).innerText(), 'Stop tour');
    await t.equal('Close-up stays away until the tour ends', await t.page.locator(field('closeup')).isVisible(), false);
    await tap(t, 'before');
    await t.equal('Manual navigation returns to the first chart', await text(t, 'chartName'), first);
    await t.equal('Tour can be started again', await t.page.locator(field('tour')).getAttribute('aria-pressed'), 'false');
    await t.equal('Nothing is left to stop', await t.page.locator(field('leave')).isVisible(), false);
    await t.visible(field('closeup'), 'Manual navigation restores the toolbar');
    await t.page.waitForTimeout(7000);
    await t.equal('No automatic advance after another tour interval', await text(t, 'chartName'), first);
    await press(t, 'tour');
    await tap(t, 'leave');
    await t.equal('Stop tour on the card ends it', await t.page.locator(field('tour')).getAttribute('aria-pressed'), 'false');
    await t.until('The keyboard stands on Close-up', () => document.activeElement.dataset.ui === 'closeup');
    const reading = await text(t, 'fullLabel');
    await t.page.keyboard.press('ArrowRight');
    await t.check('An arrow key leads to the next reading', await text(t, 'fullLabel') !== reading, reading);
    await settled(t, 'skyline');
  },

  async 'Hologram mobile WebGL context loss returns to Home and permits a fresh scene'(t) {
    await fixture(t, 'home', portrait);
    await enter(t);
    await settled(t, 'skyline');
    await t.page.locator(canvas).evaluate(el => {
      const extension = el.getContext('webgl2')?.getExtension('WEBGL_lose_context');
      if (!extension) throw new Error('GPU browser cannot simulate WebGL context loss');
      extension.loseContext();
    });
    await t.page.locator('.hx').waitFor({ state: 'detached', timeout: 15000 });
    const error = t.page.locator('.toast').filter({ hasText: 'Hologram unavailable' });
    await error.waitFor();
    await t.check('Failure message explains the WebGL requirement', (await error.innerText()).includes('WebGL'));
    await error.getByRole('button', { name: 'Dismiss' }).tap();
    await t.visible('.holo-entry:visible', 'Home offers a fresh Hologram session');
    await enter(t);
    await settled(t, 'skyline');
    await t.moving(await sceneRegion(t), 'The reopened model animates independently of the controls', { ms: 1500 });
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
  },
};
