import { fixture, enter, settled, field, click, wake, openPage, onPage, openChart, nextRow, nextReading, press } from './hologram.check.mjs';
import { installBridge, waitPlan } from './hologram-native.check.mjs';
import { reels } from '../../../hologram/recordings.js';

export const audio = true;

function monitorAudio() {
  const contexts = window.hologramContexts = [];
  const journeys = window.recordingJourneys = [];
  const carried = new WeakMap();
  for (const type of ['click', 'change', 'aac-metal']) addEventListener(type, event => { window.soundAsked = event.timeStamp; }, true);
  const fetched = window.fetch;
  window.fetch = async function (input, options) {
    const url = String(input?.url ?? input);
    if (!url.endsWith('.mp3')) return fetched.call(this, input, options);
    const journey = { url, asked: window.soundAsked, requested: performance.now() };
    journeys.push(journey);
    const response = await fetched.call(this, input, options);
    const read = response.arrayBuffer.bind(response);
    response.arrayBuffer = async () => {
      const bytes = await read();
      journey.arrived = performance.now();
      carried.set(bytes, journey);
      return bytes;
    };
    return response;
  };
  window.AudioContext = class extends AudioContext {
    constructor(...args) {
      super(...args);
      contexts.push(this);
      this.recordings = [];
      this.meter = this.createAnalyser();
      this.meter.fftSize = 32768;
      const samples = new Float32Array(this.meter.fftSize);
      this.levels = () => {
        this.meter.getFloatTimeDomainData(samples);
        const rms = [];
        for (let i = 0; i < samples.length; i += 4096) {
          let energy = 0;
          for (let j = i; j < i + 4096; j++) energy += samples[j] ** 2;
          rms.push(Math.sqrt(energy / 4096));
        }
        return rms;
      };
      const span = this.meter.fftSize / this.sampleRate;
      const history = [this.meter];
      for (let i = 1; i < 6; i++) {
        const delay = this.createDelay(span);
        delay.delayTime.value = span;
        const meter = this.createAnalyser();
        meter.fftSize = this.meter.fftSize;
        history.at(-1).connect(delay).connect(meter);
        history.push(meter);
      }
      this.loudest = since => {
        const now = this.currentTime;
        let peak = 0;
        history.forEach((meter, age) => {
          meter.getFloatTimeDomainData(samples);
          for (let i = 0; i < samples.length; i++) {
            if (now - age * span - (samples.length - i) / this.sampleRate >= since) peak = Math.max(peak, Math.abs(samples[i]));
          }
        });
        return peak;
      };
    }
    async decodeAudioData(bytes, ...rest) {
      const journey = carried.get(bytes) ?? {};
      journey.decoding = performance.now();
      const buffer = await super.decodeAudioData(bytes, ...rest);
      journey.decoded = performance.now();
      carried.set(buffer, journey);
      return buffer;
    }
  };
  const destinations = new WeakMap();
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args) {
    const result = start.apply(this, args);
    if (this.context.recordings && this.buffer) {
      const journey = carried.get(this.buffer);
      if (journey) journey.started ??= performance.now() + Math.max(0, (args[0] ?? 0) - this.context.currentTime) * 1000;
      if (this.loop && this.buffer.numberOfChannels === 2) this.context.songGain = destinations.get(this)?.gain;
      this.context.recordings.push({
        channels: this.buffer.numberOfChannels,
        duration: this.loopEnd - this.loopStart,
        time: args[0] ?? 0,
        ends: (args[0] ?? 0) + (args[2] ?? Infinity),
        lead: (args[0] ?? 0) - this.context.currentTime,
      });
    }
    return result;
  };
  const connect = AudioNode.prototype.connect;
  AudioNode.prototype.connect = function (target, ...ports) {
    const result = connect.call(this, target, ...ports);
    if (this instanceof AudioBufferSourceNode) destinations.set(this, target);
    if (target === this.context.destination && this.context.meter) {
      connect.call(this, this.context.meter, ...ports);
    }
    return result;
  };
}

async function wakeSpeakers(t) {
  const beside = await t.context.newPage();
  await beside.mouse.click(5, 5);
  await beside.evaluate(() => {
    window.output = new AudioContext();
    const murmur = new ConstantSourceNode(window.output, { offset: 0.0001 });
    murmur.connect(window.output.destination);
    murmur.start();
  });
  await beside.waitForFunction(() => window.output.currentTime > 0.5, null, { timeout: 15000 });
  await t.page.bringToFront();
}

