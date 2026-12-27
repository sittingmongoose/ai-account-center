import { homeAccounts, homeProfiles } from '../home-fixture.mjs';
import { analyticsFixture } from '../device/analytics-fixture.mjs';
import { ACCOUNTS, DASHBOARD, composedForItsBoxes, serveView } from './analytics-page.check.mjs';
import { gallery } from '../hologram-gallery.mjs';

const entry = '.holo-entry:visible';
const canvas = '.hx[open] [data-ui="canvas"]';
const field = name => '.hx[open] [data-ui="' + name + '"]';
const click = (t, key) => t.page.locator(field(key)).click();
const wake = t => t.page.keyboard.press('Shift');
const text = (t, key) => t.page.locator(field(key)).textContent();

const openers = { charts: 'chartOpen', readings: 'readingOpen', more: 'moreOpen', settings: 'settingsOpen' };
const controls = {
  more: ['tour', 'replay', 'expand', 'inspect'],
  'more style': ['style', 'grid'],
  'more filters': ['range', 'provider', 'measure', 'split', 'cache', 'focus', 'compare'],
  settings: ['depthCheck', 'center', 'fx'],
  'settings audio': ['music', 'ambience', 'sounds'],
  'settings picture': ['hdr', 'brilliance', 'resolve', 'sustain', 'diagnostics'],
  'settings tuning': ['mode', 'tabletop', 'viewingEye', 'mirror', 'gestures'],
};
const scenes = ['columns', 'deck', 'heat', 'port', 'ribbon', 'ring', 'skyline', 'stack'];
const pageOf = key => Object.keys(controls).find(page => controls[page].includes(key))?.split(' ');
const charts = {
  trend: ['Estimated cost'], donut: ['Model share of tokens'], models: ['Estimated cost by model'],
  quota: ['Quota used by account', 'Storm'], 'quota-skyline': ['Quota used by account', 'Skyline'],
  heat: ['Estimated cost by local hour'], daily: ['Daily cost by provider'], cache: ['Cache reads and writes'],
  'info-kpis': ['Usage totals'], 'home-claude-skyline': ['Claude', 'Skyline'],
};

async function openPage(t, first, inner) {
  await wake(t);
  await click(t, openers[first]);
  if (inner) await t.page.locator('.hx[open] [data-page="' + first + '"] [data-open="' + inner + '"]').click();
  await t.page.locator('.hx[open][data-sheet="' + (inner ?? first) + '"]').waitFor();
}

async function onPage(t, page, act) {
  await openPage(t, ...page);
  await act();
  await click(t, 'done');
}

async function press(t, key) {
  await openPage(t, ...pageOf(key));
  await click(t, key);
}

async function pick(t, key, value) {
  const option = t.page.locator(field(key) + ' input[value="' + value + '"]');
  if (await option.count()) await option.check();
  else await t.page.locator(field(key)).selectOption(value);
}

const select = (t, key, value) => pageOf(key) ? onPage(t, pageOf(key), () => pick(t, key, value)) : pick(t, key, value);
const chosen = (t, key) => t.page.locator(field(key)).evaluate(el => (el.querySelector('input:checked') ?? el).value);
const row = (t, list, name) => t.page.locator(field(list) + ' .hx-row')
  .filter({ has: t.page.getByText(name, { exact: true }) });

const openChart = (t, id) => onPage(t, ['charts'], async () => {
  const [name, scene] = charts[id];
  await row(t, 'chartList', name).click();
  if (scene) await t.page.locator(field('look')).getByRole('button', { name: scene, exact: true }).click();
  await t.equal('The list marks ' + name, await row(t, 'chartList', name).getAttribute('aria-current'), 'true');
});

const nextRow = t => t.page.locator(field('list') + ' .hx-row[aria-current=true] ~ .hx-row').first();

async function nextReading(t) {
  const before = await text(t, 'fullLabel');
  await onPage(t, ['readings'], async () => {
    await nextRow(t).click();
    await t.equal('The list marks one reading', await t.page.locator(field('list') + ' .hx-row[aria-current=true]').count(), 1);
  });
  await t.check('The card shows another reading', await text(t, 'fullLabel') !== before, before);
}

function eveningWorkload(ms, rand) {
  const localHour = (new Date(ms).getUTCHours() + 8) % 24;
  const morning = Math.exp(-((localHour - 8) ** 2) / 9);
  const evening = Math.exp(-((localHour - 20) ** 2) / 8);
  return (.085 + .47 * morning + 1.34 * evening) * (.79 + .39 * rand());
}

async function fixture(t, page, { width = 669, height = 869, theme = 'light', reducedMotion = 'no-preference', timezoneId, scale = 1, phone = true,
  usage = range => analyticsFixture({ range, accounts: ACCOUNTS, hourlyPattern: t.args.coastalWeek ? eveningWorkload : undefined }) } = {}) {
  await t.newContext({ viewport: { width, height }, serviceWorkers: 'block', isMobile: phone, hasTouch: phone, deviceScaleFactor: scale, reducedMotion, timezoneId });
  if (t.args.gallery) await gallery(t.page);
  await t.page.addInitScript(value => localStorage.setItem('aac-theme', value), theme);
  await t.app.signIn();
  if (timezoneId) await t.app.stub('/api/accounts/preferences', { timeZone: timezoneId });
  const answers = [];
  if (page === 'home') {
    const dashboard = () => ({ ...homeAccounts(), server: { version: '', commit: null, views: ['home'] } });
    await t.app.stub('/api/accounts/dashboard', dashboard());
    await t.app.stub('/api/claude/desktop-profiles', homeProfiles());
    await t.page.route(u => u.pathname === '/api/views/home', async route => {
      const request = route.request();
      const json = await t.app.homeView({
        dashboard: dashboard(), profiles: homeProfiles().profiles,
        antigravity: { schemaVersion: 1, hostId: 'ubuntu', profiles: [] },
        contextHeader: request.headers()['x-aac-home-context'],
        platform: new URL(request.url()).searchParams.get('platform') ?? 'mac',
      });
      answers.push(json);
      await route.fulfill({ json });
    });
  } else await t.app.stub('/api/accounts/dashboard', DASHBOARD);
  await serveView(t, url => usage(url.searchParams.get('range') || '7d'));
  await t.goto('/app/' + page + '?e2e&motion&safe=' + (t.args.insets || '0,0,34,0'), { settleMs: 300 });
  await t.page.locator(page === 'home' ? '.home :is(.hrow, .hcard)' : '.ax-page .kpi').first().waitFor({ timeout: 30000 });
  if (page === 'analytics') await composedForItsBoxes(t);
  return answers;
}

