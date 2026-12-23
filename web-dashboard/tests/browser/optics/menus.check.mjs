import { openControls } from './control-page.mjs';

const poses = {
  'half-folded Duo': { width: 669, height: 951, safe: [82, 0, 34, 0], fold: 112 },
  'open Duo': { width: 669, height: 951, safe: [82, 0, 34, 0], fold: 180 },
  'open Duo sideways': { width: 951, height: 669, safe: [0, 84, 21, 0], fold: 180, rail: true },
  'open Duo turned left': { width: 951, height: 669, safe: [0, 0, 34, 0], fold: 180, lying: 'landscape-primary', lens: [216, 611, 274, 648] },
  'open Duo turned right': { width: 951, height: 669, safe: [0, 0, 34, 0], fold: 180, lying: 'landscape-secondary', lens: [677, 21, 735, 58] },
  'closed Duo': { width: 466, height: 678, safe: [0, 84, 34, 0], fold: 0, rail: true },
  'closed Duo sideways': { width: 678, height: 466, safe: [0, 84, 21, 0], fold: 0, rail: true },
  'iPhone': { width: 402, height: 874, safe: [62, 0, 34, 0] },
  'iPhone sideways': { width: 874, height: 402, safe: [0, 62, 21, 62] },
  'computer': { width: 1440, height: 900, app: false },
};

async function open(t, pose, options) {
  await openControls(t, 'menus', poses[pose]);
  await t.page.evaluate(async options => {
    window.menus = await import('/menus.js');
    window.scene = await window.menus.openScene(options);
  }, { ...poses[pose], ...options });
}
const press = (t, selector) => t.page.evaluate(selector => document.querySelector('.hx[open] ' + selector).click(), selector);
const read = (t, key) => t.page.evaluate(key => document.querySelector(`.hx[open] [data-ui=${key}]`).textContent, key);

async function throughPages(t, look) {
  await look();
  for (const opener of ['chartOpen', 'readingOpen', 'moreOpen', 'settingsOpen']) {
    await press(t, `[data-ui=${opener}]`);
    await look();
    const deeper = await t.page.evaluate(() => [...document.querySelectorAll('.hx [data-page]:not([hidden]) [data-open]')].filter(el => el.offsetWidth).map(el => el.dataset.open));
    for (const next of deeper) {
      await press(t, `[data-page]:not([hidden]) [data-open=${next}]`);
      await look();
      await press(t, '[data-ui=back]');
    }
    await press(t, '[data-ui=done]');
  }
}

async function everyPage(t, pose, page, crowds) {
  await open(t, pose, { page, crowds });
  const found = [];
  await throughPages(t, async () => found.push(...await t.page.evaluate(safe => window.menus.faults(safe), poses[pose].safe ?? [0, 0, 0, 0])));
  await t.equal(`${page} with ${['a crowd', 'twice the crowd'][crowds - 1]} of accounts: every page fits, keeps its words and reaches every row`, found, []);
}

const rings = t => t.page.evaluate(() => {
  const button = document.querySelector('.hx[open] [data-ui=depthCheck]');
  return [button.offsetWidth > 0, button.disabled, document.querySelector('.hx[open] [data-ui=ringsHint]').textContent];
});
const ground = t => t.page.evaluate(() => ['::before', '::after'].map(part => getComputedStyle(document.body, part).display));

