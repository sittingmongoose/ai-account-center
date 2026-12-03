import { expect, test } from 'bun:test';
import { failingStep, runCaptured } from '../../spec/run-captured.mjs';

type CaptureError = Error & { code?: string | number; stdout?: string };

function captureError(fn: () => unknown): CaptureError {
  try {
    fn();
  } catch (e) {
    if (e instanceof Error) return e as CaptureError;
    throw e;
  }
  throw new Error('expected the run to fail');
}

const inner =
  "process.stdout.write('x'.repeat(2 * 1024 * 1024)); process.stderr.write('golden diff: scoreboard\\n'); process.exit(3);";
const runner = `require('node:child_process').execFileSync('node', ['-e', ${JSON.stringify(inner)}], { stdio: 'inherit' });`;

test('a large failing diff is kept in full and names its step first', () => {
  const error = captureError(() => runCaptured('node', ['-e', runner]));
  expect(error.message.startsWith('failing step: node -e ')).toBe(true);
  expect(error.message).toContain('golden diff: scoreboard');
  expect(error.stdout ? error.stdout.length : 0).toBeGreaterThanOrEqual(2 * 1024 * 1024);
  expect(error.message.length).toBeLessThan(200_000);
});

test('success returns the captured stdout', () => {
  const out = runCaptured('node', ['-e', "process.stdout.write('ok')"]);
  expect(out.toString()).toBe('ok');
});

test('a large successful output is kept in full, not truncated', () => {
  const out = runCaptured('node', [
    '-e',
    "process.stdout.write('x'.repeat(2 * 1024 * 1024));",
  ]);
  expect(out.length).toBe(2 * 1024 * 1024);
});

test('failingStep takes the innermost command line', () => {
  const output =
    'Command failed: node tests/spec/run.mjs\nnoise\nCommand failed: node tests/spec/read-number-vectors.mjs\n';
  expect(failingStep(output)).toBe('node tests/spec/read-number-vectors.mjs');
  expect(failingStep('')).toBeNull();
});

test('a failure without a step marker still reports a bounded tail', () => {
  const error = captureError(() =>
    runCaptured('node', ['-e', "process.stderr.write('boom\\n'); process.exit(2);"])
  );
  expect(error.message).toContain('no failing step marker');
  expect(error.message).toContain('boom');
});

test('the caller timeout still fires', () => {
  const error = captureError(() =>
    runCaptured('node', ['-e', 'setTimeout(() => {}, 5000);'], { timeout: 500 })
  );
  expect(error.code).toBe('ETIMEDOUT');
});
