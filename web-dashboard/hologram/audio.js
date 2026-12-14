import { scoreSpace } from './score-space.js';
import { barSeconds, prepareOpening, scoreBar, scoreClock, scorePosition } from './score.js';
import { playCue } from './cues.js';
import { landscapeMix } from './landscape-audio.js';
import { thunderAge } from './worlds/eruption-clock.js';

export const scoreRelease=.34;
export const levels = Object.freeze({ music: 1.08, ambience: .625, sounds: .416 });
const channels = Object.keys(levels);

export function scoreLevel(kind,clock,live,detail) {
  const foreground=detail ? .68 : 1;
  if (!live || kind!=='ring') return foreground;
  const age=thunderAge(clock);
  return foreground*(age>.145 && age<.508 ? .55 : 1);
}

export function soundtrackOutput(context) {
  const input=context.createGain();
  input.gain.value=1.65;
  const mix=context.createDynamicsCompressor();
  mix.threshold.value=-11.5;
  mix.ratio.value=9;
  mix.knee.value=7;
  input.connect(mix);
  mix.connect(context.destination);
  return input;
}

function silence(track) {
  clearTimeout(track.preparation);
  clearTimeout(track.retire);
  track.player?.stop();
  track.bus.disconnect();
}

function fade(bus, value, seconds) {
  bus.gain.setTargetAtTime(value, bus.context.currentTime, seconds);
}

