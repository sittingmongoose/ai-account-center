import { describe, expect, test } from 'bun:test';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dir, '../../..');
const scripts: Record<string, string> = JSON.parse(
  fs.readFileSync(path.join(root, 'package.json'), 'utf8')
).scripts;

describe('package scripts', () => {
  test('the tests optimize only the libraries, so our own crates keep their overflow checks and debug assertions', () => {
    const { profile } = Bun.TOML.parse(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8')) as {
      profile: Record<string, Record<string, unknown>>;
    };
    expect(profile.dev).toEqual({
      debug: 0,
      strip: 'symbols',
      package: { '*': { 'opt-level': 2 }, sha2: { 'opt-level': 3 } },
    });
    expect(profile.test).toEqual({ debug: 0, strip: 'symbols' });
    const cargoSettings = fs.existsSync(path.join(root, '.cargo')) ? fs.readdirSync(path.join(root, '.cargo')) : [];
    expect(cargoSettings).toEqual([]);
  });

  test('the store and status checks use the release-check profile inside their crate', () => {
    const cargoConfig = 'scripts/release-check.toml';
    const parsed = Bun.TOML.parse(fs.readFileSync(path.join(root, cargoConfig), 'utf8')) as {
      profile: Record<string, Record<string, unknown>>;
    };
    expect(Object.keys(parsed)).toEqual(['profile']);
    const { profile } = parsed;
    expect(Object.keys(profile)).toEqual(['release-check']);
    const releaseCheck = profile['release-check'];
    expect(releaseCheck).toMatchObject({ inherits: 'release', lto: 'off' });
    const { profile: original } = Bun.TOML.parse(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8')) as {
      profile: Record<string, Record<string, unknown>>;
    };
    expect(Number(releaseCheck['codegen-units'])).toBeGreaterThan(Number(original.release['codegen-units']));
    const checkProfile = `--profile release-check --config ../../${cargoConfig}`;
    for (const setting of [
      'opt-level',
      'debug-assertions',
      'overflow-checks',
      'panic',
      'package',
      'build-override',
      'incremental',
    ]) {
      expect(releaseCheck).not.toHaveProperty(setting);
    }
    for (const [name, crate] of [
      ['store', 'aac-store'],
      ['status', 'aac-status'],
    ]) {
      expect(scripts[`${name}:test`]).toBe(`cd crates/${crate} && cargo test -p ${crate} --release --locked`);
      expect(scripts[`${name}:check`]).toBe(
        `cd crates/${crate} && cargo fmt -p ${crate} --check && ` +
          `cargo clippy -p ${crate} ${checkProfile} --all-targets --locked -- -D warnings && ` +
          `cargo test -p ${crate} ${checkProfile} --locked`
      );
    }
  });

  test('the dashboard starts from the built binary, without a launcher script', () => {
    const dashboard = ['dist', 'native', 'ai-account-center'].join('/');
    expect(scripts.dev).toBe(`bun run build && ${dashboard} dashboard --no-open`);
    expect(scripts['ui:preview']).toBe(`${dashboard} dashboard`);
  });

  test('every script file a package command names exists', () => {
    for (const command of Object.values(scripts)) {
      for (const [, file] of command.matchAll(/(scripts\/[\w./-]+\.(?:[cm]?js|sh|py))/g)) {
        expect(fs.existsSync(path.join(root, file))).toBe(true);
      }
    }
  });
});