async function enter(t) {
  await t.page.locator(entry).click();
  await t.until('Hologram opens with a reading', () =>
    !!document.querySelector('.hx[open] [data-ui="value"]')?.textContent, null, { timeout: 10000, hard: true });
}

const card = ['exit', 'sound', 'track', 'settingsOpen', 'chartOpen', 'before', 'after', 'moreOpen', 'readingOpen'];

async function settled(t, kind) {
  await t.page.locator('.hx[open][data-motion=still][data-kind=' + kind + ']').waitFor({ timeout: 12000 });
  await t.painted(canvas);
  await t.check(kind + ' controls are visible without horizontal scrolling', await t.page.evaluate(names => {
    const dialog = document.querySelector('.hx[open]');
    const shown = [...dialog.querySelectorAll('.hx-top button, .hx-dock button, .hx-dock .hx-choice')].filter(el => el.checkVisibility());
    const running = dialog.dataset.tour === 'true' || dialog.dataset.expand === 'true';
    const offered = name => shown.some(el => el.dataset.ui === name);
    return dialog.scrollWidth <= dialog.clientWidth && names.every(offered) && offered('leave') === running && offered('closeup') !== running
      && shown.every(el => {
        const box = el.getBoundingClientRect();
        return box.top >= 0 && box.left >= 0 && box.bottom <= innerHeight + 1 && box.right <= innerWidth + 1;
      });
  }, card));
}

function look(t, name, reason) {
  return t.args.shots ? t.shot('hologram-' + name, reason) : undefined;
}

