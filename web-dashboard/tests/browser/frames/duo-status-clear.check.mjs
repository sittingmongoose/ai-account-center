
const SCREEN = { width: 466, height: 678 };
const CLEAR = 8;
const TAP = 44;
const SMALL_TAP = 38;
const CAMERA = 82 + 10;
const OPEN = { pill: [24, 108], activity: 204, clock: 116 };
const FOLDED = { pill: [26, 146], activity: 242, clock: 168 };
const POSES = [
  { name: 'open landscape, strip right', w: 951, h: 669, safe: '0,84,34,0', side: 'right', status: OPEN, shot: 'open-landscape' },
  { name: 'open landscape, strip left', w: 951, h: 669, safe: '0,0,34,84', side: 'left', status: OPEN },
  { name: 'open landscape, strip not reported yet', w: 951, h: 669, safe: '0,0,0,0', side: 'right', status: OPEN },
  { name: 'folded upright', w: 466, h: 678, safe: '0,84,34,0', side: 'right', status: FOLDED, shot: 'folded-upright' },
  { name: 'folded on its side, strip right', w: 678, h: 466, safe: '0,84,34,0', side: 'right', status: null, camera: 'lower' },
  { name: 'folded on its side, strip left', w: 678, h: 466, safe: '0,0,34,84', side: 'left', status: null, camera: 'upper' },
];

async function open(t, pose) {
  await t.newContext({
    viewport: { width: pose.w, height: pose.h },
    screen: SCREEN,
    isMobile: true,
    hasTouch: true,
    deviceScaleFactor: 1,
    colorScheme: 'dark',
    serviceWorkers: 'block',
  });
  await t.page.addInitScript(() => localStorage.setItem('aac-theme', 'dark'));
  await t.goto(`/app/home?e2e&safe=${pose.safe}`);
  await t.page.waitForSelector('.rail .rail-tools button');
  await t.page.evaluate(() => document.fonts.ready);
  await t.page.waitForTimeout(450);
}

const geometry = () => {
  const rail = document.querySelector('.rail');
  const box = (e) => {
    const r = e.getBoundingClientRect();
    const name = e.getAttribute('aria-label') || e.textContent.trim();
    return { x: r.x, r: r.right, y: r.y, b: r.bottom, h: r.height, name: name.slice(0, 16) };
  };
  const shown = (e) => e.getBoundingClientRect().height > 0;
  return {
    chrome: document.documentElement.dataset.chrome,
    side: document.documentElement.dataset.railSide || '',
    reserve: parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--rail-reserve')) || 0,
    rail: box(rail),
    scroll: { top: rail.scrollTop, height: rail.scrollHeight, client: rail.clientHeight },
    tabs: [...rail.querySelectorAll(':scope > a')].filter(shown).map(box),
    tools: [...rail.querySelectorAll('.rail-tools button')].filter(shown).map(box),
    w: innerWidth,
    h: innerHeight,
  };
};

const overlaps = (a, b) => a.x < b.r && b.x < a.r && a.y < b.b && b.y < a.b;
const where = (c) => `${c.name} ${Math.round(c.x)},${Math.round(c.y)}-${Math.round(c.r)},${Math.round(c.b)}`;

const drawStatus = ({ rail, status, clear }) => {
  const layer = document.createElement('div');
  layer.dataset.kitStatus = '';
  const mid = (rail.x + rail.r) / 2;
  layer.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;font:600 15px system-ui;color:#fff';
  const part = (css, text = '') => {
    const e = document.createElement('div');
    e.style.cssText = `position:absolute;box-sizing:border-box;display:flex;align-items:center;justify-content:center;${css}`;
    e.textContent = text;
    layer.append(e);
  };
  const [top, foot] = status.pill;
  part(`left:${mid - 20}px;width:40px;top:${top}px;height:${foot - top}px;border-radius:20px;background:#000;color:#5fe0b5;font-size:12px`, 'Live');
  part(
    `left:${mid - 26}px;width:52px;top:${foot + 4}px;height:${status.activity - foot - 4}px;border-radius:0 0 24px 24px;` +
      'background:linear-gradient(rgba(220,226,232,0),rgba(220,226,232,.55));flex-direction:column;justify-content:flex-start;padding-top:8px',
    '12:24'
  );
  part(`left:${mid - 17}px;width:34px;top:${status.activity - 44}px;height:34px;border-radius:50%;border:3px solid #fff`);
  part(`left:${rail.x}px;width:${rail.r - rail.x}px;top:${status.activity}px;height:${clear}px;background:rgba(255,80,80,.35)`);
  document.body.append(layer);
};

