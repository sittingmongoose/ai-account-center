import test from 'node:test';
import assert from 'node:assert/strict';
import { visibleUsageWindows } from '../public/visible-usage.mjs';

test('empty Zai reset-pack summaries disappear, while positive counts and real records remain', () => {
  const windows = [
    { key: 'reset-packs-5h', label: 'Available 5-hour reset packs', remaining: 0 },
    { key: 'reset-packs-weekly', label: 'Available weekly reset packs', remaining: null },
    { key: 'reset-pack-positive', label: 'Available reset packs', remaining: 2 },
    { key: 'pack-spent', label: 'Individual pack', remaining: 0, expiresAt: '2026-11-01T00:00:00Z' },
    { key: 'pack-adjustment', label: 'Individual pack adjustment', remaining: -2.5 },
    { key: 'usage-4', label: 'Search', used: 0, unit: 'requests' },
  ];
  const visible = visibleUsageWindows('zai', windows);
  assert.deepEqual(visible.map(row => row.key), ['reset-pack-positive', 'pack-spent', 'pack-adjustment', 'usage-4']);
  assert.equal(visibleUsageWindows('qwen', windows).length, windows.length);
  assert.equal(windows.length, 6);
});
