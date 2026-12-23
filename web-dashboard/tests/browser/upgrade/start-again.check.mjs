import { checkRecordedRequestFailures, recordRequestFailures } from '../request-failures.mjs';
import { settles } from '../settles.mjs';
import { checkRenderedHome } from './home-checks.mjs';

const PAGE = '/app/home';
const CLOCK = 62;
const LOST = {
  'the WebAssembly program': (path) => /^\/pkg\/[a-f0-9]{12}\/aac_web_bg\.wasm$/.test(path),
  'the script': (path) => /^\/pkg\/[a-f0-9]{12}\/aac_web\.js$/.test(path),
  'everything but the first document': (path) => path !== PAGE,
};
const EXPECTED = /Failed to fetch|Failed to load resource|WebAssembly|CompileError/;
const HOLDERS = { browser: ['Reload'], 'iPhone app': ['Reload', 'Change dashboard address'] };

const notice = (t) => t.page.locator('.start-message');
const button = (t, name) => t.page.getByRole('button', { name, exact: true });

async function enter(t, holder, serviceWorkers) {
  await t.newContext({ viewport: { width: 402, height: 874 }, isMobile: true, hasTouch: true, serviceWorkers });
  await t.page.addInitScript(({ app, clock }) => {
    document.addEventListener('DOMContentLoaded', () => document.documentElement.style.setProperty('--safe-top', `${clock}px`), { once: true });
    if (!app) return;
    window.messagesToTheApp = [];
    window.webkit = { messageHandlers: { aacHologram: { postMessage: (message) => window.messagesToTheApp.push(message) } } };
  }, { app: holder === 'iPhone app', clock: CLOCK });
  await t.goto('/__upgrade/ready');
  await t.app.signIn();
  await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null });
}

const disconnected = (request, event) =>
  request.method() === 'GET' && /^net::ERR_(INTERNET_DISCONNECTED|FAILED)$/.test(event.error);

async function whileTheLineIsDown(t, lost, action) {
  const refuse = (route) => route.abort('internetdisconnected');
  const matches = (url) => lost(url.pathname);
  await t.page.route(matches, refuse);
  try {
    return await recordRequestFailures(t, action, disconnected);
  } finally {
    await t.page.unroute(matches, refuse);
  }
}

async function pressReload(t) {
  await Promise.all([t.page.waitForEvent('load', { timeout: 30000 }), button(t, 'Reload').click()]);
}

export const tests = {};

for (const [holder, offered] of Object.entries(HOLDERS)) {
  for (const [part, lost] of Object.entries(LOST)) {
    tests[`${holder}: ${part} does not arrive, and the notice itself leads on`] = async (t) => {
      await enter(t, holder, 'block');
      await whileTheLineIsDown(t, lost, async () => {
        await t.goto(PAGE, { settleMs: 0 });
        await notice(t).waitFor({ state: 'visible', timeout: 15000 });
      });
      await t.check('it says what happened', (await notice(t).textContent()).startsWith('This page could not start.'));
      await t.equal('its buttons', JSON.stringify(await notice(t).getByRole('button').allTextContents()), JSON.stringify(offered));
      const boxes = await notice(t).getByRole('button').evaluateAll((all) => all.map((e) => e.getBoundingClientRect().toJSON()));
      await t.check('each is below the clock, on the glass and large enough for a finger',
        boxes.length > 0 && boxes.every((b) => b.top >= CLOCK && b.bottom <= 874 && b.left >= 0 && b.right <= 402 && b.height >= 44),
        JSON.stringify(boxes));
      if (offered.includes('Change dashboard address')) {
        await button(t, 'Change dashboard address').click();
        await t.equal('the app hears it once', JSON.stringify(await t.page.evaluate(() => window.messagesToTheApp)), '[{"action":"address"}]');
      }
      await pressReload(t);
      await checkRenderedHome(t, 'Reload starts the app once the line is back', { timeout: 20000 });
      await t.equal('and the notice is gone', await notice(t).count(), 0);
      await t.noConsoleErrors('only the lost files reached the console', { allow: [EXPECTED] });
      await checkRecordedRequestFailures(t, 'requests: only the lost files failed');
    };
  }

  tests[`${holder}: a page that starts shows neither notice nor buttons`] = async (t) => {
    await enter(t, holder, 'block');
    await t.goto(PAGE);
    await checkRenderedHome(t, 'Home is shown', { timeout: 20000 });
    await t.equal('no notice', await notice(t).count(), 0);
    for (const name of HOLDERS['iPhone app']) await t.equal(`no "${name}"`, await button(t, name).count(), 0);
  };
}

const savedPrograms = (page) => page.evaluate(async () => {
  const sizes = [];
  for (const name of await caches.keys()) {
    if (!name.startsWith('aac-shell-')) continue;
    const saved = await caches.open(name);
    for (const key of await saved.keys()) {
      if (key.url.endsWith('/aac_web_bg.wasm')) sizes.push((await (await saved.match(key)).arrayBuffer()).byteLength);
    }
  }
  return sizes;
});

const wholeCopy = async (whole) => {
  const registration = await navigator.serviceWorker.getRegistration('/');
  if (!navigator.serviceWorker.controller || registration?.active?.state !== 'activated') return false;
  const names = (await caches.keys()).filter((name) => name.startsWith('aac-shell-'));
  for (const name of names) {
    const saved = await caches.open(name);
    for (const key of await saved.keys()) {
      if (key.url.endsWith('/aac_web_bg.wasm') && (await (await saved.match(key)).arrayBuffer()).byteLength > whole) return true;
    }
  }
  return false;
};

tests['A saved copy that cannot start: Reload fetches it anew, and keeps it while the server is out of reach'] = async (t) => {
  await enter(t, 'browser', 'allow');
  await t.goto(PAGE);
  await checkRenderedHome(t, 'Home is shown', { timeout: 30000, hard: true });
  await settles(t, 'the worker holds a whole copy', wholeCopy, 100000, { timeout: 45000, hard: true });
  await t.page.evaluate(async () => {
    for (const name of await caches.keys()) {
      if (!name.startsWith('aac-shell-')) continue;
      const saved = await caches.open(name);
      for (const key of await saved.keys()) {
        if (key.url.endsWith('/aac_web_bg.wasm')) await saved.put(key, new Response('cut short', { headers: { 'content-type': 'application/wasm' } }));
      }
    }
  });
  for (const round of ['once', 'twice']) {
    await t.page.reload({ waitUntil: 'load' });
    await notice(t).waitFor({ state: 'visible', timeout: 15000 });
    await t.equal(`the browser's own reload fails ${round}`, JSON.stringify(await savedPrograms(t.page)), '[9]');
  }
  await recordRequestFailures(t, async () => {
    await t.context.setOffline(true);
    try {
      await pressReload(t);
      await notice(t).waitFor({ state: 'visible', timeout: 15000 });
      await t.equal('without the server nothing saved is thrown away', JSON.stringify(await savedPrograms(t.page)), '[9]');
    } finally {
      await t.context.setOffline(false);
    }
  }, disconnected);
  await pressReload(t);
  await checkRenderedHome(t, 'with the server Reload starts the app', { timeout: 30000 });
  await settles(t, 'and the worker saves a whole copy again', wholeCopy, 100000, { timeout: 45000 });
  await t.page.reload({ waitUntil: 'load' });
  await checkRenderedHome(t, 'the new copy starts', { timeout: 30000 });
  await t.noConsoleErrors('only the damaged copy reached the console', { allow: [EXPECTED] });
  await checkRecordedRequestFailures(t, 'requests: only those without a line failed');
};
