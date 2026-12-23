import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const cwd = fileURLToPath(new URL('../../../../', import.meta.url));
const build = "import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/finite-light.js'));";
let body;

async function open(t) {
  body ??= execFileSync('bun', ['-e', build], { cwd, maxBuffer: 24000000 });
  await t.page.route('**/finite-light.js', route => route.fulfill({ body, contentType: 'text/javascript' }));
  await t.goto('/');
}

export const tests = Object.fromEntries(['skyline', 'columns', 'stack', 'heat', 'ring', 'beams', 'ribbon', 'deck'].map(kind =>
  [`Every pixel of ${kind} holds a number, wide, close and folded`, async t => {
    await open(t);
    const rows = await t.page.evaluate(async kind => (await import('/finite-light.js')).worldLight(kind), kind);
    await t.check(kind + ' was drawn wide, close and folded',
      rows.length === 21 && rows.every(({ name, close, pictures }) => pictures > 0 && close === Number(name.endsWith('close'))), JSON.stringify(rows));
    const broken = rows.filter(({ pixels }) => pixels);
    await t.check(kind + ' has no pixel without a number', !broken.length,
      broken.map(({ name, clock, pixels, first }) => `${name} at ${clock} s: ${pixels}, the first at ${first}`).join('; '));
  }]));

tests['Paint that faces the viewer holds a number'] = async t => {
  await open(t);
  for (const [seen, tilt] of [['a degree from straight on', Math.PI / 180], ['straight on', 0]]) {
    const paints = await t.page.evaluate(async tilt => (await import('/finite-light.js')).paintLight(tilt), tilt);
    for (const { name, painted, pixels, error } of paints) {
      await t.check(`The ${name} fills the picture seen ${seen}`, painted === 512 * 512 && !error, JSON.stringify({ painted, error }));
      await t.check(`The ${name} has no pixel without a number seen ${seen}`, !pixels, `${pixels} of ${painted} pixels`);
    }
  }
};
