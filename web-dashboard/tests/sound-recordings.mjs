import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { basename } from 'node:path';
import assert from 'node:assert/strict';
import { recordingBank } from '../hologram/landscape-samples.js';
import { reels } from '../hologram/recordings.js';

export function packed(reel) {
  const file = basename(reel.url);
  const bytes = readFileSync(new URL('../hologram/recordings/' + file, import.meta.url));
  assert.equal(bytes.byteLength, reel.bytes);
  assert.equal(reel.url, '/pkg/' + createHash('sha256').update(bytes).digest('hex').slice(0, 12) + '/' + file);
  return bytes;
}

export function decodePCM(reel, input) {
  const args = ['-v','error','-nostdin','-threads','1','-i','-','-f','f32le','-threads','1','-'];
  const raw = execFileSync('ffmpeg',args,{ input, maxBuffer: 64 * 1024 * 1024 });
  const interleaved = new Float32Array(raw.buffer, raw.byteOffset, raw.byteLength/4);
  const length = interleaved.length / reel.channels;
  const channels = [];
  assert.ok(length >= reel.frames && length < reel.frames + 1152);
  for (let side = 0; side < reel.channels; side++) {
    const data = new Float32Array(reel.frames);
    for (let i = 0; i < data.length; i++) data[i] = interleaved[i*reel.channels+side];
    channels.push(data);
  }
  return {
    getChannelData(i) { return channels[i]; },
    numberOfChannels: reel.channels, sampleRate: 44100, length: reel.frames,
    duration: reel.frames / 44100,
  };
}

export function decode(reel) {
  const recording = decodePCM(reel, packed(reel));
  const bank = recordingBank(reel, recording);
  const clips = new Map();
  for (const [name, [offset, size, loop]] of Object.entries(reel.clips)) {
    const clip = bank.clips.get(name);
    assert.equal(clip.loop,loop);
    assert.equal(clip.start,offset/44100);
    assert.equal(clip.duration,size/44100);
    clips.set(name, {
      name, loop, duration: clip.duration, sampleRate: 44100, length: size,
      getChannelData(index) { return recording.getChannelData(index).subarray(offset,offset+size); },
      numberOfChannels: reel.channels,
    });
  }
  return { recording, bank, clips };
}

const cache = new WeakMap();
export function acousticStage(context,kind) {
  if (!cache.has(context)) cache.set(context, new Map());
  const used = cache.get(context);
  if (!used.has(kind)) used.set(kind,decode(reels.ambience[kind]));
  return used.get(kind);
}

export function landscapeSample(context,name) {
  for (const stage of cache.get(context)?.values() ?? []) {
    const voice=stage.clips.get(name);
    if (voice) return voice;
  }
  throw new Error('Unscheduled sample '+name);
}

export function identify(context,source,offset) {
  for (const {recording,bank,clips} of cache.get(context).values()) {
    if (source.buffer!==recording) continue;
    for (const [name,clip] of bank.clips) {
      if (offset >= clip.start && offset < clip.start+clip.duration) {
        if (clip.loop) {
          assert.equal(source.loopStart,clip.start);
          assert.equal(source.loopEnd,clip.start+clip.duration);
        }
        source.reel = source.buffer;
        source.buffer = clips.get(name);
        return offset - clip.start;
      }
    }
  }
  throw new Error('Playback outside a recording');
}
