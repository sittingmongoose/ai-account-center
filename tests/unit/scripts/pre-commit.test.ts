import { expect, test } from 'bun:test';
import { execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import writeExecutable from '../../support/write-executable.cjs';

const repo = path.resolve(import.meta.dir, '../../..');
const posixTest = process.platform === 'win32' ? test.skip : test;
const hook = '.husky/pre-commit';
const inputs = 'crates/aac-xtask/src/ui-inputs.txt';
const providerTable = 'config/tables/providers.json';

function withHookFixture(check: (fixture: {
  dir: string;
  write: (name: string, contents: string, mode?: number) => void;
  git: (...args: string[]) => string;
  env: NodeJS.ProcessEnv;
}) => void) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-pre-commit-'));
  try {
    const write = (name: string, contents: string, mode = 0o644) => {
      const file = path.join(dir, name);
      fs.mkdirSync(path.dirname(file), { recursive: true });
      if (mode & 0o111) writeExecutable(file, contents, mode);
      else fs.writeFileSync(file, contents, { mode });
    };
    const git = (...args: string[]) => execFileSync('git', args, { cwd: dir, encoding: 'utf8' }).trim();
    write(hook, fs.readFileSync(path.join(repo, hook), 'utf8'));
    write(inputs, fs.readFileSync(path.join(repo, inputs), 'utf8'));
    write('bin/hostname', '#!/bin/sh\nprintf "%s\\n" build-fixture\n', 0o755);
    fs.mkdirSync(path.join(dir, 'dist/ui'), { recursive: true });
    fs.chmodSync(path.join(dir, 'dist/ui'), 0o755);
    git('init', '--quiet');
    git('config', 'user.name', 'Hook Fixture');
    git('config', 'user.email', 'hook@example.invalid');
    git('config', 'core.hooksPath', '.hooks');
    git('add', '--', inputs);
    git('commit', '--quiet', '-m', 'fixture');
    const env = {
      ...process.env,
      PATH: `${path.join(dir, 'bin')}${path.delimiter}${process.env.PATH}`,
      AAC_NO_LOCAL_RUST_BUILD: '0',
    };
    check({ dir, write, git, env });
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

for (const staged of [providerTable, 'crates/aac-views/src/home/windows.rs']) {
  posixTest(`validates the built UI when only ${staged} is staged`, () => {
    withHookFixture(({ dir, write, git, env }) => {
      write('bin/bun', '#!/bin/sh\nprintf "validator called with %s\\n" "$*"\nexit 73\n', 0o755);
      write(inputs, '');
      write(staged, 'fixture\n');
      git('add', '--', staged);
      const result = spawnSync('sh', [hook], { cwd: dir, env, encoding: 'utf8' });
      expect(result.stdout).toContain('validator called with run ui:validate');
      expect(result.status).toBe(73);
    });
  });
}

posixTest('UI tests use the staged lock offline and stop if its dependencies cannot be restored', () => {
  withHookFixture(({ dir, write, git, env }) => {
    write('bin/bun', `#!/bin/sh
case "$*" in
  'install --offline --frozen-lockfile --ignore-scripts')
    grep -qx staged bun.lock || exit 72
    if [ "$FAIL_INSTALL" = 1 ]; then exit 73; fi
    mkdir -p node_modules
    echo staged > node_modules/installed ;;
  'run ui:validate')
    grep -qx staged node_modules/installed || exit 74
    test "$(git log -1 --format=%s)" = fixture || exit 76
    test "$(git show :bun.lock)" = staged || exit 77
    git diff --quiet -- bun.lock || exit 78 ;;
  *) exit 75 ;;
esac
`, 0o755);
    write('package.json', '{}');
    write('bun.lock', 'staged\n');
    git('add', '--', 'package.json', 'bun.lock');
    write('bun.lock', 'unstaged\n');
    write('node_modules/installed', 'working\n');
    const validate = (fail: string) => spawnSync('sh', [hook], {
      cwd: dir, env: { ...env, FAIL_INSTALL: fail }, encoding: 'utf8',
    });
    expect(validate('1').status).toBe(73);
    expect(validate('0').status).toBe(0);
    write('.git/shallow', git('rev-parse', 'HEAD') + '\n');
    expect(git('rev-parse', '--is-shallow-repository')).toBe('true');
    env.GIT_INDEX_FILE = path.join(dir, 'other-index');
    fs.copyFileSync(path.join(dir, '.git/index'), env.GIT_INDEX_FILE);
    write('bun.lock', 'primary\n');
    git('add', '--', 'bun.lock');
    const alternate = (...args: string[]) => execFileSync('git', args, { cwd: dir, encoding: 'utf8', env }).trim();
    write('bun.lock', 'staged\n');
    alternate('add', '--', 'bun.lock');
    write('bun.lock', 'working\n');
    expect(validate('0').status).toBe(0);
    expect(git('show', ':bun.lock')).toBe('primary');
    expect(alternate('show', ':bun.lock')).toBe('staged');
    expect(fs.readFileSync(path.join(dir, 'bun.lock'), 'utf8')).toBe('working\n');
    expect(fs.readFileSync(path.join(dir, 'node_modules/installed'), 'utf8')).toBe('working\n');
  });
});

posixTest('validates the staged provider table through a real commit', () => {
  withHookFixture(({ dir, write, git, env }) => {
    const working = '{"window":"old"}\n';
    const staged = '{"window":"new"}\n';
    write(providerTable, working);
    git('add', '--', providerTable);
    git('commit', '--quiet', '-m', 'table matching the build');
    const before = git('rev-parse', 'HEAD');

    write(providerTable, staged);
    git('add', '--', providerTable);
    write(providerTable, working);
    write('.hooks/pre-commit', '#!/bin/sh\nexec sh .husky/pre-commit "$@"\n', 0o755);
    write('dist/ui/built-table.json', working);
    write('bin/bun', `#!/bin/sh
case "$(ls -ld dist/ui)" in
  drwxr-xr-x*) ;;
  *) printf "packaged dashboard folder mode changed\\n"; exit 2 ;;
esac
if ! cmp -s '${providerTable}' dist/ui/built-table.json; then
  echo "dashboard source changed after the build"
  exit 1
fi
`, 0o755);

    const commit = () => spawnSync('sh', ['-c', 'umask 002; exec git commit --quiet -m "staged table"'], {
      cwd: dir, env, encoding: 'utf8',
    });
    const rejected = commit();
    expect(rejected.status).toBe(1);
    expect(rejected.stderr).toContain('dashboard source changed after the build');
    expect(git('rev-parse', 'HEAD')).toBe(before);
    expect(git('show', `:${providerTable}`)).toBe(staged.trim());
    expect(fs.readFileSync(path.join(dir, providerTable), 'utf8')).toBe(working);

    write('dist/ui/built-table.json', staged);
    expect(commit().status).toBe(0);
    expect(git('show', `HEAD:${providerTable}`)).toBe(staged.trim());
    expect(fs.readFileSync(path.join(dir, providerTable), 'utf8')).toBe(working);
  });
});
