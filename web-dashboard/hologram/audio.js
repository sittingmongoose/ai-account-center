import { barSeconds, scoreBar } from './score.js';
import { playCue } from './cues.js';
import { landscapeAudio } from './landscape-audio.js';

export const levels = Object.freeze({ music: 1.08, ambience: .46, sounds: .39 });
const channels = Object.keys(levels);

function silence(track) {
  clearTimeout(track.retire);
  track.player?.stop();
  track.bus.disconnect();
}

function fade(bus, value, seconds) {
  bus.gain.setTargetAtTime(value, bus.context.currentTime, seconds);
}

export function soundscape({ ui, toggle }, active, invalidate = () => {}) {
  let current, kind, previous = { music:true, ambience:true, sounds:true };
  const waiting = new Map();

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
    if (!current?.sounds || !active()) return;
    const { context, sounds } = current;
    if (context.state !== 'running') return;
    const now = context.currentTime;
    const transition = name === 'chart' || name === 'replay';
    if (!transition) {
      if (now < waiting.get(name)) return;
      waiting.set(name, now + (name === 'tap' ? .085 : .33));
    }
    try {
      if (transition) sounds.swell?.();
      const cancel = playCue(context, sounds.bus, name, now + .008, direction < 0 ? -1 : 1, kind);
      if (transition) sounds.swell = cancel;
    } catch {
      unavailable();
    }
  }

  function schedule(session) {
    clearTimeout(session.timer);
    if (session !== current || !session.music || !active()) return;
    try {
      const now = session.context.currentTime;
      if (session.next < now + .65) {
        const when = Math.max(session.next, now + .024);
        scoreBar(session.context, session.music.bus, when, session.index++, kind);
        session.next = when + barSeconds;
      }
      session.timer = setTimeout(() => schedule(session), Math.max(80, (session.next - now - .5) * 1000));
    } catch {
      unavailable();
    }
  }

  function route(session, key, changePlace) {
    const track = session[key];
    const level = levels[key];
    const enabled = previous[key] && (kind || key === 'sounds');
    if (track) {
      if (enabled && (!changePlace || key === 'sounds')) return;
      const seconds = enabled ? .136 : .008;
      fade(track.bus, 0, seconds);
      session[key] = null;
      if (key === 'sounds') {
        track.swell?.();
        waiting.clear();
      }
      track.retire = setTimeout(() => {
        if (session.tracks.delete(track)) silence(track);
      }, seconds * 9000);
    }
    if (!enabled) return;
    const { context, mix } = session;
    const bus = context.createGain();
    bus.gain.value = 0;
    bus.connect(mix);
    const fresh = session[key] = { bus };
    session.tracks.add(fresh);
    if (key === 'music') session.index = session.next = 0;
    if (key === 'ambience') fresh.player = landscapeAudio(context, bus, kind);
    fade(bus, level, changePlace ? .124 : key === 'sounds' ? .008 : .042);
  }

  function update(session, changePlace) {
    if (!session.started) return;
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
    if (current) update(current, true);
  }

  function frame(clock, live, closeup) {
    if (!current?.ambience) return;
    try {
      current.ambience.player.frame(clock, !!live, Number(closeup));
    } catch {
      unavailable();
    }
  }

  function listen(settings) {
    if (!active() || !channels.some(key => settings[key])) return stop();
    previous = settings;
    const acknowledge = settings.sounds && !current?.sounds;
    try {
      if (!current) {
        const context = new AudioContext({ latencyHint: 'interactive' });
        const session = current = { context, index: 0, next: 0, tracks: new Set() };
        const mix = session.mix = context.createDynamicsCompressor();
        mix.threshold.value = -7;
        mix.ratio.value = 8;
        mix.knee.value = 5;
        mix.connect(context.destination);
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
        if (acknowledge) cue('on');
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
  return { cue, place, frame, stop };
}
