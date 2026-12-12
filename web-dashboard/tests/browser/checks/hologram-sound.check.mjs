import { fixture, enter, settled, field, click } from './hologram.check.mjs';

export const audio = true;

function monitorAudio() {
  const contexts = window.hologramContexts = [];
  window.AudioContext = class extends AudioContext {
    constructor(...args) {
      super(...args);
      contexts.push(this);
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
  const connect = AudioNode.prototype.connect;
  AudioNode.prototype.connect = function (target, ...ports) {
    const result = connect.call(this, target, ...ports);
    if (target === this.context.destination && this.context.meter) {
      connect.call(this, this.context.meter, ...ports);
    }
    return result;
  };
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

    await sound.tap();
    await signal(t, 'First tap produces audio');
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
};
