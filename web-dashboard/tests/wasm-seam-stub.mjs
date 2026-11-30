// The page -> wasm seam, stubbed for Node tests: the tables the pages read live in the runtime, so a test that
// exercises a page module installs this seam first. It serves each canonical file's own bytes, exactly as the wasm
// exports do (`web-dashboard/leptos/src/page_tables.rs`), which is also what makes the test a check on the owner
// rather than on a copy.
import { readFileSync } from 'node:fs';

const OWNERS = {
  // Rust's own list (`web-dashboard/leptos/src/page_actions.rs`), read here so the stub has no copy of it either.
  pageActionsJson: 'web-dashboard/leptos/src/page_actions.rs',
  // The transport words, compiled into the runtime by `web-dashboard/leptos/src/transport.rs`.
  transportWordsJson: 'config/words/transport.json',
  // The "Open in Claude desktop" row's words, compiled in by `web-dashboard/leptos/src/claude_open.rs`.
  claudeOpenWordsJson: 'config/words/claude-open.json',
  antigravityColumnsJson: 'config/tables/antigravity-columns.json',
  cursorPlansJson: 'config/tables/cursor-plans.json',
  modelRatesJson: 'crates/aac-views/src/pricing/data.json',
};

/** Install `globalThis.aacWasm` with `hostLabels` and every page table, and return it. */
export function installWasmSeam(extra = {}) {
  const exports = {
    // The Rust const is the list; the wasm export serialises it (`page_actions_json`).
    pageActionsJson: () =>
      JSON.stringify(
        [...read(OWNERS.pageActionsJson)
          .split('FRAME_COMMANDS')[0]
          .matchAll(/^\s{4}"([a-z0-9-]+)",?$/gm)].map((m) => m[1])
      ),
    frameCommandsJson: () =>
      JSON.stringify(
        [
          ...(read(OWNERS.pageActionsJson).match(/FRAME_COMMANDS: &\[&str\] = &\[([^\]]+)\]/) ?? [])[1]
            .matchAll(/"([a-z0-9-]+)"/g),
        ].map((m) => m[1])
      ),
    hostLabels: () => {
      const registry = JSON.parse(read('web-dashboard/public/computers.json'));
      return Object.fromEntries(
        Object.entries(registry)
          .map(([id, row]) => [id, row.label])
          .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      );
    },
    // `fmt::label_at` (`labelAt`): the same words `Intl` gives in the display zone, as the runtime formats them.
    labelAt: (value, prefix, zone) => {
      if (typeof value !== 'string' || !value) return '';
      const at = new Date(value);
      if (!Number.isFinite(at.getTime())) return '';
      const options = { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZone: zone };
      if (prefix === 'Resets') options.timeZoneName = 'short';
      return `${prefix} ${new Intl.DateTimeFormat('en-US', options).format(at)}`;
    },
    ...Object.fromEntries(Object.entries(OWNERS).filter(([name]) => name !== 'pageActionsJson').map(([name, path]) => [name, () => read(path)])),
    ...extra,
  };
  const seam = { exports, ready: Promise.resolve({ exports }) };
  globalThis.aacWasm = Object.freeze(seam);
  return seam;
}

/** Remove the seam again, so a test can prove a module body does not need it. */
export function removeWasmSeam() {
  delete globalThis.aacWasm;
}

function read(path) {
  return readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
}