export const tests = {
  async 'Hologram Home draws accepted percentages, replays and returns to the dashboard'(t) {
    const answers = await fixture(t, 'home');
    await enter(t);
    const values = answers.flatMap(a => (a.view || a).sections ?? []).flatMap(s => s.rows ?? [])
      .flatMap(row => row.cells ?? []).filter(cell => cell.hasValue).map(cell => cell.valueText + '%');
    const actual = await t.page.locator(field('value')).textContent();
    await t.check('Home reading is a Rust meter from this accepted view', values.includes(actual), actual);
    await settled(t, 'skyline');
    await look(t, 'skyline', 'Office towers with the selected usage level lit');
    await t.moving(canvas);
    await select(t, 'fx', 'intro');
    await t.still(canvas);
    await t.page.mouse.move(320, 350);
    await t.page.mouse.wheel(0, 170);
    await t.moving(canvas);
    await settled(t, 'columns');
    await t.equal('Scrolling between forms keeps the selected account', await t.page.locator(field('value')).textContent(), actual);
    await look(t, 'usage', 'Material, reading labels, contact shadows and separation of usage windows');
    const paperLines = () => t.page.locator('.hx-grid').evaluate(el => getComputedStyle(el).backgroundImage !== 'none');
    await t.equal('The grid is off at first', await chosen(t, 'grid'), 'off');
    await t.equal('The page draws no paper lines at first', await paperLines(), false);
    await press(t, 'replay');
    await t.moving(canvas);
    await settled(t, 'columns');
    await t.still(canvas);
    await nextReading(t);
    await t.check('Selection keeps the completed reveal', await t.page.locator('.hx').getAttribute('data-motion') === 'still');
    await select(t, 'style', 'mechanical');
    await settled(t, 'columns');
    await look(t, 'mechanical', 'Mechanical usage columns and selected reading');
    for (const mode of ['dots', 'off', 'lines']) {
      await select(t, 'grid', mode);
      await t.equal('Grid ' + mode, await t.page.locator('.hx').getAttribute('data-grid'), mode);
      await t.equal('The page shows grid ' + mode, await chosen(t, 'grid'), mode);
      await t.equal('Paper pattern with grid ' + mode, await paperLines(), mode !== 'off');
    }
    await onPage(t, ['settings', 'tuning'], async () => {
      await pick(t, 'mode', 'duo');
      await look(t, 'calibration', 'Crease guide and calibration controls on a Duo portrait viewport');
    });
    await settled(t, 'columns');
    await look(t, 'fold', 'Both folded display projections and stationary controls');
    await t.page.evaluate(() => {
      Object.defineProperty(visualViewport, 'scale', { configurable: true, value: 1.2 });
      visualViewport.dispatchEvent(new Event('resize'));
    });
    await press(t, 'replay');
    await t.equal('Folded replay stays suspended while magnified', await t.page.locator(canvas).isVisible(), false);
    await t.check('Magnified view cannot start tracking', await t.page.locator(field('track')).isDisabled());
    await t.page.evaluate(() => {
      delete visualViewport.scale;
      visualViewport.dispatchEvent(new Event('resize'));
    });
    await t.equal('Alignment message clears after zoom resets', await t.page.locator(field('notice')).textContent(), '');
    await settled(t, 'columns');
    await press(t, 'inspect');
    await t.page.locator('.holo-entry.active:visible').waitFor();
    await enter(t);
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.visible('.home .hsec', 'Home is usable on exit');
    await enter(t);
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
  },

  async 'Hologram Home and Analytics lead through all eight scenes before one returns'(t) {
    for (const page of ['home', 'analytics']) {
      const asked = [];
      await fixture(t, page, { usage: range => {
        asked.push(range);
        return analyticsFixture({ range, accounts: ACCOUNTS });
      } });
      await t.equal(page + ' reads usage numbers for its own charts only', asked.length > 0, page === 'analytics');
      await enter(t);
      await t.page.locator(field('chartList') + ' .hx-row', { has: t.page.getByText('Estimated cost by model', { exact: true }) })
        .waitFor({ state: 'attached', timeout: 30000 });
      const shown = [];
      for (let step = 0; step < scenes.length; step++) {
        if (step) await click(t, 'after');
        const kind = await t.page.locator('.hx[open]').getAttribute('data-kind');
        await settled(t, kind);
        shown.push(await text(t, 'chartName') === 'Estimated cost by model' ? 'port' : kind);
        await look(t, page + '-turn-' + (step + 1), 'The scene for turn ' + (step + 1) + ' on ' + page + ': ' + shown.at(-1));
        await wake(t);
      }
      await t.equal(page + ' shows each scene once in eight turns', shown.toSorted().join(' '), scenes.join(' '));
      await click(t, 'exit');
      await t.page.locator('.hx').waitFor({ state: 'detached' });
    }
  },

  async 'Hologram Home offers the filters of a usage chart and opens its page, also without readings'(t) {
    await fixture(t, 'home', { usage: range => analyticsFixture({
      range, accounts: ACCOUNTS, hourlyPattern: range === '24h' ? () => 0 : undefined,
    }) });
    await enter(t);
    const filters = t.page.locator('.hx[open] [data-page="more"] [data-open="filters"]');
    await onPage(t, ['more'], () => t.equal('A chart of accounts has no filters', filters.isVisible(), false));
    await openChart(t, 'trend');
    await settled(t, 'ribbon');
    await onPage(t, ['more', 'filters'], async () => {
      await pick(t, 'range', '30d');
      await t.until('The usage chart on Home follows its range', () =>
        document.querySelector('.hx [data-ui=range]').parentElement.querySelector('b').textContent === '30 days',
      null, { hard: true, timeout: 15000 });
    });
    await openChart(t, 'donut');
    await settled(t, 'ring');
    await onPage(t, ['more', 'filters'], () => pick(t, 'range', '24h'));
    await t.until('A range without use leaves the chart empty', () =>
      document.querySelector('.hx [data-ui=empty]').textContent === 'No readings in this view', null, { hard: true, timeout: 15000 });
    await t.equal('The empty chart keeps its place', await text(t, 'chartName'), charts.donut[0]);
    await press(t, 'inspect');
    await t.page.locator('.ax-page .kpi').first().waitFor({ timeout: 30000 });
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.equal('Full page leads to Analytics', new URL(t.page.url()).pathname, '/app/analytics');
  },

  async 'The page behind a scene keeps its width and its place, free or locked by Details'(t) {
    await fixture(t, 'home', { width: 1280, height: 360, phone: false, reducedMotion: 'reduce' });
    await t.page.addStyleTag({ content: 'html::-webkit-scrollbar { width: 15px }' });
    const place = () => t.page.evaluate(() => {
      const { left, top, width } = document.querySelector('.home').getBoundingClientRect();
      return { bar: innerWidth - document.documentElement.clientWidth, scrolled: scrollY, box: [left, top, width].join(' ') };
    });
    await t.page.evaluate(() => scrollTo({ top: 30, behavior: 'instant' }));
    const start = await place();
    await t.check('The page is scrolled and its scrollbar takes room', start.bar === 15 && start.scrolled === 30, JSON.stringify(start), { hard: true });
    for (const state of ['free', 'locked']) {
      if (state === 'locked') {
        await t.page.locator('.home :is(.hrow, .hcard)').first().evaluate(card => card.click());
        await t.page.locator('.details').waitFor();
        await t.equal('Details has locked the page', (await place()).bar, 0);
      }
      const { box } = await place();
      await t.page.locator(entry).evaluate(button => button.click());
      await t.until('A scene opens over the ' + state + ' page', () => !!document.querySelector('.hx[open] [data-ui="value"]')?.textContent, null, { timeout: 10000, hard: true });
      await t.equal('The ' + state + ' page stands still behind it', (await place()).box, box);
      await click(t, 'exit');
      await t.page.locator('.hx').waitFor({ state: 'detached' });
      await t.page.locator('.details').waitFor({ state: 'detached' });
      await t.equal('The page has its width and its place back, ' + state + ' before', JSON.stringify(await place()), JSON.stringify(start));
    }
  },

  async 'Hologram Analytics renders real Rust exhibits with dark theme and screen controls'(t) {
    await fixture(t, 'analytics', { theme: 'dark' });
    await enter(t);
    const names = await t.page.locator(field('chartList') + ' .hx-row > span').allTextContents();
    await t.check('Numeric exhibits available', ['trend', 'donut', 'models', 'quota', 'heat', 'daily', 'cache', 'info-kpis']
      .every(id => names.includes(charts[id][0])), names.join(' | '), { hard: true });
    for (const [id, kind, style] of [
      ['trend', 'ribbon', 'sculpted'], ['donut', 'ring', 'mechanical'], ['heat', 'heat', 'holographic'],
      ['models', 'stack', 'sculpted'], ['daily', 'stack', 'mechanical'], ['info-kpis', 'deck', 'sculpted'],
      ['quota', 'columns', 'holographic'],
    ]) {
      await select(t, 'style', style);
      await openChart(t, id);
      await settled(t, kind);
      await look(t, id, 'Check legibility, scale and depth of ' + style + ' ' + kind);
    }
    await onPage(t, ['more', 'filters'], async () => {
      await t.visible('.hx .hx-choice:has([data-ui=range])', 'Analytics retains embedded range control');
      await pick(t, 'range', '30d');
      await t.until('The selected range follows the accepted view', () => {
        const range = document.querySelector('.hx [data-ui=range]');
        return range.value === '30d' && range.parentElement.querySelector('b').textContent === '30 days';
      }, null, { hard: true, timeout: 15000 });
    });
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await t.visible('.ax-page .kpi:first-child', 'Analytics remains mounted and its first KPI is visible');
  },
};

