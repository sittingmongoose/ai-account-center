// The same synthetic Analytics data and Safari-width poses as max round 2, with actual text ranges,
// served through the native Rust dashboard server with real test sign-in and synthetic Analytics payload.
import { readFileSync } from 'node:fs';

// The captions are the served view's own KPI sub-lines: the recorded Analytics view (tests/spec/views/analytics/
// cases.json, the JS composer's answer before the cutover and the Rust composer's own since). No composer runs here.
const RECORD = JSON.parse(readFileSync(new URL('../../../../tests/spec/views/analytics/cases.json', import.meta.url), 'utf8'));
const CASE = RECORD.cases[0];
const VIEW = CASE.views.view;
const HEAD = CASE.views.head;
const FACTS = {
  key: '7d',
  updatedAt: new Date(RECORD.now).toISOString(),
  asOf: RECORD.now,
  stale: false,
  refreshError: null,
  refreshing: false,
  activity: { status: 'ok', refreshing: false, totals: true, scanning: false },
  refreshingRemote: [],
  scanning: [],
  rangeFrom: RECORD.now - 7 * 86_400_000,
  resolution: 'hour',
  availableFrom: RECORD.now - 30 * 86_400_000,
  accountIds: [],
};
/** The KPI sub-line for `key`, as the served view words it. */
const captionAt = (key) => (VIEW.usage.kpis.find((kpi) => kpi.key === key)?.sub ?? []).map((run) => run.text).join('');

export const tests = {
  async 'Analytics KPI captions stay inside dense phone and Duo cards'(t) {
    for (const pose of [
      { name: 'Duo-Safari', width: 382, height: 678, safe: '0,84,34,0', duo: true },
      { name: 'phone', width: 390, height: 844, safe: '0,0,34,0' },
      { name: 'Duo', width: 466, height: 678, safe: '0,84,34,0', duo: true },
    ]) {
      await t.newContext({
        viewport: { width: pose.width, height: pose.height },
        screen: pose.duo ? { width: 466, height: 678 } : undefined,
        isMobile: true,
        hasTouch: true,
        deviceScaleFactor: 1,
        serviceWorkers: 'block',
      });
      await t.goto('/__upgrade/ready');
      await t.app.signIn();
      await t.app.control({ uiVersion: 'current', oldWorker: false, delayClassicMs: 0, failPath: null });
      await t.page.route((u) => new URL(u).pathname === '/api/views/analytics', (r) => r.fulfill({ json: { view: VIEW, head: HEAD, facts: FACTS } }));
      await t.goto('/app/analytics?e2e&safe=' + pose.safe);
      await t.page.waitForSelector('.kpi-sub');
      await t.page.evaluate(() => document.fonts.ready);
      const info = await t.page.evaluate(() =>
        [...document.querySelectorAll('.kpi-sub')].map((caption) => {
          const card = caption.closest('.kpi').getBoundingClientRect();
          const walker = document.createTreeWalker(caption, NodeFilter.SHOW_TEXT);
          const bad = [];
          while (walker.nextNode()) {
            const range = document.createRange();
            range.selectNodeContents(walker.currentNode);
            for (const box of range.getClientRects()) {
              if (box.left < card.left - 0.5 || box.right > card.right + 0.5) {
                bad.push({ text: walker.currentNode.textContent, left: box.left, right: box.right, cardLeft: card.left, cardRight: card.right });
              }
            }
          }
          return { text: caption.textContent, bad };
        })
      );
      const inputs = [captionAt('in'), captionAt('cost')].filter((text) => text.length > 0);
      await t.check(
        pose.name + ': the served captions are drawn',
        inputs.length === 2 && inputs.every((text) => info.some((c) => c.text.includes(text))),
        JSON.stringify({ expected: inputs, info })
      );
      await t.check(pose.name + ': every caption stays inside its card', info.length > 0 && info.every((c) => c.bad.length === 0), JSON.stringify(info));
      await t.shot('captions-' + pose.name, 'Synthetic Analytics captions at ' + pose.width + ' CSS pixels, no clipping or hidden text.');
    }
  },
};
