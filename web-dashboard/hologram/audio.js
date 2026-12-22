import { openBank, decodedReels } from './landscape-samples.js';
import { score, scoreChange } from './score.js';
import { playCue } from './cues.js';
import { landscapeMix } from './landscape-audio.js';
import { thunderAge } from './worlds/eruption-clock.js';

export const scoreRelease=.46;
export const levels = Object.freeze({ music: .76, ambience: 1, sounds: .78 });
const channels = Object.keys(levels);

export function scoreLevel(kind,clock,live,detail) {
  const foreground=detail ? .68 : 1;
  if (!live || kind!=='ring') return foreground;
  const age=thunderAge(clock);
  return foreground*(age>.145 && age<.508 ? .55 : 1);
}

export function soundtrackOutput(context) {
  const input=context.createGain();
  input.gain.value=1;
  const mix=context.createDynamicsCompressor();
  mix.threshold.value=-5.5;
  mix.ratio.value=9;
  mix.knee.value=7;
  input.connect(mix);
  mix.connect(context.destination);
  return input;
}

function silence(track) {
  clearTimeout(track.retire);
  track.player?.stop();
  track.player = track.bank = track.tail = undefined;
  track.bus.disconnect();
}

export function soundscape({ ui, toggle }, active, invalidate = () => {}, open = openBank,
                           createContext = () => new AudioContext({ latencyHint: 'interactive' }), budget, restore = false) {
  let current, kind, scene, close=false, previous = { music:true, ambience:true, sounds:true };
  const waiting = new Map();
  const gestures = new Set();
  const finished = cancel => gestures.delete(cancel);

  function cancelGestures() {
    for (const cancel of gestures) cancel();
    gestures.clear();
    waiting.clear();
    const pending = current?.transition?.name;
    if (pending && !['on','chart','replay'].includes(pending)) current.transition = undefined;
  }

  function cancelCues(sounds) {
    cancelGestures();
    if (sounds?.swell) {
      sounds.swell();
      sounds.swell = undefined;
    }
  }

  function sync(settings) {
    ui.audioError.hidden = ui.audioStatus.hidden = true;
    ui.audioError.textContent = ui.audioStatus.textContent = '';
    for (const key of channels) ui[key].checked = !!settings?.[key];
    toggle('sound', Boolean(settings));
    invalidate();
  }

  function stop() {
    const session = current;
    current = null;
    scene = undefined;
    waiting.clear();
    gestures.clear();
    sync();
    if (!session) return;
    for (const job of session.jobs.values()) job.controller.abort();
    session.jobs.clear();
    session.recordings?.clear();
    for (const timer of Object.values(session.deadlines)) clearTimeout(timer);
    clearTimeout(session.timeout);
    const { context } = session;
    context.onstatechange = null;
    for (const track of session.tracks) silence(track);
    session.tracks.clear();
    if (context.state !== 'closed') context.close().catch(() => {});
  }

  function unavailable() {
    stop();
    ui.audioError.hidden = ui.audioStatus.hidden = false;
    ui.audioError.textContent = ui.audioStatus.textContent = 'Audio paused. Tap the speaker to retry.';
    ui.sound.title = ui.audioError.textContent;
    ui.sound.setAttribute('aria-label', 'Retry sound');
  }

  function enabled(key) {
    return previous[key] && !current?.failures.has(key);
  }

  function missing(session, key) {
    session.jobs.delete(key);
    session.failures.add(key);
    if (key === 'ambience') scene = session.latest = undefined;
    if (!channels.some(enabled)) return unavailable();
    route(session, key);
    if (key === 'ambience') focus(close);
    ui[key].checked = false;
    const names = { music: 'Music', sounds: 'Interactions', ambience: 'Environment' };
    const failed = Array.from(session.failures, name => names[name]).join(', ');
    ui.audioError.hidden = ui.audioStatus.hidden = false;
    ui.audioError.textContent = ui.audioStatus.textContent = failed + ' unavailable. Turn on again to retry.';
    invalidate();
  }

  function cue(name, direction = 1) {
    if (!current || !enabled('sounds') || !active()) return;
    const transition = name === 'chart' || name === 'replay';
    if (!current.sounds) {
      if (transition || name === 'on' || !current.transition || current.transition.name === 'on') current.transition = { name, direction, expires: performance.now() + (name === 'on' ? 1500 : 250) };
      return;
    }
    const { context, sounds } = current;
    if (!sounds || context.state !== 'running') return;
    const now = context.currentTime;
    if (!transition) {
      if (now < waiting.get(name)) return;
      waiting.set(name, now + (name === 'tap' ? .085 : .33));
    }
    try {
      if (transition) cancelCues(sounds);
      const cancel = playCue(context, sounds.bus, sounds.bank, name, now + .008, direction < 0 ? -1 : 1, kind ?? 'skyline', finished);
      if (!cancel) return;
      if (transition || name === 'on') sounds.swell = cancel;
      else gestures.add(cancel);
    } catch {
      unavailable();
    }
  }

  function retire(session, track, seconds, when = session.context.currentTime) {
    track.bus.gain.cancelScheduledValues(when);
    track.bus.gain.setTargetAtTime(0, when, seconds);
    clearTimeout(track.retire);
    track.retire = setTimeout(() => {
      if (session.tracks.delete(track)) silence(track);
    }, Math.max(0, when - session.context.currentTime) * 1000 + seconds * 9_000);
  }

  function audible(session, track) {
    const now = session.context.currentTime;
    if (!track || !track.tail || track.start <= now) return track;
    const tail = track.tail;
    session.tracks.delete(track);
    silence(track);
    clearTimeout(tail.retire);
    tail.bus.gain.cancelScheduledValues(track.start);
    return tail;
  }

  function musicLevel(session, place) {
    const field = session.ambience;
    const frame = session.latest;
    const audibleStorm = enabled('ambience') && field?.place === place && field.player
      && frame?.place === place && frame.live;
    return scoreLevel(place, frame?.clock ?? 0, audibleStorm, close);
  }

  function install(session, key, place, bank) {
    const { context, mix } = session;
    const now = context.currentTime;
    const old = audible(session, session[key]);
    if (old && old.place === place) {
      session[key] = old;
      return;
    }
    const bus = context.createGain();
    bus.gain.value = 0;
    bus.connect(mix);
    const track = session[key] = { bus, place, key, start: now };
    for (const retired of session.tracks) {
      if (retired.key === key && retired !== old && retired !== session.leaving) retire(session, retired, .014);
    }
    session.tracks.add(track);
    if (key === 'music') {
      track.start = scoreChange(old?.player, now);
      track.focus = musicLevel(session, place);
      track.player = score(context, bus, bank, place, track.start, session.positions.get(place) ?? 0);
      if (old) {
        session.positions.set(old.place, old.player.position(track.start));
        old.tail = undefined;
        track.tail = old;
      }
    } else if (key === 'ambience') {
      track.player = landscapeMix(context, bus, place, bank);
      playFrame(track, session.latest);
      focus(close);
    } else {
      track.bank = bank;
      const pending = session.transition;
      session.transition = undefined;
      if (pending?.expires >= performance.now()) cue(pending.name, pending.direction);
    }
    const crossing = old || (key === 'ambience' && session.leaving?.player);
    if (old) retire(session, old, scoreRelease, track.start);
    if (key === 'ambience') session.leaving = undefined;
    const level = levels[key] * (track.focus ?? 1);
    bus.gain.setTargetAtTime(level, track.start, crossing ? .133 : key === 'sounds' ? .004 : .046);
  }

  function route(session, key) {
    const track = session[key];
    const place = key === 'ambience' ? session.latest?.place : key === 'sounds' ? 'all' : kind;
    const requested = enabled(key) && place;
    const job = session.jobs.get(key);
    if (job) {
      if (requested && job.place === place) return;
      job.controller.abort();
      session.jobs.delete(key);
    }
    if (!requested) {
      session.recordings?.clear(key);
      if (key === 'sounds') session.transition = undefined;
      if (!track && !(key === 'ambience' && session.leaving)) return;
      if (key === 'ambience') session.leaving = undefined;
      if (key === 'sounds') cancelCues(track);
      const now = session.context.currentTime;
      if (key === 'music') {
        const live = audible(session, track);
        session.positions.set(live.place, live.player.position(now));
      }
      for (const other of session.tracks) if (other.key === key) retire(session, other, .008);
      session[key] = undefined;
      return;
    }
    if (track?.place === place) return;
    if (key === 'ambience' && track) {
      retire(session, track, .106);
      session.leaving = track;
      session.ambience = undefined;
    }
    if (track?.tail && track.start > session.context.currentTime) {
      session[key] = audible(session, track);
      if (session[key].place === place) return;
    }
    const request = { place, controller: new AbortController() };
    session.jobs.set(key, request);
    const { signal } = request.controller;
    const load = async () => {
      if (signal.aborted) return;
      try {
        const bank = await Promise.race([
          session.recordings?.open(key, place, signal, open) ?? open(session.context,key,place,signal),
          new Promise((_, reject) => {
            session.deadlines[key] = setTimeout(() => reject(new Error('Recording timed out')), 15_000);
          }),
        ]);
        if (signal.aborted || current !== session) return;
        if (!active()) return stop();
        session.jobs.delete(key);
        try {
          install(session, key, place, bank);
        } catch {
          unavailable();
        }
      } catch {
        if (!signal.aborted && current === session) {
          request.controller.abort();
          missing(session, key);
        }
      } finally {
        clearTimeout(session.deadlines[key]);
        delete session.deadlines[key];
      }
    };
    session.pendingReads[key] = session.pendingReads[key]?.then(load, load) ?? load();
  }

  function update(session) {
    if (!session.started) return;
    if (!active()) return stop();
    try {
      for (const key of channels) route(session, key);
      focus(close);
    } catch {
      unavailable();
    }
  }

  function place(next) {
    if (next === kind) return;
    kind = next;
    scene = undefined;
    if (current) {
      current.transition = undefined;
      cancelCues(current.sounds);
      if (!kind || !current.ambience) current.latest = undefined;
      update(current);
    }
  }

  function focus(closeup) {
    close=!!closeup;
    const track=current?.music;
    if (!track) return;
    const level=musicLevel(current,track.place);
    if (track.focus===level) return;
    track.bus.gain.setTargetAtTime(levels.music*level, Math.max(track.start, track.bus.context.currentTime), level<.6 ? .022 : .15);
    track.focus=level;
  }

  function playFrame(track,{clock,live,closeup,turn,pan,levels}) {
    track.player.frame(clock,live,Number(closeup),turn,pan,levels);
  }

  function frame(clock, live, closeup, turn, pan, levels, place=kind) {
    if (!kind) return;
    if (place !== kind && current?.ambience?.place !== place) return;
    const latest=scene??={};
    try {
      if (!place) return focus(closeup);
      latest.place=place;
      latest.clock=clock;
      latest.live=!!live;
      latest.closeup=closeup;
      latest.turn=turn;
      latest.pan=pan;
      latest.levels=levels;
      if (current && enabled('ambience')) current.latest=latest;
      focus(closeup);
      if (!current?.started || !enabled('ambience')) return;
      if (current.ambience?.place!==place || current.jobs.has('ambience')) route(current,'ambience');
      if (current.ambience?.place===place) playFrame(current.ambience,latest);
    } catch {
      unavailable();
    }
  }

  function pause(reset = false) {
    const last = scene ?? current?.latest;
    if (last) frame(last.clock, false, last.closeup, last.turn, last.pan, last.levels, last.place);
    if (reset) scene = undefined;
  }

  function listen(settings) {
    if (!active() || !channels.some(key => settings[key])) return stop();
    previous = settings;
    if (!settings.ambience) scene = undefined;
    if (current && !settings.sounds) current.transition=undefined;
    const acknowledge = settings.sounds && !current?.sounds;
    try {
      if (!current) {
        const context = createContext();
        const session = current = { context, recordings: budget ? decodedReels(context, budget, restore) : undefined, tracks: new Set(), jobs: new Map(), pendingReads: {}, deadlines: {}, positions: new Map(), failures: new Set() };
        session.mix = soundtrackOutput(context);
        context.onstatechange = () => {
          if (current === session && context.state !== 'running' && session.started) unavailable();
        };
      }
      const session = current;
      const { context } = session;
      if (!settings.ambience) session.latest = undefined;
      else if (scene) session.latest = scene;
      session.failures.clear();
      sync(settings);
      clearTimeout(session.timeout);
      const token = session.pending = {};
      const fresh = () => current === session && token === session.pending;
      const failed = () => { if (fresh()) unavailable(); };
      const ready = () => {
        if (!fresh()) return;
        clearTimeout(session.timeout);
        if (!active() || context.state !== 'running') return failed();
        session.started = true;
        update(session);
        const pending = session.transition;
        session.transition = undefined;
        if (pending && pending.expires >= performance.now()) session.transition = pending;
        else if (acknowledge) cue('on');
      };
      if (context.state === 'running') ready();
      else {
        session.timeout = setTimeout(failed, 2500);
        context.resume().then(ready, failed);
      }
    } catch {
      unavailable();
    }
  }

  for (const key of channels) {
    ui[key].onchange = () => listen(Object.fromEntries(channels.map(name => [name, ui[name].checked])));
  }
  ui.sound.onclick = () => current ? stop() : listen(previous);
  sync();
  return { cue, cancelGestures, place, frame, focus, pause, stop, pcm:()=>current?.recordings?.bytes ?? 0 };
}
