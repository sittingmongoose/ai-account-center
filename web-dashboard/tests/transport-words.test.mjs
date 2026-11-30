// Wave 2 "words" (`PORT-PLAN-public-js.md`): the transport words — three address labels, the trusted-network note and
// the five sign-in notes — belong to the runtime (`config/words/transport.json`, compiled in by
// `web-dashboard/leptos/src/transport.rs`), not to `public/transport.mjs`. This test is the seam's own check: the page
// reads every word through `globalThis.aacWasm`, so a sentence edited in one place cannot leave the other stale.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { transportOf, transportNote, transportText, trustedNote } from '../public/transport.mjs';

const WORDS = JSON.parse(globalThis.aacWasm.exports.transportWordsJson());
const PAGE = new URL('../public/transport.mjs', import.meta.url);
const short = (word) => (word.length > 48 ? `${word.slice(0, 45)}...` : word);

test('no transport word is copied into public/transport.mjs', () => {
  const source = readFileSync(PAGE, 'utf8');
  for (const word of [WORDS.trusted, ...Object.values(WORDS.labels), ...Object.values(WORDS.notes)]) {
    assert.equal(source.includes(word), false, `transport.mjs carries a copy of "${short(word)}"`);
  }
});

test('every address label is the runtime\'s, with the address the browser asked for', () => {
  assert.equal(transportText('https', 'nas1:8443'), 'HTTPS to nas1:8443');
  assert.equal(transportText('loopback', 'localhost:8080'), 'This computer, localhost:8080');
  assert.equal(transportText('http', '192.168.50.136:8080'), 'Plain HTTP to 192.168.50.136:8080');
  assert.equal(transportText('carrier-pigeon', 'nas1'), '');
});

test('the note follows the address, then the check, and comes from the runtime', () => {
  assert.equal(transportNote('https', null), WORDS.notes.https);
  assert.equal(transportNote('loopback', null), WORDS.notes.loopback);
  // A trusted network wins over the plain-HTTP warning; an explicitly untrusted one does not.
  assert.equal(transportNote('http', { connection: { trusted: true } }), WORDS.trusted);
  assert.equal(transportNote('http', { trustedLocalNetwork: true }), WORDS.notes.untrusted);
  assert.equal(transportNote('http', { trustedLocalNetwork: false }), WORDS.notes.plainTrustOff);
  assert.equal(transportNote('http', null), WORDS.notes.plain);
  // A check that says nothing about trust is the plain-HTTP case, not a guess about the network.
  assert.equal(transportNote('http', {}), WORDS.notes.plain);
  assert.equal(trustedNote(), WORDS.trusted);
});

test('the transport itself is still the address\'s, not the network\'s', () => {
  assert.equal(transportOf('https:', 'nas1'), 'https');
  assert.equal(transportOf('http:', 'localhost'), 'loopback');
  assert.equal(transportOf('http:', '127.0.0.1'), 'loopback');
  assert.equal(transportOf('http:', '::1'), 'loopback');
  assert.equal(transportOf('http:', '[::1]'), 'loopback');
  // Any 127.x is this computer, and the rule has always read the prefix rather than the whole address.
  assert.equal(transportOf('http:', '127.0.0.53'), 'loopback');
  assert.equal(transportOf('http:', '192.168.50.136'), 'http');
  assert.equal(transportOf('http:', 'NAS1.LAN'), 'http');
});

test('a runtime without the words says so instead of showing an empty card', () => {
  const kept = globalThis.aacWasm;
  globalThis.aacWasm = Object.freeze({ exports: {}, ready: Promise.resolve({}) });
  try {
    assert.throws(() => trustedNote(), /does not export transportWordsJson\(\)/);
    assert.throws(() => transportText('https', 'nas1'), /does not export transportWordsJson\(\)/);
  } finally {
    globalThis.aacWasm = kept;
  }
});