export const tests = {
  ...Object.fromEntries(Object.keys(poses).map(pose => ['Scene menus on the ' + pose, async t => {
    await everyPage(t, pose, 'home', 1);
    await everyPage(t, pose, 'analytics', 2);
  }])),
  ...Object.fromEntries(['light', 'dark'].map(theme => [`Every word can be read in each style on a ${theme} page`, async t => {
    await open(t, 'closed Duo');
    for (const style of ['cinematic', 'sculpted', 'mechanical', 'holographic']) {
      const found = [];
      await t.page.evaluate(([theme, style]) => window.menus.dress(theme, style), [theme, style]);
      await throughPages(t, async () => found.push(...await t.page.evaluate(() => window.menus.unreadable())));
      await t.equal(`${style}: contrast below 4.5`, found, []);
    }
  }])),
  'The calibration rings say why they rest and work the moment the phone is folded': async t => {
    await open(t, 'open Duo');
    await press(t, '[data-ui=settingsOpen]');
    await t.equal('Flat', await rings(t), [true, true, 'Fold the phone halfway to use it']);
    await t.page.evaluate(() => window.menus.bend(112));
    await t.equal('Folded', await rings(t), [true, false, 'Shows whether the 3D depth lines up']);
    await press(t, '[data-ui=depthCheck]');
    await t.visible('.hx[open] [data-ui=depth]', 'The rings page opens');
    await t.until('The scene shows the rings', () => JSON.parse(window.scene.plan().layout).config.instrument === true);
    await press(t, '[data-ui=depthReturn]');
    await t.until('The way back leads to the scene', () => !JSON.parse(window.scene.plan().layout).config.instrument);
  },
  'The calibration rings follow the real hinge, whatever Fold is set to': async t => {
    const bend = angle => t.page.evaluate(angle => window.menus.bend(angle), angle);
    await open(t, 'half-folded Duo');
    await press(t, '[data-ui=settingsOpen]');
    await t.equal('Half folded', await rings(t), [true, false, 'Shows whether the 3D depth lines up']);
    await press(t, '[data-ui=mode] [value=duo]');
    await t.equal('Half folded, Fold set to Folded', await rings(t), [true, false, 'Shows whether the 3D depth lines up']);
    await bend(180);
    await t.equal('Lying open, Fold set to Folded', await rings(t), [true, true, 'Fold the phone halfway to use it']);
    await bend(20);
    await t.equal('Nearly closed, Fold set to Folded', await rings(t), [true, true, 'Open the phone halfway to use it']);
    await bend(112);
    await press(t, '[data-ui=mode] [value=flat]');
    await t.equal('Half folded, Fold set to Flat', await rings(t), [true, true, 'Set Fold to Automatic under Fine tuning']);
    await press(t, '[data-ui=mode] [value=duo]');
    await press(t, '[data-ui=depthCheck]');
    await t.visible('.hx[open] [data-ui=depth]', 'The rings page opens');
    await bend(180);
    await t.until('Unfolding the phone closes the rings', () => document.querySelector('.hx[open] [data-ui=depth]').hidden);
  },
  'Scene and sound keep running beside an open menu': async t => {
    await open(t, 'half-folded Duo');
    for (const [opener, page] of [['settingsOpen', 'settings'], ['moreOpen', 'more'], ['readingOpen', 'readings']]) {
      await press(t, `[data-ui=${opener}]`);
      await t.equal('The menu is open', await t.page.evaluate(() => document.querySelector('.hx[open]').dataset.sheet), page);
      const [live, playing] = await t.page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => {
        window.scene.drawn(performance.now() / 1000);
        resolve([window.scene.plan().live, window.scene.heard.at(-1)]);
      }))));
      await t.equal(`${page}: scene and sound`, [live, playing], [true, true]);
      await press(t, '[data-ui=done]');
    }
  },
  'Nothing lies under the inner camera while it runs': async t => {
    for (const pose of ['open Duo turned left', 'open Duo turned right']) {
      const [left, top, right, bottom] = poses[pose].lens, covered = new Set();
      await open(t, pose);
      await press(t, '[data-ui=track]');
      await t.page.evaluate(() => window.scene.face(20));
      await t.until('The camera runs', () => document.querySelector('.hx[open] [data-ui=track]').getAttribute('aria-pressed') === 'true');
      await throughPages(t, async () => {
        const page = await t.page.evaluate(() => document.querySelector('.hx[open]').dataset.sheet || 'awake');
        for (const box of await t.page.evaluate(() => window.menus.painted())) {
          if (box.left < right && box.right > left && box.top < bottom && box.bottom > top) covered.add(`${page}: ${box.name}`);
        }
      });
      await t.equal(`${pose}: covered by the lens`, [...covered], []);
    }
  },
  'A hint leaves with the controls and comes back only with a new reason': async t => {
    const hint = () => t.page.evaluate(() => {
      const el = document.querySelector('.hx[open] [data-ui=notice]');
      return [el.textContent, el.offsetHeight > 0 && getComputedStyle(el.parentElement).opacity !== '0'];
    });
    const touch = () => t.page.evaluate(() => {
      const wake = document.querySelector('.hx[open] [data-ui=wake]');
      for (const type of ['pointerdown', 'pointerup']) wake.dispatchEvent(new PointerEvent(type, { pointerId: 1, pointerType: 'touch', bubbles: true }));
    });
    const resting = () => t.until('The controls rest', () => {
      const { opacity } = getComputedStyle(document.querySelector('.hx[open] .hx-ui'));
      return document.querySelector('.hx[open]').dataset.quiet === 'true' && opacity === '0' && document.querySelector('.hx[open] [data-ui=notice]').hidden;
    });
    await open(t, 'half-folded Duo');
    await press(t, '[data-ui=track]');
    await t.page.evaluate(() => window.scene.lose());
    await t.until('Without a face it says what to do', () => document.querySelector('.hx[open] [data-ui=notice]').textContent.startsWith('Tilt the upper half back'));
    await t.equal('The hint stands beside the controls', (await hint())[1], true);
    await resting();
    await touch();
    await t.equal('The same hint stays away', [(await hint())[0].startsWith('Tilt'), (await hint())[1]], [true, false]);
    await t.page.evaluate(() => window.menus.bend(145));
    await t.until('Another reason brings its hint', () => {
      const el = document.querySelector('.hx[open] [data-ui=notice]');
      return el.textContent.startsWith('Bring the upper half up') && el.offsetHeight > 0;
    });
  },
  'Each style says what one sees, and the grid reaches the scene': async t => {
    await open(t, 'half-folded Duo');
    await press(t, '[data-ui=moreOpen]');
    await t.equal('The page of the styles names the chosen one', await t.page.evaluate(() => document.querySelector('.hx[open] [data-open=style] em').textContent), 'Cinematic');
    await press(t, '[data-open=style]');
    const looks = await t.page.evaluate(() => [...document.querySelectorAll('.hx[open] [data-ui=style] label')].map(row => ({ line: row.querySelector('small').textContent, height: row.offsetHeight })));
    await t.shot('menu-style', 'the four styles with their lines');
    await t.check('Four different lines, each on a row for a thumb', new Set(looks.map(({ line }) => line)).size === 4 && looks.every(({ line, height }) => line.length > 10 && height >= 44));
    for (const style of ['holographic', 'sculpted', 'mechanical', 'cinematic']) {
      await t.page.locator(`.hx[open] [data-ui=style] label:has([value=${style}])`).click();
      await t.until(style + ' is chosen', style => document.querySelector('.hx[open]').dataset.style === style, style);
    }
    for (const grid of ['dots', 'lines', 'off']) {
      await t.page.locator(`.hx[open] [data-ui=grid] label:has([value=${grid}])`).click();
      await t.until(`The scene gets ${grid}`, grid => JSON.parse(window.scene.plan().layout).config.grid === grid, grid);
    }
  },
  'The ground for the clock leaves while the app draws the scene and returns with the page': async t => {
    for (const pose of ['open Duo', 'closed Duo']) {
      await open(t, pose);
      await t.equal(`${pose}: scene`, await ground(t), ['none', 'none']);
      await t.page.evaluate(() => window.scene.close());
      await t.equal(`${pose}: page`, await ground(t), ['block', 'block']);
    }
  },
  'A list opened by touch starts at the chosen account and its provider button leads there': async t => {
    await open(t, 'closed Duo', { crowds: 2 });
    await press(t, '[data-ui=chartOpen]');
    await t.page.evaluate(() => [...document.querySelectorAll('.hx[open] [data-ui=chartList] .hx-row')].find(row => row.textContent.startsWith('Weekly usage')).click());
    await press(t, '[data-ui=done]');
    await press(t, '[data-ui=readingOpen]');
    const place = () => t.page.evaluate(() => {
      const list = document.querySelector('.hx[open] [data-ui=list]'), { top } = list.getBoundingClientRect();
      const heading = [...list.querySelectorAll('h3')].findLast(el => el.getBoundingClientRect().top <= top + 1)?.textContent;
      return [heading, document.querySelector('.hx[open] [data-ui=facets] [aria-pressed=true]').textContent];
    });
    await t.equal('It opens at the first provider', await place(), ['Claude', 'Claude']);
    await t.page.evaluate(() => [...document.querySelectorAll('.hx[open] [data-ui=facets] button')].find(el => el.textContent === 'Antigravity').click());
    await t.equal('The button leads to its provider', await place(), ['Antigravity', 'Antigravity']);
    await t.page.evaluate(() => { document.querySelector('.hx[open] [data-ui=list]').scrollTop = 0; });
    await t.until('Scrolling moves the mark', () => document.querySelector('.hx[open] [data-ui=facets] [aria-pressed=true]').textContent === 'Claude');
  },
};
