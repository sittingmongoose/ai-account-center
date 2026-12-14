import { scoreSpace } from '../../../hologram/score-space.js';
import { levels, scoreLevel, scoreRelease, soundscape, soundtrackOutput } from '../../../hologram/audio.js';
import { reel } from './samples.js';
import { prepareOpening, scoreBar, barSeconds, scoreClock, scorePosition } from '../../../hologram/score.js';
import { playCue } from '../../../hologram/cues.js';
import { landscapeSpace } from '../../../hologram/landscape-space.js';
import { landscapeMix } from '../../../hologram/landscape-audio.js';

export async function sampleTiming() {
  const context=new OfflineAudioContext(2,2*48000,48000);
  const bus=context.createGain();
  const rooms=[];
  const pass=()=>reel.scenes.map(({kind})=>{
    const start=performance.now();
    const room=scoreSpace(context,bus,kind);
    const ready=performance.now();
    scoreBar(context,room.input,context.currentTime+.01,0,kind);
    const end=performance.now();
    rooms.push(room);
    const ms=n=>Math.round(n*100)/100;
    return {kind,ms:ms(end-start),room:ms(ready-start),score:ms(end-ready)};
  });
  const fresh=pass();
  bus.connect(context.destination);
  const stop=context.suspend(.21);
  const drained=context.suspend(1.21);
  const result=context.startRendering();
  await stop;
  for(const room of rooms) room.stop();
  await context.resume();
  await drained;
  const cached=pass();
  await context.resume();
  await result;
  const ahead=new OfflineAudioContext(2,48000,48000);
  const prepared=reel.scenes.map(({kind})=>{
    const tasks=prepareOpening(ahead,kind);
    let longest=0, start, done;
    do {
      start=performance.now();
      done=tasks.next().done;
      longest=Math.max(longest,performance.now()-start);
    } while (!done);
    start=performance.now();
    const space=scoreSpace(ahead,ahead.destination,kind);
    scoreBar(ahead,space.input,.01,0,kind);
    const ms=Math.round((performance.now()-start)*100)/100;
    return {kind,ms,longest:Math.round(longest*100)/100};
  });
  await ahead.startRendering();
  return {fresh,cached,prepared};
}

async function changeScore(route) {
  const rate=48000, context=new OfflineAudioContext(2,7*rate,rate);
  const change=context.suspend(5.65);
  const late=route==='redirect'||route==='direct' ? context.suspend(5.82) : null;
  let active=true;
  const live=globalThis.AudioContext;
  const ui={sound:{},music:{},ambience:{},sounds:{},audioError:{},audioStatus:{}};
  const mix=soundscape({ui,toggle(){}},()=>active);
  try {
    globalThis.AudioContext=class {
      constructor() {
        return new Proxy(context,{set(source,key,value){source[key]=value;return true;},get(source,key){
          if(key==='state') return 'running';
          if(key==='close') return async()=>{};
          const value=source[key];
          return typeof value==='function' ? value.bind(source) : value;
        }});
      }
    };
    mix.place('skyline');
    ui.music.checked=true;
    ui.music.onchange();
    globalThis.AudioContext=live;
    const rendered=context.startRendering();
    await change;
    if(route==='steady') ui.music.onchange();
    if(route==='inactive') active=false;
    if(route==='redirect') mix.place('ring');
    if(route==='normal'||route==='inactive') mix.place('beams');
    await context.resume();
    if(late){
      await late;
      mix.place('beams');
      await context.resume();
    }
    const stereo=await rendered;
    const levels=[];
    for(let window=0;window<13;window++){
      const start=Math.round((5.45+window*.08)*rate);
      const span=Math.round(.08*rate);
      let energy=0;
      for (const channel of [0,1]) {
        const samples=stereo.getChannelData(channel);
        for (let i=start;i<start+span;i++) energy+=samples[i]*samples[i];
      }
      levels.push(Math.sqrt(energy/(span*2)));
    }
    return {levels,stereo};
  } finally {
    globalThis.AudioContext=live;
    mix.stop();
  }
}

