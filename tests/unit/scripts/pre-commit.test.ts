import { expect, test } from 'bun:test';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const repo = path.resolve(import.meta.dir, '../../..');
const posixTest = process.platform === 'win32' ? test.skip : test;

for (const staged of ['config/tables/providers.json', 'crates/aac-views/src/home/windows.rs']) {
  posixTest(`validates the built UI when only ${staged} is staged`, () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-pre-commit-'));
    try {
      const hook = '.husky/pre-commit';
      const inputs = 'crates/aac-xtask/src/ui-inputs.txt';
      const write = (name: string, contents: string, mode = 0o644) => {
        const file = path.join(dir, name);
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, contents, { mode });
      };
      write(hook, fs.readFileSync(path.join(repo, hook), 'utf8'));
      // The release 67 hook can run the same fixture without a shared input list.
      if (fs.existsSync(path.join(repo, inputs))) write(inputs, fs.readFileSync(path.join(repo, inputs), 'utf8'));
      write('bin/hostname', '#!/bin/sh\nprintf "%s\\n" build-fixture\n', 0o755);
      write('bin/bun', '#!/bin/sh\nprintf "validator called with %s\\n" "$*"\nexit 73\n', 0o755);
      fs.mkdirSync(path.join(dir, 'dist/ui'), { recursive: true });
      write(staged, 'fixture\n');
      execFileSync('git', ['init', '--quiet'], { cwd: dir });
      execFileSync('git', ['add', '--', staged], { cwd: dir });
      const result = spawnSync('sh', [hook], {
        cwd: dir,
        env: {
          ...process.env,
          PATH: `${path.join(dir, 'bin')}${path.delimiter}${process.env.PATH}`,
          AAC_NO_LOCAL_RUST_BUILD: '0',
        },
        encoding: 'utf8',
      });
      expect(result.stdout).toContain('validator called with run ui:validate');
      expect(result.status).toBe(73);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
}