async function tune(t, kind) {
  const song = reels.music[kind];
  await t.until(song.title + ' begins with the full stereo loop', duration => {
    const context = window.hologramContexts.at(-1);
    return context?.recordings.some(voice => voice.channels === 2
      && Math.abs(voice.duration - duration) < .001 && voice.time < context.currentTime)
      && document.querySelector('.hx[open] [data-ui="audioError"]')?.hidden;
  }, song.clips[kind][1] / 44100, { timeout: 10000, hard: true });
  const leads = await t.page.evaluate(() => window.hologramContexts.at(-1).recordings
    .filter(voice => voice.channels === 2 && voice.duration > 1).map(voice => voice.lead));
  await t.check('Each decoded song through ' + song.title + ' starts within 250 ms',
    leads.length > 0 && leads.every(seconds => seconds <= .25));
}

const maySkipConfirming = ({ url, asked, decoded }) => url.endsWith(reels.sounds.url) && decoded - asked > 1400;

function ownTime({ asked, requested, arrived, decoding, decoded, started }) {
  return requested - asked + decoding - arrived + (started ?? decoded) - decoded;
}

async function answers(t, label, from, count) {
  const journeys = await t.page.evaluate(since => window.recordingJourneys.slice(since).filter(journey => journey.decoded), from);
  const shares = journeys.map(journey => {
    const own = ownTime(journey);
    return Math.round(own) + ' ms app, ' + Math.round((journey.started ?? journey.decoded) - journey.asked - own) + ' ms download and decoding' + (journey.started === undefined ? ', not played' : '');
  });
  console.log(label + ': ' + shares.join('; '));
  await t.check(label + ' within one second of the app\'s own time', journeys.length >= count
    && journeys.every(journey => ownTime(journey) <= 1000 && (journey.started !== undefined || maySkipConfirming(journey))), shares.join('; '));
}

async function load(t, label, act, count = 1) {
  const from = await t.page.evaluate(() => window.recordingJourneys.length);
  await act();
  await t.until(label, ({ from, count }) => window.recordingJourneys.slice(from).filter(journey => journey.decoded).length >= count,
    { from, count }, { timeout: 8000, hard: true });
  await answers(t, label, from, count);
}

async function fieldJoins(t, label, known = 0) {
  await t.until(label, count =>
    window.hologramContexts.at(-1).recordings.filter(voice => voice.channels === 1 && voice.duration > 1).length > count,
  known, { timeout: 8000, hard: true });
  const latest = await t.page.evaluate(() => window.recordingJourneys.findLastIndex(({ url, started }) => url.includes('/field-') && started !== undefined));
  await answers(t, label, latest, 1);
}

function nextWindow(t) {
  return t.page.evaluate(() => {
    const ctx = window.hologramContexts.at(-1);
    return ctx.currentTime + ctx.meter.fftSize / ctx.sampleRate;
  });
}

async function signal(t, label, sustained = false) {
  const after = sustained ? await nextWindow(t) : 0;
  await t.until(label, start => {
    const ctx = window.hologramContexts.at(-1);
    if (ctx?.state !== 'running' || ctx.currentTime < start) return false;
    const levels = ctx.levels();
    return (start ? Math.min(...levels) : Math.max(...levels)) > 0.001;
  }, after, { timeout: 2500, hard: true });
}

function cuesEnd(t) {
  return t.until('No cue sounds any more', () => {
    const ctx = window.hologramContexts.at(-1);
    return ctx.recordings.every(voice => voice.ends === Infinity || voice.ends < ctx.currentTime);
  }, null, { timeout: 8000, hard: true });
}

async function fieldAlone(t, label) {
  await cuesEnd(t);
  await signal(t, label, true);
}

async function cue(t, label, act) {
  const since = await t.page.evaluate(() => window.hologramContexts.at(-1).currentTime);
  await act();
  await t.until(label, start => window.hologramContexts.at(-1).loudest(start) > 0.001, since, { timeout: 2500, hard: true });
}

async function resumes(t, label) {
  await load(t, 'The touch recording is ready again', () => t.page.locator(field('sound')).tap());
  await cuesEnd(t);
  await onPage(t, ['readings'], () => cue(t, label, () => nextRow(t).tap()));
}

async function quiet(t, label) {
  await t.until(label, start => {
    const ctx = window.hologramContexts.at(-1);
    return ctx.state === 'running' && ctx.currentTime >= start && Math.max(...ctx.levels()) < 0.00001;
  }, await nextWindow(t), { timeout: 6000, hard: true });
}

async function closed(t, label, count) {
  await t.until(label, expected => window.hologramContexts.length === expected
    && window.hologramContexts.every(ctx => ctx.state === 'closed'), count, { hard: true });
}

