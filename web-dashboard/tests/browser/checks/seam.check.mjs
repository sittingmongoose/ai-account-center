import { readFileSync } from 'node:fs';

const registry = JSON.parse(
  readFileSync(new URL('../../../public/computers.json', import.meta.url), 'utf8')
);
const expected = Object.fromEntries(
  Object.entries(registry)
    .map(([id, row]) => [id, row.label])
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
);

export const tests = {
  async 'seam: the runtime is published before the page modules, and ready settles'(t) {
    await t.app.open({ page: 'home' });
    await t.page.waitForSelector('.route:not([hidden]) .page.home', { timeout: 30000 });
    const shape = await t.page.evaluate(() => {
      const seam = globalThis.aacWasm;
      return {
        present: typeof seam === 'object' && seam !== null,
        frozen: Object.isFrozen(seam),
        ready: typeof seam?.ready?.then === 'function',
        exports: typeof seam?.exports === 'object' && seam.exports !== null,
        hostLabels: typeof seam?.exports?.hostLabels === 'function',
      };
    });
    await t.check('the seam object exists and is frozen', shape.present && shape.frozen, JSON.stringify(shape));
    await t.check(
      'it carries the glue namespace and a ready promise',
      shape.ready && shape.exports,
      JSON.stringify(shape)
    );
    await t.check('the runtime exports hostLabels()', shape.hostLabels, JSON.stringify(shape));
    const labels = await t.page.evaluate(async () => {
      const module = await globalThis.aacWasm.ready;
      return module.exports.hostLabels();
    });
    await t.check(
      'host labels equal the registry file',
      JSON.stringify(labels) === JSON.stringify(expected),
      `${JSON.stringify(labels)} vs ${JSON.stringify(expected)}`
    );
  },

  async 'seam: an embedding page skips the sign-in module but keeps the seam'(t) {
    await t.app.open({ page: 'status', query: 'embed=1' });
    const shape = await t.page.evaluate(() => ({
      present: typeof globalThis.aacWasm === 'object' && globalThis.aacWasm !== null,
      ready: typeof globalThis.aacWasm?.ready?.then === 'function',
    }));
    await t.check('an embedded page still publishes the seam', shape.present && shape.ready, JSON.stringify(shape));
  },
};