function drawFace(context) {
  const oval = (x, y, width, height, fill, from = 0, to = 2 * Math.PI) => {
    context.beginPath();
    context.ellipse(x, y, width, height, 0, from, to);
    context.fillStyle = fill;
    context.fill();
  };
  const glow = (x, y, radius, inner, outer) => {
    const shade = context.createRadialGradient(x, y, 0, x, y, radius);
    shade.addColorStop(0, inner);
    shade.addColorStop(1, outer);
    return shade;
  };
  const line = (points, width, color) => {
    context.beginPath();
    context.moveTo(points[0], points[1]);
    context.quadraticCurveTo(...points.slice(2));
    context.lineWidth = width;
    context.lineCap = 'round';
    context.strokeStyle = color;
    context.stroke();
  };
  oval(0, 268, 215, 118, '#38536d');
  context.fillStyle = '#b57f62';
  context.fillRect(-46, 92, 92, 88);
  oval(0, 128, 62, 34, '#94614a');
  oval(0, -34, 116, 138, '#2c1d15');
  for (const side of [-1, 1]) oval(side * 100, 6, 14, 29, '#bd8468');
  oval(0, 8, 98, 134, glow(-18, -26, 170, '#efc3a4', '#b9805f'));
  oval(0, -98, 88, 44, '#2c1d15');
  for (const side of [-1, 1]) {
    oval(side * 52, 42, 30, 24, glow(side * 52, 42, 30, 'rgba(214, 122, 100, .35)', 'rgba(214, 122, 100, 0)'));
    oval(side * 40, -16, 30, 20, glow(side * 40, -16, 30, 'rgba(110, 66, 48, .5)', 'rgba(110, 66, 48, 0)'));
    oval(side * 40, -14, 19, 9, '#f6f1ea');
    oval(side * 40, -14, 8.5, 8.5, '#4d321f');
    oval(side * 40, -14, 4, 4, '#0d0806');
    oval(side * 40 - 3, -17, 2, 2, '#ffffff');
    line([side * 40 - 20, -13, side * 40, -30, side * 40 + 20, -13], 3.4, '#3a241a');
    line([side * 40 - 18, -11, side * 40, 0, side * 40 + 18, -11], 1.6, '#8d5a45');
    line([side * 18, -38, side * 42, -52, side * 66, -37], 7, '#33211a');
    line([side * 9, -14, side * 11, 18, side * 17, 34], 5, 'rgba(140, 88, 66, .35)');
    oval(side * 9, 41, 5, 3.4, '#6d3d2d');
    line([side * 12, 45, side * 25, 44, side * 19, 30], 2.4, '#a06a51');
  }
  oval(0, 26, 11, 18, glow(-2, 24, 18, 'rgba(255, 226, 205, .8)', 'rgba(255, 226, 205, 0)'));
  oval(0, 76, 33, 9, '#a9544c', Math.PI, 2 * Math.PI);
  oval(0, 76, 31, 13, '#bd665b', 0, Math.PI);
  line([-34, 76, 0, 80, 34, 76], 2.6, '#6a2c2a');
  oval(0, 106, 24, 8, glow(0, 106, 24, 'rgba(120, 74, 56, .4)', 'rgba(120, 74, 56, 0)'));
}

async function videoFixture(t) {
  await t.page.evaluate(async face => {
    const drawFace = new Function('return ' + face)();
    const camera = document.createElement('canvas');
    camera.width = 640;
    camera.height = 480;
    const context = camera.getContext('2d');
    window.fixtureTracks = [];
    window.hideFace = false;
    window.fixtureStats = [];
    const output = document.querySelector('.hx [data-ui="stats"]');
    new MutationObserver(() => window.fixtureStats.push(output.textContent)).observe(output, { childList: true });
    navigator.mediaDevices.getUserMedia = async options => {
      if (!options.video || options.audio) throw new Error('Unexpected camera options');
      if (options.video.facingMode?.exact) throw new OverconstrainedError('facingMode', '');
      const stream = camera.captureStream(20);
      const [track] = stream.getTracks();
      window.fixtureTracks.push(track);
      function draw() {
        if (track.readyState === 'ended') return;
        const time = performance.now() * 0.0021;
        context.fillStyle = 'black';
        context.fillRect(0, 0, 640, 480);
        if (!window.hideFace) {
          context.fillStyle = '#9fb0bd';
          context.fillRect(0, 0, 640, 480);
          context.save();
          context.translate(320 - 80 * Math.sin(time), 236 - 8 * Math.cos(time));
          drawFace(context);
          context.restore();
        }
        requestAnimationFrame(draw);
      }
      draw();
      return stream;
    };
  }, drawFace.toString());
}

