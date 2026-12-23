import { levels, scoreLevel, scoreRelease } from '../../web-dashboard/hologram/audio.js';
import { scoreChange } from '../../web-dashboard/hologram/score.js';
import { cuePattern } from '../../web-dashboard/hologram/cues.js';
import { landscapeTimeline } from '../../web-dashboard/hologram/landscape-audio.js';
import { reflectionPaths } from '../../web-dashboard/hologram/landscape-space.js';
import { reels } from '../../web-dashboard/hologram/recordings.js';

const rate = 44100;
const library = [reels.sounds, ...Object.values(reels.ambience), ...Object.values(reels.music)];
const begin = 1, fade = 2, play = 3, move = 4, cancel = 5, room = 6, sweep = 7, remove = 8, mute = 9;
const effects = 0, field = 1, music = 2;
const impact = 0, gesture = 1, swell = 2, all = 3;
const stride = 16;

export function director() {
  let now, loaded, cursor, submitted, serial = 0;
  let place, replay, frame, close, taps, weather, song, pending;
  let mix = {}, scoreRequest, fieldRequest;
  const positions = new Map(), waiting = new Map();
  const data = new Float64Array(1 + 128 * stride);
  const request = reel => {
    const bit = 1 << library.indexOf(reel);
    data[0] |= bit;
    return !!(loaded & bit);
  };
  function command(...values) {
    if (cursor + stride > data.length || values.length > stride) throw Error('Excess audio commands');
    data.fill(0, cursor, cursor + stride);
    data.set(values, cursor);
    cursor += stride;
  }
  function voice(bus, name, at, offset, speed, gain, pan, wet, group, attack = 0, trigger = submitted) {
    const [first, frames, loop] = bus.reel.clips[name];
    const id = ++serial;
    command(play, bus.id, id, library.indexOf(bus.reel), first, frames, Number(loop),
      at, offset % (frames / rate), speed, gain, pan, Number(wet), group, attack, trigger);
    return id;
  }
  function fadeOut(bus, seconds, at = now) {
    if (bus) command(fade, bus.id, at, 0, seconds, 1);
  }
  function level(kind) {
    const moving = mix.ambience && weather?.kind === kind && frame?.kind === kind && frame.live;
    return levels.music * scoreLevel(kind, frame?.clock ?? 0, moving, close);
  }
  function focus() {
    if (!song) return;
    const gain = level(song.kind);
    if (gain !== song.gain) {
      command(fade, song.id, Math.max(song.start, now), gain, gain < .6 * levels.music ? .022 : .15, 0);
      song.gain = gain;
    }
  }
  function position(track, time) {
    const elapsed = track.offset + Math.max(0, time - track.start);
    const phase = elapsed % track.duration;
    return track.duration - phase <= Number.EPSILON * 2 * elapsed ? 0 : phase;
  }
  function routeSong() {
    const target = mix.music && place;
    if (song?.tail) {
      if (now >= song.start) song.tail = null;
      else if (target !== song.kind) {
        command(remove, song.id);
        song = song.tail;
        command(fade, song.id, now, song.gain, .014, 0);
      }
    }
    if (!target) {
      scoreRequest = null;
      if (song) positions.set(song.kind, position(song, now));
      fadeOut(song, .008);
      song = null;
      return;
    }
    const reel = reels.music[target];
    const ready = request(reel);
    if (song?.kind === target) {
      scoreRequest = null;
      return;
    }
    if (scoreRequest?.kind !== target) scoreRequest = { kind: target, trigger: submitted };
    if (!ready) return;
    const start = scoreChange(song, now);
    const offset = positions.get(target) ?? 0;
    const duration = reel.clips[target][1] / rate;
    if (song) {
      positions.set(song.kind, position(song, start));
      fadeOut(song, scoreRelease, start);
    }
    song = { id: ++serial, kind: target, reel, start, offset, duration, meter: reel.meter,
      tempi: reel.tempi, tail: song, gain: level(target) };
    command(begin, song.id, music, start, song.gain, song.tail ? .133 : .046);
    voice(song, target, start, offset, 1, 1, 0, false, impact, 0, scoreRequest.trigger);
    scoreRequest = null;
  }
  function ambience(kind, reel, crossing, trigger) {
    const bus = { id: ++serial, kind, reel };
    const paths = reflectionPaths[kind];
    const reach = Math.max(paths[0], paths[1]) / 343;
    command(begin, bus.id, field, now, levels.ambience, crossing ? .133 : .046, ...paths);
    let offset = 0, resume = 0, pressure = 1, wet = 0;
    const anchors = new Map();
    function layer(name, pan, speed = 1, reflected = false) {
      const id = voice(bus, name, now + .005, offset, speed, 0, pan, reflected, impact, 0, trigger);
      offset += 1.347;
      let level = 0;
      return (gain, position = pan) => {
        if (gain !== level || position !== pan) command(move, bus.id, id, gain, position);
        level = gain;
        pan = position;
      };
    }
    function call(name, gain, pan, speed = 1, anchor, seek = 0) {
      const length = reel.clips[name][1] / rate;
      if (seek >= length) return;
      const id = voice(bus, name, now, seek, speed, gain, pan, true, impact, seek ? .003 : 0);
      if (anchor !== undefined) anchors.set(id, { anchor, gain, until: now + (length - seek) / speed });
    }
    function prepare(live, near, seek, pan) {
      if (seek) {
        command(cancel, bus.id, impact, .008, .05);
        anchors.clear();
        resume = now + reach;
      }
      for (const [id, event] of anchors) {
        if (now >= event.until) anchors.delete(id);
        else if (live && Number.isFinite(pan?.[event.anchor])) command(move, bus.id, id, event.gain, pan[event.anchor]);
      }
      const target = live && now >= resume ? 1 - .49 * near : 0;
      if (target !== wet) command(room, bus.id, wet = target, pressure);
    }
    const advance = landscapeTimeline(kind, layer, call, (name, pan, speed) => layer(name, pan, speed, true), prepare);
    advance(0, false);
    bus.frame = f => {
      const next = advance(f.clock, f.live, Number(f.close), f.turn, f.pan, f.levels);
      if (next !== undefined && next !== pressure) command(room, bus.id, wet, pressure = next);
    };
    return bus;
  }
  let departing = false;
  function routeField() {
    if (!mix.ambience || !frame) {
      fieldRequest = null;
      fadeOut(weather, .008);
      weather = null;
      departing = false;
      return;
    }
    const kind = frame.kind;
    if (weather && weather.kind !== kind) {
      fadeOut(weather, .106);
      weather = null;
      departing = true;
    }
    const reel = reels.ambience[kind];
    if (!weather && fieldRequest?.kind !== kind) fieldRequest = { kind, trigger: submitted };
    if (request(reel) && !weather) {
      weather = ambience(kind, reel, departing, fieldRequest.trigger);
      fieldRequest = null;
      departing = false;
      weather.frame(frame);
    }
  }
  function clearCues(includeSwell) {
    waiting.clear();
    if (includeSwell || !['on', 'chart', 'replay'].includes(pending?.name)) pending = null;
    if (taps) command(cancel, taps.id, includeSwell ? all : gesture, .00125, .008);
  }
  function cue(name, direction = 1, trigger = submitted) {
    if (!mix.sounds || !place) return;
    const pattern = cuePattern(place, name);
    if (!pattern) return;
    const transition = name === 'chart' || name === 'replay';
    if (!taps) {
      if (transition || !pending || pending.name === 'on') pending = { name, direction, trigger, expires: now + (name === 'on' ? 1.5 : .25) };
      return;
    }
    if (transition) clearCues(true);
    else {
      if (now < waiting.get(name)) return;
      waiting.set(name, now + (name === 'tap' ? .085 : .33));
    }
    function strike(side, delay) {
      const id = voice(taps, place + '-' + name, now + .008 + delay, 0, 1, pattern.gain,
        side * pattern.path[0], false, transition || name === 'on' ? swell : gesture, 0, trigger);
      command(sweep, taps.id, id, pattern.path.length, ...pattern.path.map(x => x * side));
    }
    const sign = direction < 0 ? -1 : 1;
    strike(sign, 0);
    if (pattern.pair) strike(-sign, .017);
  }
  function routeTaps() {
    if (!mix.sounds) {
      clearCues(true);
      fadeOut(taps, .008);
      taps = null;
      return;
    }
    if (request(reels.sounds) && !taps) {
      taps = { id: ++serial, reel: reels.sounds };
      command(begin, taps.id, effects, now, levels.sounds, .004);
      const next = pending;
      pending = null;
      if (next?.expires >= now) cue(next.name, next.direction, next.trigger);
    }
  }
  function send(event, time, ready, hostTime = 0) {
    submitted = hostTime;
    cursor = 1;
    data[0] = 0;
    now = time;
    loaded = ready;
    if (event.place && Object.hasOwn(reels.music, event.place)) {
      if (place !== event.place || replay !== event.replay) {
        if (weather && frame) {
          frame = { ...frame, live: false };
          weather.frame(frame);
        }
        if (place !== event.place) clearCues(true);
        if (!weather) frame = undefined;
      }
      place = event.place;
      replay = event.replay;
      close = !!event.inspect;
    }
    if (event.mix) {
      const acknowledge = !mix.sounds && event.mix.sounds;
      if (mix.sounds && !event.mix.sounds) command(mute, effects);
      if (mix.music && !event.mix.music) command(mute, music);
      if (mix.ambience && !event.mix.ambience) command(mute, field);
      mix = event.mix;
      if (!mix.ambience) frame = undefined;
      if (acknowledge) cue('on');
    }
    if (event.focus !== undefined) close = !!event.focus;
    const kind = event.soundKind ?? place;
    const incoming = Number.isFinite(event.audioClock) && mix.ambience && place && (kind === place || kind === weather?.kind);
    if (incoming) {
      close = !!event.inspect;
      frame = { kind, clock: Number.isFinite(event.soundTime) ? event.soundTime : event.audioClock,
        live: !!event.playing, close, turn: event.turn, pan: event.soundPan, levels: event.soundLevels };
    }
    routeTaps();
    routeSong();
    const previous = weather;
    routeField();
    if (incoming && weather && weather === previous) weather.frame(frame);
    focus();
    if (event.cancelGestures) clearCues(false);
    if (event.cue) cue(event.cue, event.direction);
    return data.subarray(0, cursor);
  }
  return { send, manifest: JSON.stringify(library.map(({ url, bytes, frames, channels, clips, loopPadding }) =>
    ({ url, bytes, frames, channels, padding: loopPadding ?? 0, clips: Object.values(clips).map(([f, n, loop]) => [f, n, +loop]) }))) };
}

globalThis.duoSound = director();
