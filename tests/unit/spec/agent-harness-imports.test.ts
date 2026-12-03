import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'bun:test';

const DIR = 'tests/spec/agent';
const RETIRED_MODULES = ['plan_usage', 'plan_common'];
const RETIRED_HARNESSES = ['quota.py', 'quota-review.py', 'quota_readers.py'];

const harnesses = (): string[] =>
  readdirSync(DIR)
    .filter((name) => name.endsWith('.py'))
    .sort();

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
    expect(listed.filter((name) => !existsSync(path.join(DIR, name)))).toEqual([]);
  });
});
