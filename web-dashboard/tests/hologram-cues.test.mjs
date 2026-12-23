import test from 'node:test';
import assert from 'node:assert/strict';
import { playCue } from '../hologram/cues.js';
import { soundscape } from '../hologram/audio.js';
import { manipulation } from '../hologram/direct.js';

import { studio, tick, openFixture, fixtureBank } from './sound-fixture.mjs';
import { decode } from './sound-recordings.mjs';
import { reels } from '../hologram/recordings.js';
import { createHash } from 'node:crypto';

const kinds = ['skyline', 'ribbon', 'stack', 'columns', 'deck', 'heat', 'beams', 'ring'];

const lengths = {
  tap: [0.1, 0.23],
  grab: [0.17, 0.35],
  spin: [1.1, 1.2],
  expand: [0.4, 0.8],
  collapse: [0.4, 0.8],
  chart: [0.9, 1.1],
  replay: [1.9, 2.1],
  style: [0.25, 0.5],
  on: [0.4, 0.8],
};

function interactive(t, unlock, open = openFixture) {
  const prior = globalThis.AudioContext;
  t.after(() => {
    if (prior === undefined) delete globalThis.AudioContext;
    else globalThis.AudioContext = prior;
  });
  const { controls, ui, buffers, context } = studio();
  Object.assign(context, {
    state: unlock ? 'suspended' : 'running',
    sources: buffers,
    resume: () => unlock,
    currentTime: 0,
  });
  globalThis.AudioContext = class { constructor() { return context; } };
  const mixer = soundscape(controls, () => true, () => {}, open);
  mixer.place('skyline');
  ui.sounds.checked = true;
  ui.sounds.onchange();
  t.after(mixer.stop);
  return { mixer, context, ui };
}

test('each accepted chart and replay cancels the active swell and every delayed strike', async t => {
  const { mixer, context } = interactive(t);
  await tick();
  let previous = [];
  for (const [time, name] of [[1, 'chart'], [1.12, 'chart'], [1.24, 'replay'], [1.32, 'replay'], [1.68, 'replay'], [2.2, 'chart']]) {
    context.currentTime = time;
    const first = context.sources.length;
    mixer.cue(name);
    assert.ok(context.sources.length > first, name + ' at ' + time);
    for (const old of previous) assert.ok(old.stopTime <= time + 0.008, String(old.stopTime));
    previous = context.sources.slice(first);
    assert.ok(previous.some(node => node.stopTime > time + 0.5));
  }
  const latest = context.sources.length;
  mixer.cue('tap');
  const tapped = context.sources.length;
  mixer.cue('tap');
  assert.ok(tapped > latest);
  assert.equal(context.sources.length, tapped);
  assert.ok(previous.some(node => node.stopTime > 2.7));
});

test('a Page Down, new grab or motion stop cancels the flick without shortening a new entrance', async t => {
  const { mixer, context } = interactive(t);
  await tick();
  for (const interrupt of ['page', 'grab', 'reduce', 'replay', 'place']) {
    const direct = manipulation({ ...mixer, changed() {} });
    context.currentTime += 2;
    const first = context.sources.length;
    direct.accept('point', { time: 0, x: .5, y: .47 });
    direct.accept('point', { time: 60, x: .59, y: .47 });
    direct.accept('point', { time: 120, x: .67, y: .47 });
    assert.ok(direct.sample(120, 16, false).spinning);
    const spin = context.sources.slice(first);
    assert.ok(spin.some(src => src.stopTime > context.currentTime + .6));
    context.currentTime += .1;
    if (interrupt === 'page') {
      direct.cancel(true);
      mixer.place('beams');
      mixer.cue('chart');
    } else if (interrupt === 'grab') direct.accept('pinch', { time: 220, x: .68, y: .47 });
    else if (interrupt === 'reduce') direct.sample(220, 16, true);
    else if (interrupt === 'place') mixer.place('stack');
    else {
      mixer.cue('replay');
      direct.cancel(true);
    }
    for (const voice of spin) assert.ok(voice.stopTime <= context.currentTime + .008, interrupt);
    if (interrupt === 'page' || interrupt === 'replay') assert.ok(context.sources.slice(first+spin.length).some(v => v.stopTime > context.currentTime + .8));
  }
});

test('a refresh replacing the exhibit cancels Replay even without another entrance sound', async t => {
  const { mixer, context } = interactive(t);
  await tick();
  context.currentTime = 1;
  const start = context.sources.length;
  mixer.cue('replay');
  const replay = context.sources.slice(start);
  assert.ok(replay.some(v => v.stopTime > 2.2));
  context.currentTime = 1.1;
  mixer.place('skyline');
  assert.ok(replay.some(v => v.stopTime > 2.2));
  mixer.place(undefined);
  assert.ok(replay.every(v => v.stopTime <= 1.108));
  mixer.place('columns');
  mixer.cue('replay');
  const second = context.sources.slice(start + replay.length);
  assert.ok(second.some(v => v.stopTime > 2.3));
  context.currentTime = 1.2;
  mixer.place('heat');
  assert.ok(second.every(v => v.stopTime <= 1.208));
});

test('only the newest fresh navigation cue survives delayed audio unlock', async t => {
  let now = 100;
  t.mock.method(performance, 'now', () => now);
  for (const [delay, expected] of [[63, 'replay'], [400, 'on']]) {
    let resume;
    const ready = new Promise(resolve => { resume = resolve; });
    const { mixer, context } = interactive(t, ready);
    mixer.cue('chart');
    mixer.place('beams');
    mixer.cue('replay');
    mixer.cue('spin');
    assert.equal(context.sources.length, 0);
    now += delay;
    context.state = 'running';
    resume();
    await ready;
    await tick();
    const reference = studio();
    playCue(reference.context, {}, fixtureBank(reels.sounds), expected, .008, 1, 'beams');
    const times = nodes => nodes.map(src => [src.when,src.offset,src.stopTime]);
    assert.deepEqual(times(context.sources),times(reference.buffers));
    mixer.stop();
  }
});

