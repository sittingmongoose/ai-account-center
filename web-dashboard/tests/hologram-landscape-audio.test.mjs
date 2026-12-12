import assert from 'node:assert/strict';
import test from 'node:test';
import { landscapeAudio } from '../hologram/landscape-audio.js';
import { eruptionLight } from '../hologram/worlds/volcano-eruption.js';

const kinds = ['skyline', 'columns', 'ribbon', 'ring', 'stack', 'deck', 'beams', 'heat'];

function session() {
  const sources = [], buffers = [];
  const param = () => ({
    value: 0, changes: [],
    setTargetAtTime(value, at, time) {
      assert.ok(Number.isFinite(value) && at >= context.currentTime && time > 0);
      this.changes.push([value, at, time]);
      this.value = value;
    },
  });
  const node = () => ({
    connect(output) { this.output = output; },
    disconnect() { this.output = null; },
  });
  const context = {
    currentTime: 2,
    createBuffer(channels, length, rate) {
      assert.equal(channels, 1);
      const samples = new Float32Array(length);
      buffers.push(samples);
      return { duration: length / rate, sampleRate: rate, getChannelData: () => samples };
    },
    createGain: () => ({ ...node(), gain: param() }),
    createStereoPanner: () => ({ ...node(), pan: param() }),
    createBufferSource() {
      const source = {
        ...node(), playbackRate: {},
        start(at, offset = 0) {
          assert.ok(at >= context.currentTime && offset >= 0 && offset < this.buffer.duration);
          this.startAt = at;
          this.offset = offset;
          this.gain = this.output.gain;
          this.pan = this.output.output.pan;
        },
        stop(at = context.currentTime) { this.stopAt = at; },
      };
      sources.push(source);
      return source;
    },
  };
  return { context, sources, buffers };
}

function render(kind, seconds = 16, closeup = 1, live = true) {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, kind);
  const rate = 24000, block = rate / 120;
  const left = new Float32Array(rate * seconds), right = left.slice();
  for (let i = 0; i < left.length; i += block) {
    context.currentTime = 2 + i / rate;
    audio.frame(i / rate, live, closeup);
    for (const source of sources) {
      const { buffer, gain, pan, playbackRate, startAt, offset } = source;
      const samples = buffer.getChannelData(0);
      const step = playbackRate.value * buffer.sampleRate / rate;
      if (source.index === undefined) {
        source.index = offset * buffer.sampleRate;
        source.level = source.loop ? 0 : gain.value;
        source.position = pan.value;
      }
      const fade = 1 - Math.exp(-1 / (rate * (gain.changes.at(-1)?.[2] ?? .01)));
      const move = 1 - Math.exp(-1 / (rate * (pan.changes.at(-1)?.[2] ?? .01)));
      const start = Math.max(i, Math.round((startAt - 2) * rate));
      for (let j = start; j < i + block; j++) {
        if (source.index >= samples.length) {
          if (!source.loop) break;
          source.index -= samples.length;
        }
        const index = Math.floor(source.index);
        const a = samples[index], b = samples[index + 1] ?? samples[0];
        source.level += (gain.value - source.level) * fade;
        source.position += (pan.value - source.position) * move;
        const angle = (1 + source.position) * Math.PI / 4;
        const sample = source.level * (a + (b - a) * (source.index - index));
        left[j] += sample * Math.cos(angle);
        right[j] += sample * Math.sin(angle);
        source.index += step;
      }
    }
  }
  audio.stop();
  let l = 0, r = 0, mono = 0, side = 0, peak = 0;
  for (let i = 0; i < left.length; i++) {
    l += left[i] ** 2;
    r += right[i] ** 2;
    mono += ((left[i] + right[i]) / 2) ** 2;
    side += ((left[i] - right[i]) / 2) ** 2;
    peak = Math.max(peak, Math.abs(left[i]), Math.abs(right[i]));
  }
  const rms = energy => Math.sqrt(energy / left.length);
  return { left: rms(l), right: rms(r), mono: rms(mono), side: rms(side), peak };
}

test('the stereo mix preserves mono detail and headroom through a full close-up and first thunder', () => {
  for (const kind of kinds) {
    const mix = render(kind);
    const message = kind + ' ' + JSON.stringify(mix);
    for (const channel of [mix.left, mix.right]) assert.ok(channel > .018 && channel < .03, message);
    assert.ok(mix.peak < .26 && mix.mono > .015 && mix.side > .006, message);
  }
});

