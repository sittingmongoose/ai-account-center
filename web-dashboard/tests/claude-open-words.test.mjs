// Wave 2 "words": the "Open in Claude desktop" row's words — the platform names, the progress templates and the four
// sentences a row can end on — belong to the runtime (`config/words/claude-open.json`, compiled in by
// `web-dashboard/leptos/src/claude_open.rs`), not to `public/claude-open.mjs`. This test keeps the page's own line and
// the owner's words the same thing: every sentence the row can show is read through `globalThis.aacWasm`.
import { installWasmSeam } from './wasm-seam-stub.mjs';

installWasmSeam();

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { claudeOpenWords, openProgressText, validOperation } from '../public/claude-open.mjs';

const WORDS = JSON.parse(globalThis.aacWasm.exports.claudeOpenWordsJson());
const PAGE = new URL('../public/claude-open.mjs', import.meta.url);

/** The words long enough that finding one in the page module means a copy, not a coincidence ("Mac", "Opened"). */
const COPIED = [
  WORDS.onPlatform.trim(),
  ...Object.values(WORDS.platforms),
  ...Object.values(WORDS.progress),
  ...Object.values(WORDS.sentences),
].filter((word) => word.split(' ').length > 2 || word.length > 16);

test('no claude-open word is copied into public/claude-open.mjs', () => {
  assert.ok(COPIED.length >= 5, 'the filter keeps the sentences');
  const source = readFileSync(PAGE, 'utf8');
  for (const word of COPIED) {
    assert.equal(source.includes(word), false, `claude-open.mjs carries a copy of "${word.slice(0, 48)}"`);
  }
});

test('the progress line is the runtime\'s template, with the count and the platform filled in', () => {
  const op = (over) => ({ platform: 'mac', state: 'checking', totalCount: null, confirmedCount: null, message: null, ...over });
  assert.equal(openProgressText(op({})), 'Checking history on Mac');
  assert.equal(openProgressText(op({ platform: 'windows' })), 'Checking history on Windows');
  assert.equal(openProgressText(op({ state: 'copying', totalCount: 18, confirmedCount: 3 })), 'Copying history 3 of 18');
  // More copied than reported is shown as the total, never as "19 of 18".
  assert.equal(openProgressText(op({ state: 'copying', totalCount: 18, confirmedCount: 19 })), 'Copying history 18 of 18');
  assert.equal(openProgressText(op({ state: 'copying' })), 'Copying history');
  assert.equal(openProgressText(op({ state: 'opening' })), 'Opening on Mac');
  assert.equal(openProgressText(op({ state: 'opened' })), 'Opened on Mac');
  // A platform the words do not name is left off rather than guessed.
  assert.equal(openProgressText(op({ state: 'opening', platform: 'linux' })), 'Opening');
  assert.equal(openProgressText(op({ state: 'somewhere-else' })), '');
});

test('a reported message wins over the sentence, and the sentences are the runtime\'s', () => {
  const op = (over) => ({ platform: 'mac', state: 'failed', totalCount: null, confirmedCount: null, message: null, ...over });
  assert.equal(openProgressText(op({ message: 'Claude desktop request failed.' })), 'Claude desktop request failed.');
  for (const state of ['failed', 'blocked_uncertain', 'lost', 'timeout']) {
    assert.equal(openProgressText(op({ state })), WORDS.sentences[state], state);
  }
  assert.deepEqual(claudeOpenWords(), WORDS);
});

test('an operation is checked against the words\' own platform keys', () => {
  const good = { id: 'op-1', platform: 'windows', state: 'copying', confirmedCount: 2, totalCount: 5, message: null };
  assert.equal(validOperation(good).platform, 'windows');
  assert.equal(validOperation({ ...good, platform: 'linux' }), null);
  assert.equal(validOperation({ ...good, state: 'invented' }), null);
  assert.equal(validOperation({ ...good, id: '' }), null);
});

test('a runtime without the words says so instead of showing a blank row', () => {
  const kept = globalThis.aacWasm;
  globalThis.aacWasm = Object.freeze({ exports: {}, ready: Promise.resolve({}) });
  try {
    assert.throws(() => claudeOpenWords(), /does not export claudeOpenWordsJson\(\)/);
    assert.throws(() => openProgressText({ platform: 'mac', state: 'opened' }), /does not export claudeOpenWordsJson\(\)/);
  } finally {
    globalThis.aacWasm = kept;
  }
});