export function soundscape({ ui, toggle }, active, invalidate = () => {}, neighbors = () => []) {
  let current, kind, close=false, previous = { music:true, ambience:true, sounds:true };
  const waiting = new Map();
  const gestures = new Set();
  const finished = cancel => gestures.delete(cancel);

  function cancelGestures() {
    for (const cancel of gestures) cancel();
    waiting.clear();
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
    waiting.clear();
    gestures.clear();
    sync();
    if (!session) return;
    clearTimeout(session.timer);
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

  function cue(name, direction = 1) {
    if (!current || !previous.sounds || !active()) return;
    const transition = name === 'chart' || name === 'replay';
    if (!current.started) {
      if (transition) current.transition = { name, direction, expires: performance.now() + 250 };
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
      const cancel = playCue(context, sounds.bus, name, now + .008, direction < 0 ? -1 : 1, kind, finished);
      if (transition || name === 'on') sounds.swell = cancel;
      else gestures.add(cancel);
    } catch {
      unavailable();
    }
  }

  function schedule(session) {
    clearTimeout(session.timer);
    if (session !== current || !session.music || !active()) return;
    try {
      const { context, music } = session;
      const now = context.currentTime;
      const ready = now + .024;
      if (music.next < now + .65) {
        music.clock ??= scoreClock(music.tail?.clock ?? session.clock, music.place, ready);
        session.clock = music.clock;
        const { origin } = music.clock;
        const { index, when, elapsed } = scorePosition(origin, Math.max(music.next, ready), music.place);
        music.previous = music.cancel;
        music.cancel = scoreBar(context, music.player.input, when, index, music.place, elapsed, music.from);
        if (music.startsAt === undefined) {
          music.startsAt = when;
          if (music.tail) retire(session, music.tail, scoreRelease, when);
        } else music.tail = undefined;
        music.from = undefined;
        music.next = origin + (index + 1) * barSeconds(music.place);
        prepareMusic(session, music, index);
      }
      session.timer = setTimeout(() => schedule(session), Math.max(80, (music.next - now - .5) * 1000));
    } catch {
      unavailable();
    }
  }

  function prepareMusic(session, track, index) {
    clearTimeout(track.preparation);
    function* openings() {
      const nearby = new Set(neighbors());
      for (const bar of [index, index + 1]) for (const next of nearby) {
        if (next && next !== kind) yield* prepareOpening(session.context, next, bar);
      }
    }
    const pieces = openings();
    function prepare() {
      if (session !== current || session.music !== track || !active() || session.context.state !== 'running') return;
      try {
        if (!pieces.next().done) track.preparation = setTimeout(prepare, 44);
      } catch {
        clearTimeout(track.preparation);
      }
    }
    track.preparation = setTimeout(prepare, 280);
  }

  function retire(session, track, seconds, when=session.context.currentTime) {
    track.bus.gain.setTargetAtTime(0, when, seconds);
    track.retire = setTimeout(() => {
      if (session.tracks.delete(track)) silence(track);
    }, Math.max(0,when-session.context.currentTime)*1000+seconds*9000);
  }

  function route(session, key, changePlace) {
    let track = session[key];
    const level = levels[key];
    const place = key === 'ambience' ? session.latest?.place : kind;
    const enabled = previous[key] && (place || key === 'sounds');
    if (track) {
      if (enabled && (key === 'sounds' || track.place === place)) return;
      clearTimeout(track.preparation);
      if (key === 'music') {
        const now = session.context.currentTime;
        track.previous?.(now);
        track.cancel?.(now);
        if (track.startsAt > now) {
          const pending = track;
          track = pending.tail;
          session.tracks.delete(pending);
          silence(pending);
          if (track) {
            clearTimeout(track.retire);
            track.bus.gain.cancelScheduledValues(pending.startsAt);
          }
        }
        if (track) track.tail = undefined;
      }
      if (!enabled) {
        for (const other of session.tracks) {
          if (other!==track && other.key===key) fade(other.bus,0,.008);
        }
      }
      if (track && (!enabled || key!=='music')) retire(session,track,enabled ? .136 : .008);
      session[key] = null;
      if (key === 'sounds') cancelCues(track);
    }
    if (!enabled) return;
    const { context, mix } = session;
    const bus = context.createGain();
    bus.gain.value = 0;
    bus.connect(mix);
    const fresh = session[key] = { bus, place, key };
    session.tracks.add(fresh);
    if (key === 'music') {
      fresh.tail = track;
      fresh.from = track?.place;
      fresh.next = 0;
      fresh.focus = scoreLevel(kind,session.latest?.clock ?? 0,previous.ambience && session.latest?.live,close);
      fresh.player = scoreSpace(context, bus, kind);
    }
    if (key === 'ambience') {
      fresh.player = landscapeMix(context, bus, place);
      playFrame(fresh,session.latest);
    }
    fade(bus, level*(fresh.focus ?? 1), changePlace ? .124 : key === 'sounds' ? .008 : .042);
  }

  function update(session, changePlace) {
    if (!session.started) return;
    if (!active()) return stop();
    try {
      for (const key of channels) route(session, key, changePlace);
      schedule(session);
    } catch {
      unavailable();
    }
  }

  function place(next) {
    if (next === kind) return;
    kind = next;
    if (current) {
      current.transition = undefined;
      cancelCues(current.sounds);
      if (!kind) current.latest=undefined;
      update(current, true);
    }
  }

  function focus(closeup, clock=0, live=false) {
    close=!!closeup;
    const track=current?.music;
    if (!track) return;
    const level=scoreLevel(kind,clock,live,close);
    if (track.focus===level) return;
    fade(track.bus,levels.music*level,level<.6 ? .022 : .15);
    track.focus=level;
  }

  function playFrame(track,{clock,live,closeup,turn,pan,levels}) {
    track.player.frame(clock,live,Number(closeup),turn,pan,levels);
  }

  function frame(clock, live, closeup, turn, pan, levels, place=kind) {
    if (!current) return;
    try {
      focus(closeup,clock,live && previous.ambience && place===kind);
      if (!previous.ambience || !kind || !place) return;
      const latest=current.latest??={};
      latest.place=place;
      latest.clock=clock;
      latest.live=!!live;
      latest.closeup=closeup;
      latest.turn=turn;
      latest.pan=pan;
      latest.levels=levels;
      if (!current.started) return;
      if (current.ambience?.place!==place) route(current,'ambience',true);
      else playFrame(current.ambience,latest);
    } catch {
      unavailable();
    }
  }

  function pause() {
    const last=current?.latest;
    if(last) frame(last.clock,false,last.closeup,last.turn,last.pan,last.levels,last.place);
  }

  function listen(settings) {
    if (!active() || !channels.some(key => settings[key])) return stop();
    previous = settings;
    if (current && !settings.ambience) current.latest=undefined;
    if (current && !settings.sounds) current.transition=undefined;
    const acknowledge = settings.sounds && !current?.sounds;
    try {
      if (!current) {
        const context = new AudioContext({ latencyHint: 'interactive' });
        const session = current = { context, tracks: new Set() };
        session.mix = soundtrackOutput(context);
        context.onstatechange = () => {
          if (current === session && context.state !== 'running' && session.started) unavailable();
        };
      }
      const session = current;
      const { context } = session;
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
        update(session, false);
        const pending = session.transition;
        session.transition = undefined;
        if (pending && pending.expires >= performance.now()) cue(pending.name, pending.direction);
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
  return { cue, cancelGestures, place, frame, focus, pause, stop };
}
