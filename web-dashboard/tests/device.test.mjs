import test from 'node:test';
import assert from 'node:assert/strict';
import { isAppleMobile, installRow } from '../public/device.mjs';

test('isAppleMobile matches iPhone, iPad and touch Macs', () => {
  assert.equal(isAppleMobile('Mozilla/5.0 (iPhone; CPU iPhone OS 26_4 like Mac OS X)'), true);
  assert.equal(isAppleMobile('Mozilla/5.0 (iPad; CPU OS 26_4 like Mac OS X)'), true);
  assert.equal(isAppleMobile('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', { touchPoints: 5 }), true);
  assert.equal(isAppleMobile('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', { touchPoints: 0 }), false);
  assert.equal(isAppleMobile('Mozilla/5.0 (Linux; Android 16; Pixel 10)'), false);
});

test('installRow picks the install hint', () => {
  assert.equal(installRow({ standalone: true, deferredPrompt: true }), 'hidden');
  assert.equal(installRow({ deferredPrompt: true }), 'chromium');
  assert.equal(installRow({ appleMobile: true }), 'ios');
  assert.equal(installRow({}), 'hidden');
});
