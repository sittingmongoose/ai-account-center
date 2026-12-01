import { describe, expect, test } from 'bun:test';
import * as fs from 'node:fs';
import * as path from 'node:path';

// Release 57's docker smoke test ran `scripts/stage-dashboard-package.js`, which required
// `./build-cursor-account` - a script deleted with the Cursor reader's port - so the check threw
// MODULE_NOT_FOUND on any host. Every relative require the build tooling makes must resolve here.
const root = path.resolve(import.meta.dir, '../../..');
const roots = ['scripts', 'docker', '.github'];
const extensions = new Set(['.js', '.mjs', '.cjs', '.ts', '.mts', '.sh', '.yml', '.yaml']);
const pattern = /require\(\s*['"](\.[^'"]+)['"]\s*\)|from\s+['"](\.[^'"]+)['"]/g;

function files(dir: string, out: string[] = []): string[] {
  for (const entry of fs.readdirSync(path.join(root, dir), { withFileTypes: true })) {
    const rel = path.posix.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === 'node_modules') continue;
      files(rel, out);
    } else if (extensions.has(path.extname(entry.name))) {
      out.push(rel);
    }
  }
  return out;
}

function resolves(base: string): boolean {
  const candidates = [base, `${base}.js`, `${base}.mjs`, `${base}.cjs`, `${base}.ts`, `${base}.sh`];
  candidates.push(path.join(base, 'index.js'), path.join(base, 'index.mjs'), path.join(base, 'mod.ts'));
  return candidates.some((candidate) => fs.existsSync(candidate));
}

describe('build tooling requires', () => {
  test('every relative require or import in scripts, docker and .github names a file in this tree', () => {
    const missing: string[] = [];
    for (const rel of roots.flatMap((dir) => files(dir))) {
      const source = fs.readFileSync(path.join(root, rel), 'utf8');
      for (const match of source.matchAll(pattern)) {
        const spec = match[1] ?? match[2];
        // A shell script's embedded `node -e` snippet runs from the repository root, so a spec
        // counts when it resolves next to the file or from the root.
        const beside = path.resolve(root, path.dirname(rel), spec);
        if (!resolves(beside) && !resolves(path.resolve(root, spec))) {
          missing.push(`${rel} -> ${spec}`);
        }
      }
    }
    expect(missing).toEqual([]);
  });
});
