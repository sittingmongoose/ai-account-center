import test from 'node:test';
import assert from 'node:assert/strict';
import { instrument } from '../hologram/orchestra.js';
import { orchestra, sampleRate } from '../hologram/sound-bank.js';
import { soundscape } from '../hologram/audio.js';
import { scoreSpace } from '../hologram/score-space.js';
import { barSeconds, prepareOpening, scoreBar } from '../hologram/score.js';
import { scenes } from '../hologram/score-scenes.js';

const pitch = note => 440 * Math.pow(2,(note-69)/12);

function renderer() {
  const nodes = [], buffers = [];
  const parameter = () => ({
    value: 0, events: [],
    setValueAtTime(value, time) { this.events.push([value,time]); },
    linearRampToValueAtTime(value, time) { this.events.push([value,time]); },
    setValueCurveAtTime(curve, time, length) {
      this.events.push([curve[0], time],[curve.at(-1), time+length]);
    },
  });
  const node = data => ({
    ...data,
    connect(target) { this.bus=target; return target; },
    disconnect() { this.bus=null; },
  });
  return {
    nodes, buffers,
    createBuffer(channels, size, rate) {
      assert.equal(channels, 1);
      assert.equal(rate, 24000);
      const data = new Float32Array(size);
      buffers.push(data);
      return { duration:size/rate,getChannelData:()=>data };
    },
    createBufferSource() {
      const source = node({
        playbackRate:parameter(), detune:parameter(),
        start(time) { this.begin=time; },
        stop(time) { this.end=time; },
      });
      nodes.push(source);
      return source;
    },
    createPeriodicWave() { return {}; },
    createOscillator() {
      return Object.assign(this.createBufferSource(),{frequency:parameter(), setPeriodicWave(){}});
    },
    createGain: () => node({ gain:parameter() }),
    createStereoPanner: () => node({ pan:parameter() }),
  };
}

function roomStudio() {
  const context=renderer(), record=context.createBuffer;
  const halls=[], responses=[],fades=[];
  const stage=()=>({gain:{},Q:{},frequency:{},connect(node){return node;},disconnect(){}});
  Object.assign(context, {
    halls,responses,fades,state:'running',sampleRate:48000,currentTime:0,destination:stage(),
    createBiquadFilter:stage,
    createDynamicsCompressor:()=>({...stage(),threshold:{},knee:{},ratio:{}}),
    createGain:()=>({...stage(),context,gain:{setTargetAtTime(...args){fades.push(args);},setValueAtTime(){},linearRampToValueAtTime(){}}}),
    createBuffer(channels,size,rate) {
      if (channels===1) return record(channels,size,rate);
      const samples=[new Float32Array(size),new Float32Array(size)];
      responses.push(samples);
      return {getChannelData:i=>samples[i],duration:size/rate};
    },
    createConvolver() {
      const space=stage();
      halls.push(space);
      return space;
    },
    async close() { context.state='closed'; },
  });
  return context;
}

test('preparing each next score creates no voices, plays each first note from cache and reuses one untouched hall',()=>{
  for (const kind of Object.keys(scenes)) {
    const context=roomStudio();
    for (let i=0;i<2;i++) {
      const tasks=prepareOpening(context,kind);
      let more;
      do {
        const count=context.buffers.length+context.halls.length+context.responses.length;
        more=!tasks.next().done;
        assert.ok(context.buffers.length+context.halls.length+context.responses.length<=count+1);
      } while (more);
    }
    assert.equal(context.halls.length,1);
    assert.equal(context.responses.length,1);
    assert.equal(context.nodes.length,0);
    const samples=context.buffers.length;
    const room=scoreSpace(context,context.destination,kind);
    scoreBar(context,room.input,.024,0,kind);
    assert.ok(context.nodes.length>0);
    assert.equal(context.buffers.length,samples,kind);
    assert.equal(context.halls.length,1);
    room.stop();
  }
});

test('a late preparation step cannot replace a live or draining room',()=>{
  const context=roomStudio();
  const prepare=prepareOpening(context,'heat');
  prepare.next();
  const live=scoreSpace(context,context.destination,'heat');
  prepare.next();
  assert.equal(context.halls.length,1);
  live.stop();
  const overlap=scoreSpace(context,context.destination,'heat');
  assert.equal(context.halls.length,2);
  overlap.stop();
});

