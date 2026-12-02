/** Offline server parity (slow bucket: starts HTTP and uses the same runtime as dist/). */
import { test } from 'bun:test';
import { fileURLToPath } from 'node:url';
import { runCaptured } from '../../spec/run-captured.mjs';

// What this runs is `tests/spec/run.mjs`: the inventory, the shared tables and the number vectors agree
// with the source. The binary step inside it runs only when AAC_RUST_PUBLIC_BINARY names one, so the name
// below says table drift, not route answers.
test('the spec inventory, shared tables and number vectors agree', () => {
  // Output streams to a file: a large corpus diff must not surface ENOBUFS or truncate away the failing
  // step (TOOL-ISSUES catalog-astra-T1); on failure the step is named first, then a bounded tail.
  const output = runCaptured('node', ['tests/spec/run.mjs'], {
    cwd: fileURLToPath(new URL('../../..', import.meta.url)),
    timeout: 120_000,
  });
  for (const line of output.split(/\r?\n/)) {
    if (line.startsWith('[!] One-file policy NOT CHECKED:')) console.warn(line);
  }
}, 125_000);
