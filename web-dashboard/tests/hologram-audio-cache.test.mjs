import test from 'node:test';
import assert from 'node:assert/strict';
import { reels } from '../hologram/recordings.js';
import { decodedReels, openBank } from '../hologram/landscape-samples.js';

const rate = 44100;
const context = { sampleRate: 48000 };
const kinds = Object.keys(reels.music);
const [first, second, third] = kinds;

function recorded(kind) {
  const reel = reels.music[kind];
  return { bytes: Math.ceil((reel.frames / rate + .08) * context.sampleRate) * reel.channels * 4, clips: new Map(), title: reel.title };
}

function counter() {
  const reads = [];
  const read = async (ctx, channel, kind) => {
    reads.push(kind);
    return recorded(kind);
  };
  return { reads, read };
}

function budget() {
  return recorded(first).bytes * 2 + 1024;
}

test('a reel already in the cache is served from memory without a read', async () => {
  const { reads, read } = counter();
  const cache = decodedReels(context, budget());
  const signal = new AbortController().signal;
  const bank = await cache.open('music', first, signal, read);
  const again = await cache.open('music', first, signal, read);
  assert.equal(reads.length, 1);
  assert.equal(again, bank);
  assert.equal(cache.bytes, bank.bytes);
});

test('a committed bank evicts the least recently used reel and the cache stays inside the budget', async () => {
  const { read } = counter();
  const limit = budget();
  const cache = decodedReels(context, limit);
  const signal = new AbortController().signal;
  await cache.open('music', first, signal, read);
  await cache.open('music', second, signal, read);
  assert.ok(cache.bytes > 0 && cache.bytes <= limit);
  await cache.open('music', third, signal, read);
  assert.ok(cache.bytes > 0 && cache.bytes <= limit, `bytes ${cache.bytes} must stay at or below ${limit}`);
});

test('an aborted read loses the reels it evicted', async () => {
  const controller = new AbortController();
  const read = async (ctx, channel, kind) => {
    if (kind === third) {
      controller.abort();
      return undefined;
    }
    return recorded(kind);
  };
  const cache = decodedReels(context, budget());
  await cache.open('music', first, controller.signal, read);
  await cache.open('music', second, controller.signal, read);
  const before = cache.bytes;
  await cache.open('music', third, controller.signal, read);
  assert.ok(cache.bytes < before);
});

test('an oversized playback through openBank empties the cache before it decodes and is not kept', async () => {
  const allocated = [];
  let cache;
  const decoder = {
    ...context,
    async decodeAudioData(reel) {
      allocated.push(cache.bytes);
      const length = Math.round(reel.frames * this.sampleRate / rate);
      const data = new Float32Array(length);
      return {
        length, numberOfChannels: reel.channels, sampleRate: this.sampleRate,
        duration: length / this.sampleRate, getChannelData: () => data,
      };
    },
  };
  const read = (ctx, channel, kind, signal) => openBank(ctx, channel, kind, signal, async reel => reel);
  const smallest = kinds.reduce((least, kind) => recorded(kind).bytes < recorded(least).bytes ? kind : least);
  const largest = kinds.reduce((most, kind) => recorded(kind).bytes > recorded(most).bytes ? kind : most);
  const limit = recorded(smallest).bytes + 1024;
  const signal = new AbortController().signal;
  cache = decodedReels(decoder, limit);
  const held = await cache.open('music', smallest, signal, read);
  assert.equal(cache.bytes, held.bytes);
  const huge = await cache.open('music', largest, signal, read);
  assert.ok(huge.bytes > limit);
  assert.equal(cache.bytes, 0);
  const again = await cache.open('music', smallest, signal, read);
  assert.notEqual(again, held);
  assert.equal(cache.bytes, held.bytes);
  assert.deepEqual(allocated, [0, 0, 0]);
});

test('a failed read leaves the cache unchanged and reports no bank', async () => {
  const cache = decodedReels(context, budget());
  const signal = new AbortController().signal;
  const fail = async () => { throw new Error('offline'); };
  await cache.open('music', first, signal, async (ctx, channel, kind) => recorded(kind));
  const before = cache.bytes;
  await assert.rejects(() => cache.open('music', second, signal, fail), /offline/);
  assert.equal(cache.bytes, before);
});

const realContext = { sampleRate: rate };
const MiB = 1024 * 1024;
const active = new AbortController().signal;
const readBank = async (_, channel, kind) => {
  const reel = channel === 'sounds' ? reels.sounds : reels[channel][kind];
  return { bytes: reel.frames * reel.channels * Float32Array.BYTES_PER_ELEMENT, clips: new Map() };
};

