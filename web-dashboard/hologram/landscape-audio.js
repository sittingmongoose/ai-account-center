import { landscapeSpace } from './landscape-space.js';
import { worlds } from './landscape-worlds.js';

const { sin } = Math;
const clamp = x => Math.min(1, Math.max(0, x));

export function landscapeMix(context, destination, kind, bank) {
  const pressure = kind === 'ring' ? context.createGain() : null;
  if (pressure) {
    pressure.gain.value = 1;
    pressure.connect(destination);
  }
  const bed = landscapeAudio(context, pressure ?? destination, kind, bank);
  let level = 1;
  function frame(clock, live, closeup, turn, pan, levels) {
    const accent = bed.frame(clock, live, closeup, turn, pan, levels);
    if (pressure && accent !== undefined && accent !== level) {
      pressure.gain.setTargetAtTime(accent, context.currentTime, accent > level ? .009 : .028);
      level = accent;
    }
  }
  return {
    frame,
    stop() {
      bed.stop();
      pressure?.disconnect();
    },
  };
}

export function landscapeAudio(context, destination, kind, bank) {
  const space = Object.hasOwn(worlds, kind) ? landscapeSpace(context, destination, kind) : null;
  const voices = new Set();
  let stopped = false, now;

  function follow(param, start, response) {
    let target = Math.fround(start);
    return value => {
      const next = Math.fround(value);
      if (target === next) return;
      param.setTargetAtTime(value, now, response);
      target = next;
    };
  }

  function voice(name, pan, rate, loop, reflected = !loop) {
    const source = context.createBufferSource();
    const volume = context.createGain();
    const stereo = context.createStereoPanner();
    const clip = bank.clips.get(name);
    if (!clip || clip.loop !== loop) throw new Error('Missing landscape recording');
    source.loop = loop;
    source.playbackRate.value = rate;
    volume.gain.value = 0;
    stereo.pan.value = pan;
    source.connect(volume);
    if (reflected) volume.connect(space.input);
    volume.connect(stereo);
    stereo.connect(destination);
    function release() {
      source.onended = null;
      source.disconnect();
      volume.disconnect();
      stereo.disconnect();
      voices.delete(handle);
    }
    const position = follow(stereo.pan, pan, .034);
    const handle = { source, volume, release, position, clip };
    voices.add(handle);
    source.onended = release;
    if (loop) {
      const amplitude = follow(volume.gain, 0, .022);
      handle.set = (gain, location) => {
        amplitude(gain);
        if (location !== undefined) position(location);
      };
    }
    return handle;
  }

  function layer(name, pan, rate = 1) {
    return voice(name, pan, rate, true).set;
  }

  function focus(name, pan, rate = 1) {
    return voice(name, pan, rate, true, true).set;
  }

  function call(name, gain, pan, rate = 1, anchor, offset = 0) {
    const handle = voice(name, pan, rate, false);
    handle.anchor = anchor;
    const { source, volume } = handle;
    if (offset > 0) volume.gain.setTargetAtTime(gain, now, .003);
    else volume.gain.value = gain;
    if (!handle.clip.play(source, now, offset)) handle.release();
  }

  const advance = landscapeTimeline(kind, layer, call, focus, (live, near, seek, soundPan) => {
    now = context.currentTime;
    space.mix(now, live, near, seek);
    if (seek) {
      for (const { source, volume } of voices) {
        if (source.loop) continue;
        volume.gain.setTargetAtTime(0, now, .008);
        source.stop(now + .05);
      }
    }
    if (soundPan && live && !seek) {
      for (const { anchor, position } of voices) {
        if (anchor !== undefined && Number.isFinite(soundPan[anchor])) position(soundPan[anchor]);
      }
    }
  });
  const start = context.currentTime + .005;
  let offset = 0;
  for (const { source, clip } of voices) {
    clip.play(source, start, offset);
    offset += 1.347;
  }

  function frame(...args) {
    if (!stopped) return advance(...args);
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    space?.stop();
    for (const { source, release } of voices) {
      source.stop();
      release();
    }
  }

  frame(0, false);
  return { frame, stop };
}

export function landscapeTimeline(kind, layer, call, focus, prepare) {
  let last, moving, daylight;
  let cosine = 1, sine = 0;
  const locate = (x, z) => Math.max(-1, Math.min(1, cosine * x + sine * z));
  const update = Object.hasOwn(worlds, kind) ? worlds[kind](layer, call, locate, focus) : null;
  return function frame(seconds, live, closeup = 0, turn = 0, soundPan, levels) {
    if (!update || !Number.isFinite(seconds)) return;
    const elapsed = seconds - last;
    const light = kind === 'heat' && Number.isFinite(levels?.[0]) ? levels[0] : daylight;
    if (moving === live && (!live ? daylight === light : elapsed >= 0 && elapsed < 1 / 36)) return;
    daylight = light;
    const angle = live && Number.isFinite(turn) ? turn : 0;
    cosine = Math.cos(angle);
    sine = sin(angle);
    const seek = moving && (!live || elapsed < 0 || elapsed >= .25);
    const near = clamp(closeup || 0);
    prepare(live, near, seek, soundPan);
    const from = moving && live && elapsed > 0 && elapsed < .25 ? last : seconds;
    const accent = update(seconds, live ? 1 : 0, near, from, soundPan, levels);
    last = seconds;
    moving = live;
    return accent;
  };
}
