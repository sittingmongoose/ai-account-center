import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

export const tests = {
  'Atlantic headlands keep textured, continuous relief as the light turns and the viewer leans': async t => {
    const cwd = fileURLToPath(new URL('../../../../', import.meta.url));
    const build = "import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/heat-headlands.js'));";
    const body = execFileSync('bun', ['-e', build], { cwd, maxBuffer: 24000000 });
    await t.page.route('**/headlands.js', route => route.fulfill({ body, contentType: 'text/javascript' }));
    await t.goto('/');
    const data = await t.page.evaluate(async () => (await import('/headlands.js')).headlandSamples());
    const details = JSON.stringify(data);
    console.log('AtlanticHeadlands', details);
    const strips = data.views.flatMap(v => [v.near, v.neutral]);
    await t.check('Distant rock has no sharp scratches', strips.every(v => v.fineP99 <= 10), details);
    await t.check('Ridges have relief without bright blocks', strips.every(v => v.broadMedian >= 1 && v.broadP95 <= 32), details);
    await t.check('Opposite low suns light different slopes', data.reversedLightMedian >= 1, details);
    await t.check('Relief stays on the same rays while leaning and returns exactly at midnight',
      data.views.every(v => v.leanP99 <= 8) && data.exactReturn, details);
  },
};
