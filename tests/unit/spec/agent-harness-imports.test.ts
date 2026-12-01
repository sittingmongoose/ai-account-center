import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'bun:test';

// The agent spec harnesses under tests/spec/agent are run by hand on a build host, not by the gate or CI, so a harness
// whose reference implementation was deleted fails only when someone runs it — `quota.py` imported the old
// `scripts/account-usage/plan_usage.py` and `plan_common.py` for years after the approved Python cut (`88e8f9856`)
// removed them. `quota_readers.py` and `quota-review.py` load that same module, so the whole reference-side family
// went with it (lead decision: drop the retired harness parts, no restore). These three rules keep the next harness
// from rotting the same way and keep `transport.py`'s own suite list honest.
const DIR = 'tests/spec/agent';
const RETIRED_MODULES = ['plan_usage', 'plan_common'];
const RETIRED_HARNESSES = ['quota.py', 'quota-review.py', 'quota_readers.py'];

const harnesses = (): string[] =>
  readdirSync(DIR)
    .filter((name) => name.endsWith('.py'))
    .sort();

/** A harness's top-level imports, without the dotted part (`import urllib.request` is `urllib`). */
function importsOf(file: string): string[] {
  const source = readFileSync(path.join(DIR, file), 'utf8');
  const names: string[] = [];
  for (const line of source.split('\n')) {
    const match = /^(?:import|from)\s+([A-Za-z_][\w.]*)/.exec(line);
    if (match) names.push(match[1].split('.')[0]);
  }
  return names;
}

describe('the agent spec harnesses do not import what the Python cut deleted', () => {
  it('imports no retired reference module', () => {
    const rot = harnesses().flatMap((file) =>
      importsOf(file)
        .filter((name) => RETIRED_MODULES.includes(name))
        .map((name) => `${DIR}/${file} imports ${name}`),
    );
    expect(rot).toEqual([]);
  });

  it('keeps the retired harnesses gone instead of shipping one that cannot run', () => {
    expect(RETIRED_HARNESSES.filter((name) => existsSync(path.join(DIR, name)))).toEqual([]);
  });

  it("runs only harnesses that exist from transport.py's own suite list", () => {
    const source = readFileSync(path.join(DIR, 'transport.py'), 'utf8');
    const listed = [...source.matchAll(/\('([\w./-]+\.py)'/g)].map((match) => match[1]);
    // The Python cut removed transport.py's harness loop (and the harnesses it ran); any list the
    // file still carries must name files that exist, or the next runner reports a phantom pass.
    expect(listed.filter((name) => !existsSync(path.join(DIR, name)))).toEqual([]);
  });
});
