import assert from 'node:assert/strict';
import test from 'node:test';
import { checkSound } from '../../scripts/hologram/sound.mjs';
import { reels } from '../hologram/recordings.js';
import { allPlaces } from './sound-fixture.mjs';

function offline() {
  const rows = [];
  for (const rate of [48000, 44100]) {
    for (const kind of allPlaces) {
      const song = reels.music[kind];
      rows.push({ studioSound: {
        kind, rate, title: song.title, field: [.01, 0], song: [.04, .01], tap: [.02, 0], gap: [0, 0],
        spans: [Math.round(song.clips[kind][1] / 44100 * rate) / rate,
          Object.keys(reels.ambience[kind].clips).length, Object.keys(reels.sounds.clips).length],
      } });
    }
  }
  return [...rows, { studioSound: { complete: true } }];
}

test('offline proof requires each scene at both rates, audible channels, stereo music and a muted gap', () => {
  const rows = offline();
  assert.equal(checkSound(rows, 'offline').renders, 16);
  assert.throws(() => checkSound(rows.slice(0, -1), 'offline'), /incomplete/);
  assert.throws(() => checkSound(rows.slice(1), 'offline'), /incomplete/);
  assert.throws(() => checkSound([rows[0], ...rows], 'offline'), /duplicate/);
  assert.throws(() => checkSound([{ studioSound: { error: 'decode' } }, ...rows], 'offline'), /decode/);
  for (const part of ['field', 'tap', 'song', 'gap']) {
    const bad = offline();
    bad[8].studioSound[part] = part === 'gap' ? [.01, 0] : [0, 0];
    assert.throws(() => checkSound(bad, 'offline'), /energy|gap/);
  }
  rows[0].studioSound.song[1] = 0;
  assert.throws(() => checkSound(rows, 'offline'), /stereo/);
});

function tour(mode, preset = 'full') {
  const backend = mode === 'off' ? 'native' : mode;
  const rows = [{ mixerLoaded: true }];
  const selected = key => preset === 'full' || preset === key;
  if (mode !== 'off') rows.push({ audio: { enabled: true, backend,
    music: selected('music'), ambience: selected('ambience'), taps: selected('sounds') } });
  if (mode === 'native') rows.push({ nativeSound: { started: { rate: 48000 } } });
  for (const [index, name] of allPlaces.entries()) {
    const h34 = { backend, requestedBackend: backend, preset, nativeActivations: mode === 'native' ? 1 : 0 };
    if (mode === 'native') {
      const markers = [];
      if (selected('sounds')) markers.push({ reel: 0 });
      if (selected('ambience')) markers.push({ reel: 1 + index });
      if (selected('music')) markers.push({ reel: 9 + index });
      h34.native = { markers, voices: 3, capacityFailures: 0, sampleDiscontinuities: 0, lostMarkers: 0,
        peakPCMBytes: 120000000 };
    }
    if (mode === 'web') {
      h34.webBridge = { replies: 3, failures: 0, outputClock: { currentTime: 1 + index } };
      for (const key of ['sounds', 'music', 'ambience']) {
        if (selected(key)) rows.push({ webSound: { key, kind: name, state: 'running', bytes: 1000 } });
      }
    }
    rows.push({ name, fps: 120, h34 }, { complete: name });
  }
  return rows;
}

test('off requires a live tour and rejects a transient audio session', () => {
  const rows = tour('off');
  assert.equal(checkSound(rows, 'off').scenes, 8);
  assert.throws(() => checkSound(rows.slice(0, -1), 'off'), /missing scene/);
  assert.throws(() => checkSound([{ nativeActivationMS: 0 }, ...rows], 'off'), /audio active/);
  assert.throws(() => checkSound(tour('web'), 'off'), /audio active/);
});

test('native playback needs real start markers for the selected reels without losses or over-budget PCM', () => {
  assert.equal(checkSound(tour('native'), 'native').renderedReels, 17);
  for (const preset of ['music', 'ambience']) {
    const rows = tour('native', preset);
    assert.equal(checkSound(rows, 'native').renderedReels, 8);
    rows[3].h34.native.markers.push({ reel: 0 });
    assert.throws(() => checkSound(rows, 'native'), /reel coverage/);
  }
  const rows = tour('native');
  const mixer = rows[3].h34.native;
  const cold = { ...rows[3], h34: { ...rows[3].h34, native: { ...mixer, voices: 0, markers: [], peakPCMBytes: 0 } } };
  assert.equal(checkSound([cold, ...rows], 'native').renderedReels, 17);
  assert.throws(() => checkSound([...rows, { audio: { enabled: false } }], 'native'), /unexpected channels/);
  assert.throws(() => checkSound([...rows, { nativeSound: { stopped: {} } }], 'native'), /interrupted native/);
  mixer.lostMarkers = 1;
  assert.throws(() => checkSound(rows, 'native'), /render errors/);
  mixer.lostMarkers = 0;
  mixer.peakPCMBytes = 180 * 1024 * 1024 + 1;
  assert.throws(() => checkSound(rows, 'native'), /PCM peak/);
  mixer.peakPCMBytes--;
  assert.equal(checkSound(rows, 'native').renderedReels, 17);
  mixer.markers.pop();
  assert.throws(() => checkSound(rows, 'native'), /reel coverage/);
});

test('web traces need decoded banks and a running clock without native fallback', () => {
  const rows = tour('web');
  assert.equal(checkSound(rows, 'web').decodedReels, 17);
  assert.throws(() => checkSound(rows.filter(row => row.webSound?.key !== 'sounds'), 'web'), /reel coverage/);
  assert.throws(() => checkSound([...rows, { nativeSound: { started: {} } }], 'web'), /native activity/);
  assert.throws(() => checkSound([...rows, { nativeActivationMS: 0 }], 'web'), /native activity/);
  for (const row of rows) if (row.h34) row.h34.webBridge.outputClock.currentTime = 1;
  assert.throws(() => checkSound(rows, 'web'), /advancing/);
});

test('app return needs prior playback, an observed lifecycle and live frames with no unsolicited sound', () => {
  for (const mode of ['native', 'web']) {
    const rows = [...tour(mode), { paused: true }, { resumed: true }, { fps: 120, h34: { backend: mode } }];
    assert.ok(checkSound(rows, 'return').mutedAfterReturn);
    assert.throws(() => checkSound(rows.slice(0, -1), 'return'), /live frames/);
    assert.throws(() => checkSound([...rows, { audio: { enabled: true } }], 'return'), /unexpected audio/);
    assert.throws(() => checkSound(rows.slice(-3), 'return'), /missing pause/);
  }
});
