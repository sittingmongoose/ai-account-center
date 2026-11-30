// The page -> wasm seam, stubbed for Node tests: the tables the pages read live in the runtime, so a test that
// exercises a page module installs this seam first. It serves each canonical file's own bytes, exactly as the wasm
// exports do (`web-dashboard/leptos/src/page_tables.rs`), which is also what makes the test a check on the owner
// rather than on a copy.
import { readFileSync } from 'node:fs';

const OWNERS = {
  antigravityColumnsJson: 'config/tables/antigravity-columns.json',
  cursorPlansJson: 'config/tables/cursor-plans.json',
  modelRatesJson: 'crates/aac-views/src/pricing/data.json',
};

/** Install `globalThis.aacWasm` with `hostLabels` and every page table, and return it. */
export function installWasmSeam(extra = {}) {
  const exports = {
    hostLabels: () => {
      const registry = JSON.parse(read('web-dashboard/public/computers.json'));
      return Object.fromEntries(
        Object.entries(registry)
          .map(([id, row]) => [id, row.label])
          .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
      );
    },
    ...Object.fromEntries(Object.entries(OWNERS).map(([name, path]) => [name, () => read(path)])),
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