tests['Hologram local WebGL inference, loss, dense replay and teardown'] = async t => {
  await fixture(t, 'analytics', { theme: 'dark' });
  await enter(t);
  await openChart(t, 'heat');
  await select(t, 'mode', 'duo');
  await settled(t, 'heat');
  await videoFixture(t);
  const tracking = () => t.until('A valid pose reached both displays', () =>
    document.querySelector('.hx [data-ui=notice]').textContent.startsWith('Tracking')
      && document.querySelector('.hx [data-ui=stats]').textContent.includes('pose age'),
    null, { timeout: 30000, hard: true });
  await click(t, 'track');
  await tracking();
  await t.moving(canvas);
  await press(t, 'replay');
  await t.moving(canvas);
  await settled(t, 'heat');
  await t.page.evaluate(() => { window.hideFace = true; });
  await t.until('Pose expires on blank frames', () =>
    document.querySelector('.hx [data-ui=notice]').textContent === 'Looking for a face', null, { timeout: 10000, hard: true });
  await t.page.evaluate(() => { window.hideFace = false; });
  await tracking();
  await onPage(t, ['more', 'filters'], async () => {
    await pick(t, 'range', '30d');
    await t.until('Accepted a 30-day view with tracking active', () =>
      document.querySelector('.hx [data-ui=range]').value === '30d', null, { hard: true, timeout: 15000 });
  });
  await tracking();
  await t.page.waitForTimeout(Number(t.args.sustainMs) || 2800);
  const samples = await t.page.evaluate(() => window.fixtureStats.filter(x => x.includes('pose age')));
  await t.check('Frames, inference and pose age are reported separately',
    samples.length >= 3 && samples.every(s => /fps.*CPU\/frame.*ms inference.*ms pose age/.test(s)), samples.join('\n'));
  t.mark('Tracked frame samples ' + JSON.stringify(samples));
  await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pagehide')));
  await t.check('Hiding the page releases the camera', await t.page.evaluate(() => window.fixtureTracks[0].readyState === 'ended'));
  await t.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent('pageshow')));
  await t.equal('Resume requires a fresh camera action', await t.page.locator(field('track')).getAttribute('aria-pressed'), 'false');
  await click(t, 'track');
  await tracking();
  await click(t, 'exit');
  await t.page.locator('.hx').waitFor({ state: 'detached' });
  await t.check('Both camera tracks stopped', await t.page.evaluate(() =>
    window.fixtureTracks.length === 2 && window.fixtureTracks.every(x => x.readyState === 'ended')));
};

export {
  fixture, enter, settled, select, field, click, canvas, wake, text, card, openPage, onPage, press, pick, chosen, row,
  openChart, nextRow, nextReading,
};

async function handFixture(t) {
  await t.page.evaluate(() => {
    let session;
    const calls = [];
    function send(data) {
      if (!session) return;
      const { generation, revision } = session;
      const detail = { generation, revision, sentAt: Date.now(), ageMs: 12, ...data };
      window.dispatchEvent(new CustomEvent('aac-native-pose', { detail }));
    }
    function pose() { send({ valid: true, x: 0, y: 0, z: 0 }); }
    let interval;
    window.webkit = { messageHandlers: { aacHologram: { postMessage(command) {
      calls.push(command);
      if (command.action === 'display') return;
      if (command.action === 'stop') {
        clearInterval(interval);
        session = null;
      } else {
        session = command;
        clearInterval(interval);
        interval = setInterval(pose, 50);
        pose();
      }
    } } } };
    window.aacNativeHinge = { angleDegrees: null, maximumFramesPerSecond: 120 };
    window.handCalls = calls;
    window.handSample = send;
  });
}

async function gesture(t, name, x = 0.5, y = 0.47, span, extra) {
  await t.page.evaluate(sample => window.handSample(sample), { gesture: name, x, y, span, ...extra });
}

function changedShare(before, after) {
  let changed = 0;
  for (let at = 0; at < before.data.length; at += 4) {
    if ([0, 1, 2].some(channel => Math.abs(before.data[at + channel] - after.data[at + channel]) > 8)) changed += 4;
  }
  return changed / before.data.length;
}

async function stillWhileFollowed(t) {
  const resolution = () => t.page.locator(canvas).evaluate(async picture => {
    const size = picture.width + ' x ' + picture.height;
    await new Promise(shown => requestAnimationFrame(() => requestAnimationFrame(shown)));
    return size;
  });
  const steps = [await resolution()];
  let share;
  do {
    const frames = await t.frames(canvas);
    steps.push(await resolution());
    share = steps.at(-1) === steps.at(-2) ? Math.max(...frames.slice(1).map((frame, i) => changedShare(frames[i], frame))) : undefined;
  } while (share === undefined && steps.length < 16);
  await t.check('The followed picture stands still at one resolution', share <= .0002, (share * 100).toFixed(3) + '% of its pixels changed; ' + steps.join(', '));
}

tests['Hologram direct manipulation, air tap, two-hand expansion, spin and native shutdown'] = async t => {
  await fixture(t, 'home', { theme: 'dark' });
  await handFixture(t);
  await enter(t);
  await settled(t, 'skyline');
  await look(t, 'district', 'Warm windows, cool skyline and streetlight reflections');
  const item = () => text(t, 'fullLabel');
  const first = await item();
  await t.page.keyboard.press('ArrowRight');
  const neighbor = await item();
  await t.page.keyboard.press('ArrowLeft');
  await t.equal('The arrow keys step to the neighbor and back', await item(), first);
  await onPage(t, ['settings', 'tuning'], () => t.page.locator(field('gestures')).check());
  await settled(t, 'skyline');
  await click(t, 'track');
  await t.until('A trusted native pose reaches the display', () =>
    document.querySelector('.hx [data-ui=notice]').textContent === 'Following your head', null, { timeout: 4500, hard: true });
  await gesture(t, 'pair', 0.5, 0.5, 0.15);
  for (let i = 0; i < 7; i++) {
    await t.page.waitForTimeout(68);
    await gesture(t, 'pair', 0.5, 0.5, 0.15 + i * 0.05);
  }
  await gesture(t, 'release');
  await t.page.waitForTimeout(820);
  await t.equal('Both hands open the selected reading', await t.page.locator(field('expand')).getAttribute('aria-pressed'), 'true');
  await t.painted(canvas);
  await look(t, 'spread', 'Focal measurement and both adjacent readings separate in space');
  const rightReading = [0.634, 0.443];
  await gesture(t, 'point', ...rightReading);
  await t.page.waitForTimeout(80);
  await gesture(t, 'point', ...rightReading);
  await look(t, 'pointer', 'Check the pointing reticle over the neighboring reading');
  await gesture(t, 'tap', ...rightReading);
  await gesture(t, 'release');
  await t.page.waitForTimeout(190);
  await look(t, 'pulse', 'Inspect the selected reading and air tap pulse');
  await t.check('Air tap selects the right neighbor', neighbor !== first && await item() === neighbor, await item());
  await gesture(t, 'pair', 0.5, 0.5, 0.59);
  await t.page.waitForTimeout(75);
  await gesture(t, 'pair', 0.5, 0.5, 0.19);
  await gesture(t, 'release');
  await t.page.waitForTimeout(1450);
  await t.equal('Closing both hands restores the exhibit', await t.page.locator(field('expand')).getAttribute('aria-pressed'), 'false');
  await select(t, 'fx', 'off');
  await settled(t, 'skyline');
  await stillWhileFollowed(t);
  const selected = await item();
  for (const x of [0.3,0.43,0.58]) {
    await gesture(t, 'point', x);
    await t.page.waitForTimeout(52);
  }
  await gesture(t, 'release');
  await t.moving(canvas);
  await t.equal('Index flick spins in place', await item(), selected);
  await gesture(t, 'next', 0, 0, 0, { ageMs: 1200 });
  await t.equal('Expired palm sweep is ignored', await t.page.locator('.hx').getAttribute('data-kind'), 'skyline');
  await gesture(t, 'next');
  await settled(t, 'columns');
  await gesture(t, 'replay');
  await t.moving(canvas);
  await settled(t, 'columns');
  await onPage(t, ['settings'], () => gesture(t, 'previous'));
  await t.equal('Calibration blocks hand actions', await t.page.locator('.hx').getAttribute('data-kind'), 'columns');
  await click(t, 'exit');
  await t.page.locator('.hx').waitFor({ state: 'detached' });
  await t.check('Camera and high refresh requests end on exit', await t.page.evaluate(() =>
    window.handCalls.some(m => m.action === 'start' && m.gestures)
      && window.handCalls.some(m => m.action === 'stop')
      && window.handCalls.some(m => m.action === 'display' && m.active)
      && window.handCalls.filter(m => m.action === 'display').at(-1)?.active === false
      && window.aacHologramDisplay === undefined));
};