export async function downbeatHandoff() {
  const {levels}=await changeScore('normal');
  const {levels:steady}=await changeScore('steady');
  const direct=await changeScore('direct'), redirect=await changeScore('redirect');
  const {levels:inactive}=await changeScore('inactive');
  let error=0,energy=0;
  for(const channel of [0,1]){
    const a=direct.stereo.getChannelData(channel), b=redirect.stereo.getChannelData(channel);
    for(let i=6*direct.stereo.sampleRate;i<a.length;i++){
      error+=(a[i]-b[i])**2;
      energy+=a[i]*a[i];
    }
  }
  return {levels,steady,difference:Math.sqrt(error/energy),silent:Math.max(...inactive.slice(6))};
}

export async function reuseTail() {
  const rate=48000, context=new OfflineAudioContext(2,rate*3,rate);
  const bus=context.createGain();
  bus.connect(context.destination);
  const negative=context.createGain();
  negative.gain.value=-1;
  negative.connect(bus);
  function impulse(room,when,amplitude) {
    const source=context.createBufferSource();
    source.buffer=context.createBuffer(1,1,rate);
    source.buffer.getChannelData(0)[0]=amplitude;
    source.connect(room.input);
    source.start(when);
  }
  const first=scoreSpace(context,bus,'ribbon');
  impulse(first,.0625,1);
  const retire=context.suspend(.154), borrow=context.suspend(1.21);
  const rendered=context.startRendering();
  await retire;
  first.stop();
  const overlap=scoreSpace(context,bus,'ribbon');
  impulse(overlap,.375,.125);
  await context.resume();
  await borrow;
  overlap.stop();
  const warmed=scoreSpace(context,bus,'ribbon');
  const clean=scoreSpace(context,negative,'ribbon');
  impulse(warmed,1.5,.5);
  impulse(clean,1.5,.5);
  await context.resume();
  const samples=await rendered;
  const windows=[[.128,.15],[.17,.36],[.45,.51],[1.24,1.48],[1.5,3]];
  return windows.map(([from,to])=>{
    let peak=0;
    for(let ch=0;ch<2;ch++) {
      const p=samples.getChannelData(ch);
      for(let i=Math.ceil(from*rate);i<to*rate;i++) peak=Math.max(peak,Math.abs(p[i]));
    }
    return peak;
  });
}

export async function siteResponses() {
  const rate=48000, frames=rate/2, kinds=reel.scenes.map(scene=>scene.kind);
  const context=new OfflineAudioContext(2,frames*kinds.length,rate);
  for(const [index,kind] of kinds.entries()){
    const room=landscapeSpace(context,context.destination,kind);
    const start=index*.5;
    room.mix(start,true,0,false);
    room.mix(start+.285,false,0,true);
    for(const offset of [.055,.315]){
      const source=context.createBufferSource();
      source.buffer=context.createBuffer(1,1,rate);
      source.buffer.getChannelData(0)[0]=1;
      source.connect(room.input);
      source.start(start+offset);
    }
  }
  const audio=await context.startRendering();
  return kinds.map((kind,index)=>{
    const points=[0,1].map(channel=>audio.getChannelData(channel).subarray(index*frames,(index+1)*frames));
    const channels=points.map((samples,channel)=>{
      let peak=0, sample=0, late=0;
      for(let i=0;i<samples.length;i++){
        const value=Math.abs(samples[i]);
        if(value>peak){peak=value;sample=i;}
        if(i>rate*.315) late=Math.max(late,value);
      }
      return {peak,time:sample/rate-.055,cross:Math.abs(points[1-channel][sample]),late};
    });
    return {kind,channels};
  });
}

