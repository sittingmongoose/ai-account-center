import assert from 'node:assert/strict';
import test from 'node:test';
import { createMemoryReader, keepPeaks, procMemory } from './browser/optics/renderer-memory.mjs';

test('renderer memory reads resident and peak working sets independently', () => {
  const status = 'Name:\tChrome\nVmPeak:\t9500000 kB\nVmHWM:\t  41132 kB\nVmRSS:\t  30728 kB\nVmData:\t999 kB\n';
  assert.deepEqual(procMemory(status), { rssKiB: 30728, highWaterKiB: 41132 });
  assert.deepEqual(procMemory(status.replace('41132', '30728')), { rssKiB: 30728, highWaterKiB: 30728 });
  assert.throws(() => procMemory(status.replace('VmHWM:', 'VmSwap:')), /peak resident/);
  assert.throws(() => procMemory(status.replace('41132', '30727')), /peak resident/);
  assert.throws(() => procMemory(status.replace('30728 kB', '30728 B')), /resident memory/);
  assert.throws(() => procMemory(status.replace('30728', '0')), /resident memory/);
});

test('a peak stays the highest one read when the kernel later reports a lower one', async () => {
  const readings = {
    7: [[321900, 321900], [310000, 321520], [330000, 330400]],
    8: [[1000, 1200]],
  };
  const read = keepPeaks(pid => {
    const [rssKiB, highWaterKiB] = readings[pid].shift();
    return { rssKiB, highWaterKiB };
  });
  assert.deepEqual(await read(7), { rssKiB: 321900, highWaterKiB: 321900 });
  assert.deepEqual(await read(7), { rssKiB: 310000, highWaterKiB: 321900 });
  assert.deepEqual(await read(8), { rssKiB: 1000, highWaterKiB: 1200 });
  assert.deepEqual(await read(7), { rssKiB: 330000, highWaterKiB: 330400 });
});

test('the live reader verifies process identifiers and preserves its own process high water mark', async () => {
  if (!['linux', 'win32'].includes(process.platform)) {
    assert.throws(() => createMemoryReader(), /unavailable/);
    return;
  }
  const reader = createMemoryReader();
  try {
    for (const bad of [NaN, 0, -1, 1.1, '12', 2147483648]) {
      assert.throws(() => reader.read(bad), /Invalid renderer PID/);
    }
    const before = await reader.read(process.pid);
    const after = await reader.read(process.pid);
    assert.ok(before.rssKiB > 0 && before.highWaterKiB >= before.rssKiB);
    assert.ok(after.rssKiB > 0 && after.highWaterKiB >= after.rssKiB);
    assert.ok(after.highWaterKiB >= before.highWaterKiB);
  } finally {
    await reader.close();
  }
});