async function cloudDetail(source) {
  await new Promise(requestAnimationFrame);
  const edges = name => source.parentElement.querySelector(name).getBoundingClientRect();
  const box = source.getBoundingClientRect();
  const sceneMiddle = ((edges('.hx-top').bottom + edges('.hx-dock').top) / 2 - box.top) / box.height;
  const aboveHills = sceneMiddle - .323;
  const canvas = document.createElement('canvas');
  const w = canvas.width = Math.round(source.width * .245);
  const h = canvas.height = Math.round(source.height * .11);
  const context = canvas.getContext('2d', {willReadFrequently:true});
  context.drawImage(source,-Math.floor(.028*source.width),-Math.floor(aboveHills*source.height));
  const pixels = context.getImageData(0,0,w,h).data;
  let horizontal = 0, vertical = 0, samples = 0;
  const dx = Math.round(w/14), dy = Math.round(h/8);
  for (let y=0;y<h-dy;y+=2) for(let x=0;x<w-dx;x+=2) {
    const i=(y*w+x)*4;
    for (let c=0;c<3;c++) {
      horizontal += Math.abs(pixels[i+c]-pixels[i+dx*4+c]);
      vertical += Math.abs(pixels[i+c]-pixels[i+dy*w*4+c]);
      samples++;
    }
  }
  return {across: horizontal/samples, down: vertical/samples};
}

tests['Hologram Cinematic locations, illumination and chart navigation'] = async t => {
  await fixture(t, 'analytics', {
    width: Number(t.args.locationWidth || 769), height: Number(t.args.locationHeight || 1014),
    theme: 'light', scale: Number(t.args.locationScale || 1),
  });
  await enter(t);
  await t.equal('Cinematic is the opening finish', await chosen(t, 'style'), 'cinematic');
  await t.equal('Full-speed animation is enabled', await t.page.locator(field('sustain')).isChecked(), true);
  if (t.args.budget) {
    await select(t, 'mode', 'duo');
    await t.page.evaluate(() => {
      const stats = document.querySelector('.hx [data-ui=stats]');
      window.hologramTimings = [];
      new MutationObserver(() => window.hologramTimings.push(stats.textContent)).observe(stats, { childList: true });
    });
  }
  const locations = [
    ['quota-skyline','skyline','Rainy night skyline and the lit share of each tower'],
    ['heat','heat','Spending across the hours of the selected weekday'],
    ['quota','columns','Storm over the prairie, grain silos and current usage'],
    ['donut','ring','The island, its labeled model shares and the selected model'],
    ['trend','ribbon','Mountain ridges, accumulating snow and trend labels'],
    ['models','stack','Container terminal, tug and scaled model costs'],
    ['daily','stack','Desert mesas and their dated layers'],
    ['info-kpis','deck','Lanterns, maples and illuminated storefronts'],
  ];
  const requested = t.args.locations?.split(',');
  if (requested?.some(id => !locations.some(location => location[0] === id))) throw new Error('Unknown Hologram location');
  for (const [id, kind, subject] of locations) {
    if (requested && !requested.includes(id)) continue;
    await openChart(t, id);
    await settled(t, kind);
    await t.moving(canvas, id + ' has living detail');
    if (id==='quota' && !t.args.budget) {
      const cloud = await t.page.locator(canvas).evaluate(cloudDetail);
      await t.check('Prairie clouds retain vertical detail above the hills', cloud.down>4 && cloud.down>.24*cloud.across, JSON.stringify(cloud));
    }
    if (t.args.budget) {
      await t.page.waitForTimeout(Number(t.args.budget));
      const samples = await t.page.evaluate(() => window.hologramTimings.splice(0));
      await t.check(id + ' delivered complete timing windows', samples.length >= 2);
      await t.mark('Duo timing ' + id + ' ' + JSON.stringify(samples));
    }
    await look(t, 'cinematic-' + id, subject);
    if (t.args.closeups) {
      const value = () => t.page.locator(field('value')).textContent();
      const original = await value();
      await click(t, 'closeup');
      await settled(t, kind);
      await t.equal(id + ' close-up preserves the selected reading', await value(), original);
      await t.equal(id + ' has a visible return control', await t.page.locator(field('closeup')).getAttribute('aria-pressed'), 'true');
      await look(t, 'detail-' + id, 'Check the focus, lighting, and moving details of ' + id);
      await click(t, 'closeup');
      await settled(t, kind);
      await t.equal(id + ' returns to the whole scene', await t.page.locator(field('closeup')).getAttribute('aria-pressed'), 'false');
    }
  }
  await click(t, 'exit');
  await t.visible('.ax-page .kpi:first-child', 'Analytics returns from Cinematic');
};

