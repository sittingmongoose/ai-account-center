import { readFileSync, readdirSync, statSync } from 'fs';
import path from 'path';
import { describe, expect, it } from 'bun:test';

/** Ship lists record POSIX paths on every platform (tool-issues 58/59). */
const toPosix = (p: string) => p.split(path.sep).join('/');

const SHIPPED_CRATES = ['crates/aac-core/', 'crates/aac-files/', 'crates/aac-num/'];

function rustFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const full = path.join(dir, name);
    return statSync(full).isDirectory() ? rustFiles(full) : name.endsWith('.rs') ? [full] : [];
  });
}

/** A packed tree must still resolve native status's path crates (L3 review L4). */
describe('npm files for shipped Rust sources', () => {
  const files = JSON.parse(readFileSync('package.json', 'utf8')).files as string[];
  const shipped = (file: string) =>
    files.some((entry) => (entry.endsWith('/') ? file.startsWith(entry) : file === entry));

  it('ships the workspace manifest and the crates native status compiles against', () => {
    for (const needed of ['Cargo.toml', ...SHIPPED_CRATES]) expect(files).toContain(needed);
  });

  it('ships every file a shipped crate compiles in, test modules included (Lows batch 3 review L2)', () => {
    const missing: string[] = [];
    for (const crate of SHIPPED_CRATES)
      for (const file of rustFiles(path.join(crate, 'src'))) {
        const source = readFileSync(file, 'utf8');
        // Every include in the file, not only those before its first #[cfg(test)]: `aac-files/src/registry.rs`
        // compiles `config/rust-service-routes.json` from inside a test module (line 406, after the split at
        // 338), so a prefix scan would have looked at the file and never at that include.
        for (const match of source.matchAll(/include_(?:str|bytes)!\(\s*"([^"]+)"\s*\)/g)) {
          const target = toPosix(path.relative('.', path.resolve(path.dirname(file), match[1] as string)));
          if (!shipped(target)) missing.push(`${file} -> ${target}`);
        }
      }
    expect(missing).toEqual([]);
  });
});
