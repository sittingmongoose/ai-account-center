import assert from 'node:assert/strict';
import test from 'node:test';
import { landscapeAudio as bed, landscapeMix as mix } from '../hologram/landscape-audio.js';
import { acousticStage, landscapeSample, identify } from './sound-recordings.mjs';
import { reels } from '../hologram/recordings.js';
import { tick } from './sound-fixture.mjs';
import { scoreLevel, soundscape } from '../hologram/audio.js';
import { coastLight } from '../hologram/worlds/coast-light.js';
import { bursts, strikes, storm, thunderAge } from '../hologram/worlds/eruption-clock.js';
import { eruptionLight } from '../hologram/worlds/volcano-eruption.js';

const kinds = ['skyline', 'columns', 'ribbon', 'ring', 'stack', 'deck', 'beams', 'heat'];

function landscapeAudio(context, bus, kind) {
  return bed(context, bus, kind, acousticStage(context, kind).bank);
}

function landscapeMix(context, bus, kind) {
  return mix(context, bus, kind, acousticStage(context, kind).bank);
}

function session() {
  const sources = [], buffers = [], paths = [];
  const param = () => ({
    value: 0, changes: [],
    cancelScheduledValues(at) { this.changes=this.changes.filter(change=>change[1]<at); },
    setTargetAtTime(value, at, time) {
      assert.ok(Number.isFinite(value) && at >= context.currentTime && time > 0);
      this.changes.push([value, at, time]);
      this.value = value;
    },
  });
  const node = () => ({
    outputs: [],
    connect(output) { this.outputs.push(output); this.output = output; },
    disconnect() { this.outputs.length = 0; this.output = null; },
  });
  const context = {
    currentTime: 2,
    createBuffer(channels, length, rate) {
      assert.equal(channels, 1);
      const samples = new Float32Array(length);
      buffers.push(samples);
      return { duration: length / rate, sampleRate: rate, getChannelData: () => samples };
    },
    createDelay(max) {
      const delay = { ...node(), max, delayTime: param() };
      paths.push(delay);
      return delay;
    },
    createBiquadFilter: () => ({ ...node(), frequency: param(), Q: param(), gain:param() }),
    createGain: () => ({ ...node(), gain: param() }),
    createStereoPanner: () => ({ ...node(), pan: param() }),
    createBufferSource() {
      const source = {
        ...node(), playbackRate: {},
        start(at, offset = 0) {
          assert.ok(at >= context.currentTime && offset >= 0 && offset < this.buffer.duration);
          this.startAt = at;
          this.offset = identify(context,this,offset);
          this.gain = this.output.gain;
          this.pan = this.output.output.pan;
        },
        stop(at = context.currentTime) { this.stopAt = at; },
      };
      sources.push(source);
      return source;
    },
  };
  return { context, sources, buffers, paths };
}

test('foreground reflections follow each site, clear on seek and leave the sky and score dry', () => {
  const times = {};
  for (const kind of kinds) {
    const { context, sources, paths } = session();
    const bus = {};
    const player = landscapeAudio(context, bus, kind);
    assert.equal(paths.length, 2);
    const walls = paths.map(path => path.delayTime.value);
    times[kind] = walls;
    assert.ok(Math.abs(walls[0] - walls[1]) > .01);
    const input = sources.find(s => s.output.outputs.length === 2).output.outputs[0];
    assert.equal(input.type, 'highpass');
    assert.deepEqual(input.outputs, paths);
    assert.ok(sources.filter(s => s.gain.value > 0).every(s => s.output.outputs.length === 1));
    const nodes = [input];
    let returns;
    for (const [i, path] of paths.entries()) {
      assert.ok(walls[i] > 0 && walls[i] < path.max && path.max <= .25);
      const low = path.output, gain = low.output, pan = gain.output;
      assert.equal(low.type, 'lowpass');
      assert.ok(low.frequency.value > input.frequency.value && low.frequency.value < 5000);
      assert.ok(gain.gain.value > .05 && gain.gain.value < .24);
      assert.ok(i === 0 ? pan.pan.value < -.7 : pan.pan.value > .7);
      assert.equal(pan.output.output, bus);
      if (returns) assert.equal(pan.output, returns);
      returns = pan.output;
      nodes.push(path, low, gain, pan, returns);
    }
    assert.equal(returns.gain.value, 0);
    player.frame(0, true);
    assert.equal(returns.gain.value, 1);
    context.currentTime += .05;
    player.frame(.05, true, 1);
    assert.ok(returns.gain.value > 0 && returns.gain.value < .65);
    context.currentTime += .05;
    player.frame(1, true);
    assert.equal(returns.gain.value, 0);
    for (let i = 1; i <= 7; i++) {
      context.currentTime += .04;
      player.frame(1 + i * .04, true);
      if (i * .04 < Math.max(...walls)) assert.equal(returns.gain.value, 0);
    }
    assert.equal(returns.gain.value, 1);
    player.frame(1.3, false);
    assert.equal(returns.gain.value, 0);
    player.stop();
    assert.ok(nodes.every(n => n.outputs.length === 0));
  }
  assert.equal(new Set(Object.values(times).map(v => v.join())).size, kinds.length);
  assert.ok(Math.max(...times.deck) < Math.min(...times.skyline));
  assert.ok(Math.min(...times.stack) > Math.max(...times.skyline));
});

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

