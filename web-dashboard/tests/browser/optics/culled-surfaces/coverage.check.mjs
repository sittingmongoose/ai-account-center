import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { worlds } from '../../../../hologram/landscape-worlds.js';
import { reel } from '../samples.js';

const root = fileURLToPath(new URL('../../../../../', import.meta.url));
const source = "import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/culled-surfaces/entry.js'));";
const body = execFileSync('bun', ['-e', source], { cwd: root, maxBuffer: 128_000_000 }).toString();

const readings = new Map(reel.scenes.map(scene => [scene.kind, scene]));

export const tests = Object.fromEntries(Object.keys(worlds).map(kind => [
  'culled surface coverage ' + kind, async t => {
    const scene = readings.get(kind);
    if (!scene) throw Error('Missing coverage reading for landscape ' + kind);
    await t.page.route('**/coverage.js', route => route.fulfill({ body, contentType: 'text/javascript' }));
    await t.goto('/');
    const seats = await t.page.evaluate(async kind => {
      const module = await import('/coverage.js');
      window.coverage = module;
      window.endCoverage = await module.setup(kind);
      return module.seatGrid();
    }, scene.kind);
    const matrix = seats.flatMap(seat => [0, 12, scene.clock].map(clock =>
      ({ seat, clock, angle: 134.06, turn: 0, inspect: false })));
    matrix.push(...seats.map(seat => ({ seat, clock: scene.clock, angle: 105, turn: scene.turn, inspect: true })));
    const cases = [];
    let mirror;
    try {
      for (const witness of matrix) {
        const result = await t.page.evaluate(input => window.coverage.audit(input), witness);
        cases.push({ witness, ...result });
      }
      mirror = await t.page.evaluate(input => window.coverage.audit(input, true), matrix[1]);
    } finally {
      await t.page.evaluate(() => window.endCoverage());
    }
    const issues = cases.flatMap(({ witness, issues }) => issues.filter(issue => issue.unclassifiedBackground || issue.display?.pixels || issue.display?.rawOutside
      || issue.display && issue.display.rawInside !== issue.taggedBackground)
      .map(issue => ({ witness, ...issue })));
    const output = process.env.HOLOGRAM_COVERAGE_RESULTS;
    if (output) writeFileSync(join(output, scene.kind + '.json'), JSON.stringify({ cases, mirror }));
    await t.check('face culling does not expose background through geometry', issues.length === 0,
      JSON.stringify({ failures: issues.length, examples: issues.slice(0, 8) }));
    await t.check('both panes submitted coverage draws', cases.every(row =>
      ['pane-0', 'pane-1'].every(pass => row.repeats.some(draw => draw.pass === pass))));
    if (mirror.repeats.some(pass => pass.pass === 'mirror')) {
      await t.check('closed mirror box retains front coverage', mirror.controls.length > 0
        && mirror.controls.every(control => control.affected === 0) && mirror.controls.some(control => control.original > 0)
        && mirror.repeats.find(pass => pass.pass === 'mirror').determinant > 0 && mirror.reversedWindingPixels > 0,
        JSON.stringify(mirror.controls));
    }
  },
]));
