import { test } from 'bun:test';
import { fileURLToPath } from 'node:url';
import { runCaptured } from '../../spec/run-captured.mjs';

test('the spec inventory, shared tables, file policy and number vectors agree', () => {
  runCaptured('node', ['tests/spec/run.mjs', '--require-file-policy'], {
    cwd: fileURLToPath(new URL('../../..', import.meta.url)),
    timeout: 120_000,
  });
}, 125_000);
