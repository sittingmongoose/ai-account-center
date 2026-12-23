import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { reels } from '../../web-dashboard/hologram/recordings.js';
import { objects } from './heat.mjs';

const places = Object.keys(reels.music);
const library = [reels.sounds, ...Object.values(reels.ambience), ...Object.values(reels.music)];
const positive = value => Number.isFinite(value) && value > 0;
const channels = ['music', 'ambience', 'sounds'];

function offline(rows) {
  const remaining = new Set([44100, 48000].flatMap(rate => places.map(kind => rate + '/' + kind)));
  let complete = false;
  for (const { studioSound: proof } of rows) {
    if (proof === undefined) continue;
    assert.ok(!complete && proof && proof.error == null, 'unexpected offline result ' + JSON.stringify(proof));
    if (proof.complete === true) {
      complete = true;
      continue;
    }
    const { rate, kind, title, spans, gap } = proof;
    const key = rate + '/' + kind;
    assert.ok(Number.isInteger(rate) && remaining.delete(key), 'unexpected or duplicate ' + key);
    const song = reels.music[kind];
    assert.equal(title, song.title, key);
    assert.deepEqual(spans, [Math.round(song.clips[kind][1] * rate / 44100) / rate,
      Object.keys(reels.ambience[kind].clips).length, Object.keys(reels.sounds.clips).length], key);
    for (const part of ['field', 'song', 'tap']) {
      const level = proof[part];
      assert.ok(Array.isArray(level) && level.length === 2 && positive(level[0]) &&
        Number.isFinite(level[1]) && level[1] >= 0, key + ' missing energy in ' + part);
    }
    assert.ok(positive(proof.song[1]), key + ' missing stereo score');
    assert.deepEqual(gap, [0, 0], key + ' sound in muted gap');
  }
  assert.ok(complete && !remaining.size, 'incomplete offline render ' + [...remaining].join(', '));
  return { mode: 'offline', renders: places.length * 2 };
}

function quiet(row) {
  return !row.nativeSound && row.nativeActivationMS == null && !row.webSound && !row.audio?.enabled &&
    !row.h34?.native && !row.h34?.appSession && !row.h34?.webBridge && !row.audioFrames && !row.mixStarted;
}

function returned(rows) {
  const pause = rows.findIndex(row => row.paused);
  const resume = rows.findIndex(row => row.resumed);
  assert.ok(pause > 0 && resume > pause, 'missing pause and return');
  const before = rows.slice(0, pause);
  assert.ok(before.some(({ h34 }) => h34?.native?.voices > 0 ||
    (h34?.webBridge?.replies > 0 && positive(h34.webBridge.outputClock?.currentTime))), 'no playback before pause');
  const after = rows.slice(pause);
  assert.ok(after.every(quiet), 'unexpected audio activity during pause or after return');
  assert.ok(rows.slice(resume + 1).some(row => ['native', 'web', 'reopen'].includes(row.h34?.backend) &&
    positive(row.fps)), 'no live frames after return');
  return { mode: 'return', mutedAfterReturn: true };
}

export function checkSound(rows, mode) {
  for (const row of rows) {
    assert.ok(row.error == null && row.nativeFailure == null && row.nativeStartError == null &&
      row.nativeSound?.decodeFailure == null && !row.audioUnavailable && !row.audio?.failed &&
      !row.soundProcessEnded && row.complete !== 'unavailable', 'audio or renderer failure');
  }
  if (mode === 'offline') return offline(rows);
  if (mode === 'return') return returned(rows);
  assert.ok(['off', 'native', 'web'].includes(mode), 'expected off, native, web, return or offline');
  assert.ok(rows.some(r => r.mixerLoaded === true), 'studio did not load');
  const windows = rows.filter(r => positive(r.fps) && r.h34);
  for (const kind of places) {
    assert.ok(windows.some(r => r.name === kind) && rows.some(r => r.complete === kind), 'missing scene ' + kind);
  }
  assert.ok(!rows.some(r => r.paused || r.resumed), 'interrupted tour');
  if (mode === 'off') {
    assert.ok(rows.every(quiet) && windows.every(r => r.h34.nativeActivations === 0), 'audio active in off tour');
    return { mode, scenes: places.length };
  }
  const preset = windows[0].h34.preset;
  const selected = preset === 'full' ? channels : [preset];
  assert.ok(selected.every(key => channels.includes(key)), 'unsupported channel preset');
  assert.ok(windows.every(({ h34 }) => h34.backend === mode && h34.requestedBackend === mode &&
    h34.preset === preset), 'audio backend or preset changed');
  const start = rows.findIndex(r => r.audio?.enabled === true);
  const controls = rows.slice(start).filter(r => r.audio).map(r => r.audio);
  assert.ok(start >= 0 && controls.every(sound => sound.enabled === true && sound.backend === mode &&
    channels.every(key => sound[key === 'sounds' ? 'taps' : key] === selected.includes(key))), 'unexpected channels');
  const expected = new Set(selected.flatMap(key => key === 'sounds' ? [0] :
    Object.values(reels[key]).map(reel => library.indexOf(reel))));
  const observed = new Set();
  if (mode === 'native') {
    assert.ok(rows.some(row => row.nativeSound?.started) && !rows.some(row => row.webSound || row.nativeSound?.stopped),
      'missing or interrupted native session');
    for (const { h34: { native } } of windows) {
      if (!native) continue;
      assert.ok(native.capacityFailures === 0 && native.lostMarkers === 0 &&
        native.sampleDiscontinuities === 0, 'native render errors');
      assert.ok(Number.isSafeInteger(native.peakPCMBytes) && native.peakPCMBytes >= 0 &&
        (native.peakPCMBytes > 0 || !native.markers.length) && native.peakPCMBytes <= 180 * 1024 * 1024,
        'native PCM peak missing or over budget');
      for (const marker of native.markers) observed.add(marker.reel);
    }
  } else {
    assert.ok(rows.every(r => !r.nativeSound && !r.h34?.native && r.nativeActivationMS == null &&
      !r.h34?.nativeActivations), 'native activity during web tour');
    for (const { webSound: bank } of rows) {
      if (!bank) continue;
      assert.ok(positive(bank.bytes) && bank.state === 'running', 'invalid web decode');
      observed.add(library.indexOf(bank.key === 'sounds' ? reels.sounds : reels[bank.key]?.[bank.kind]));
    }
    if (selected.includes('ambience')) {
      const bridges = windows.map(r => r.h34.webBridge).filter(Boolean);
      const clocks = bridges.filter(b => b.replies > 0).map(b => b.outputClock?.currentTime);
      assert.ok(bridges.every(b => b.failures === 0) && clocks.length > 1 &&
        clocks.every(Number.isFinite) && clocks.at(-1) > clocks[0], 'no advancing Web Audio trace');
    }
  }
  assert.deepEqual(observed, expected, 'incomplete or unexpected reel coverage');
  return { mode, preset, scenes: places.length, [mode === 'native' ? 'renderedReels' : 'decodedReels']: observed.size };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [mode, ...files] = process.argv.slice(2);
  if (!files.length) throw Error('node scripts/hologram/sound.mjs off|native|web|return|offline metrics.jsonl [...]');
  for (const file of files) console.log(JSON.stringify({ file, ...checkSound(Array.from(objects(file), r => r.row), mode) }));
}