tests['Hologram first light and optical handoff'] = async t => {
  const readings = await fixture(t,'home',{ width: 820, height: 1080 });
  await enter(t);
  await settled(t, 'skyline');
  const value = () => t.page.locator(field('value')).textContent();
  const first = await value();
  await t.check('A measured account is in flight', readings.length > 0 && !!first);
  await t.moving(canvas, 'The rain and traffic are moving');
  await look(t, 'first-light', 'Inspect the office interiors, rain, street reflections and train');
  await press(t, 'expand');
  await t.page.waitForTimeout(1100);
  await t.painted(canvas);
  await look(t, 'first-split', 'Readouts pulled into the foreground with adjacent measurements');
  await click(t, 'leave');
  await t.page.locator(field('expand') + '[aria-pressed=false]').waitFor({ state: 'attached', timeout: 10000 });
  await t.visible(field('closeup'), 'The card closes the expanded reading');
  await select(t, 'mode', 'duo');
  await t.page.waitForTimeout(1100);
  await t.painted(canvas);
  await t.equal('Changing posture preserves the reading',await value(),first);
  await look(t, 'first-fold', 'Both optical passes and the same skyline crossing the fold');
  await click(t, 'exit');
  await t.visible(entry, 'Home returns after a skyline close-up');
};

tests['Hologram Lighthouse keeps every bottom control reachable at tablet and landscape sizes'] = async t => {
  await fixture(t,'analytics',{width:800,height:540,theme:'dark'});
  await enter(t);
  await openChart(t,'heat');
  await settled(t,'heat');
  const failures = [];
  for (const [width,height,view] of [
    [800,540,'dial'],[1280,560,'city'],[790,481,'day'],[790,580,'map'],
    [790,581,'dial'],[800,700,'day'],[810,1080,'city'],[830,600,'dial'],
    [939,1335,'day'],[1024,768,'map'],[1366,768,'dial']
  ]) {
    await t.page.setViewportSize({width,height});
    await select(t,'heatView',view);
    const issues = await t.page.evaluate(async ({names,view}) => {
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const root = document.querySelector('.hx[open]');
      const problems = [];
      const target = name => {
        const el = root.querySelector('[data-ui="'+name+'"]');
        return el.closest('.hx-choice') ?? el;
      };
      const wanted = [...names,'closeup','heatView','peak',...view === 'map' ? [] : ['weekday','hour']];
      const visible = [];
      for (const name of wanted) {
        const el = target(name), rect = el.getBoundingClientRect();
        if (!rect.width || !el.contains(document.elementFromPoint(rect.left+rect.width/2,rect.top+rect.height/2))) problems.push([name,'missing or covered']);
        if (el.scrollWidth > el.clientWidth+1 || rect.left < 0 || rect.top < 0 || rect.right > innerWidth+1 || rect.bottom > innerHeight+1) {
          problems.push([name,'overflow',el.scrollWidth-el.clientWidth]);
        }
        visible.push([name,rect]);
      }
      for (const box of ['.hx-heat','.hx-dock']) {
        const el = root.querySelector(box);
        if (el.scrollWidth > el.clientWidth+1) problems.push([box,'scrolls sideways']);
      }
      visible.forEach(([name,a],index) => {
        for (const [other,b] of visible.slice(index+1)) {
          if (a.left+.5 < b.right && b.left+.5 < a.right && a.top+.5 < b.bottom && b.top+.5 < a.bottom) problems.push([name,'overlaps',other]);
        }
      });
      return problems;
    },{names:card,view});
    if (issues.length) failures.push([width,height,view,issues]);
  }
  await t.check('Close-up, hour, weekday and toolbar hit areas stay separate',!failures.length,JSON.stringify(failures));
  await click(t,'exit');
};

async function sceneSketch(t) {
  const above = await t.page.locator('.hx[open] .hx-top').boundingBox();
  const below = await t.page.locator('.hx[open] .hx-dock').boundingBox();
  const y = above.y + above.height;
  const png = await t.page.screenshot({ clip: { x: 0, y, width: t.page.viewportSize().width, height: below.y - y } });
  return t.page.evaluate(async data => {
    const picture = await createImageBitmap(await (await fetch('data:image/png;base64,' + data)).blob(),
      { resizeWidth: 24, resizeHeight: 48, resizeQuality: 'high' });
    const copy = new OffscreenCanvas(24, 48).getContext('2d');
    copy.drawImage(picture, 0, 0);
    return [...copy.getImageData(0, 0, 24, 48).data];
  }, png.toString('base64'));
}

const apart = (a, b) => a.reduce((sum, value, index) => sum + Math.abs(value - b[index]), 0) / a.length;

