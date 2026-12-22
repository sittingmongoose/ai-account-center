import { reels } from './recordings.js';

const rate = 44100;

export function landscapeDuration(name) {
  for (const field of Object.values(reels.ambience)) {
    const clip = field.clips[name];
    if (clip) return clip[1] / rate;
  }
  return 0;
}

async function checked(response, reel) {
  if (!response?.ok || response.redirected) throw new Error('Missing recording');
  const bytes = await response.arrayBuffer();
  if (bytes.byteLength !== reel.bytes) throw new Error('Incomplete recording');
  if (globalThis.crypto?.subtle) {
    const hash = await crypto.subtle.digest('SHA-256', bytes);
    const id = Array.from(new Uint8Array(hash, 0, 6), n => n.toString(16).padStart(2, '0')).join('');
    if (!reel.url.startsWith('/pkg/' + id + '/')) throw new Error('Wrong recording');
  }
  return bytes;
}

async function recording(reel, signal) {
  try {
    const response = await fetch(reel.url, { mode: 'same-origin', signal });
    return await checked(response, reel);
  } catch (error) {
    if (signal.aborted || !('caches' in globalThis)) throw error;
    for (const name of await caches.keys()) {
      if (signal.aborted) throw error;
      if (!name.startsWith('aac-shell-')) continue;
      try {
        const saved = await (await caches.open(name)).match(reel.url);
        if (saved) return await checked(saved, reel);
      } catch {
        continue;
      }
    }
    throw error;
  }
}

function closeSeam(buffer, offset, frames, padding) {
  const n = Math.round(buffer.sampleRate * .012);
  if (offset < n || frames < n || !n) throw new Error('Invalid recording cue');
  for (let channel = 0; channel < buffer.numberOfChannels; channel++) {
    const data = buffer.getChannelData(channel);
    const end = offset + frames;
    for (let i = 0; i < n; i++) {
      const x = i / n;
      const w = x * x * (3 - 2 * x);
      data[end - n + i] += w * (data[offset - n + i] - data[end - n + i]);
    }
    const bridge = Math.min(12, n);
    const correction = (data[offset] - data[end - 1]) * .5;
    for (let i = 0; i < bridge; i++) {
      const x = 1 - i / bridge;
      const step = x * x * (3 - 2 * x) * correction;
      data[end - 1 - i] += step;
      data[offset + i] -= step;
    }
    if (padding) data.copyWithin(end, offset, offset + Math.min(padding, bridge));
  }
}

export function recordingBank(reel, buffer) {
  const extra = buffer.duration - reel.frames / rate;
  if (!Number.isFinite(extra) || extra < -.003 || extra > .08 || buffer.numberOfChannels !== reel.channels) {
    throw new Error('Incorrect recording format');
  }
  const delay = extra > .022 ? 1105 / rate : 0;
  const padding = Math.round((reel.loopPadding ?? 0) / rate * buffer.sampleRate);
  const clips = new Map();
  for (const [name, [first, length, loop]] of Object.entries(reel.clips)) {
    const offset = Math.round((first / rate + delay) * buffer.sampleRate);
    const frames = Math.round(length / rate * buffer.sampleRate);
    if (offset < 0 || frames < 1 || offset + frames > buffer.length) throw new Error('Invalid recording cue');
    if (loop) {
      if (padding < 0 || offset < padding || offset + frames + padding > buffer.length) throw new Error('Invalid loop padding');
      closeSeam(buffer, offset, frames, padding);
    }
    const start = offset / buffer.sampleRate;
    const duration = frames / buffer.sampleRate;
    clips.set(name, {
      start, duration, loop,
      play(source, when, seek = 0) {
        source.buffer = buffer;
        if (loop) {
          source.loop = true;
          source.loopStart = start;
          source.loopEnd = start + duration;
          source.start(when, start + (seek % duration));
        } else if (seek < duration) {
          source.start(when, start + seek, duration - seek);
        } else {
          return false;
        }
        return true;
      },
    });
  }
  return { bytes: buffer.length * buffer.numberOfChannels * Float32Array.BYTES_PER_ELEMENT, clips, meter: reel.meter, tempi: reel.tempi, title: reel.title };
}

function source(channel,kind) {
  return channel === 'sounds' ? reels.sounds : reels[channel][kind];
}

export async function openBank(context, channel, kind, signal, read = recording, admit) {
  const reel = source(channel,kind);
  const bytes = await read(reel, signal);
  if (signal.aborted) return;
  if (admit) {
    const admission = admit();
    if (admission !== true && !(await admission)) return;
    if (signal.aborted) return;
  }
  const buffer = await context.decodeAudioData(bytes);
  if (!signal.aborted) return recordingBank(reel, buffer);
}

const pcmLimit = 180 * 1024 * 1024;

export function decodedReels(context, limit = pcmLimit, cacheBeforeDecode = true) {
  const recent = new Map();
  const loading = new Set();
  const waiting = new Set();
  let held = 0, pending = 0;

  function drop(reel) {
    const entry = recent.get(reel);
    if (!entry) return;
    held -= entry.bank.bytes;
    recent.delete(reel);
  }

  function reserve(size, budget = limit) {
    for (const reel of recent.keys()) {
      if (held + pending + size <= budget) break;
      drop(reel);
    }
  }

  function admit(job, size, signal) {
    if (job.cleared || signal.aborted) return false;
    if (size + pending <= limit || pending === 0) {
      reserve(size, size > limit ? pcmLimit : limit);
      pending += size;
      job.reserved = size;
      return true;
    }
  }

  function waitForDecode(job, size, signal) {
    const admitted = admit(job, size, signal);
    if (admitted !== undefined) return admitted;
    return new Promise(resolve => {
      const check = () => {
        const admission = admit(job, size, signal);
        if (admission === undefined) return;
        waiting.delete(check);
        signal.removeEventListener('abort', check);
        resolve(admission);
      };
      waiting.add(check);
      signal.addEventListener('abort', check, { once: true });
    });
  }

  return {
    get bytes() { return held; },
    clear(channel) {
      for (const [reel, entry] of recent) {
        if (!channel || entry.channel === channel) drop(reel);
      }
      for (const job of loading) {
        if (!channel || job.channel === channel) job.cleared = true;
      }
      for (const check of waiting) check();
    },
    async open(channel, kind, signal, read) {
      if (signal.aborted) return;
      const reel = source(channel,kind);
      const hit = recent.get(reel);
      if (hit) {
        recent.delete(reel);
        recent.set(reel,hit);
        return hit.bank;
      }
      const frames = Math.ceil((reel.frames / rate + .08) * (context.sampleRate ?? rate));
      const size = frames * reel.channels * Float32Array.BYTES_PER_ELEMENT;
      const job = { channel, reserved: 0, cleared: false };
      if (cacheBeforeDecode) {
        loading.add(job);
      } else {
        reserve(size);
        pending += size;
        job.reserved = size;
      }
      try {
        const bank = cacheBeforeDecode
          ? await read(context, channel, kind, signal, undefined, () => waitForDecode(job, size, signal))
          : await read(context, channel, kind, signal);
        pending -= job.reserved;
        job.reserved = 0;
        if (signal.aborted || job.cleared || !bank) return;
        if (bank.bytes > 0 && bank.bytes + pending <= limit) {
          drop(reel);
          reserve(bank.bytes);
          recent.set(reel,{ channel, bank });
          held += bank.bytes;
        }
        return bank;
      } finally {
        pending -= job.reserved;
        loading.delete(job);
        for (const check of waiting) check();
      }
    },
  };
}
