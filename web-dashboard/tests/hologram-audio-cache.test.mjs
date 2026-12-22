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

test('an aborted read restores the reels it evicted', async () => {
  const reads = [];
  const controller = new AbortController();
  const read = async (ctx, channel, kind) => {
    reads.push(kind);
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
  assert.ok(before > 0);
  const result = await cache.open('music', third, controller.signal, read);
  assert.equal(result, undefined);
  assert.equal(cache.bytes, before, 'an aborted read must leave the cache as it found it');
});

test('after an aborted read the next visit is still a cache hit', async () => {
  const reads = [];
  const controller = new AbortController();
  const read = async (ctx, channel, kind) => {
    reads.push(kind);
    if (kind === third) {
      controller.abort();
      return undefined;
    }
    return recorded(kind);
  };
  const cache = decodedReels(context, budget());
  const live = new AbortController().signal;
  const kept = await cache.open('music', first, live, read);
  await cache.open('music', second, controller.signal, read);
  await cache.open('music', third, controller.signal, read);
  const before = reads.length;
  const again = await cache.open('music', first, new AbortController().signal, read);
  assert.equal(reads.length, before, 'the restored reel must not be decoded again');
  assert.equal(again, kept);
});

test('with restore off an aborted read still loses the reels it evicted', async () => {
  const controller = new AbortController();
  const read = async (ctx, channel, kind) => {
    if (kind === third) {
      controller.abort();
      return undefined;
    }
    return recorded(kind);
  };
  const cache = decodedReels(context, budget(), false);
  await cache.open('music', first, controller.signal, read);
  await cache.open('music', second, controller.signal, read);
  const before = cache.bytes;
  await cache.open('music', third, controller.signal, read);
  assert.ok(cache.bytes < before, 'restore off keeps the original behaviour, which is what the switch turns back on');
});

test('a reel larger than the whole budget is returned uncached and the held reels survive', async () => {
  const { read } = counter();
  const smallest = kinds.reduce((least, kind) => recorded(kind).bytes < recorded(least).bytes ? kind : least);
  const largest = kinds.reduce((most, kind) => recorded(kind).bytes > recorded(most).bytes ? kind : most);
  const cache = decodedReels(context, recorded(smallest).bytes + 1024);
  const signal = new AbortController().signal;
  const held = await cache.open('music', smallest, signal, read);
  assert.equal(cache.bytes, held.bytes);
  const huge = await cache.open('music', largest, signal, read);
  assert.ok(huge && huge.bytes > recorded(smallest).bytes);
  assert.equal(cache.bytes, held.bytes, 'a reel that cannot be cached must not evict the ones that could');
});

test('an oversized playback through openBank preserves smaller cached music only with the trial enabled', async () => {
  const decoder = {
    ...context,
    async decodeAudioData(reel) {
      const length = Math.round(reel.frames * this.sampleRate / rate);
      const data = new Float32Array(length);
      return {
        length, numberOfChannels: reel.channels, sampleRate: this.sampleRate,
        duration: length / this.sampleRate, getChannelData: () => data,
      };
    },
  };
  const read = (ctx, channel, kind, signal, _, admit) => openBank(ctx, channel, kind, signal, async reel => reel, admit);
  const smallest = kinds.reduce((least, kind) => recorded(kind).bytes < recorded(least).bytes ? kind : least);
  const largest = kinds.reduce((most, kind) => recorded(kind).bytes > recorded(most).bytes ? kind : most);
  const limit = recorded(smallest).bytes + 1024;
  const signal = new AbortController().signal;
  for (const restore of [false, true]) {
    const cache = decodedReels(decoder, limit, restore);
    const held = await cache.open('music', smallest, signal, read);
    assert.equal(cache.bytes, held.bytes);
    const huge = await cache.open('music', largest, signal, read);
    assert.ok(huge.bytes > limit);
    assert.equal(cache.bytes, restore ? held.bytes : 0);
    const again = await cache.open('music', smallest, signal, read);
    assert.equal(again === held, restore);
    assert.equal(cache.bytes, held.bytes);
  }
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

test('an oversized playback cannot keep other banks beyond the 180 MiB decode boundary', async () => {
  const small = kinds.reduce((a, b) => recorded(a).bytes < recorded(b).bytes ? a : b);
  const large = kinds.reduce((a, b) => recorded(a).bytes > recorded(b).bytes ? a : b);
  const decoder = { sampleRate: 120000 };
  const size = kind => Math.ceil((reels.music[kind].frames / rate + .08) * decoder.sampleRate) * reels.music[kind].channels * 4;
  const cache = decodedReels(decoder, size(small), true);
  assert.ok(size(large) > size(small) && size(large) < 180 * MiB && size(small) + size(large) > 180 * MiB);
  const read = async (_, channel, kind, signal, fetch, admit) => {
    assert.equal(await admit(), true);
    assert.ok(cache.bytes + size(kind) <= 180 * MiB);
    return { bytes: size(kind) };
  };
  const held = await cache.open('music', small, active, read);
  assert.equal(cache.bytes, held.bytes);
  assert.ok(await cache.open('music', large, active, read));
  assert.equal(cache.bytes, 0);
  assert.notEqual(await cache.open('music', small, active, read), held);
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
    const cache = decodedReels(realContext, 50 * MiB);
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

test('clearing a channel while a successful read is pending invalidates its commit', async () => {
  const cache = decodedReels(realContext, 50 * MiB);
  const fetch = Promise.withResolvers();
  const flight = cache.open('music', 'beams', active, () => fetch.promise);
  cache.clear('music');
  fetch.resolve(await readBank(null, 'music', 'beams'));
  assert.equal(await flight, undefined);
  assert.equal(cache.bytes, 0);
  assert.ok(await cache.open('music', 'beams', active, readBank));
  assert.ok(cache.bytes > 0);
});

for (const rejects of [true, false]) {
  test('a fetch abort ' + (rejects ? 'rejecting' : 'resolving') + ' under eviction pressure preserves the cache', async t => {
    const cache = decodedReels(realContext, 50 * MiB);
    const ring = await cache.open('music', 'ring', active, readBank);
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
    assert.equal(cache.bytes, ring.bytes);
    assert.equal(await cache.open('music', 'ring', active, assert.fail), ring);
  });
}

test('starting a decode releases enough cached PCM before the decoder allocates', async () => {
  const cap = 180 * MiB;
  const cache = decodedReels(realContext, cap);
  for (const place of ['ring', 'skyline', 'heat', 'columns']) await cache.open('music', place, active, readBank);
  const bytesBefore = cache.bytes;
  const entered = Promise.withResolvers();
  const done = Promise.withResolvers();
  const flight = cache.open('music', 'deck', active, async (ctx, channel, kind, _, fetch, admit) => {
    assert.equal(cache.bytes, bytesBefore);
    assert.equal(await admit(), true);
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

for (const cancels of [true, false]) {
  test('decode waiting for another reservation ' + (cancels ? 'can abort without allocating' : 'starts when the budget is released'), async () => {
    const cache = decodedReels(realContext, 50 * MiB);
    const firstStarted = Promise.withResolvers();
    const firstDone = Promise.withResolvers();
    const first = cache.open('music', 'ring', active, async (ctx, channel, kind, _, fetch, admit) => {
      assert.equal(await admit(), true);
      firstStarted.resolve();
      await firstDone.promise;
      return readBank(ctx, channel, kind);
    });
    await Promise.race([firstStarted.promise, first]);
    const controller = new AbortController();
    const secondWaiting = Promise.withResolvers();
    let didRead = false;
    const second = cache.open('ambience', 'ribbon', controller.signal, async (ctx, channel, kind, _, fetch, admit) => {
      const admission = admit();
      assert.ok(admission instanceof Promise);
      secondWaiting.resolve();
      if (!(await admission)) return;
      didRead = true;
      return readBank(ctx, channel, kind);
    });
    await Promise.race([secondWaiting.promise, second]);
    assert.equal(didRead, false);
    if (cancels) {
      controller.abort();
      assert.equal(await second, undefined);
    }
    firstDone.resolve();
    await first;
    await second;
    assert.equal(didRead, !cancels);
    assert.ok(cache.bytes <= 50 * MiB);
  });
}

test('with restore off a direct clear preserves the legacy in-flight commit without an abort', async () => {
  const cache = decodedReels(realContext, 50 * MiB, false);
  const fetch = Promise.withResolvers();
  const flight = cache.open('music', 'beams', active, () => fetch.promise);
  cache.clear('music');
  const bank = await readBank(null, 'music', 'beams');
  fetch.resolve(bank);
  assert.equal(await flight, bank);
  assert.equal(cache.bytes, bank.bytes);
});
