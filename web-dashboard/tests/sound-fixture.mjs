import assert from 'node:assert/strict';
import { reels } from '../hologram/recordings.js';
import { recordingBank } from '../hologram/landscape-samples.js';

export const allPlaces = ['skyline', 'ribbon', 'stack', 'columns', 'deck', 'heat', 'beams', 'ring'];

export function fixtureBank(reel, rate = 44100, trim = 0) {
  const length = Math.ceil((reel.frames + trim) / 44100 * rate);
  const channels = new Array(reel.channels);
  return recordingBank(reel, {
    url: reel.url, sampleRate: rate, numberOfChannels: reel.channels,
    length, duration: length / rate,
    getChannelData(index) {
      assert.ok(Number.isInteger(index) && index >= 0 && index < reel.channels);
      return channels[index] ??= new Float32Array(length);
    },
  });
}

export async function openFixture(context, key, place) {
  return fixtureBank(key === 'sounds' ? reels.sounds : reels[key][place]);
}

export const tick = () => new Promise(resolve => setImmediate(resolve));

export function studio() {
  const buffers = [];
  const nodes = [];
  const param = () => ({
    value: 0,
    events: [],
    setValueAtTime(...record) { this.events.push(['set', ...record]); this.value=record[0]; },
    setTargetAtTime(...record) { this.events.push(['to', ...record]); this.value=record[0]; },
    linearRampToValueAtTime(...record) { this.events.push(['linear', ...record]); },
    cancelScheduledValues(time) { this.events = this.events.filter(e => e[2] < time); },
  });
  const node = properties => {
    const n = {
      ...properties,
      context, connects: [],
      connect(next) { this.connects.push(next); return next; },
      disconnect() { this.off = true; },
    };
    nodes.push(n);
    return n;
  };
  const context = {
    state: 'running', currentTime: 0, destination: {},
    createGain: () => node({ gain:param() }),
    createStereoPanner: () => node({ pan:param() }),
    createDelay: () => node({ delayTime:param() }),
    createBiquadFilter: () => node({ frequency:param(), Q:param(), gain:param() }),
    createDynamicsCompressor: () => node({ threshold:param(), ratio:param(), knee:param() }),
    createBufferSource() {
      const source = node({
        playbackRate:param(),
        start(when, offset, length) {
          Object.assign(this, { when,offset,length,stopTime:when+length });
          assert.ok(this.buffer);
          assert.ok(when>=context.currentTime);
          assert.ok(offset>=0 && offset<this.buffer.duration);
        },
        stop(when = context.currentTime) { this.stopTime = this.until = when; },
        finish() { this.onended?.(); },
      });
      buffers.push(source);
      return source;
    },
    close: async () => { context.state = 'closed'; },
  };
  const controls = { ui: {}, toggle(key, value) { this.ui[key].on = value; } };
  const ui = controls.ui;
  for (const key of ['music','ambience','sounds','sound','audioError','audioStatus']) ui[key] = {};
  ui.sound.setAttribute = (key,value) => { ui.sound[key] = value; };
  controls.toggle = controls.toggle.bind(controls);
  return { controls, ui, context, buffers, nodes };
}
