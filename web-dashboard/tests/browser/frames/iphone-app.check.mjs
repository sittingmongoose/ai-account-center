const OUTER_GLASS = { width: 466, height: 678 };
const POSITIONS = [
  { name: 'folded upright', w: 466, h: 678, safe: '0,84,34,0', chrome: 'rail', clock: 252 },
  { name: 'folded on its side, strip right', w: 678, h: 466, safe: '0,84,34,0', chrome: 'rail', clock: 12 },
  { name: 'folded on its side, strip left', w: 678, h: 466, safe: '0,0,34,84', chrome: 'rail', clock: 12 },
  { name: 'open upright', w: 669, h: 951, safe: '82,0,34,0', chrome: 'band', clock: 0 },
  { name: 'open on its side, strip right', w: 951, h: 669, safe: '0,84,34,0', chrome: 'rail', clock: 216 },
  { name: 'open on its side, strip left', w: 951, h: 669, safe: '0,0,34,84', chrome: 'rail', clock: 216 },
];
const PAGES = {
  home: '.shell',
  analytics: '.shell',
  accounts: '.shell',
  status: '.c2-row',
  scoreboard: '.picks',
};
const ROW = '.acct-menu .menu-item:has-text("Change address")';

async function visit(t, position, holder, page) {
  await t.newContext({
    viewport: { width: position.w, height: position.h },
    screen: OUTER_GLASS,
    isMobile: true,
    hasTouch: true,
    deviceScaleFactor: 1,
    colorScheme: 'light',
    serviceWorkers: 'block',
  });
  await t.page.addInitScript((holder) => {
    Object.defineProperty(navigator, 'standalone', { value: holder === 'web app' });
    if (holder !== 'iPhone app') return;
    window.messagesToTheApp = [];
    window.webkit = {
      messageHandlers: { aacHologram: { postMessage: (message) => window.messagesToTheApp.push(message) } },
    };
  }, holder);
  if (page === 'sign-in') {
    const answers = {
      '/api/auth/setup': { configured: true, sessionTimeoutHours: 720, setupCodeRequired: false },
      '/api/auth/check': { authenticated: false },
    };
    await t.page.route(
      (url) => answers[new URL(url).pathname],
      (route) => route.fulfill({ json: answers[new URL(route.request().url()).pathname] })
    );
  }
  await t.goto(`/app/${page === 'sign-in' ? 'home' : page}?e2e&safe=${position.safe}`);
  await t.page.waitForSelector(page === 'sign-in' ? '.signin-card' : PAGES[page]);
  await t.page.evaluate(() => document.fonts.ready);
  await t.page.waitForTimeout(450);
}

const places = () => {
  const seen = (e) => e.getClientRects().length > 0;
  const box = (e) => {
    const r = e.getBoundingClientRect();
    return [r.x, r.y, r.width, r.height].map((n) => Math.round(n * 10) / 10);
  };
  const controls = [...document.querySelectorAll('.rail a, .rail button, .band-tabs a, .band-tabs button')].filter(seen);
  return {
    chrome: document.documentElement.dataset.chrome,
    side: document.documentElement.dataset.railSide || '',
    bars: ['.chrome', '.topbar', '.band-head', '.rail', '.tabbar']
      .map((name) => [name, document.querySelector(name)])
      .filter(([, e]) => e && seen(e))
      .map(([name, e]) => [name, ...box(e)]),
    content: box(document.querySelector('main.content')).slice(0, 3),
    controls: controls.map(box),
  };
};

const messages = (t) => t.page.evaluate(() => window.messagesToTheApp);

export const tests = {};

for (const position of POSITIONS) {
  tests[`iPhone app: ${position.name} looks like the web app`] = async (t) => {
    for (const page of Object.keys(PAGES)) {
      await visit(t, position, 'web app', page);
      const wanted = await t.page.evaluate(places);
      await visit(t, position, 'iPhone app', page);
      const shown = await t.page.evaluate(places);
      await t.equal(`${page}: the page chose the Duo's layout`, shown.chrome, position.chrome);
      await t.equal(`${page}: every bar and button sits where the web app has it`, JSON.stringify(shown), JSON.stringify(wanted));
      const top = Math.min(...shown.controls.map(([, y]) => y));
      await t.check(`${page}: the buttons start below the clock`, top >= position.clock, `${top} >= ${position.clock}`);
    }
  };

  tests[`iPhone app: ${position.name} opens the address screen from the account menu`] = async (t) => {
    await visit(t, position, 'iPhone app', 'home');
    await t.page.locator('button[aria-label="Account"]:visible').click();
    const [row, menu] = await t.page.evaluate(() => {
      const box = (e) => e.getBoundingClientRect().toJSON();
      const rows = [...document.querySelectorAll('.acct-menu .menu-item')];
      return [box(rows.find((e) => e.textContent.startsWith('Change address'))), box(document.querySelector('.acct-menu'))];
    });
    const [, right, bottom, left] = position.safe.split(',').map(Number);
    await t.check(
      'the whole menu is on the glass and clear of the strip',
      menu.top >= 0 && menu.bottom <= position.h - bottom && menu.left >= left && menu.right <= position.w - right,
      JSON.stringify(menu)
    );
    await t.check('the row is tall enough for a finger', row.height >= 40, `${row.height}`);
    await t.page.locator(ROW).click();
    await t.equal('the app hears it once', JSON.stringify(await messages(t)), '[{"action":"address"}]');
    await t.equal('the menu closes', await t.page.locator('.acct-menu').count(), 0);
  };
}

tests['iPhone app: the sign-in page opens the address screen'] = async (t) => {
  for (const position of POSITIONS) {
    await visit(t, position, 'iPhone app', 'sign-in');
    await t.page.getByRole('button', { name: 'Change dashboard address' }).click();
    await t.equal(`${position.name}: the app hears it once`, JSON.stringify(await messages(t)), '[{"action":"address"}]');
  }
};

tests['iPhone app: a browser offers no address row'] = async (t) => {
  const position = POSITIONS.find(({ name }) => name === 'open upright');
  for (const holder of ['web app', 'Safari']) {
    await visit(t, position, holder, 'home');
    await t.page.locator('button[aria-label="Account"]:visible').click();
    await t.page.waitForSelector('.acct-menu');
    await t.equal(`${holder}: no row`, await t.page.locator(ROW).count(), 0);
    await visit(t, position, holder, 'sign-in');
    await t.equal(
      `${holder}: no button on the sign-in page`,
      await t.page.getByRole('button', { name: 'Change dashboard address' }).count(),
      0
    );
  }
};

tests['iPhone app: the page tells the app which controls it offers'] = async (t) => {
  await t.newContext({ serviceWorkers: 'block' });
  await t.goto('/app/home?e2e');
  const served = await t.page.evaluate(async () => (await fetch('/app/home')).text());
  await t.check('the served page names the address row', served.includes('<meta name="aac-app-controls" content="address"'));
};
