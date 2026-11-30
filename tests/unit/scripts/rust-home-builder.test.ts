import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'bun:test';
import { startRustBuilder } from '../../../web-dashboard/tests/browser/rust-home-builder.mjs';
import { tests as homeServerView } from '../../../web-dashboard/tests/browser/checks/home-server-view.check.mjs';

// `--set rustHome=1` answers Home from the kit's own Rust service, which needs the front door's M3 presentation
// envelope. The recorder that computed it (tests/spec/views/home/envelope.ts) was deleted with src/ (`b30b40a19`),
// and the Home spec's case table is not a recorder, so the mode cannot complete: it must say so at setup instead of
// starting a service whose every answer counts as `noContext`, and the two tests it feeds must not record a passing
// assertion when the mode is off (a check that passes whatever the app does reports the comparison as verified).
describe("the kit's Rust Home builder refuses what it cannot do", () => {
  it('names the retired recorder and the flag before it starts a service', async () => {
    const repo = mkdtempSync(path.join(tmpdir(), 'aac-rust-home-test-'));
    try {
      const refused = await startRustBuilder('/nonexistent/aac-http', repo).then(
        () => '',
        (error: Error) => error.message,
      );
      expect(refused).toContain(path.join('tests', 'spec', 'views', 'home', 'envelope.ts'));
      expect(refused).toContain('--set rustHome=1');
      expect(refused).toContain('b30b40a19');
    } finally {
      rmSync(repo, { recursive: true, force: true });
    }
  });

  it('records no assertion when the mode it needs is off', async () => {
    const names: string[] = [];
    const t = { args: {}, check: (name: string) => names.push(name) };
    await homeServerView['home server view: real wiring'](t);
    await homeServerView['home server view: fixture, desktop and phone'](t);
    expect(names).toEqual([]);
  });
});