for (const kind of ['ribbon', 'columns']) {
  test('aborting music after a concurrent ' + kind + ' ambience commit respects the 180 MiB cap', async () => {
    const cap = 180 * MiB;
    const cache = decodedReels(realContext, cap);
    for (const place of ['ring', 'skyline', 'heat', 'columns']) await cache.open('music', place, active, readBank);
    const controller = new AbortController();
    const fetch = Promise.withResolvers();
    const flight = cache.open('music', 'beams', controller.signal, () => fetch.promise);
    const field = await cache.open('ambience', kind, active, readBank);
    controller.abort();
    fetch.resolve();
    assert.equal(await flight, undefined);
    assert.ok(cache.bytes <= cap, `cached ${cache.bytes} B exceeds ${cap} B`);
    assert.equal(await cache.open('ambience', kind, active, assert.fail), field);
  });
}

for (const cancelled of [true, false]) {
  test('least recently used reel is the one discarded ' + (cancelled ? 'after abort' : 'without abort'), async () => {
    const cache = decodedReels(realContext, 90 * MiB);
    const skyline = await cache.open('music', 'skyline', active, readBank);
    const ring = await cache.open('music', 'ring', active, readBank);
    if (cancelled) {
      const controller = new AbortController();
      await cache.open('music', 'columns', controller.signal, () => controller.abort());
    }
    await cache.open('music', 'beams', active, readBank);
    assert.equal(await cache.open('music', 'ring', active, readBank), ring);
    assert.notEqual(await cache.open('music', 'skyline', active, readBank), skyline);
  });
}

for (const channel of ['music', 'ambience']) {
  test('an abort after clearing ' + channel + ' only preserves uncleared banks', async () => {
    const cache = decodedReels(realContext, 180 * MiB);
    const ring = await cache.open('music', 'ring', active, readBank);
    const controller = new AbortController();
    const fetch = Promise.withResolvers();
    const flight = cache.open('music', 'beams', controller.signal, () => fetch.promise);
    controller.abort();
    cache.clear(channel);
    fetch.resolve();
    assert.equal(await flight, undefined);
    assert.equal(cache.bytes, channel === 'music' ? 0 : ring.bytes);
  });
}

for (const rejects of [true, false]) {
  test('a fetch abort ' + (rejects ? 'rejecting' : 'resolving') + ' gives its reserved room back', async t => {
    const cache = decodedReels(realContext, 50 * MiB);
    const controller = new AbortController();
    const fetch = Promise.withResolvers();
    t.mock.method(globalThis, 'fetch', (_, { signal }) => {
      signal.addEventListener('abort', () => fetch.reject(signal.reason), { once: true });
      return fetch.promise;
    });
    const flight = cache.open('music', 'beams', controller.signal, rejects ? openBank : () => fetch.promise);
    controller.abort();
    if (rejects) {
      await assert.rejects(flight, { name: 'AbortError' });
    } else {
      fetch.resolve();
      assert.equal(await flight, undefined);
    }
    const ring = await cache.open('music', 'ring', active, readBank);
    assert.equal(cache.bytes, ring.bytes);
    assert.equal(await cache.open('music', 'ring', active, assert.fail), ring);
  });
}

test('starting a read releases enough cached PCM before the decoder allocates', async () => {
  const cap = 180 * MiB;
  const cache = decodedReels(realContext, cap);
  for (const place of ['ring', 'skyline', 'heat', 'columns']) await cache.open('music', place, active, readBank);
  const bytesBefore = cache.bytes;
  const entered = Promise.withResolvers();
  const done = Promise.withResolvers();
  const flight = cache.open('music', 'deck', active, async (ctx, channel, kind) => {
    const bank = await readBank(ctx, channel, kind);
    entered.resolve(bank.bytes);
    await done.promise;
    return bank;
  });
  const bytes = await Promise.race([entered.promise, flight]);
  assert.ok(cache.bytes + bytes <= cap);
  assert.equal(bytesBefore - cache.bytes, (await readBank(null, 'music', 'ring')).bytes);
  done.resolve();
  assert.ok(await flight);
});

test('a direct clear without an abort lets the read in flight still commit', async () => {
  const cache = decodedReels(realContext, 50 * MiB);
  const fetch = Promise.withResolvers();
  const flight = cache.open('music', 'beams', active, () => fetch.promise);
  cache.clear('music');
  const bank = await readBank(null, 'music', 'beams');
  fetch.resolve(bank);
  assert.equal(await flight, bank);
  assert.equal(cache.bytes, bank.bytes);
});
