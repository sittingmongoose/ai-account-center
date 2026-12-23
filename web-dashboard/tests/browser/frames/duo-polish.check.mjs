import { readFileSync } from 'node:fs';

const SCREEN = { width: 466, height: 678 };
const RADIUS = 55;
const MARGIN = 12;
const RAIL_POSES = [
  { name: 'open landscape, strip right', w: 951, h: 669, safe: '0,84,34,0', side: 'right', reserve: 216 },
  { name: 'open landscape, strip left', w: 951, h: 669, safe: '0,0,34,84', side: 'left', reserve: 216 },
  { name: 'folded upright', w: 466, h: 678, safe: '0,84,34,0', side: 'right', reserve: 252 },
  { name: 'folded on its side, strip right', w: 678, h: 466, safe: '0,84,34,0', side: 'right', reserve: 12 },
  { name: 'folded on its side, strip left', w: 678, h: 466, safe: '0,0,34,84', side: 'left', reserve: 92 },
];
const BAND_POSES = [
  { name: 'open upright', w: 669, h: 951, safe: '82,0,34,0' },
  { name: 'open upright, retained 869 window', w: 669, h: 869, safe: '82,0,34,0' },
];
const UNFOLDED = { fold: 180, glass: ['inner', 'inner', 'inner', 'inner'] };
const SCENE_POSES = [
  { name: 'open upright', w: 669, h: 951, safe: '82,0,34,0', hidesClock: true, held: 'portrait-primary', ...UNFOLDED },
  { name: 'open, turned left', w: 951, h: 669, safe: '0,0,34,84', hidesClock: true, held: 'landscape-primary', ...UNFOLDED },
  { name: 'open, turned right', w: 951, h: 669, safe: '0,84,34,0', hidesClock: true, held: 'landscape-secondary', ...UNFOLDED },
  { name: 'open upright below the clock', w: 669, h: 951, safe: '82,0,34,0', held: 'portrait-primary', ...UNFOLDED },
  { name: 'open beside the strip', w: 951, h: 669, safe: '0,84,34,0', held: 'landscape-secondary', ...UNFOLDED },
  { name: 'folded upright', w: 466, h: 678, safe: '0,84,34,0', held: 'portrait-primary', fold: 0, glass: ['hinge', 'outer', 'outer', 'hinge'] },
  { name: 'folded, turned left', w: 678, h: 466, safe: '0,0,34,84', held: 'landscape-primary', fold: 0, glass: ['outer', 'outer', 'hinge', 'hinge'] },
  { name: 'folded, turned right', w: 678, h: 466, safe: '0,84,34,0', held: 'landscape-secondary', fold: 0, glass: ['hinge', 'hinge', 'outer', 'outer'] },
];
const HALF_OF_A_CORNER = {
  inner: [[0, 68.5], [0, 44.68], [2.48, 36.04], [7.14, 27.34], [11.79, 18.63]],
  outer: [[0, 75.63], [0, 49.33], [2.74, 39.8], [7.88, 30.18], [13.02, 20.57]],
  hinge: [[0, 10.26], [0, 6.69], [0.37, 5.4], [1.07, 4.09], [1.77, 2.79]],
};
const SCENE_GAP = 8;
const PHONE_PIXEL = 1 / 3;
const USUAL_MARGIN = 11;
const PAGES = { status: '.c2-row', scoreboard: '.picks', home: '.shell', analytics: '.shell', accounts: '.shell' };

function longStatusView() {
  const view = JSON.parse(
    readFileSync(new URL('../../../leptos/fixtures/status-design-view.json', import.meta.url))
  );
  view.headline.runs = [
    { text: '2 questions', strong: true, tone: 'warn' },
    { text: ' for you · ' },
    { text: '2 pinned threads are looping', strong: true, tone: 'crit' },
    { text: ' (Improve Example Page Readability, task X-BATCH2) · ' },
    { text: '3 pinned threads wait on you', strong: true, tone: 'warn' },
    { text: ' (Build Example Concept and Background Activity) · 51 of 83 items landed · ' },
    { text: '3 blocked', strong: true, tone: 'warn' },
    { text: ' · ' },
    { text: '1 source not current', strong: true, tone: 'warn' },
  ];
  return view;
}