test('all looping textures are click-free across wrap seams and free of NaN or DC offset', () => {
  const { context } = session();
  for (const kind of kinds) {
    const bank = acousticStage(context, kind);
    for (const [name, buf] of bank.clips) {
      if (!buf.loop) continue;
      const d = buf.getChannelData(0);
      let mean = 0, diff2 = 0, maxAbs = 0;
      for (let i = 0; i < d.length; i++) {
        assert.ok(Number.isFinite(d[i]), `${name} non-finite sample`);
        mean += d[i];
        maxAbs = Math.max(maxAbs, Math.abs(d[i]));
        if (i) diff2 += (d[i] - d[i - 1]) ** 2;
      }
      const diffRms = Math.sqrt(diff2 / (d.length - 1)) || 1e-6;
      const seamJump = Math.abs(d[0] - d[d.length - 1]);
      assert.ok(Math.abs(mean / d.length) < .004, `${name} DC offset too high`);
      assert.ok(maxAbs > .05 && maxAbs < .72, `${name} amplitude out of bounds: ${maxAbs}`);
      assert.ok(seamJump < diffRms * 2, `${name} wrap seam jump ${seamJump.toFixed(4)} vs diffRms ${diffRms.toFixed(4)}`);
    }
  }
});

test('each frozen scene opens with a bed and returns to it without replaying the foreground', () => {
  const { context, sources, buffers } = session();
  const destination = {};
  const owners = new Map();
  for (const kind of kinds) {
    const first = sources.length;
    const audio = landscapeAudio(context, destination, kind);
    const loops = sources.slice(first);
    const gains = () => loops.map(v => v.gain.value);
    const resting = gains();
    assert.equal(resting.filter(v => v > 0).length, 3);
    assert.ok(loops.length <= 8 && loops.every(v => v.loop && v.startAt === loops[0].startAt));
    const chain = loops.map(v => [v, v.output, v.output.output]);
    for (const [,, stereo] of chain) assert.equal(stereo.output, destination);
    let active = false;
    for (let i = 0; i < 15 * 120; i++) {
      context.currentTime += 1 / 120;
      const sun = kind === 'heat' ? [Math.max(0, 1 - Math.abs(i-600) / 600), i < 600 ? 1 : -1] : undefined;
      audio.frame(i / 120, true, 1, 0, undefined, sun);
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
    for (const {buffer} of sources.slice(first)) {
      assert.equal(owners.get(buffer) ?? kind, kind);
      owners.set(buffer, kind);
    }
    const allocated = buffers.length;
    landscapeAudio(context, destination, kind).stop();
    assert.equal(buffers.length, allocated);
  }
  assert.ok(owners.size >= 45);
  assert.equal(buffers.length,0);
  for(const {frames,channels} of Object.values(reels.ambience)) assert.ok(frames*channels*4 < 24 * 1024 * 1024);
});

test('the train, cable car, raptor, bell and horn follow the scene clock once per crossing, cancel on freeze and rearm on replay', () => {
  for (const [kind, at] of [['skyline', 5.6], ['skyline', 7.89], ['skyline', 9.17], ['skyline',10.5], ['ribbon',7.5], ['ribbon',23.5], ['ribbon',39.5], ['stack', .088 * 66], ['deck', 4.8], ['beams', (12.8 - 5) / 1.89]]) {
    const { context, sources } = session();
    const audio = landscapeAudio(context, {}, kind);
    const motion = kind === 'skyline';
    const target = motion ? new Map([[5.6,'brakes'],[7.89,'doors'],[9.17,'platform'],[10.5,'traction']]).get(at) : undefined;
    const match = v => !v.loop && (!motion || v.buffer.name===target);
    const calls = () => sources.filter(v => match(v) && v.offset < .05);
    audio.frame(at + 1, true);
    const joined = sources.filter(match);
    assert.equal(joined.length, Number(motion));
    if (motion) assert.ok(Math.abs(joined[0].offset - 1) < 1e-8);
    audio.frame(at - .05, true);
    if (motion) assert.equal(joined[0].gain.value, 0);
    assert.equal(calls().length, 0);
    for (let i = 0; i < 12; i++) {
      context.currentTime += 1 / 120;
      audio.frame(at + i / 120, true);
    }
    assert.equal(calls().length, 1, `${kind} ${at}`);
    const first = calls()[0];
    assert.ok(first.gain.value > 0);
    audio.frame(at + .11, false);
    assert.equal(first.gain.value, 0);
    assert.ok(first.stopAt > context.currentTime && first.stopAt < context.currentTime + .1);
    first.onended();
    assert.equal(first.output, null);
    audio.frame(at + .12, true);
    assert.equal(calls().length, 1);
    assert.equal(sources.filter(v => match(v) && v.gain.value > 0).length, Number(motion));
    audio.frame(at - .05, true);
    audio.frame(at + .01, true);
    assert.equal(calls().length, 2);
    audio.frame(0, true);
    assert.equal(calls()[1].gain.value, 0);
    audio.stop();
  }
});

test('the moving train resumes in sync across a delayed start, pause, seek and service wrap', () => {
  for (const [name,at] of [['brakes',5.6],['traction',10.5]]) {
    const {context,sources}=session();
    const audio=landscapeAudio(context,{},'skyline');
    const current=()=>sources.filter(src=>!src.loop && !src.stopAt && src.buffer.name===name);
    for (const [lap,offset] of [[0,.05],[1,.7],[1,.1],[1,1.45]]) {
      const time=lap*70/2.6 + at + offset;
      context.currentTime+=.4;
      audio.frame(time,true,0,0,[-.4]);
      assert.equal(current().length,1);
      const [voice]=current();
      assert.equal(voice.buffer,landscapeSample(context,name));
      assert.ok(Math.abs(voice.offset-offset)<1e-8);
      assert.equal(voice.startAt,context.currentTime);
      assert.deepEqual(voice.gain.changes[0].slice(1),[context.currentTime,.003]);
      assert.equal(voice.pan.value,-.4);
      audio.frame(time+.06,true,0,0,[.7]);
      assert.deepEqual(current(),[voice]);
      assert.equal(voice.pan.value,.7);
      if (lap===0) {
        audio.frame(time+.06,false);
        assert.equal(current().length,0);
      }
    }
    audio.frame(at+landscapeSample(context,name).duration+.01,true);
    assert.equal(current().length,0);
    audio.stop();
  }
});

test('every visible volcanic flash gets a crack and a longer rumble, including the next storm', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'ring');
  const thunder = sources.filter(s => s.buffer.name === 'boltRip' || (s.buffer.name === 'magmaVent' && s.playbackRate.value === .68));
  assert.equal(thunder.length,3);
  const level = () => Math.max(...thunder.map(v=>v.gain.value));
  let strikes = 0;
  for (let t = 0; t < 145; t += .05) {
    if (eruptionLight(t).flash < .75 || eruptionLight(t - .05).flash >= .75) continue;
    strikes++;
    audio.frame(t - .12, true);
    assert.ok(level() < .11);
    const start = t - thunderAge(t);
    assert.ok(t - start > .19 && t - start < .29);
    audio.frame(start + .219, true);
    assert.equal(sources.filter(s => s.buffer.name === 'thunderhead').length, strikes - 1);
    audio.frame(start + .253, true);
    assert.ok(level() > .25);
    const hits = sources.filter(s => s.buffer.name === 'thunderhead');
    assert.equal(hits.length, strikes);
    assert.ok(hits.at(-1).gain.value > .35);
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

test('The two breakers share the reef and lightning strikes above the vent in the projected stereo image',()=>{
  for (const [kind,when] of [['heat',1.65],['heat',4.6],['ring',12.3]]) {
    const {context,sources}=session();
    const player=landscapeAudio(context,{},kind);
    for (const [turn,pan] of [[0,[.34,.49]],[Math.PI,[-.72,-.63]]]) {
      player.frame(when+(kind==='heat'?.13:.28),true,1,turn,pan);
      const [first,second]=pan;
      if (kind==='heat') {
        assert.ok(sources[4].gain.value>.14);
        assert.equal(sources[4].pan.value,first);
        player.frame(when+.61,true,1,turn,pan);
        assert.ok(sources[5].gain.value>.08);
        assert.equal(sources[5].pan.value,second);
      } else {
        assert.ok(sources[4].gain.value>.16);
        assert.equal(sources[3].pan.value,first);
        assert.equal(sources[4].pan.value,second);
      }
      player.frame(when+2,false);
    }
    player.stop();
  }
});

test('moving train, cabin, horn and temple tones follow their owners after they start', () => {
  for (const [kind,at,index] of [['skyline',5.6,0],['skyline',10.5,0],['ribbon',7.5,1],['deck',4.8,0],['beams',(12.8-5)/1.89,0]]) {
    const {context,sources}=session();
    const player=landscapeAudio(context,{},kind);
    const first=[-.67,.86], second=[.73,-.42];
    player.frame(at-.05,true,0,0,first);
    player.frame(at+.01,true,0,0,first);
    const tone=sources.find(s=>!s.loop);
    assert.equal(tone.pan.value,first[index]);
    const level=tone.gain.value;
    context.currentTime+=.05;
    player.frame(at+.06,true,0,0,second);
    assert.equal(tone.pan.value,second[index]);
    assert.equal(tone.gain.value,level);
    const voices=sources.filter(s=>!s.loop);
    const actions=kind==='skyline' ? at===5.6 ? ['brakes'] : ['platform','traction'] :
      kind==='ribbon' ? ['arrival'] : kind==='deck' ? ['bell'] : ['horn'];
    assert.deepEqual(voices.map(s=>s.buffer.name),actions);
    assert.ok(voices.every(s=>s.pan.value===second[index]));
    if(kind==='skyline') assert.deepEqual(sources.filter(s=>s.buffer.name==='tyreSpray').map(s=>s.pan.value),[second[1],second[1]]);
    if(kind==='deck') assert.equal(sources[3].pan.value,second[1]);
    player.stop();
  }
  const {context,sources}=session();
  const storm=landscapeAudio(context,{},'columns');
  storm.frame(4,true,0,0,[-.55,.7]);
  assert.equal(sources.at(-1).pan.value,-.55);
  assert.ok(Math.abs(sources[0].pan.value-.36*.7)<1e-6);
  storm.stop();
});

test('the passing sedan carries two wheel splashes through the stereo field as water builds up', () => {
  const { context, sources } = session();
  const audio = landscapeAudio(context, {}, 'skyline');
  const [tyre, spray] = sources.filter(v=>v.buffer.name==='tyreSpray');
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

test('cable noise travels with the cabin and dies away before the doors open at either end',()=>{
  const {context,sources}=session();
  const player=landscapeAudio(context,{},'ribbon');
  const wheels=sources[3];
  for(const [arrival,side] of [[7.5,1],[23.5,-1],[39.5,1]]){
    function at(shift) {
      context.currentTime=arrival+shift+3;
      player.frame(arrival+shift,true);
      return wheels.gain.value;
    }
    const travel=at(-3);
    assert.ok(travel>.055);
    assert.ok(at(-.11)<travel*.09);
    assert.equal(at(0),0);
    assert.equal(at(2.49),0);
    assert.ok(wheels.pan.value*side>.12);
    assert.ok(at(4.72)>.055);
  }
  player.stop();
});

test('the folded picture places the tug, its wake and the cable car in stereo before their arrival cues',()=>{
  for (const [kind,at] of [['ribbon',7.5],['beams',7.8/1.89]]){
    const {context,sources}=session();
    const player=landscapeAudio(context,{},kind);
    const pair=[.38,-.27];
    player.frame(at-.06,true,0,Math.PI,pair);
    context.currentTime+=.06;
    player.frame(at,true,0,Math.PI,pair);
    const call=sources.find(source=>!source.loop);
    if(kind==='beams'){
      assert.equal(sources[3].pan.value,pair[1]);
      assert.equal(sources[4].pan.value,pair[0]);
      assert.equal(call.pan.value,pair[0]);
    }else{
      assert.equal(sources[3].pan.value,pair[0]);
      assert.equal(call.pan.value,pair[1]);
    }
    player.stop();
  }
});

test('the flame and hiss follow the visible near burner and the far burner has a separate pan',()=>{
  const {context,sources}=session();
  const player=landscapeAudio(context,{},'stack');
  const angle=-50*Math.PI/180;
  for(const pair of [[-.65,.37],[-.23,.7]]){
    context.currentTime+=.06;
    player.frame(context.currentTime,true,0,angle,pair);
    assert.deepEqual(sources.filter(source=>source.buffer.name==='burnerJet').map(source=>source.pan.value),[pair[0],pair[0],pair[1]]);
  }
  player.stop();
});

test('a half-turn mirrors local sound cues in each world without changing their energy',()=>{
  for(const [kind,when] of Object.entries({skyline:5.6,columns:6,ribbon:7.5,stack:.13,deck:4.8,
    beams:(12.8-5)/1.89,ring:12.57,heat:4.73})){
    function hear(angle){
      const {context,sources}=session();
      const player=landscapeAudio(context,{},kind);
      player.frame(when-.06,true,0,angle);
      context.currentTime+=.06;
      player.frame(when,true,0,angle);
      const levels=sources.map(({pan,gain})=>[pan.value,gain.value]);
      player.stop();
      return levels;
    }
    const front=hear(0), rear=hear(Math.PI);
    assert.equal(front.length,rear.length);
    let located=false;
    front.forEach(([pan,gain],i)=>{
      assert.equal(gain,rear[i][1],kind);
      if(gain>0 && Math.abs(pan)>.04 && Math.abs(pan+rear[i][0])<1e-6) located=true;
    });
    assert.ok(located,kind);
  }
});

test('a moving sun voices the clock in both directions and leaves the stopped surf lit',()=>{
  const {context,sources}=session();
  const player=landscapeAudio(context,{},'heat');
  const phase={time:{value:0}};
  const sky=coastLight({phase,tick(){},prepareView(){}},1);
  const bed=sources.length;
  let t=0;
  function step(live) {
    context.currentTime+=1/120;
    if(live) t+=1/120;
    sky.advance(1000/120);
    assert.equal(phase.soundLevels[0],sky.light.daylight.value);
    player.frame(t,live,0,0,undefined,phase.soundLevels);
  }
  step(true);
  const night=sources[0].gain.value;
  for(const [hour,notes] of [[12,[784,1175,1568]],[1,[1568,1175,784]]]){
    sky.set(hour);
    const before=sources.length;
    for(let i=0;i<204;i++) step(true);
    assert.deepEqual(sources.slice(before).map(s=>Math.round(s.playbackRate.value*1175)),notes);
    assert.equal(phase.soundLevels[1],0);
    if(hour===12) assert.ok(sources[0].gain.value<night);
  }
  assert.equal(sources[0].gain.value,night);
  for(const hour of [12,1]){
    sky.set(hour);
    for(let i=0;i<204;i++) step(false);
    assert.equal(sources.length,bed+6);
    assert.equal(sources[0].gain.value<night,hour===12);
  }
  player.stop();
});

test('the audible spray follows on-screen water energy separately from the nearest motor',()=>{
  const {sources,context}=session();
  const player=landscapeAudio(context,{},'skyline');
  const spray=sources.at(-1);
  for(const [t,pan,energy] of [[1.85,-.28,0],[4.6,-.76,.94],[4.65,.41,.39],[4.7,.2,0]]){
    context.currentTime=t+2;
    player.frame(t,true,.5,0,[.39,.84],[pan,energy]);
    assert.equal(spray.pan.value,pan);
    assert.equal(spray.gain.value,(.153+.085*.5)*energy);
  }
  player.frame(4.76,false,1,0,[0,0],[.5,.89]);
  assert.equal(spray.gain.value,0);
  player.stop();
});

test('thunder ducks the score around each crack only when the storm is moving and audible',()=>{
  const {sources,context}=session();
  const player=landscapeAudio(context,{},'ring');
  for(const stamp of strikes) for(const epoch of [0,storm,storm*1200]){
    const t=stamp+epoch;
    for(const near of [0,1]){
      const level=near?.68:1;
      for(const [offset,duck] of [[-.02,1],[.01,1],[.22,.55],[.41,.55],[.66,1]]){
        assert.equal(scoreLevel('ring',t+offset,true,near),level*duck);
        assert.equal(scoreLevel('ring',t+offset,false,near),level);
        assert.equal(scoreLevel('skyline',t+offset,true,near),level);
      }
    }
    context.currentTime+=1;
    player.frame(t+.253,true,1,0,[-.53,.65]);
    assert.equal(sources[4].buffer.name,'boltRip');
    assert.ok(sources[4].gain.value>.21);
    assert.equal(sources[4].pan.value,.65);
    player.frame(t+.26,false);
    assert.equal(sources[4].gain.value,0);
  }
  player.stop();
});

test('the pressure front fires once as the bolt crosses the sound delay and cancels on seek',()=>{
  const {context,sources,buffers}=session();
  const bus={};
  const player=landscapeMix(context,bus,'ring');
  const pressure=sources[0].output.output.output;
  assert.equal(pressure.output,bus);
  assert.equal(pressure.gain.value,1);
  const strikesHeard=()=>sources.filter(s=>s.buffer.name==='thunderhead');
  for(const epoch of [0,1200*storm]) for(const start of strikes) {
    const before=strikesHeard().length;
    for(let n=0;n<=7;n++){
      context.currentTime+=1/24;
      player.frame(start+epoch+n/24,true,1,0,[.18,n<7?-.61:-.32]);
      assert.equal(strikesHeard().length,before+Number(n>=6));
      if(n===6) {
        assert.ok(pressure.gain.value>1.17 && pressure.gain.value<1.35);
        assert.equal(strikesHeard().at(-1).pan.value,-.61);
      }
    }
    const impact=strikesHeard().at(-1);
    assert.equal(impact.pan.value,-.32);
    assert.equal(impact.buffer.name,'thunderhead');
    assert.ok(!impact.loop && impact.buffer.duration>5 && impact.buffer.duration<6);
    player.frame(epoch+start-.4,true);
    assert.equal(impact.stopAt,context.currentTime+.05);
    assert.equal(pressure.gain.value,1);
    player.frame(epoch+start+.27,true);
    assert.equal(strikesHeard().length,before+1);
    player.frame(epoch+start+.27,false);
    assert.equal(pressure.gain.value,1);
  }
  assert.equal(buffers.length,0);
  assert.equal(new Set(sources.filter(s=>!s.loop && s.buffer.name==='thunderhead').map(s=>s.buffer)).size,1);
  player.stop();
  assert.equal(pressure.output,null);
  assert.ok(sources.every(v=>!v.output && !v.onended));
});

test('a stationary Dial received before audio unlock sets daytime surf and an outgoing hall holds its place',async t=>{
  const {context,sources}=session();
  const before=globalThis.AudioContext;
  const ui={sound:{},music:{},ambience:{},sounds:{},audioError:{},audioStatus:{}};
  const mixer=soundscape({ui,toggle(){}},()=>true,()=>{},async (ctx,key,place)=>acousticStage(ctx,place).bank);
  let unlocked;
  const ready=new Promise(resolve=>{unlocked=resolve;});
  Object.assign(context,{
    state:'suspended',destination:{},close:async()=>{},resume:()=>ready,
    createDynamicsCompressor:()=>({threshold:{},knee:{},ratio:{},connect(){}}),
  });
  const gain=context.createGain;
  context.createGain=()=>({...gain(),context});
  globalThis.AudioContext=class {constructor(){return context;}};
  t.after(()=>{
    mixer.stop();
    if(before) globalThis.AudioContext=before;
    else delete globalThis.AudioContext;
  });
  mixer.place('heat');
  ui.ambience.checked=true;
  ui.ambience.onchange();
  mixer.frame(10,false,false,0,[.7,.4],[0,0],'heat');
  mixer.frame(10,false,false,0,[.7,.4],[1,0],'heat');
  assert.equal(sources.length,0);
  context.state='running';
  unlocked();
  await ready;
  await tick();
  assert.equal(sources.length,8);
  assert.equal(sources[0].gain.value,.17-.052);
  assert.ok(sources.every(v=>v.loop));
  mixer.place('skyline');
  mixer.pause();
  mixer.frame(10.1,true,false,0,[.7,.4],[1,0],'heat');
  mixer.frame(10.23,true,false,0,[.7,.4],[1,0],'heat');
  assert.equal(sources.length,8);
  mixer.frame(.4,true,false,0,[.7,.4],[-.45,.88],'skyline');
  await tick();
  assert.ok(sources.length>8);
  assert.equal(sources.filter(v=>v.buffer.name==='tyreSpray').at(-1).pan.value,-.45);
  assert.equal(sources.filter(v=>v.buffer.name==='tyreSpray').at(-1).gain.value,.153*.88);
  mixer.place('deck');
  const count=sources.length;
  mixer.place('stack');
  mixer.frame(.6,true,false,0,[.6,.41],[.27,.4],'skyline');
  assert.equal(sources.length,count);
  assert.equal(sources.filter(v=>v.buffer.name==='tyreSpray').at(-1).pan.value,.27);
  mixer.stop();
});

test('the sheet tears, the bale hits and hinged wood and tin rebound in order at their projected positions',()=>{
  for(const start of [0,14,1400]){
    const {context,sources}=session();
    const bed=landscapeAudio(context,{},'columns');
    const expected=[[3.3,3],[5.15,2],[7.2,2],[7.55,3]];
    const pans=[.08,-.44,.21,.67];
    let t=0;
    for(const [time,sourceIndex] of expected){
      while (t<time-.04){
        t=Math.min(t+.125,time-.04);
        context.currentTime+=.125;
        bed.frame(start+t,true,.8,0,pans);
      }
      const count=sources.length;
      context.currentTime+=.05;
      t=time+.01;
      bed.frame(start+t,true,.8,0,pans);
      const hit=sources.at(-1);
      assert.equal(sources.length,count+1);
      assert.ok(!hit.loop && hit.gain.value>.06);
      assert.equal(hit.pan.value,pans[sourceIndex]);
      context.currentTime+=.05;
      t+=.05;
      bed.frame(start+t,true,.8,0,pans.map(x=>-x));
      assert.equal(hit.pan.value,-pans[sourceIndex]);
    }
    const hits=sources.filter(s=>!s.loop && s.buffer.name!=='pump');
    assert.deepEqual(hits.map(v=>v.buffer.name),['tear','rail','rail','tin']);
    assert.notEqual(hits[0].buffer,hits[3].buffer);
    assert.equal(hits[1].buffer,hits[2].buffer);
    assert.notEqual(hits[0].buffer,hits[1].buffer);
    assert.ok(hits[1].playbackRate.value<hits[2].playbackRate.value);
    bed.frame(start+3.4,true);
    bed.frame(start+7.6,true);
    assert.ok(hits.every(s=>s.gain.value===0 && s.stopAt>context.currentTime));
    assert.equal(sources.filter(s=>!s.loop && s.buffer.name!=='pump').length,4);
    bed.stop();
  }
});

test('a moving source keeps each distinct stereo target without queuing the same position over and over', () => {
  const { context, sources } = session();
  const player = landscapeAudio(context, {}, 'ring');
  const anchor = .25;
  const next = anchor + 2 ** -25;
  const play = (seconds, x) => {
    context.currentTime = 2 + seconds;
    player.frame(seconds, true, 0, 0, [x, -.3]);
  };
  const launch = bursts[1];
  play(launch - .05, anchor);
  play(launch + .01, anchor);
  const voice = sources.find(source => !source.loop);
  assert.ok(voice);
  assert.equal(voice.pan.value, anchor);
  play(launch + .05, anchor);
  play(launch + .09, anchor + 2 ** -27);
  assert.deepEqual(voice.pan.changes, []);
  play(launch + .13, next);
  play(launch + .17, next);
  play(launch + .21, anchor);
  assert.deepEqual(voice.pan.changes.map(([value, at]) => [value, at]), [
    [next, 2 + (launch + .13)], [anchor, 2 + (launch + .21)],
  ]);
  player.stop();
});

test('fading recordings keep quiet tails and queue each change once at AudioParam precision', () => {
  const { context, sources } = session();
  const player = landscapeAudio(context, {}, 'ring');
  for (let i = 0; i < 30 * 24; i++) {
    const t = i / 24;
    context.currentTime = 2 + t;
    player.frame(t, true);
  }
  let quiet = 0;
  for (const {loop, gain} of sources) {
    if (!loop) continue;
    let previous = 0;
    for (const [value, at] of gain.changes) {
      const current = Math.fround(value);
      assert.notEqual(previous, current, 'repeated gain at ' + at);
      if (current > 0 && current < 1e-5) quiet++;
      previous = current;
    }
  }
  assert.ok(quiet > 0);
  player.stop();
});
