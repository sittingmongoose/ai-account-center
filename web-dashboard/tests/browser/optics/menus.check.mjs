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

const renew = (t, change = {}) => t.page.evaluate(change => window.scene.renew(change), change);
const hold = (t, selector) => t.page.locator('.hx[open] ' + selector).focus();
const keyboard = t => t.page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve(window.menus.keyboard())))));
const actions = t => t.page.evaluate(() => [...document.querySelectorAll('.hx[open] .hx-acts button')].filter(el => el.offsetWidth).map(el => el.textContent));
const lasting = { tour: 'Stop tour', expand: 'Close reading' };

async function start(t, action) {
  await press(t, '[data-ui=moreOpen]');
  await press(t, `[data-ui=${action}]`);
  await t.until(`${lasting[action]} stands on the card`, words => {
    const leave = document.querySelector('.hx[open] [data-ui=leave]');
    return !leave.hidden && leave.textContent === words;
  }, lasting[action]);
}
const over = (t, action) => t.until(`${lasting[action]} leaves the card`, () => document.querySelector('.hx[open] [data-ui=leave]').hidden);

async function showChart(t, name) {
  await press(t, '[data-ui=chartOpen]');
  await t.page.evaluate(name => [...document.querySelectorAll('.hx[open] [data-ui=chartList] .hx-row')].find(row => row.textContent.startsWith(name)).click(), name);
  await press(t, '[data-ui=done]');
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
    await showChart(t, 'Weekly usage');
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
  'The keyboard stays in the scene when the control under it leaves': async t => {
    const steps = async (when, key, shown) => {
      const before = await read(t, shown);
      await t.page.keyboard.press(key);
      await t.check(`${when} ${key} still leads on`, await read(t, shown) !== before, before);
    };
    for (const pose of ['computer', 'iPhone']) {
      await open(t, pose);
      await steps(`${pose}, at first`, 'ArrowRight', 'fullLabel');
      for (const [action, words] of Object.entries(lasting)) {
        await start(t, action);
        await hold(t, '[data-ui=leave]');
        await t.page.keyboard.press('Enter');
        await over(t, action);
        await t.equal(`${pose}, after ${words} the keyboard stands on the button that took its place`, await keyboard(t), 'closeup');
        await steps(`${pose}, after ${words}`, 'ArrowRight', 'fullLabel');
      }
      await start(t, 'tour');
      await hold(t, '[data-ui=leave]');
      await steps(`${pose}, on Stop tour`, 'ArrowDown', 'chartName');
      await t.equal(`${pose}, the key that ended the tour leaves the keyboard on Close-up`, await keyboard(t), 'closeup');
    }
    await open(t, 'computer', { page: 'analytics' });
    await showChart(t, 'Activity by hour');
    await hold(t, '[data-ui=peak]');
    await steps('On Peak', 'PageDown', 'chartName');
    await t.check('The keyboard stays when the row of the hours leaves', await keyboard(t) !== 'nowhere', await keyboard(t));
    await steps('Without the row of the hours', 'PageDown', 'chartName');
    await open(t, 'computer');
    await hold(t, '[data-ui=readingOpen]');
    await t.page.evaluate(() => window.scene.empty());
    await t.equal('The keyboard goes to the next button when the card has left', await keyboard(t), 'moreOpen');
    await renew(t);
    await hold(t, '[data-ui=readingOpen]');
    await press(t, '[data-ui=readingOpen]');
    await t.page.evaluate(() => window.scene.empty());
    await press(t, '[data-ui=done]');
    await t.equal('The same when the card has left under its open list', await keyboard(t), 'moreOpen');
    await press(t, '[data-ui=settingsOpen]');
    await press(t, '[data-open=tuning]');
    await press(t, '[data-ui=eyeY] ~ [data-step="1"]');
    await hold(t, '.hx-slide:has([data-ui=eyeY]) [data-restore]');
    await t.page.keyboard.press('Enter');
    await t.equal('A used Reset hands the keyboard to its slider', await keyboard(t), 'Decrease Height');
  },
  'The keyboard keeps its place in an open list when numbers arrive': async t => {
    await open(t, 'computer');
    await press(t, '[data-ui=readingOpen]');
    for (const [news, change] of [['the same numbers', {}], ['new numbers', { more: 1 }]]) {
      await hold(t, '[data-ui=about] button');
      await renew(t, change);
      await t.equal(`Details with ${news}`, await keyboard(t), 'detail');
    }
    await hold(t, '[data-ui=list] .hx-row:nth-of-type(4)');
    const row = await keyboard(t);
    await renew(t, { more: 2 });
    await t.equal('A row with new numbers', await keyboard(t), row);
    await hold(t, '[data-ui=facets] button:last-child');
    const place = await keyboard(t);
    await renew(t, { without: ['Codex'] });
    await t.equal('A provider button when another provider leaves', await keyboard(t), place);
    await hold(t, '[data-ui=list] [aria-current=true]');
    await t.page.evaluate(() => window.scene.empty());
    await t.equal('A list that has emptied hands it to the next button', await keyboard(t), 'done');
    await renew(t, { without: ['Codex'] });
    await press(t, '[data-ui=done]');
    await press(t, '[data-ui=chartOpen]');
    await hold(t, '[data-ui=chartList] .hx-row:nth-of-type(3)');
    const chart = await keyboard(t);
    await renew(t);
    await t.equal('A chart whose number of readings grows', await keyboard(t), chart);
  },
  'A new reading is said once, unchanged numbers say nothing': async t => {
    await open(t, 'computer');
    await t.page.evaluate(() => { window.said = window.menus.listen(); });
    const heard = async act => {
      await act();
      return t.page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => resolve(window.said.splice(0)))));
    };
    const says = async (name, act, amount) => t.equal(name, await heard(act), [`${await read(t, 'fullLabel')}, ${amount}`]);
    await says('A saved reading', () => t.page.keyboard.press('ArrowRight'), 'Cached 22%');
    await says('A fresh one', () => t.page.keyboard.press('ArrowLeft'), '38.4%');
    await t.equal('The same numbers', await heard(() => renew(t)), []);
    await says('New numbers for this reading', () => renew(t, { more: 1 }), '39.4%');
    const turn = await heard(() => t.page.keyboard.press('ArrowDown'));
    await t.equal('The same reading in the next chart', turn, [await read(t, 'chartName')]);
    await press(t, '[data-ui=readingOpen]');
    await t.page.evaluate(() => { window.said.length = 0; });
    await t.equal('Under an open list', await heard(() => renew(t, { more: 2 })), []);
  },
  'An open list carries the name of the chart it shows': async t => {
    const titles = async () => [await read(t, 'heading'), await t.page.evaluate(() => document.querySelector('.hx[open] [data-ui=list] .hx-row span').textContent)];
    await open(t, 'half-folded Duo');
    await showChart(t, 'Antigravity');
    await press(t, '[data-ui=readingOpen]');
    const before = await titles();
    await t.check('It opens as Antigravity', before[0].startsWith('Antigravity'), before.join(' | '));
    await renew(t, { more: 1 });
    await t.equal('New numbers keep its name', await titles(), before);
    await renew(t, { without: ['Antigravity'] });
    const after = await titles();
    await t.equal('Another chart brings its own name', after[0], await read(t, 'chartName'));
    await t.check('With its own readings', after[1] !== before[1], after.join(' | '));
    await t.equal('Opened at the chosen reading', await t.page.evaluate(safe => window.menus.faults(safe), poses['half-folded Duo'].safe), []);
  },
  'Close-up stays away while a tour runs or a reading is open': async t => {
    await open(t, 'half-folded Duo');
    for (const [action, words] of Object.entries(lasting)) {
      await start(t, action);
      await t.equal(`${words} stands beside More`, await actions(t), [words, 'More']);
      await renew(t, { more: 1 });
      await t.equal(`${words} after new numbers`, await actions(t), [words, 'More']);
      await press(t, '[data-ui=leave]');
      await over(t, action);
      await t.equal(`After ${words}`, await actions(t), ['Close-up', 'More']);
    }
    await t.page.evaluate(() => window.scene.empty());
    await t.equal('Without a reading', await actions(t), ['More']);
    await renew(t);
    await t.equal('With readings again', await actions(t), ['Close-up', 'More']);
  },
  'Offline, a reading kept from before says Cached on the card, in the list, on its sign and aloud': async t => {
    const told = () => t.page.evaluate(() => {
      const words = selector => document.querySelector('.hx[open] ' + selector)?.textContent ?? '';
      return [words('[data-ui=value]'), words('[data-ui=state]'), words('[data-ui=list] [aria-current=true] small'), window.scene.sign(), words('[data-ui=stale]')];
    });
    const fits = async part => t.equal(part + ' still fits', await t.page.evaluate(safe => window.menus.faults(safe), poses['half-folded Duo'].safe), []);
    for (const [page, age] of [['home', 'Offline · 1m ago'], ['analytics', 'Offline · data from 1m ago']]) {
      await open(t, 'half-folded Duo', { page });
      const online = await told(), [value, , row] = online;
      await t.equal(`${page}: a fresh reading`, online, [value, '', row, value, '']);
      const said = await t.page.evaluateHandle(() => window.menus.listen());
      await t.page.evaluate(() => window.scene.offline());
      const offline = await told();
      await t.equal(`${page}: offline`, offline, [value, 'Cached', [row, 'Cached'].filter(Boolean).join(' · '), 'Cached ' + value, age]);
      await t.page.evaluate(() => window.scene.ask());
      await t.equal(`${page}: while the page asks again`, (await told()).slice(0, 4), offline.slice(0, 4));
      await t.page.evaluate(() => window.scene.offline());
      await t.equal(`${page}: said once`, (await said.jsonValue()).map(words => words.split(', ').at(-1)), ['Cached ' + value]);
      await fits(`${page}: the card`);
      await press(t, '[data-ui=readingOpen]');
      await fits(`${page}: the list`);
      await t.page.evaluate(() => window.scene.online());
      await t.equal(`${page}: online again`, await told(), online);
    }
  },
  'Folding or turning the phone in the middle of a gesture ends the whole gesture': async t => {
    const { mouse } = t.page, from = [330, 480];
    const state = () => t.page.evaluate(async () => {
      for (let frame = 0; frame < 8; frame++) await new Promise(requestAnimationFrame);
      return { chart: document.querySelector('.hx[open] [data-ui=chartName]').textContent, ...window.scene.view() };
    });
    const bend = angle => t.page.evaluate(angle => window.menus.bend(angle), angle);
    async function gesture([x, y, rest = 0], midway) {
      const to = way => mouse.move(from[0] + way * x, from[1] + way * y);
      await to(0);
      await mouse.down();
      if (rest) await t.page.waitForTimeout(rest);
      await to(1);
      const then = await midway?.();
      await to(2);
      await to(3);
      await mouse.up();
      return then;
    }
    async function ends(name, way, part, reshape) {
      const then = await gesture(way, async () => {
        await reshape();
        return state();
      });
      const changed = async () => {
        const now = await state();
        return Object.keys(now).filter(key => now[key] !== then[key]);
      };
      await t.equal(name + ' on the way: nothing more comes of it', await changed(), []);
      await gesture(way);
      await t.equal(name + ' before: it works', await changed(), [part]);
    }
    const swipe = [0, -70];
    await open(t, 'open Duo');
    await ends('A swipe, turned sideways', swipe, 'chart', () => t.page.setViewportSize({ width: 951, height: 669 }));
    await open(t, 'open Duo');
    for (const [name, way, part] of [['A swipe', swipe, 'chart'], ['A look around', [30, 0, 320], 'side'], ['A turn', [50, 0], 'angle']]) {
      await bend(180);
      await ends(name + ', folded', way, part, () => bend(112));
    }
  },
  'The paper lines follow the grid from the first moment on': async t => {
    const lines = () => t.page.evaluate(() => {
      const chosen = document.querySelector('.hx[open] [data-ui=grid] :checked').value;
      return [chosen, getComputedStyle(document.querySelector('.hx[open] .hx-grid')).backgroundImage !== 'none'];
    });
    await open(t, 'computer');
    await t.equal('When the scene opens', await lines(), ['off', false]);
    for (const grid of ['lines', 'dots', 'off']) {
      await press(t, `[data-ui=grid] [value=${grid}]`);
      await t.equal(grid, await lines(), [grid, grid !== 'off']);
    }
  },
  'The button back to the recommended values names what it resets': async t => {
    const controls = { fold: '[data-ui=mode] [value=duo]', eyes: '[data-ui=viewingEye] [value=left]', camera: '[data-ui=mirror]', hands: '[data-ui=gestures]', screen: '[data-ui=widthMm] ~ [data-step="1"]' };
    const states = () => t.page.evaluate(controls => Object.fromEntries(Object.entries(controls).map(([part, selector]) => {
      const el = document.querySelector('.hx[open] ' + selector);
      return [part, el.tagName === 'BUTTON' ? el.parentElement.querySelector('input').value : String(el.checked)];
    })), controls);
    await open(t, 'half-folded Duo');
    await press(t, '[data-ui=settingsOpen]');
    await press(t, '[data-open=tuning]');
    const usual = await states();
    for (const selector of Object.values(controls)) await press(t, selector);
    const changed = await states();
    await t.equal('Every part of the page takes a change', Object.keys(controls).filter(part => changed[part] === usual[part]), []);
    await press(t, '[data-ui=reset]');
    const now = await states(), line = await read(t, 'reset');
    await t.equal('It names the parts that are back, and no other', Object.keys(controls).filter(part => line.toLowerCase().includes(part)), Object.keys(controls).filter(part => now[part] === usual[part]));
  },
};