function inTheIPhoneApp({ held, fold }) {
  Object.defineProperty(screen.orientation, 'type', { get: () => held });
  window.aacNativeHinge = { metal: 1, angleDegrees: fold };
  window.webkit = { messageHandlers: { aacHologram: { postMessage() {} } } };
}

async function open(t, pose, theme, page = 'status', view = null) {
  await t.newContext({
    viewport: { width: pose.w, height: pose.h },
    screen: SCREEN,
    isMobile: true,
    hasTouch: true,
    deviceScaleFactor: 1,
    colorScheme: theme,
    serviceWorkers: 'block',
  });
  await t.page.addInitScript((theme) => localStorage.setItem('aac-theme', theme), theme);
  if (pose.held) await t.page.addInitScript(inTheIPhoneApp, pose);
  if (view)
    await t.page.route(
      (u) => new URL(u).pathname === '/api/status',
      (r) => r.fulfill({ json: view })
    );
  await t.goto(`/app/${page}?e2e&safe=${pose.safe}`);
  await t.page.waitForSelector(PAGES[page]);
  await t.page.evaluate(() => document.fonts.ready);
  await t.page.waitForTimeout(450);
}

const lum = (rgb) =>
  rgb
    .map((v) => {
      v /= 255;
      return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    })
    .reduce((s, v, i) => s + v * [0.2126, 0.7152, 0.0722][i], 0);
