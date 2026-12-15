import { fixture, enter, settled, field, click, select } from './hologram.check.mjs';
import { reels } from '../../../hologram/recordings.js';

export const audio = true;

function monitorAudio() {
  const contexts = window.hologramContexts = [];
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
    }
  };
  const start = AudioBufferSourceNode.prototype.start;
  AudioBufferSourceNode.prototype.start = function (...args) {
    const result = start.apply(this, args);
    if (this.context.recordings && this.buffer) {
      this.context.recordings.push({
        channels: this.buffer.numberOfChannels,
        duration: this.loopEnd - this.loopStart,
        time: args[0] ?? 0,
      });
    }
    return result;
  };
  const connect = AudioNode.prototype.connect;
  AudioNode.prototype.connect = function (target, ...ports) {
    const result = connect.call(this, target, ...ports);
    if (target === this.context.destination && this.context.meter) {
      connect.call(this, this.context.meter, ...ports);
    }
    return result;
  };
}

async function tune(t, kind) {
  const song = reels.music[kind];
  await t.until(song.title + ' begins with the full stereo loop', duration => {
    const context = window.hologramContexts.at(-1);
    return context?.recordings.some(voice => voice.channels === 2
      && Math.abs(voice.duration - duration) < .001 && voice.time < context.currentTime)
      && document.querySelector('.hx[open] [data-ui="audioError"]')?.hidden;
  }, song.clips[kind][1] / 44100, { timeout: 10000, hard: true });
}

async function signal(t, label, sustained = false) {
  const after = sustained ? await t.page.evaluate(() => {
    const ctx = window.hologramContexts.at(-1);
    return ctx.currentTime + ctx.meter.fftSize / ctx.sampleRate;
  }) : 0;
  await t.until(label, start => {
    const ctx = window.hologramContexts.at(-1);
    if (ctx?.state !== 'running' || ctx.currentTime < start) return false;
    const levels = ctx.levels();
    return (start ? Math.min(...levels) : Math.max(...levels)) > 0.001;
  }, after, { timeout: 2500, hard: true });
}

async function quiet(t, label) {
  await t.until(label, () => {
    const ctx = window.hologramContexts.at(-1);
    return ctx.state === 'running' && Math.max(...ctx.levels()) < 0.00001;
  }, null, { timeout: 6000, hard: true });
}

async function closed(t, label, count) {
  await t.until(label, expected => window.hologramContexts.length === expected
    && window.hologramContexts.every(ctx => ctx.state === 'closed'), count, { hard: true });
}

export const tests = {
  async 'Hologram audio starts silent, separates music and cues, mutes in one tap and stops on exit'(t) {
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
    await click(t, 'next');
    await t.equal('Silent navigation allocates no audio', await t.page.evaluate(() => window.hologramContexts.length), 0);
    await t.equal('The muted player requests no recordings', recordings.length, 0);

    await sound.tap();
    await signal(t, 'First tap produces audio');
    await tune(t, 'skyline');
    await t.until('Rain and touch recordings join the piano', () =>
      window.hologramContexts.at(-1).recordings.some(voice => voice.channels === 1 && voice.duration > 1),
    null, { timeout: 8000, hard: true });
    await t.equal('Only the current scene and the interaction bank are requested', recordings.sort().join(),
      [reels.music.skyline.url, reels.ambience.skyline.url, reels.sounds.url].sort().join());
    await t.equal('Sound is on', await sound.getAttribute('aria-pressed'), 'true');
    await click(t, 'calibrate');
    await t.check('One tap enabled all channels', await ambience.isChecked() && await music.isChecked() && await sounds.isChecked());
    await sounds.uncheck();
    await music.uncheck();
    await click(t, 'done');
    await signal(t, 'Rain plays without music and interaction cues', true);
    await click(t, 'calibrate');
    await music.check();
    await ambience.uncheck();
    await t.check('Music stays enabled without effects', await music.isChecked());
    await click(t, 'done');
    await signal(t, 'Music sustains across the entire sample window without effects', true);

    await click(t, 'calibrate');
    await sounds.check();
    await music.uncheck();
    await t.check('Effects stay enabled without music', await sounds.isChecked());
    await click(t, 'done');
    await quiet(t, 'Muting music leaves a silent interval between effects');
    await t.page.locator(field('next')).tap();
    await signal(t, 'Tapping the next reading produces a cue');
    await quiet(t, 'The tap cue decays to silence');
    await click(t, 'replay');
    await signal(t, 'Replay produces a fresh cue');
    await signal(t, 'The replay sound lasts longer than a tap', true);
    await settled(t, 'skyline');
    await quiet(t, 'Replay ends without restarting music');

    await click(t, 'calibrate');
    await sounds.uncheck();
    await closed(t, 'Turning off the last channel closes the shared context', 1);
    await click(t, 'done');
    await sound.tap();
    await signal(t, 'Sound resumes after all channels were disabled');
    await sound.tap();
    await closed(t, 'One tap stops all output', 2);
    await t.equal('Master mute is reflected on the button', await sound.getAttribute('aria-pressed'), 'false');
    await click(t, 'calibrate');
    await t.check('Master mute cleared all three channels', !await ambience.isChecked() && !await music.isChecked() && !await sounds.isChecked());
    await click(t, 'done');
    await sound.tap();
    await signal(t, 'Live audio is playing before exit');
    await click(t, 'exit');
    await t.page.locator('.hx').waitFor({ state: 'detached' });
    await closed(t, 'Exit releases every audio context', 3);
  },
  async 'Hologram audio recovers one missing score and follows the next Analytics scene'(t) {
    await fixture(t, 'analytics');
    await t.page.addInitScript(monitorAudio);
    await t.page.reload();
    await t.page.locator('.holo-entry:visible').waitFor();
    await enter(t);
    await select(t, 'exhibit', 'heat');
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
    await signal(t, 'The coast keeps playing without the music', true);
    await click(t, 'calibrate');
    await t.page.locator(field('music')).check();
    await click(t, 'done');
    await tune(t, 'heat');
    await t.equal('Only an explicit retry reopens the failed recording', attempts, 2);
    await select(t, 'exhibit', 'trend');
    await settled(t, 'ribbon');
    await tune(t, 'ribbon');
    await signal(t, 'The Alpine scene sustains sound after the transition', true);
    await click(t, 'exit');
    await closed(t, 'Recovery and a scene change share one context and release it on exit', 1);
  },
};