export async function mixdown(save, shots=reel) {
  const rate=48000;
  const frames=rate*shots.seconds;
  const duration=frames*shots.scenes.length;
  const context=new OfflineAudioContext(2,duration,rate);
  const limiter=soundtrackOutput(context);
  let now=0;
  const clock={
    get currentTime(){return now;},
    createGain:()=>context.createGain(),
    createBiquadFilter:()=>context.createBiquadFilter(),
    createDelay:max=>context.createDelay(max),
    createStereoPanner:()=>context.createStereoPanner(),
    createBufferSource:()=>context.createBufferSource(),
    createBuffer:(...options)=>context.createBuffer(...options),
  };
  const final=duration/rate;
  const motionRate=shots.rate ?? 60;
  const clocks=[];
  for (const [i,{kind}] of shots.scenes.entries()) {
    const ready=i*shots.seconds+.024;
    const step=scoreClock(clocks.at(-1),kind,ready);
    clocks.push({...step,...scorePosition(step.origin,ready,kind)});
  }
  function track(level,start,end,handoffAt) {
    const node=context.createGain();
    const gain=node.gain;
    gain.value=0;
    gain.setTargetAtTime(level,start,start===0?.042:.124);
    if (end!==undefined) {
      const handoff=handoffAt!==undefined;
      const at=handoff ? handoffAt : end===final ? end-.98 : end;
      gain.setTargetAtTime(0,at,handoff ? scoreRelease : .136);
    }
    node.connect(limiter);
    return node;
  }
  let location, player, environment, lastClock;
  const sounds=track(levels.sounds,0,final);
  for (const [i,shot] of shots.scenes.entries()) {
    const {kind}=shot;
    const start=i*shots.seconds, end=start+shots.seconds;
    now=start;
    const expression=context.createGain();
    expression.connect(track(levels.music,start,end,clocks[i+1]?.when));
    const music=scoreSpace(context,expression,kind).input;
    let volume=1;
    let {index,when,elapsed,origin}=clocks[i];
    let from=shots.scenes[i-1]?.kind;
    while (when<(end===final ? end-.98 : end)) {
      const cancel=scoreBar(context,music,when,index,kind,elapsed,from);
      if (end!==final) cancel(end);
      when=origin+barSeconds(kind)*++index;
      elapsed=0;
      from=undefined;
    }
    const cue=(name,at)=>playCue(context,sounds,name,start+at+.008,1,kind);
    cue(i===0?'replay':'chart',0);
    if (shot.tap) cue('tap',shot.tap);
    const approach=shot.approach ?? (shot.detail ? 3.24 : 4.1);
    const returnAt=shot.returnAt ?? (shot.detail ? 6.58 : 6.64);
    if (shot.spread) { cue('expand',approach); cue('collapse',returnAt); }
    if (shot.detail) { cue('tap',approach); cue('tap',returnAt); }
    for (let step=0; step<shots.seconds*motionRate; step++) {
      const time=step/motionRate;
      now=start+time;
      const frame=shots.moments?.[i*shots.seconds*motionRate+step];
      const place=frame?.kind ?? kind;
      const at=frame?.clock ?? shot.clock+time;
      if (place!==location) {
        if (environment) environment.gain.setTargetAtTime(0,now,.136);
        environment=track(levels.ambience,now,place===shots.scenes.at(-1).kind ? final : undefined);
        player=landscapeMix(clock,environment,place);
        location=place;
      } else if (frame && step && at-lastClock<1/24-.00001) continue;
      lastClock=at;
      const span=Math.PI*time/shots.seconds;
      const turn=(shot.turn||0)*Math.sin(span)*Math.sin(span*2);
      const detail=shot.detail && time>=approach && time<returnAt ? 1 : 0;
      const level=scoreLevel(kind,at,place===kind,detail);
      if(level!==volume) expression.gain.setTargetAtTime(level,now,level<.6?.022:.15);
      volume=level;
      player.frame(at,true,detail,turn,frame?.pan??shot.pan?.[step],frame?.levels??shot.levels?.[step]);
    }
  }
  const audio=await context.startRendering();
  const result=[];
  const left=audio.getChannelData(0),right=audio.getChannelData(1);
  for (const [i,shot] of shots.scenes.entries()) {
    let peak=0,squares=0,difference=0,spike=0;
    function impulse(samples,j) {
      const a=samples[j]-samples[j-1],b=samples[j]-samples[j+1];
      return a*b>0 ? Math.min(Math.abs(a),Math.abs(b)) : 0;
    }
    for (let j=i*frames;j<(i+1)*frames;j++){
      peak=Math.max(peak,Math.abs(left[j]),Math.abs(right[j]));
      squares+=left[j]**2+right[j]**2;
      difference+=(left[j]-right[j])**2;
      if(j && j+1<duration) spike=Math.max(spike,impulse(left,j),impulse(right,j));
    }
    result.push({kind:shot.kind,spike,rms:Math.sqrt(squares/frames/2),peak,stereo:Math.sqrt(difference/frames)});
  }
  if (save) {
    const data=new Int16Array(duration*2);
    for(let j=0;j<duration;j++) {
      data[j*2]=Math.round(left[j]*32767);
      data[j*2+1]=Math.round(right[j]*32767);
    }
    window.stereoMix=new Uint8Array(data.buffer);
  }
  return result;
}