const contrast = (a, b) => {
  const x = lum(a),
    y = lum(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
};
const hex = (c) => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('');

async function column(t, x, height) {
  const img = await t.pixels({ x, y: 0, width: 1, height }, { scroll: false });
  const rows = [];
  for (let y = 0; y < img.height; y++) {
    const i = y * img.width * 4;
    rows.push({ y, c: [img.data[i], img.data[i + 1], img.data[i + 2]] });
  }
  return rows;
}

const bare = (rows, x, controls) =>
  rows.filter(({ y }) => !controls.some((b) => b.x < x + 1 && b.r > x && b.y < y + 1 && b.b > y));

const differ = (a, b, tolerance) => a.c.some((v, k) => Math.abs(v - b.c[k]) > tolerance);

function seam(rows, tolerance = 3) {
  const i = rows.findIndex((row) => differ(row, rows[0], tolerance));
  return i < 0 ? null : { y: rows[i].y, above: hex(rows[i - 1].c), below: hex(rows[i].c) };
}

function step(rows, tolerance = 3) {
  const i = rows.findIndex((row, i) => i > 0 && differ(row, rows[i - 1], tolerance));
  return i < 0 ? null : { y: rows[i].y, above: hex(rows[i - 1].c), below: hex(rows[i].c) };
}

const railGeometry = () => {
  const rail = document.querySelector('.rail').getBoundingClientRect();
  const css = getComputedStyle(document.documentElement);
  return {
    chrome: document.documentElement.dataset.chrome,
    side: document.documentElement.dataset.railSide || '',
    rail: { x: rail.x, r: rail.right, y: rail.y, b: rail.bottom, w: rail.width },
    reserve: parseFloat(css.getPropertyValue('--rail-reserve')) || 0,
    controls: [...document.querySelectorAll('.rail a, .rail button')]
      .map((e) => e.getBoundingClientRect())
      .filter((r) => r.height)
      .map((r) => ({ x: r.x, r: r.right, y: r.y, b: r.bottom })),
    h: innerHeight,
  };
};

const sheetCurveEnd = () => {
  const sheet = document.querySelector('.sheet');
  return sheet.getBoundingClientRect().y + parseFloat(getComputedStyle(sheet).borderTopLeftRadius);
};

const withoutSheetSmoothing = (rows, curveEnd) => rows.filter(({ y }) => y !== Math.floor(curveEnd) - 1);

async function railColumns(t, label, g, curveEnd = null) {
  const scrim = curveEnd !== null;
  const inner = g.side === 'left' ? Math.floor(g.rail.r) - 6 : Math.ceil(g.rail.x) + 5;
  const edge = g.side === 'left' ? Math.ceil(g.rail.r) - 1 : Math.floor(g.rail.x);
  const surface = await column(t, inner, g.h);
  const line = await column(t, edge, g.h);
  const find = scrim ? step : seam;
  const s = find(bare(surface, inner, g.controls));
  await t.check(
    scrim
      ? `${label}: the rail dims as one column, with no edge where its top meets the rest`
      : `${label}: the rail's surface is one colour from the top edge to the bottom edge`,
    !s,
    s ? `at y=${s.y} ${s.above} turns ${s.below} (x=${inner})` : `${hex(surface[0].c)} at x=${inner}`
  );
  const l = find(scrim ? withoutSheetSmoothing(line, curveEnd) : line);
  await t.check(
    `${label}: the rail's edge line runs unbroken from the top edge`,
    !l,
    l ? `at y=${l.y} ${l.above} turns ${l.below} (x=${edge})` : `${hex(line[0].c)} at x=${edge}`
  );
  return surface;
}

export const tests = {};

for (const pose of RAIL_POSES)
  for (const theme of ['dark', 'light'])
    tests[`duo polish: rail ${pose.name}, ${theme}, is one column`] = async (t) => {
      await open(t, pose, theme);
      const g = await t.page.evaluate(railGeometry);
      await t.check(
        `${pose.name}: the rail is on the strip's side`,
        g.chrome === 'rail' && g.side === pose.side,
        JSON.stringify({ chrome: g.chrome, side: g.side })
      );
      await t.check(
        `${pose.name}: the rail runs from the top edge to the bottom edge`,
        Math.abs(g.rail.y) < 0.5 && Math.abs(g.rail.b - g.h) < 0.5,
        JSON.stringify(g.rail)
      );
      await t.check(
        `${pose.name}: every rail control starts below the strip's ${pose.reserve} pt reserve`,
        g.reserve === pose.reserve && g.controls.length >= 8 && g.controls.every((c) => c.y >= pose.reserve - 0.5),
        JSON.stringify({ reserve: g.reserve, tops: g.controls.map((c) => Math.round(c.y)) })
      );
      const surface = await railColumns(t, `${pose.name} ${theme}`, g);
      const top = surface.slice(2, Math.max(4, pose.reserve - 2));
      const min = Math.min(...top.map(({ c }) => contrast([255, 255, 255], c)));
      await t.check(
        `${pose.name} ${theme}: white status glyphs keep 7:1 on the rail's top`,
        min >= 7,
        `minimum ${min.toFixed(2)}:1`
      );
      await t.page.locator('.c2-row').first().click();
      await t.page.waitForSelector('.sheet-close');
      await t.page.waitForTimeout(400);
      const curveEnd = await t.page.evaluate(sheetCurveEnd);
      const under = await railColumns(t, `${pose.name} ${theme} under an open sheet`, g, curveEnd);
      const dim = Math.min(...under.slice(2, Math.max(4, pose.reserve - 2)).map(({ c }) => contrast([255, 255, 255], c)));
      await t.check(
        `${pose.name} ${theme} under an open sheet: white status glyphs keep 7:1`,
        dim >= 7,
        `minimum ${dim.toFixed(2)}:1`
      );
      await t.page.keyboard.press('Escape');
      if (theme === 'dark' && pose.side === 'right' && pose.w > 900)
        await t.shot(
          'rail-open-landscape-right-dark',
          'Open landscape, strip right (the owner pose): the rail is one column from the top edge; the 216 pt above Home (room for a Live Activity) is the rail itself.'
        );
      if (theme === 'light' && pose.side === 'left' && pose.w > 900)
        await t.shot(
          'rail-open-landscape-left-light',
          'Open landscape, strip left, light theme: the rail is one dark column (white status glyphs), mirrored to the left.'
        );
    };

const bandLines = () => {
  const info = document.querySelector('.band-info');
  const tabs = document.querySelector('.band-tabs').getBoundingClientRect();
  const head = document.querySelector('.band-head').getBoundingClientRect();
  const lines = [];
  const walker = document.createTreeWalker(info, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const n = walker.currentNode;
    if (!n.textContent.trim()) continue;
    const range = document.createRange();
    range.selectNodeContents(n);
    for (const r of range.getClientRects())
      if (r.width > 0 && r.height > 0)
        lines.push({ x: r.x, r: r.right, y: r.y, b: r.bottom, text: n.textContent.trim().slice(0, 24) });
  }
  const box = info.getBoundingClientRect();
  return {
    chrome: document.documentElement.dataset.chrome,
    w: innerWidth,
    lines,
    info: { y: box.y, b: box.bottom, h: box.height },
    tabs: { y: tabs.y, b: tabs.bottom },
    head: { b: head.bottom },
    summaryLines: new Set(lines.filter((l) => l.y > lines[0].b - 1).map((l) => Math.round(l.y))).size,
    toasts: document.querySelector('.toasts').getBoundingClientRect().top,
  };
};

const cornerClear = (dx, dy) =>
  dx >= RADIUS || dy >= RADIUS || Math.hypot(RADIUS - dx, RADIUS - dy) <= RADIUS - MARGIN;

for (const pose of BAND_POSES)
  for (const [page, long] of [
    ['status', true],
    ['status', false],
    ['scoreboard', false],
    ['home', false],
    ['analytics', false],
    ['accounts', false],
  ])
    tests[`duo polish: band ${pose.name}, ${page}${long ? ' (owner-length summary)' : ''} clears the corners`] =
      async (t) => {
        await open(t, pose, 'dark', page, long ? longStatusView() : null);
        const s = await t.page.evaluate(bandLines);
        const label = `${pose.name} ${page}${long ? ' long' : ''}`;
        await t.equal(`${label}: band chrome`, s.chrome, 'band');
        await t.check(`${label}: the band shows the page line`, s.lines.length >= 1, JSON.stringify(s.lines));
        const bad = s.lines.filter(
          (l) => l.y < 0 || !cornerClear(l.x, l.y) || !cornerClear(s.w - l.r, l.y)
        );
        await t.check(
          `${label}: no line of the band within ${MARGIN} pt of a rounded top corner or above the top edge`,
          bad.length === 0,
          JSON.stringify(bad.length ? bad : s.lines.slice(0, 2))
        );
        if (s.info.h > 82.5)
          await t.check(
            `${label}: dense: a taller band starts its page line where the corner allows, no lower`,
            s.lines[0].y <= 34,
            `first line top ${s.lines[0].y.toFixed(1)}, band ${s.info.h.toFixed(1)}`
          );
        await t.check(
          `${label}: the band's text ends above the tab row`,
          s.lines.every((l) => l.b <= s.tabs.y + 0.5) && s.info.b <= s.tabs.y + 0.5,
          JSON.stringify({ info: s.info, tabs: s.tabs })
        );
        if (s.summaryLines <= 1)
          await t.check(
            `${label}: a one-line summary keeps the band at the 82 pt strip`,
            s.info.h <= 82.5,
            JSON.stringify(s.info)
          );
        await t.check(
          `${label}: toasts start below the band`,
          s.toasts >= s.head.b - 0.5,
          JSON.stringify({ toasts: s.toasts, head: s.head })
        );
        await t.page.locator('.band-tools .icon-btn[aria-label="Account"]').click();
        await t.page.waitForSelector('.acct-menu');
        const menu = await t.page.evaluate(() => document.querySelector('.acct-menu').getBoundingClientRect().top);
        await t.check(
          `${label}: the account menu opens below the band, not over its button`,
          menu >= s.head.b - 0.5,
          JSON.stringify({ menu, head: s.head })
        );
        await t.page.keyboard.press('Escape');
        if (page === 'status' && long && pose.h === 951)
          await t.shot(
            'band-status-long-summary',
            'Open upright, Status with the owner-length summary: the page line sits clear of the rounded top-left corner; the band grows down, the tabs follow.'
          );
        if (page === 'scoreboard' && pose.h === 951)
          await t.shot('band-scoreboard', 'Open upright, Scoreboard: one-line summary, the band stays 82 pt.');
      };

function curveOfACorner(half) {
  const points = [...half, ...half.map(([x, y]) => [y, x]).reverse()];
  return [0, 3, 6].flatMap((from) => {
    const [a, b, c, d] = points.slice(from, from + 4);
    return Array.from({ length: 33 }, (_, i) => i / 32).map((at) =>
      [0, 1].map((k) => (1 - at) ** 3 * a[k] + 3 * (1 - at) ** 2 * at * b[k] + 3 * (1 - at) * at ** 2 * c[k] + at ** 3 * d[k])
    );
  });
}

function edgesOfACorner(half) {
  const curve = curveOfACorner(half);
  return curve.slice(1).flatMap(([x, y], i) => {
    const [fromX, fromY] = curve[i];
    const length = Math.hypot(x - fromX, y - fromY);
    return length ? [{ x, y, right: (fromY - y) / length, down: (x - fromX) / length }] : [];
  });
}

const GLASS_EDGES = Object.fromEntries(
  Object.entries(HALF_OF_A_CORNER).map(([corner, half]) => [corner, edgesOfACorner(half)])
);

const roomInside = (corner, { x, y, radius }) => {
  const toTheGlass = ({ right, down, ...edge }) => (x + radius - edge.x) * right + (y + radius - edge.y) * down;
  return Math.min(...GLASS_EDGES[corner].map(toTheGlass)) - radius;
};

const sceneSurfaces = () => {
  const found = [];
  const paints = (e) => {
    const { visibility, backgroundColor } = getComputedStyle(e);
    return visibility === 'visible' && e.getClientRects().length > 0 && !/^rgba\(.*, 0\)$/.test(backgroundColor);
  };
  const outermost = (e) => [...e.children].forEach((child) => (paints(child) ? found.push(child) : outermost(child)));
  outermost(document.querySelector('.hx[open]'));
  return found.map((e) => {
    const { left, top, right, bottom } = e.getBoundingClientRect();
    const css = getComputedStyle(e);
    return {
      name: e.dataset.ui || e.className,
      corners: [
        { name: 'upper left', x: left, y: top, radius: parseFloat(css.borderTopLeftRadius) },
        { name: 'upper right', x: innerWidth - right, y: top, radius: parseFloat(css.borderTopRightRadius) },
        { name: 'lower right', x: innerWidth - right, y: innerHeight - bottom, radius: parseFloat(css.borderBottomRightRadius) },
        { name: 'lower left', x: left, y: innerHeight - bottom, radius: parseFloat(css.borderBottomLeftRadius) },
      ],
    };
  });
};

async function hideTheClock(t) {
  await t.page.locator('[data-safe-probe]').evaluate((probe) => {
    probe.style.padding = '0px 0px 34px';
  });
  await t.page.waitForFunction(() => {
    const css = getComputedStyle(document.documentElement);
    return ['top', 'right', 'left'].every((side) => css.getPropertyValue(`--safe-${side}`) === '0px');
  });
}

const told = (places) => places.map(({ place, room }) => `${place} ${room.toFixed(1)} pt`).join(' | ');

for (const pose of SCENE_POSES)
  tests[`duo polish: scene ${pose.name} keeps its controls on the round glass`] = async (t) => {
    await open(t, pose, 'dark', 'home');
    await t.page.locator('.holo-entry:visible').click();
    await t.page.waitForSelector('.hx[open] .hx-top button');
    if (pose.hidesClock) await hideTheClock(t);
    const press = (control) =>
      t.page.evaluate((control) => document.querySelector(`.hx[open] ${control}`).click(), control);
    const insideTheGlass = async (page) => {
      const places = (await t.page.evaluate(sceneSurfaces)).flatMap(({ name, corners }) =>
        corners.map((corner, i) => ({ place: `${name}, ${corner.name}`, room: roomInside(pose.glass[i], corner) }))
      );
      const cut = places.filter(({ room }) => room < SCENE_GAP - PHONE_PIXEL);
      await t.check(
        `${pose.name}, ${page}: everything stays ${SCENE_GAP} pt inside the glass`,
        places.length > 0 && cut.length === 0,
        told(cut.length ? cut : places)
      );
      return places;
    };
    const ends = (await insideTheGlass('controls')).filter(({ place }) =>
      ['exit, upper left', 'settingsOpen, upper right'].includes(place)
    );
    await t.check(
      `${pose.name}: the top row keeps its usual margin where the glass allows it`,
      ends.length === 2 && Math.min(...ends.map(({ room }) => room)) <= USUAL_MARGIN,
      told(ends)
    );
    await press('[data-ui=settingsOpen]');
    await insideTheGlass('settings');
    await press('[data-open=tuning]');
    await insideTheGlass('fine tuning');
    await press('[data-ui=done]');
    await press('[data-ui=moreOpen]');
    await insideTheGlass('more');
  };