test('redirect, mute and closing the exhibition cancel preparation without any stale scheduled notes',()=>{
  const context=roomStudio(), timers=new Map();
  const before=[globalThis.AudioContext,globalThis.setTimeout,globalThis.clearTimeout];
  const ui={sound:{},music:{checked:true},ambience:{},sounds:{},audioError:{},audioStatus:{}};
  const mixer=soundscape({ui,toggle(){}},()=>true,()=>{},()=>['deck','heat']);
  try {
    globalThis.AudioContext=class { constructor() { return context; } };
    globalThis.setTimeout=(fn,delay)=>{timers.set(fn,delay);return fn;};
    globalThis.clearTimeout=fn=>timers.delete(fn);
    const next=()=>{
      const fn=[...timers.keys()].sort((a,b)=>timers.get(a)-timers.get(b))[0];
      timers.delete(fn);
      fn();
      return fn;
    };
    mixer.place('skyline');
    ui.music.checked=true;
    ui.music.onchange();
    assert.equal(context.halls.length,1);
    const stale=next();
    assert.equal(context.responses.length,2);
    mixer.place('columns');
    const voices=context.nodes.length;
    stale();
    assert.equal(context.halls.length,2);
    assert.equal(context.nodes.length,voices);
    const again=next();
    ui.music.checked=false;
    ui.music.onchange();
    again();
    assert.equal(context.state,'closed');
    assert.equal(context.nodes.length,voices);
    assert.equal(timers.size,0);
  } finally {
    mixer.stop();
    [globalThis.AudioContext,globalThis.setTimeout,globalThis.clearTimeout]=before;
    if(before[0]===undefined)delete globalThis.AudioContext;
  }
});

test('muting ambience during a crossfade silences both rooms while the score stays live', t=>{
  const context=roomStudio(), before=globalThis.AudioContext;
  const ui={sound:{},music:{},ambience:{},sounds:{},audioError:{},audioStatus:{}};
  const mixer=soundscape({ui,toggle(){}},()=>true);
  const { createBuffer,createStereoPanner,createGain }=context;
  const buses=[];
  context.createBuffer=(channels,size,rate)=>{
    if (channels!==1 || rate===24000) return createBuffer(channels,size,rate);
    const data=new Float32Array(size);
    return {duration:size/rate,getChannelData:()=>data};
  };
  context.createDelay=()=>({...createGain(),delayTime:{}});
  context.createStereoPanner=()=>{
    const pan=createStereoPanner();
    pan.pan.setTargetAtTime=()=>{};
    return pan;
  };
  context.createGain=()=>{
    const node=createGain();
    const changes=[];
    node.gain.setTargetAtTime=(...change)=>changes.push(change);
    buses.push(changes);
    return node;
  };
  globalThis.AudioContext=class {constructor(){return context;}};
  t.after(()=>{
    mixer.stop();
    if (before) globalThis.AudioContext=before;
    else delete globalThis.AudioContext;
  });
  mixer.place('skyline');
  ui.music.checked=ui.ambience.checked=true;
  ui.ambience.onchange();
  mixer.frame(1,true,false,0);
  context.currentTime=1;
  mixer.place('beams');
  mixer.frame(1.3,true,false,0);
  const rooms=buses.filter(events=>events[0]?.[0]===.625);
  assert.equal(rooms.length,2);
  assert.deepEqual(rooms[0].at(-1),[0,1,.136]);
  context.currentTime=1.12;
  ui.ambience.checked=false;
  ui.ambience.onchange();
  for (const events of rooms) assert.deepEqual(events.at(-1),[0,1.12,.008]);
  assert.equal(context.state,'running');
  assert.equal(ui.music.checked,true);
  assert.equal(buses.findLast(events=>events[0]?.[0]===1.08).at(-1)[0],1.08);
});

for (const switchAt of [5.65,5.81]) test(`switching at ${switchAt}s bridges to the first incoming note and rejoins after a stalled timer`, t=>{
  const context=roomStudio(), timers=new Map();
  const ui={sound:{},music:{},ambience:{},sounds:{},audioError:{},audioStatus:{}};
  const mixer=soundscape({ui,toggle(){}},()=>true);
  const before=[globalThis.AudioContext,globalThis.setTimeout,globalThis.clearTimeout];
  globalThis.AudioContext=class { constructor(){return context;} };
  globalThis.setTimeout=(fn,delay)=>{timers.set(fn,context.currentTime+delay/1000);return fn;};
  globalThis.clearTimeout=fn=>timers.delete(fn);
  t.after(()=>{
    mixer.stop();
    [globalThis.AudioContext,globalThis.setTimeout,globalThis.clearTimeout]=before;
    if(before[0]===undefined) delete globalThis.AudioContext;
  });
  function wake(at) {
    const due=[...timers].filter(([,time])=>time<=at).sort((a,b)=>a[1]-b[1]);
    assert.ok(due.length);
    context.currentTime=at;
    for (const [fn] of due) if (timers.delete(fn)) fn();
  }
  function pitches(nodes) {
    return nodes.map(node=>[node.buffer,node.playbackRate.value,node.begin.toFixed(9),node.end.toFixed(9)]);
  }
  const expected = (...args)=>{
    const start=context.nodes.length;
    scoreBar(context,{},...args);
    return pitches(context.nodes.splice(start));
  };
  mixer.place('skyline');
  ui.music.checked=true;
  ui.music.onchange();
  const first=context.nodes.length;
  wake(5.55);
  const second=context.nodes.slice(first);
  assert.equal(second.length,scenes.skyline.bars[1][1].length+scenes.skyline.bars[1][2].length+4);
  assert.ok(second.every(note=>note.begin>=6.024));
  context.currentTime=switchAt;
  const scheduled=context.nodes.length;
  mixer.place('columns');
  assert.ok(second.every(note=>note.end===switchAt));
  const [,release]=context.fades.find(([target])=>target===0);
  assert.equal(release,6.024);
  assert.equal(release,Math.min(...context.nodes.slice(scheduled).map(n=>n.begin)));
  assert.deepEqual(pitches(context.nodes.slice(scheduled)),expected(6.024,1,'columns',0,'skyline'));
  context.currentTime=8;
  const entered=context.nodes.length;
  mixer.place('heat');
  assert.equal(context.fades.findLast(([v])=>v===0)[1],8.024);
  const beforeStall=context.nodes.slice(entered);
  assert.deepEqual(pitches(beforeStall),expected(8.024,1,'heat',(8.024-6.024)*5.6/(14/3),'columns'));
  assert.ok(beforeStall.every(note=>note.begin>=8.024));
  const rejoin=context.nodes.length;
  wake(25.75);
  assert.deepEqual(pitches(context.nodes.slice(rejoin)),expected(25.774,4,'heat',25.774-22.424));
  const next=context.nodes.length;
  wake(27.6);
  assert.deepEqual(pitches(context.nodes.slice(next)),expected(28.024,5,'heat'));
});

