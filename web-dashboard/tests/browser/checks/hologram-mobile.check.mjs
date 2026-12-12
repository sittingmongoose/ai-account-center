import { fixture, enter, settled, select, field, click, canvas } from './hologram.check.mjs';

export const audio = true;

const portrait = { width: 390, height: 844 };
const tap = (t, key) => t.page.locator(field(key)).tap();
const caption = (t, key) => t.page.locator(`.hx[open] [data-choice="${key}"] span`).innerText();

async function sceneRegion(t) {
  const bounds = await t.page.locator(canvas).boundingBox();
  const title = await t.page.locator('.hx[open] .hx-title').boundingBox();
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
  const issues = await t.page.evaluate(keys => {
    const problems = [];
    for (const key of keys) {
      const control = document.querySelector(`.hx[open] [data-ui="${key}"]`);
      if (!control || control.disabled) {
        problems.push(key + ' unavailable');
        continue;
      }
      const box = control.getBoundingClientRect();
      if (box.left < -1 || box.right > innerWidth + 1 || box.top < -1 || box.bottom > innerHeight - 34 + 1) {
        problems.push(key + ' outside safe area');
      }
      const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      if (!control.contains(hit)) problems.push(key + ' covered or hidden');
      if (control.matches('button') && !control.innerText.trim() && !control.querySelector('svg')?.getClientRects().length) {
        problems.push(key + ' has no visible icon or text');
      }
    }
    return problems;
  }, [
    'tour', 'expand', 'sound', 'track', 'calibrate', 'exit', 'before', 'exhibit', 'after',
    'prev', 'item', 'next', 'more', 'replay', 'style', 'fx', 'grid', 'inspect',
  ]);
  await t.check(`${width}x${height} controls fit above the home indicator and accept taps`, !issues.length, issues.join(', '));
  await t.visible(field('sound'), 'Speaker is reachable without scrolling', { scroll: false });
}

export const tests = {
  async 'Hologram mobile portrait keeps sound and navigation usable from 320 to 390 px'(t) {
    await fixture(t, 'home', { width: 320, height: 568 });
    await enter(t);
    for (const [width, height] of [[320, 568], [365, 740], [390, 844]]) {
      if (width !== 320) await t.viewport(width, height);
      await checkControls(t, width, height);
      const sound = t.page.locator(field('sound'));
      await tap(t, 'sound');
      await t.equal(`${width} px speaker offers mute after a tap`, await sound.getAttribute('aria-label'), 'Mute sound');
      await tap(t, 'sound');
      await t.equal(`${width} px speaker returns to muted`, await sound.getAttribute('aria-pressed'), 'false');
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
    await t.equal('Grid control shows the selected background', await caption(t, 'grid'), 'Dots');
    if (t.args.shots) await t.shot('hologram-mobile-landscape', 'Judge the horizontal toolbar and reading against the short dark scene');
    const first = await t.page.locator(field('count')).innerText();
    await tap(t, 'next');
    await t.check('Next steps to another reading', await t.page.locator(field('count')).innerText() !== first);
    await tap(t, 'calibrate');
    await t.visible(field('done'), 'Calibration can be dismissed on a short screen');
    await tap(t, 'done');
    await t.visible(field('replay'), 'Toolbar is accessible after closing calibration');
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
    const reading = await caption(t, 'item');
    await tap(t, 'expand');
    const expand = t.page.locator(field('expand') + '[aria-pressed=true]');
    await expand.waitFor({ timeout: 10000 });
    await click(t, 'replay');
    await t.page.locator(field('expand') + '[aria-pressed=false]').waitFor({ timeout: 10000 });
    await t.still(scene, 'Replay leaves a stable model under reduced motion');
    await t.painted(scene, 'Replay leaves the model visible', { minColors: 16 });
    await t.equal('Replay preserves the chosen reading', await caption(t, 'item'), reading);
  },

  async 'Hologram mobile Tour advances and stays stopped after manual chart navigation'(t) {
    await fixture(t, 'home', portrait);
    await enter(t);
    await settled(t, 'skyline');
    const first = await caption(t, 'exhibit');
    const next = await t.page.locator(field('exhibit')).evaluate(el => el.options[(el.selectedIndex + 1) % el.options.length].text);
    await tap(t, 'tour');
    await t.until('Tour advances to the next chart without input', title =>
      document.querySelector('.hx[open] [data-choice=exhibit] span')?.textContent === title,
    next, { timeout: 20000, hard: true });
    await t.equal('Tour still offers Pause after advancing', await t.page.locator(field('tour')).getAttribute('aria-label'), 'Pause tour');
    await tap(t, 'before');
    await t.equal('Manual navigation returns to the first chart', await caption(t, 'exhibit'), first);
    await t.equal('Tour offers Play again', await t.page.locator(field('tour')).getAttribute('aria-label'), 'Play tour');
    await t.visible(field('replay'), 'Manual navigation restores the toolbar');
    await t.page.waitForTimeout(7000);
    await t.equal('No automatic advance after another tour interval', await caption(t, 'exhibit'), first);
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
