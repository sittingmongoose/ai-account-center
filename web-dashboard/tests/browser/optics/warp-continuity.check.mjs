import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repo = fileURLToPath(new URL('../../../../', import.meta.url));
const entry = '../tests/browser/optics/warp-continuity.js';
let bundle;
function source() {
  bundle ??= execFileSync('bun', ['-e', 'import { bundle } from "./scripts/bundle-hologram.mjs"; process.stdout.write(await bundle("web-dashboard/hologram", process.argv.at(-1)));', entry],
    { cwd: resolve(repo), maxBuffer: 20000000 });
  return bundle;
}
async function open(t) {
  await t.page.route('**/warp-continuity.js', route => route.fulfill({ body: source(), contentType: 'text/javascript' }));
  await t.page.route('**/warp-harness.html', route => route.fulfill({ body: '<!doctype html><meta charset=utf-8><title>Warp continuity</title>', contentType: 'text/html' }));
  await t.goto('/warp-harness.html');
}

export const tests = {
  'The shader continuity probe distinguishes a closed warp from a split shared edge': async t => {
    await open(t);
    const { valid, cracked, closed } = await t.page.evaluate(async () => (await import('/warp-continuity.js')).witness());
    await t.check('The valid closed box keeps its shared vertices coincident', closed && valid.comparisons > 0 && valid.splits === 0, JSON.stringify(valid));
    await t.check('Applying per-face displacement opens the same shared edges', cracked.comparisons === valid.comparisons && cracked.splits > 0, JSON.stringify(cracked));
  },
};

for (const kind of ['skyline', 'columns', 'ribbon', 'ring', 'deck', 'stack', 'beams', 'heat']) {
  tests[kind + ' closed opaque surface edges stay coincident through the vertex shader'] = async t => {
    await open(t);
    const result = await t.page.evaluate(async kind => (await import('/warp-continuity.js')).sweep(kind), kind);
    const pairs = result.rows.reduce((total, row) => total + row.compared, 0);
    const splits = result.rows.filter(row => row.closedSplits);
    console.log(JSON.stringify({ kind, ...result }));
    await t.check(kind + ' exercises both panes, the measured seat corners, and the animation phases',
      result.seats.length === 9 && result.phases.length === 7 && pairs > 0, String(pairs) + ' projected pairs');
    await t.check(kind + ' keeps coincident shared edges on closed opaque surfaces', splits.length === 0, JSON.stringify(splits));
  };
}