export const tests = {};

for (const pose of POSES)
  tests[`duo status clear: ${pose.name}`] = async (t) => {
    await open(t, pose);
    const g = await t.page.evaluate(geometry);
    const controls = [...g.tabs, ...g.tools];
    await t.check(
      `${pose.name}: the rail, on the strip's side, with its five tabs and four menu buttons`,
      g.chrome === 'rail' && g.side === pose.side && g.tabs.length === 5 && g.tools.length === 4,
      JSON.stringify({ chrome: g.chrome, side: g.side, tabs: g.tabs.length, tools: g.tools.length })
    );
    if (pose.status) {
      for (const [what, foot] of [
        [`a Live Activity (its pill, then the clock and ring to ${pose.status.activity} pt)`, pose.status.activity],
        [`no Live Activity (the clock and ring to ${pose.status.clock} pt)`, pose.status.clock],
      ]) {
        const area = { x: g.rail.x, r: g.rail.r, y: 0, b: foot + CLEAR };
        const first = g.tabs[0];
        await t.check(
          `${pose.name}: Home, the rail's first button, clears the status area with ${what} by ${CLEAR} pt`,
          !!first && first.name === 'Home' && !overlaps(first, area),
          first ? `${where(first)}; status area to ${foot} + ${CLEAR}` : 'no first tab'
        );
        const under = controls.filter((c) => overlaps(c, area));
        await t.check(
          `${pose.name}: no rail button sits in the status area with ${what}`,
          under.length === 0,
          under.length ? under.map(where).join('; ') : `first top ${Math.round(first?.y)}`
        );
      }
    } else {
      const start = pose.camera === 'upper' ? CAMERA : 12;
      await t.equal(
        `${pose.name}: no status in a sideways strip and the camera at its ${pose.camera} end, so the rail starts ${start} pt down`,
        g.reserve,
        start
      );
    }
    const bottom = g.h - (pose.camera === 'lower' ? CAMERA : Math.max(Number(pose.safe.split(',')[2]), 10));
    const tap = pose.camera ? SMALL_TAP : TAP;
    const small = controls.filter((c) => c.h < tap - 0.5);
    const off = controls.filter((c) => c.y < -0.5 || c.b > bottom + 0.5);
    await t.check(
      `${pose.name}: all nine controls are on screen above ${pose.camera === 'lower' ? 'the camera' : 'the home indicator'}, at ${tap} pt or more`,
      controls.length === 9 && small.length === 0 && off.length === 0,
      [...small, ...off].map(where).join('; ') || `last ends at ${Math.round(controls.at(-1)?.b)} of ${bottom}`
    );
    await t.check(
      `${pose.name}: the rail fits without scrolling`,
      g.scroll.height <= g.scroll.client + 1 && g.scroll.top === 0,
      JSON.stringify(g.scroll)
    );
    const lastTab = g.tabs.at(-1);
    const lastTool = g.tools.at(-1);
    await t.check(
      `${pose.name}: the tabs come first and the menu buttons stay at the bottom`,
      !!lastTab && !!lastTool && lastTab.b <= g.tools[0].y + 0.5 && Math.abs(lastTool.b - bottom) <= 1,
      `tabs end ${Math.round(lastTab?.b)}, menu ${Math.round(g.tools[0]?.y)}-${Math.round(lastTool?.b)}, bottom ${bottom}`
    );
    if (pose.shot) {
      await t.page.evaluate(drawStatus, { rail: g.rail, status: pose.status, clear: CLEAR });
      await t.shot(
        `status-clear-${pose.shot}`,
        `${pose.name}, dark, with the owner's Live Activity drawn where iOS puts it (pill, clock and ring, red: the ` +
          `${CLEAR} pt below it): Home starts below the red band, the rail is one column, the menu buttons at the bottom.`
      );
    }
  };
