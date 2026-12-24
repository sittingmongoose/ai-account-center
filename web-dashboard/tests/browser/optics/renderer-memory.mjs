import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

function memory(rssKiB, highWaterKiB) {
  assert.ok(Number.isSafeInteger(rssKiB) && rssKiB > 0, 'Invalid resident memory');
  assert.ok(Number.isSafeInteger(highWaterKiB) && highWaterKiB >= rssKiB, 'Invalid peak resident memory');
  return { rssKiB, highWaterKiB };
}

export function procMemory(status) {
  return memory(Number(/^VmRSS:\s+(\d+) kB$/m.exec(status)?.[1]),
    Number(/^VmHWM:\s+(\d+) kB$/m.exec(status)?.[1]));
}

const windows = `
$ErrorActionPreference = 'Stop'
while ($null -ne ($line = [Console]::ReadLine())) {
  $renderer = [System.Diagnostics.Process]::GetProcessById([int]$line)
  try {
    [Console]::WriteLine('{0} {1} {2}', $renderer.Id, $renderer.WorkingSet64, $renderer.PeakWorkingSet64)
  } finally {
    $renderer.Dispose()
  }
}
`;

export function keepPeaks(read) {
  const peaks = new Map();
  return async pid => {
    const { rssKiB, highWaterKiB } = await read(pid);
    const peak = Math.max(highWaterKiB, peaks.get(pid) ?? 0);
    peaks.set(pid, peak);
    return { rssKiB, highWaterKiB: peak };
  };
}

export function createMemoryReader() {
  let read, close = async () => {};
  if (process.platform === 'linux') {
    read = pid => procMemory(readFileSync('/proc/' + pid + '/status', 'utf8'));
  } else if (process.platform === 'win32') {
    const helper = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', windows],
      { windowsHide: true, stdio: ['pipe', 'pipe', 'inherit'] });
    const lines = createInterface({ input: helper.stdout })[Symbol.asyncIterator]();
    const exit = once(helper, 'close').then(([code]) => code, error => error);
    read = async pid => {
      const sent = new Promise((resolve, reject) => {
        helper.stdin.write(pid + '\n', err => err ? reject(err) : resolve());
      });
      const [{ value }] = await Promise.all([lines.next(), sent]);
      assert.ok(value, 'Memory helper closed without a result');
      const [reported, current, peak] = value.split(' ').map(Number);
      assert.equal(reported, pid);
      return memory(current / 1024, peak / 1024);
    };
    close = async () => {
      helper.stdin.end();
      assert.equal(await exit, 0, 'Memory helper failed');
    };
  } else {
    throw Error('Renderer peak memory measurement is unavailable on ' + process.platform);
  }
  const peakKept = keepPeaks(read);
  return {
    read(pid) {
      assert.ok(Number.isSafeInteger(pid) && pid > 0 && pid <= 0x7fffffff, 'Invalid renderer PID');
      return peakKept(pid);
    },
    close,
  };
}
