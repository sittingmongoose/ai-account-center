import assert from 'node:assert/strict';
import test from 'node:test';
import { tests as locations } from './browser/optics/locations.check.mjs';
import { tests as extended } from './browser/optics/optics.check.mjs';
import { tests as parallax } from './browser/optics/parallax.check.mjs';
import { attempt } from './fixtures/check-outcome.mjs';

const kit = Object.entries({ ...locations, ...parallax });
const outcome = async (run, args) => (await attempt(run, args)).outcome;

async function outcomes(args) {
  const rows = [];
  for (const [name, run] of kit) rows.push([name, await outcome(run, args)]);
  return rows;
}

const named = (rows, result) => rows.filter(row => row[1] === result).map(([name]) => name);

test('Asked for, every measurement of the optics kit is made', async () => {
  const rows = await outcomes({ scenes: 'all', references: 'all' });
  assert.equal(named(rows, 'measures').length, kit.length, JSON.stringify(rows));
});

test('A measurement of the optics kit that nobody asked for says that it did not run', async () => {
  const unasked = await outcomes({});
  assert.deepEqual(named(unasked, 'ends without a word'), []);
  assert.equal(named(unasked, 'says that it did not run').length, 16, JSON.stringify(unasked));
  const one = await outcomes({ scenes: 'ring', references: 'ring,heat', world: 'ring' });
  assert.deepEqual(named(one, 'ends without a word'), []);
  assert.equal(await outcome(locations['Folded rendering cost for ring'], { scenes: 'ring' }), 'measures');
  assert.equal(await outcome(locations['Folded rendering cost of each glass reference for heat'], { references: 'ring,heat' }), 'measures');
});

test('A name that the optics kit does not know fails instead of measuring nothing', async () => {
  for (const key of ['scenes', 'references', 'world']) {
    const rows = await outcomes({ [key]: 'rings' });
    assert.ok(rows.some(([, result]) => result.startsWith(`--set ${key}=rings names nothing here.`)), JSON.stringify(rows));
    assert.deepEqual(named(rows, 'ends without a word'), []);
  }
});

test('The extended range is measured with hardware WebGPU, and anywhere else says that it did not run', async t => {
  const own = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  t.after(() => {
    Object.defineProperty(globalThis, 'navigator', own);
    delete globalThis.window;
  });
  globalThis.window = { measure() { throw new Error('measures'); } };
  const page = { evaluate: act => act() };
  for (const [gpu, expected] of [
    [undefined, 'says that it did not run'],
    [{ requestAdapter: async () => null }, 'says that it did not run'],
    [{ requestAdapter: async () => ({ info: { isFallbackAdapter: true } }) }, 'says that it did not run'],
    [{ requestAdapter: async () => ({ info: { isFallbackAdapter: false } }) }, 'measures'],
  ]) {
    Object.defineProperty(globalThis, 'navigator', { value: { gpu }, configurable: true });
    for (const run of Object.values(extended)) assert.equal((await attempt(run, {}, page)).outcome, expected);
  }
});