tests['Hologram Lighthouse follows the chosen weekday and local hour across four views'] = async t => {
  const width = Number(t.args.hourWidth || 390);
  const height = Number(t.args.hourHeight || 844);
  await fixture(t, 'analytics', {width, height, theme:'dark', timezoneId:t.args.coastZone, scale:Number(t.args.hourScale || 1)});
  await enter(t);
  await openChart(t,'heat');
  await settled(t,'heat');
  const summary = () => t.page.locator(field('readingOpen')).innerText();
  const hour = () => t.page.locator(field('hour')).inputValue();
  const pickHour = async n => {
    await t.page.locator(field('hour')).selectOption({label:String(n).padStart(2,'0')+':00'});
    await t.page.waitForFunction(() => document.querySelector('.hx[open]')?.dataset.motion === 'still');
    await settled(t,'heat');
  };
  await t.equal('Dial opens by default',await chosen(t,'heatView'),'dial');
  await t.equal('All 24 local hours are selectable',await t.page.locator(field('hour')+' option').count(),24);
  await t.check('View, weekday and hour can be read on the card',await t.page.evaluate(()=>['heatView','weekday','hour'].every(name=>{
    const picker=document.querySelector('.hx[open] [data-ui='+name+']');
    const shown=picker.parentElement.querySelector('b'), rect=shown.getBoundingClientRect();
    return picker.getAttribute('aria-label') && shown.textContent===picker.selectedOptions[0].textContent
      && rect.height>=12 && shown.scrollWidth<=shown.clientWidth+1 && rect.bottom<=innerHeight;
  })));
  const peak=await hour();
  await onPage(t,['readings'],async()=>{
    await t.page.locator(field('facets')).getByRole('button',{name:'Wed',exact:true}).click();
    await t.equal('The list shows the 24 hours of one day',await t.page.locator(field('list')+' .hx-row').count(),24);
  });
  await t.equal('The card follows the weekday of the list',await t.page.locator(field('weekday')).evaluate(el=>el.selectedOptions[0].textContent),'Wed');
  await pickHour(21);
  await press(t,'replay');
  await settled(t,'heat');
  const id=await hour();
  await t.check('The total belongs to Wednesday evenings', (await summary()).includes('Wednesdays, 9–10 PM'), await summary());
  await t.moving(canvas, 'The beacon rotates and spray breaks on the rocks');
  await look(t,'lighthouse-night','The beacon, local time and dial at 9 PM');
  for(const key of ['day','map','city','dial']) {
    await select(t,'heatView',key);
    await settled(t,'heat');
    await t.equal('The same hour remains selected in '+key,await hour(),id);
    await t.equal('Active hourly view '+key,await chosen(t,'heatView'),key);
    await t.equal('Weekday and hour are offered unless the whole week is shown in '+key,
      await t.page.locator('.hx-heat .hx-choice:visible').count(),key==='map'?1:3);
    await t.check('All hourly controls fit '+key,await t.page.evaluate(()=>{
      const row=document.querySelector('.hx-heat');
      return row.scrollWidth<=row.clientWidth+1 && row.getBoundingClientRect().bottom<=innerHeight;
    }));
    if(key!=='dial') await look(t,'lighthouse-'+key,'Inspect the 9 PM selection in '+key);
  }
  await select(t,'fx','off');
  await settled(t,'heat');
  let shown=await sceneSketch(t);
  for(const key of ['day','map','city','dial']) {
    await select(t,'heatView',key);
    await settled(t,'heat');
    const next=await sceneSketch(t);
    await t.check('The scene itself changes to '+key,apart(shown,next)>5,apart(shown,next).toFixed(1));
    shown=next;
  }
  await select(t,'fx','live');
  await settled(t,'heat');
  await pickHour(6);
  await look(t,'lighthouse-dawn','Dawn, sea and lantern glass');
  await pickHour(13);
  await look(t,'lighthouse-day','Daylight on the cliff, keeper path and roof');
  await click(t,'closeup');
  await settled(t,'heat');
  await look(t,'lighthouse-detail','Close-up on the lighthouse, its walkway and stairs');
  await click(t,'closeup');
  await click(t,'peak');
  await settled(t,'heat');
  await t.equal('Peak recovers the highest total for one weekday and hour across the selected range',await hour(),peak);
  await click(t,'exit');
  await t.visible('.ax-page .kpi:first-child','The hourly selection returns to Analytics');
};

tests['Hologram pages lead in, go back and give the focus back'] = async t => {
  await fixture(t,'analytics',{width:402,height:874});
  await enter(t);
  await openChart(t,'heat');
  await settled(t,'heat');
  const sheet = () => t.page.locator('.hx').getAttribute('data-sheet');
  const pages = () => t.page.evaluate(() => [...document.querySelectorAll('.hx [data-page]')].filter(el => el.checkVisibility()).map(el => el.dataset.page).join());
  for (const [first,inner,title] of [['readings','detail','Details'],['more','detail','Details'],['more','filters','Filters'],['more','style','Style'],
    ['settings','audio','Sound'],['settings','picture','Picture'],['settings','tuning','Fine tuning']]) {
    await openPage(t,first,inner);
    await t.equal(first+' opens '+inner+' alone',await pages(),inner);
    await t.equal('Its title',await text(t,'heading'),title);
    await click(t,'back');
    await t.equal('Back returns to '+first,await pages(),first);
    await t.equal('The first page offers no way back',await t.page.locator(field('back')).isVisible(),false);
    await click(t,'done');
    await t.equal('Done leaves no page open',await sheet()+await pages(),'');
    await t.check('Done returns to the button',await t.page.evaluate(name => document.activeElement?.dataset.ui === name,openers[first]));
  }
  await openPage(t,'settings','picture');
  await t.page.keyboard.press('Escape');
  await t.equal('Escape closes the page',await sheet(),'');
  await t.visible(canvas,'Escape keeps the scene');
  await openPage(t,'charts');
  await t.page.mouse.click(201,60);
  await t.equal('A tap beside the page closes it',await sheet(),'');
  await t.visible(canvas,'The tap reaches no control behind the page');
  await onPage(t,['readings','detail'],async()=>{
    await t.check('Details repeat the reading of the card',(await text(t,'fullLabel')).includes(await text(t,'name'))
      && (await text(t,'fullValue')).length>0,await text(t,'fullLabel'));
  });
  await t.page.keyboard.press('Escape');
  await t.page.locator('.hx').waitFor({state:'detached'});
};