test('each frozen scene opens with a bed and returns to it without replaying the foreground', () => {
  const { context, sources, buffers } = session();
  const destination = {};
  for (const kind of kinds) {
    const first = sources.length;
    const audio = landscapeAudio(context, destination, kind);
    const loops = sources.slice(first);
    const gains = () => loops.map(v => v.gain.value);
    const resting = gains();
    assert.equal(resting.filter(v => v > 0).length, 3);
    assert.ok(loops.length <= 7 && loops.every(v => v.loop && v.startAt === loops[0].startAt));
    const chain = loops.map(v => [v, v.output, v.output.output]);
    for (const [,, stereo] of chain) assert.equal(stereo.output, destination);
    let active = false;
    for (let i = 0; i < 15 * 120; i++) {
      context.currentTime += 1 / 120;
      audio.frame(i / 120, true, 1);
      active ||= gains().some((v, j) => v > resting[j] + .025);
    }
    assert.ok(active, kind);
    for (const source of loops) {
      assert.ok(source.gain.changes.length <= 15 * 36 + 1);
      assert.ok(source.pan.changes.every(([pan]) => Math.abs(pan) <= 1));
    }
    audio.frame(15, false);
    assert.deepEqual(gains(), resting);
    const count = sources.length;
    for (let i = 0; i < 240; i++) audio.frame(i / 10, false, 1);
    assert.equal(sources.length, count);
    assert.deepEqual(gains(), resting);
    audio.stop();
    audio.stop();
    audio.frame(8.4, true, 1);
    assert.ok(chain.flat().every(node => node.output === null));
    assert.ok(sources.slice(first).every(v => v.stopAt === context.currentTime && !v.onended));
    const allocated = buffers.length;
    landscapeAudio(context, destination, kind).stop();
    assert.equal(buffers.length, allocated);
  }
  assert.ok(buffers.reduce((sum, data) => sum + data.byteLength, 0) < 3 * 1024 * 1024);
});

test('the raptor, bell and horn follow the scene clock once per crossing, cancel on freeze and rearm on replay', () => {
  for (const [kind, at] of [['stack', 3.4], ['deck', 4.8], ['beams', (12.8 - 5) / 1.89]]) {
    const { context, sources } = session();
    const audio = landscapeAudio(context, {}, kind);
    const calls = () => sources.filter(v => !v.loop);
    audio.frame(at + 1, true);
    audio.frame(at - .05, true);
    assert.equal(calls().length, 0);
    for (let i = 0; i < 12; i++) {
      context.currentTime += 1 / 120;
      audio.frame(at + i / 120, true);
    }
    assert.equal(calls().length, 1);
    const first = calls()[0];
    assert.ok(first.gain.value > 0);
    audio.frame(at + .11, false);
    assert.equal(first.gain.value, 0);
    assert.ok(first.stopAt > context.currentTime && first.stopAt < context.currentTime + .1);
    first.onended();
    assert.equal(first.output, null);
    audio.frame(at + .12, true);
    assert.equal(calls().length, 1);
    audio.frame(at - .05, true);
    audio.frame(at + .01, true);
    assert.equal(calls().length, 2);
    audio.frame(0, true);
    assert.equal(calls()[1].gain.value, 0);
    audio.stop();
  }
});

test('every visible volcanic flash gets a crack and a longer rumble, including the next storm', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'ring');
  const quiet = sources.filter(v => v.gain.value === 0);
  const level = () => Math.max(...quiet.map(v => v.gain.value));
  let strikes = 0;
  for (let t = 0; t < 145; t += .05) {
    if (eruptionLight(t).flash < .75 || eruptionLight(t - .05).flash >= .75) continue;
    strikes++;
    audio.frame(t - .12, true);
    assert.ok(level() < .11);
    audio.frame(t + .1, true);
    assert.ok(level() > .25);
    audio.frame(t + 1.2, true);
    assert.ok(level() > .14);
    audio.frame(t + 1.21, false);
    assert.equal(level(), 0);
  }
  assert.equal(strikes, 6);
  audio.stop();
});

test('the smaller lighthouse plume and main breaker each have a swell, impact and foam tail', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'heat');
  const [swell, crash, foam, retreat] = sources.filter(v => v.gain.value === 0);
  for (const at of [1.65, 4.6, 7.25, 10.2]) {
    audio.frame(at - .2, true);
    assert.ok(swell.gain.value > .09 && crash.gain.value < .005);
    audio.frame(at + .13, true);
    assert.ok(crash.gain.value > .14 && foam.gain.value < .01);
    audio.frame(at + .61, true);
    assert.ok(foam.gain.value > .08 && retreat.gain.value < .01);
    audio.frame(at + 1.2, true);
    assert.ok(retreat.gain.value > .075);
  }
  audio.stop();
});

test('the passing sedan carries two wheel splashes through the stereo field as water builds up', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'skyline');
  const [tyre, spray] = sources.slice(-2);
  const crossing = 11.3 - 31.5 / 5;
  function pass(t) {
    audio.frame(t - .74, true);
    assert.ok(tyre.pan.value < -.3);
    audio.frame(t - .17, true);
    const front = spray.gain.value;
    audio.frame(t + .16, true);
    const between = spray.gain.value;
    audio.frame(t + .29, true);
    assert.ok(front > between && spray.gain.value > between);
    audio.frame(t + .74, true);
    assert.ok(tyre.pan.value > .3);
    return front;
  }
  const first = pass(crossing);
  assert.ok(pass(crossing + 24) > 2 * first);
  audio.stop();
});

test('the alpine front lifts fresh powder only after snow has accumulated', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'ribbon');
  const [frost, snow, thump] = sources.slice(-3);
  audio.frame(.52, true);
  assert.ok(frost.gain.value > .08);
  assert.equal(snow.gain.value, 0);
  for (const time of [8.6, 17.2, 25.8]) {
    audio.frame(time + .28, true);
    assert.equal(snow.gain.value, 0);
    audio.frame(time + .53, true);
    assert.ok(snow.gain.value > .08);
    assert.equal(thump.gain.value, 0);
    audio.frame(time + 1.02, true);
    assert.ok(thump.gain.value > .09);
  }
  audio.stop();
});