test('recorded instruments decode individually and share decoded samples only within the same mix',()=>{
  const first = renderer(), second = renderer();
  const note = instrument(first,'felt',pitch(60));
  assert.equal(first.buffers.length,1);
  assert.equal(note.playbackRate.value,1);
  assert.equal(instrument(first,'felt',pitch(61)).buffer,note.buffer);
  assert.equal(first.buffers.length,1);
  assert.notEqual(instrument(second,'felt',pitch(61)).buffer,note.buffer);
  assert.ok(Math.abs(instrument(first,'felt',pitch(61)).playbackRate.value-2**(1/12))<1e-6);
});

test('all 34 orchestral recordings have clean sustained loops or natural decaying tails',()=>{
  const context=renderer();
  let bytes=0;
  for(const [name,takes] of Object.entries(orchestra)) {
    for(const [note,repeat] of takes) {
      const voice = instrument(context,name,pitch(note));
      const data = voice.buffer.getChannelData(0);
      bytes += data.byteLength;
      assert.ok(data.every(value=>Number.isFinite(value) && Math.abs(value)<4));
      assert.ok(Math.abs(data[0]) < .002 && Math.abs(voice.playbackRate.value-1)<1e-6);
      assert.ok(voice.buffer.duration>.65 && voice.buffer.duration<=3.3);
      if (!repeat) {
        assert.ok(!voice.loop && Math.abs(data.at(-1)) < .01);
        continue;
      }
      assert.ok(voice.loop);
      assert.equal(voice.loopStart*sampleRate,repeat);
      assert.equal(voice.loopEnd,voice.buffer.duration);
      assert.ok(voice.loopEnd-voice.loopStart>1.4);
      let power=0,slope=0;
      for(let i=repeat;i<data.length;i++){
        power+=data[i]**2;
        slope+=(data[i]-data[i-1])**2;
      }
      const rms=Math.sqrt(power/(data.length-repeat));
      assert.ok(rms>.42 && rms<.65);
      assert.ok(Math.abs(data.at(-1)-data[repeat]) < 3.3*Math.sqrt(slope/(data.length-repeat)));
    }
  }
  assert.equal(context.buffers.length,34);
  assert.ok(bytes < 8*1024*1024);
});

test('the entire landscape score uses the tuned samples and releases foreground voices through the supplied bus',()=>{
  const context = renderer();
  for (const kind of Object.keys(scenes)) {
    const bus = {};
    const from = context.nodes.length;
    for(let i=0;i<16;i++) scoreBar(context,bus,1+i*barSeconds(kind),i,kind);
    const notes = context.nodes.slice(from);
    assert.ok(notes.filter(n=>n.buffer).length > 96,kind);
    for(const voice of notes){
      assert.ok(voice.begin < voice.end && voice.end-voice.begin <= barSeconds(kind)+2);
      assert.equal(voice.bus.bus.bus,bus);
      const envelope=voice.bus.gain.events;
      assert.deepEqual(envelope[0],[0,voice.begin]);
      assert.deepEqual(envelope.at(-1),[0,voice.end]);
      for(let i=1;i<envelope.length;i++) {
        assert.ok(envelope[i][1]>envelope[i-1][1]);
        assert.ok(envelope[i][0]>=0 && envelope[i][0]<.18);
      }
      if(voice.buffer) assert.ok(voice.playbackRate.value>=.5 && voice.playbackRate.value<2);
      voice.onended();
      assert.equal(voice.bus,null);
    }
  }
  assert.ok(context.buffers.length<=34);
});