async function environmentFrame(t, kind) {
  await t.until('Metal queues ' + kind, name => {
    const bridge = window.metalTest;
    return bridge.last('set')?.chart?.kind === name && bridge.last('plan')?.version === bridge.messages('set').length;
  }, kind, { hard: true, timeout: 6000 });
  return t.page.evaluate(soundKind => {
    const { version, epoch, replay } = window.metalTest.last('plan');
    window.metalTest.emit({ version, epoch, replay, presented: true });
    return { version, epoch, replay, soundKind, audioClock: 6.55, playing: true };
  }, kind);
}

export const tests = {
  async 'Hologram audio leaves the score alone when Crater Cove thunder cannot play'(t) {
    await wakeSpeakers(t);
    await fixture(t, 'analytics');
    await t.page.evaluate(monitorAudio);
    await t.page.evaluate(installBridge, true);
    await enter(t);
    await openChart(t, 'donut');
    const cove = await environmentFrame(t, 'ring');
    await t.page.evaluate(url => {
      const original = window.fetch;
      window.fetch = function (input, options) {
        if (input !== url) return original.call(this, input, options);
        window.fetch = original;
        return new Promise(resolve => {
          window.failStorm = () => resolve(new Response('', { status: 503 }));
        });
      };
    }, reels.ambience.ring.url);
    await t.page.locator(field('sound')).tap();
    await waitPlan(t, 'The volcano has requested Environment', { ambience: true });
    await tune(t, 'ring');
    const strike = now => t.page.evaluate(data => window.metalTest.emit(data), { ...cove, audioClock: now, soundTime: 12.55 });
    const volume = async (label, target) => {
      const start = await nextWindow(t);
      await t.until(label, ({ start, target }) => {
        const context = window.hologramContexts.at(-1);
        return context.currentTime > start && Math.abs(context.songGain?.value - target) < .005;
      }, { start, target }, { hard: true, timeout: 3500 });
    };
    await strike(12.55);
    await t.until('The thunder download is pending', () => !!window.failStorm, null, { hard: true });
    await volume('A pending thunder recording leaves the score at its full level', .76);
    await t.page.evaluate(() => window.failStorm());
    await waitPlan(t, 'The failed environment turns off its native clock', { ambience: false });
    await volume('No further presentation is needed for normal music after failure', .76);
    await onPage(t, ['settings', 'audio'], () => t.page.locator(field('ambience')).check());
    await waitPlan(t, 'Environment retries in the same scene', { ambience: true });
    await load(t, 'The storm recording is ready after the retry', () => strike(13));
    await volume('The matching storm recording lowers the music during the crack', .76 * .55);
    await t.equal('One song plays through failure and retry', await t.page.evaluate(() => window.hologramContexts.at(-1)
      .recordings.filter(voice => voice.channels === 2 && voice.duration > 1).length), 1);
    await wake(t);
    await click(t, 'exit');
    await closed(t, 'Crater Cove closes the shared audio graph', 1);
  },

  async 'Hologram audio follows presented native frames after a muted visit and a stalled load'(t) {
    await wakeSpeakers(t);
    await fixture(t, 'analytics');
    await t.page.evaluate(monitorAudio);
    await t.page.evaluate(installBridge, true);
    const requests = [];
    t.page.on('request', request => {
      const path = new URL(request.url()).pathname;
      if (path.includes('/field-') && path.endsWith('.mp3')) requests.push(path);
    });
    await enter(t);
    await waitPlan(t, 'The first plan keeps Environment silent', { version: 1, ambience: false });
    await openChart(t, 'heat');
    const heat = await environmentFrame(t, 'heat');
    const emit = data => t.page.evaluate(detail => window.metalTest.emit(detail), data);
    const set = (key, enabled) => onPage(t, ['settings', 'audio'], () => t.page.locator(field(key)).setChecked(enabled));
    const loops = () => t.page.evaluate(() => window.hologramContexts.at(-1).recordings
      .filter(voice => voice.channels === 1 && voice.duration > 1).length);
    await wake(t);
    await t.page.locator(field('sound')).tap();
    await waitPlan(t, 'Environment listens for the first presented clock', { ambience: true });
    await emit(heat);
    await tune(t, 'heat');
    await fieldJoins(t, 'The recording of the coast joins the music');
    await set('music', false);
    await signal(t, 'Atlantic Light plays its coast without music', true);
    const first = await loops();
    await t.check('Shore recordings started', first > 0);
    await set('ambience', false);
    await openChart(t, 'trend');
    const mountain = await environmentFrame(t, 'ribbon');
    await set('ambience', true);
    await waitPlan(t, 'Alpine requests sound from the next presentation', { version: mountain.version, ambience: true });
    await emit({ ...heat, audioClock: 8 });
    await quiet(t, 'An old native clock cannot restart the coast in the mountains');
    await t.equal('No old or future field was opened before a matching clock', requests.join(), reels.ambience.heat.url);
    await t.equal('No stale looping source restarted', await loops(), first);
    await emit({ ...mountain, soundKind: 'heat', audioClock: 8.1, soundTime: 7.2 });
    await quiet(t, 'A current clock can still describe the outgoing coast and must leave it muted');
    await t.equal('A departing field must already be playing to keep receiving clocks', requests.join(), reels.ambience.heat.url);
    await t.equal('No outgoing field started on re-enable', await loops(), first);
    await emit({ ...mountain, audioClock: 8.4 });
    await fieldJoins(t, 'The recording of the mountains joins', first);
    await signal(t, 'The matching Alpine clock starts its mountain bed', true);
    await t.check('Only the new field started', requests.join() === [reels.ambience.heat.url, reels.ambience.ribbon.url].join() && await loops() > first);
    await t.page.evaluate(url => {
      const original = window.fetch;
      const hold = new Promise(resolve => { window.releaseCoast = resolve; });
      window.fetch = async function(input, options) {
        if (input !== url) return original.call(this, input, options);
        window.fetch = original;
        window.coastRequest = options.signal;
        const response = await original.call(this, input, options);
        const bytes = await response.arrayBuffer();
        window.coastWaiting = true;
        await hold;
        return new Response(bytes, { headers: response.headers });
      };
    }, reels.ambience.heat.url);
    try {
      await openChart(t, 'heat');
      const next = await environmentFrame(t, 'heat');
      await emit({ ...next, soundKind: 'ribbon', audioClock: 9.2, soundTime: 8.6 });
      await signal(t, 'Sound follows the outgoing picture through the change', true);
      await emit({ ...next, audioClock: 9.6 });
      await emit({ ...next, soundKind: 'ribbon', audioClock: 10, soundTime: 8.8 });
      await quiet(t, 'Alpine fades after the new presentation even while its coast download stalls');
      await t.until('The incoming field is still waiting', () => window.coastWaiting && !window.coastRequest.aborted, null, { hard: true });
      await t.until('The stalled channel offers a retry without closing the active graph', () => {
        const item = key => document.querySelector('.hx[open] [data-ui="' + key + '"]');
        return !item('ambience').checked && item('audioError').textContent.startsWith('Environment unavailable')
          && item('sounds').checked && window.hologramContexts.at(-1).state === 'running';
      }, null, { hard: true, timeout: 18000 });
      await t.check('The field read was canceled at its deadline', await t.page.evaluate(() => window.coastRequest.aborted));
      const stalled = await loops();
      await set('ambience', true);
      await waitPlan(t, 'Retry listens for the current presentation', { ambience: true });
      await emit({ ...next, audioClock: 24.7 });
      await fieldJoins(t, 'The recording of the coast joins again', stalled);
      await signal(t, 'The coast recovers in the same graph', true);
      const restarted = await loops();
      await emit({ ...next, soundKind: 'ribbon', audioClock: 25, soundTime: 9 });
      await t.page.evaluate(() => window.releaseCoast());
      await signal(t, 'Late audio cannot interrupt the retry', true);
      await t.equal('The overdue field did not start another loop', await loops(), restarted);
    } finally {
      await t.page.evaluate(() => window.releaseCoast());
    }
    await wake(t);
    await click(t, 'exit');
    await closed(t, 'The repaired native audio graph closes', 1);
  },

  async 'Hologram audio starts silent, separates music and cues, mutes in one tap and stops on exit'(t) {
    await wakeSpeakers(t);
    await fixture(t, 'home', { width: 390, height: 844 });
    const recordings = [];
    t.page.on('request', request => {
      const path = new URL(request.url()).pathname;
      if (path.endsWith('.mp3')) recordings.push(path);
    });
    await t.page.addInitScript(monitorAudio);
    await t.page.reload();
    await t.page.locator('.home .hrow').first().waitFor();
    await enter(t);
    await settled(t, 'skyline');
    const sound = t.page.locator(field('sound'));
    const music = t.page.locator(field('music'));
    const sounds = t.page.locator(field('sounds'));
    const ambience = t.page.locator(field('ambience'));
    await t.equal('Sound starts off', await sound.getAttribute('aria-pressed'), 'false');
    await t.check('All channels default to off', !await ambience.isChecked() && !await music.isChecked() && !await sounds.isChecked());
    await nextReading(t);
    await t.equal('Silent navigation allocates no audio', await t.page.evaluate(() => window.hologramContexts.length), 0);
    await t.equal('The muted player requests no recordings', recordings.length, 0);

    await load(t, 'The first recording is ready', () => sound.tap());
    await signal(t, 'First tap produces audio');
    await tune(t, 'skyline');
    await fieldJoins(t, 'Rain and touch recordings join the piano');
    await t.until('All three recordings are ready', () => window.recordingJourneys.filter(journey => journey.decoded).length === 3, null, { timeout: 8000, hard: true });
    await answers(t, 'Every channel answers the first tap', 0, 3);
    await t.equal('Only the current scene and the interaction bank are requested', recordings.sort().join(),
      [reels.music.skyline.url, reels.ambience.skyline.url, reels.sounds.url].sort().join());
    await t.equal('Sound is on', await sound.getAttribute('aria-pressed'), 'true');
    await openPage(t, 'settings', 'audio');
    await t.check('One tap enabled all channels', await ambience.isChecked() && await music.isChecked() && await sounds.isChecked());
    await sounds.uncheck();
    await music.uncheck();
    await click(t, 'done');
    await signal(t, 'Rain plays without music and interaction cues', true);
    await openPage(t, 'settings', 'audio');
    await load(t, 'The music is ready again', () => music.check());
    await ambience.uncheck();
    await t.check('Music stays enabled without effects', await music.isChecked());
    await click(t, 'done');
    await signal(t, 'Music sustains across the entire sample window without effects', true);

    await openPage(t, 'settings', 'audio');
    await load(t, 'The effects are ready again', () => sounds.check());
    await music.uncheck();
    await t.check('Effects stay enabled without music', await sounds.isChecked());
    await click(t, 'done');
    await quiet(t, 'Muting music leaves a silent interval between effects');
    await onPage(t, ['readings'], () =>
      cue(t, 'Tapping the next reading produces a cue', () => nextRow(t).tap()));
    await quiet(t, 'The tap cue decays to silence');
    await cue(t, 'Replay produces a fresh cue', () => press(t, 'replay'));
    await signal(t, 'The replay sound lasts longer than a tap', true);
    await settled(t, 'skyline');
    await quiet(t, 'Replay ends without restarting music');

    await openPage(t, 'settings', 'audio');
    await sounds.uncheck();
    await closed(t, 'Turning off the last channel closes the shared context', 1);
    await click(t, 'done');
    await resumes(t, 'Sound resumes after all channels were disabled');
    await sound.tap();
    await closed(t, 'One tap stops all output', 2);
    await t.equal('Master mute is reflected on the button', await sound.getAttribute('aria-pressed'), 'false');
    await openPage(t, 'settings', 'audio');
    await t.check('Master mute cleared all three channels', !await ambience.isChecked() && !await music.isChecked() && !await sounds.isChecked());
    await click(t, 'done');
    await resumes(t, 'Live audio is playing before exit');
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await closed(t, 'Exit releases every audio context', 3);
  },
  async 'Hologram audio recovers one missing score and follows the next Analytics scene'(t) {
    await wakeSpeakers(t);
    await fixture(t, 'analytics');
    await t.page.addInitScript(monitorAudio);
    await t.page.reload();
    await t.page.locator('.holo-entry:visible').waitFor();
    await enter(t);
    await openChart(t, 'heat');
    await settled(t, 'heat');
    let attempts = 0;
    await t.page.route(url => url.pathname === reels.music.heat.url, route => {
      if (++attempts > 1) return route.continue();
      return route.fulfill({ status: 200, contentType: 'audio/mpeg', body: 'interrupted file' });
    });
    await t.page.locator(field('sound')).tap();
    await t.until('A missing score leaves the other two channels available', () => {
      const item = key => document.querySelector('.hx[open] [data-ui="' + key + '"]');
      return item('audioError').textContent.startsWith('Music unavailable') && !item('music').checked
        && item('sounds').checked && item('ambience').checked;
    }, null, { hard: true });
    await fieldJoins(t, 'The recording of the coast joins without the music');
    await fieldAlone(t, 'The coast keeps playing without the music');
    await openPage(t, 'settings', 'audio');
    await t.page.locator(field('music')).check();
    await click(t, 'done');
    await tune(t, 'heat');
    await t.equal('Only an explicit retry reopens the failed recording', attempts, 2);
    await openChart(t, 'trend');
    await settled(t, 'ribbon');
    await tune(t, 'ribbon');
    await signal(t, 'The Alpine scene sustains sound after the transition', true);
    await click(t, 'exit');
    await closed(t, 'Recovery and a scene change share one context and release it on exit', 1);
  },
};