test('the sound that confirms turning on waits 1.5 seconds for its recording, and taps sound either way', async t => {
  let now = 100;
  t.mock.method(performance, 'now', () => now);
  for (const [delay, confirmations] of [[1500, 1], [1501, 0]]) {
    let arrive;
    const recording = new Promise(resolve => { arrive = resolve; });
    const { mixer, context } = interactive(t, undefined, (...request) => recording.then(() => openFixture(...request)));
    now += delay;
    assert.equal(context.sources.length, 0);
    arrive();
    await recording;
    await tick();
    const reference = studio();
    playCue(reference.context, {}, fixtureBank(reels.sounds), 'on', .008);
    assert.deepEqual(context.sources.map(voice => voice.offset),
      reference.buffers.slice(0, confirmations).map(voice => voice.offset), delay + ' ms');
    mixer.cue('tap');
    assert.ok(context.sources.length > confirmations, delay + ' ms');
    mixer.stop();
  }
});

const recordings=decode(reels.sounds);

function energy(samples) {
  let power=0, peak=0;
  for (const v of samples) {
    assert.ok(Number.isFinite(v));
    power+=v*v;
    peak=Math.max(peak, Math.abs(v));
  }
  return { rms: Math.sqrt(power / samples.length), peak };
}

for (const [name,[min,max]] of Object.entries(lengths)) {
  test(name+' starts promptly, stays in its action and fades completely in every world', () => {
    const variants = new Set();
    for (const kind of kinds) {
      const key=kind+'-'+name;
      const clip=recordings.clips.get(key);
      const wave=clip.getChannelData(0);
      const {rms,peak}=energy(wave);
      const onset=wave.findIndex(v=>Math.abs(v)>.01);
      const boundary=energy(wave.subarray(-32));
      const detail=[key,clip.duration,rms,peak,onset/44.1,boundary.peak].join();
      assert.ok(clip.duration>=min && clip.duration<=max,detail);
      assert.ok(peak>.14 && peak<1 && rms>.045 && rms<.14,detail);
      assert.ok(onset>=0 && onset<.04*44100,detail);
      assert.ok(boundary.peak<.015 && Math.abs(wave[0])<.015,detail);
      variants.add(createHash('sha256').update(wave).digest('hex'));
    }
    assert.equal(variants.size,8);
  });
}

function schedule(name,direction=1,kind='skyline') {
  const { context,buffers }=studio();
  const target={};
  const ends=[];
  const cancel=playCue(context,target,recordings.bank,name,1,direction,kind,done=>ends.push(done));
  return { context,buffers,target,cancel,ends };
}

test('all 72 physical sounds start in the right clip, release every node and cancel as one unit',()=>{
  assert.equal(recordings.clips.size,72);
  for (const kind of kinds) for (const name of Object.keys(lengths)) {
    const {context,buffers,target,cancel,ends}=schedule(name,1,kind);
    const clip=recordings.bank.clips.get(kind+'-'+name);
    assert.equal(buffers.length, ['expand','collapse'].includes(name)?2:1);
    for (const source of buffers) {
      assert.equal(source.buffer,recordings.recording);
      assert.equal(source.offset,clip.start);
      assert.equal(source.length,clip.duration);
      assert.equal(source.when,source===buffers[0]?1:1.017);
    }
    const pan=buffers.map(s=>s.connects[0]);
    const gate=pan[0].connects[0];
    assert.ok(pan.every(p=>p.connects[0]===gate));
    assert.equal(gate.connects[0],target);
    context.currentTime=1+.25*clip.duration;
    cancel();
    cancel();
    assert.deepEqual(gate.gain.events,[['to',0,context.currentTime,.00125]]);
    for(const source of buffers){
      assert.equal(source.until,context.currentTime+.008);
      source.finish();
      assert.ok(source.off);
      source.finish();
    }
    assert.ok(gate.off && pan.every(p=>p.off));
    assert.deepEqual(ends,[cancel]);
  }
});

test('all directional cues reverse exactly and readings spread outward then return',()=>{
  const path=source=>source.connects[0].pan.events.map(e=>e[1]);
  for(const kind of kinds) for(const name of Object.keys(lengths)){
    const forward=schedule(name,1,kind).buffers;
    const backward=schedule(name,-1,kind).buffers;
    assert.equal(forward.length,backward.length);
    for(const [i,source] of forward.entries()) {
      const curve=path(source);
      assert.deepEqual(path(backward[i]),curve.map(v=>-v));
      assert.ok(curve.length>=2 && curve.every(v=>Math.abs(v)<=1));
      assert.ok(Math.abs(curve[0]-curve[1])>.01);
      if(name==='chart') assert.ok(curve[0]<-.6 && curve.at(-1)>.4);
      if(name==='spin') assert.ok(curve.filter((x,i)=>x*curve[i-1]<0).length>=4);
      if(name==='expand'||name==='collapse'){
        assert.deepEqual(path(forward[1-i]),curve.map(v=>-v));
        assert.equal(Math.abs(curve[0])<Math.abs(curve.at(-1)),name==='expand');
      }
    }
  }
});

test('a gesture cancelled while the atlas is decoding cannot play later',async t=>{
  const {mixer,context}=interactive(t);
  mixer.cue('spin');
  mixer.cancelGestures();
  await tick();
  assert.equal(context.sources.length,0);
  mixer.cue('spin');
  assert.equal(context.sources.length,1);
  assert.equal(context.sources[0].length,recordings.clips.get('skyline-spin').duration);
});
