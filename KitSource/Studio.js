import { manipulation } from '../web-dashboard/hologram/direct.js';
const gestureReport=motion=>window.webkit.messageHandlers.studio.postMessage({motion,version,replay,channel});
let channel=0,request=0,last=0,reduced=false,lastMotion;
const direct=manipulation({
  hit(x,y){ gestureReport({hit:[x,y]}); },
  cue(kind,direction){ if(enabled) sound.cue(kind,direction); },
  cancelGestures(){ if(enabled) sound.cancelGestures(); },
  changed(){}
});
function resetHands(id) {
  channel=id;
  if(request) cancelAnimationFrame(request);
  request=last=0;
  lastMotion=null;
  direct.cancel(true);
}
function move(now) {
  request=0;
  const state=direct.sample(now,last ? Math.max(0,now-last) : 9,reduced);
  last=now;
  const {angle,lift,spread,pointer}=state;
  if(!lastMotion||lastMotion.angle!==angle||lastMotion.lift!==lift||lastMotion.spread!==spread||
     lastMotion.pointer?.x!==pointer?.x||lastMotion.pointer?.y!==pointer?.y) {
    lastMotion={angle,lift,spread,pointer};
    gestureReport(lastMotion);
  }
  if(state.active) request=requestAnimationFrame(move);
  else last=0;
}
function acceptHand(data) {
  if(data.channel!==channel) return;
  if(data.toggle) direct.expand(!direct.expanded);
  else direct.accept(data.kind,{...data,time:performance.now()});
  if(!request) request=requestAnimationFrame(move);
}
import { soundscape } from '../web-dashboard/hologram/audio.js';
const node = id => document.getElementById(id);
const keys = ['music', 'ambience', 'sounds'];
const ui = Object.fromEntries([...keys,'sound','audioStatus','audioError'].map(id => [id,node(id)]));
const mix = node('mix');
const options = node('options');
const controls = node('controls');
const status = node('status');
let enabled=false,active=true,place,version=0,replay=0;
const trial = window.duoTrial ?? {};
let backend = trial.backend ?? 'web', preset = trial.mix ?? 'full', revision = 0;
let desired = keys.filter(key => preset === 'full' || key === preset);
let webIdle, trackedContext, sound;
const idleMix = () => preset === 'idle' || preset === 'suspended';
const latencyHint = trial.hint ?? 'interactive';
const native = () => backend === 'native' || backend === 'reopen';
const notify = packet => window.webkit.messageHandlers.studio.postMessage(packet);
function report() {
  window.webkit.messageHandlers.studio.postMessage({
    backend, revision, idle: enabled && idleMix(), enabled, ambience: enabled && ui.ambience.checked, music: enabled && ui.music.checked,
    taps: enabled && ui.sounds.checked, expanded: !options.hidden, failed: !ui.audioError.hidden
  });
}
function show(expanded) {
  controls.hidden=expanded;
  options.hidden=!expanded;
  mix.setAttribute('aria-expanded',String(expanded));
  report();
}
function toggle(key, on) {
  enabled=on;
  if (!on) trackedContext=undefined;
  ui.sound.setAttribute('aria-pressed',String(on));
  ui.sound.setAttribute('aria-label',on?'Mute sound':'Play sound');
  status.textContent=on?'On':'Off';
  ui.sound.title=on?'Mute sound':'Play sound';
}
function describe(context) {
  const info = {rate:context.sampleRate, state:context.state, latencyHint};
  for (const key of ['baseLatency','outputLatency']) if (Number.isFinite(context[key])) info[key]=context[key];
  return info;
}
async function observeBank(context, key, kind, signal, read, admit) {
  const before = performance.now();
  const bank = await openBank(context, key, kind, signal, read, admit);
  if (bank && !signal.aborted) notify({webSound:{...describe(context), key, kind, readMS:performance.now()-before, bytes:bank.bytes, limit:trial.limit}});
  return bank;
}
function createContext() {
  const context=webIdle ?? new AudioContext({latencyHint});
  context.onstatechange=null;
  webIdle=undefined;
  if (trial.trace) trackedContext=context;
  return context;
}
window.duoTiming=()=>{
  const context=trackedContext;
  if (!trial.trace || !context || context.state!=='running') return {};
  const info={currentTime:context.currentTime,now:performance.now(),retained:web.pcm()};
  if (context.getOutputTimestamp) {
    const {contextTime,performanceTime}=context.getOutputTimestamp();
    if (Number.isFinite(contextTime) && Number.isFinite(performanceTime)) Object.assign(info,{contextTime,performanceTime});
  }
  return info;
};
const web=soundscape({ui,toggle},()=>active,report,observeBank,createContext,trial.limit,trial.cache===true);
sound=web;
const webClick=ui.sound.onclick, webChange=ui.music.onchange;
function closeIdle() {
  if (!webIdle) return;
  const context = webIdle;
  webIdle = undefined;
  context.onstatechange = null;
  context.close().catch(()=>{});
}
function switches(on) {
  revision++;
  for (const key of keys) ui[key].checked=on && desired.includes(key);
  ui.audioError.hidden=ui.audioStatus.hidden=true;
  ui.audioError.textContent=ui.audioStatus.textContent='';
  toggle('sound',on);
  report();
}
function retry(message) {
  ui.audioError.textContent=ui.audioStatus.textContent=message;
  ui.audioError.hidden=ui.audioStatus.hidden=false;
  ui.sound.setAttribute('aria-label',message);
  ui.sound.title=message;
  status.textContent='Retry';
}
function idle() {
  try {
    const context=webIdle=new AudioContext({latencyHint});
    const suspended=preset==='suspended';
    switches(true);
    const failed=()=>{
      if (webIdle!==context) return;
      closeIdle();
      switches(false);
      retry('Idle audio paused. Tap to retry.');
    };
    context.resume().then(()=>{
      if (webIdle===context && suspended) return context.suspend();
    }).then(()=>{
      if (webIdle!==context) return;
      const expected=suspended?'suspended':'running';
      if (context.state!==expected) return failed();
      notify({webSound:{...describe(context),idle:true}});
      context.onstatechange=()=>{if(context.state!==expected)failed()};
    },failed);
  } catch {
    closeIdle();
    switches(false);
    retry('Idle audio unavailable. Tap to retry.');
  }
}
const control={
  cue(name,direction=1) {
    if (enabled && ui.sounds.checked) notify({nativeCue:name,direction,version,replay,channel,revision});
  },
  cancelGestures() {
    if (enabled) notify({cancelGestures:true,version,replay,channel,revision});
  },
  pause(){},
  place(kind){ web.place(kind); },
  focus(value){ web.focus(value); },
  stop(){ switches(false); }
};
sound=native()?control:web;
for (const key of keys) ui[key].onchange=()=>{
  if (!active) return;
  const selected=keys.filter(name=>ui[name].checked);
  if (selected.length) desired=selected;
  preset='custom';
  if (!selected.length) closeIdle();
  if (native()) switches(selected.length>0);
  else webChange();
};
ui.sound.onclick=()=>{
  if (!active || !place) return;
  if (enabled) {
    if (webIdle) { closeIdle(); switches(false); }
    else sound.stop();
    return;
  }
  if (native()) return switches(true);
  if (idleMix()) return idle();
  if (preset==='full') return webClick();
  for (const key of keys) ui[key].checked=desired.includes(key);
  webChange();
};
window.duoFailure=event=>{
  if (!native() || !enabled || revision!==event.revision) return;
  if (event.channel && keys.includes(event.channel)) {
    ui[event.channel].checked=false;
    if (keys.some(key=>ui[key].checked)) {
      retry('Recording unavailable. Turn the channel on to retry.');
      report();
      return;
    }
  }
  if (event.fallback) {
    backend='web';
    sound=web;
    if (!idleMix()) preset='custom';
  }
  switches(false);
  retry(event.fallback?'Native audio unavailable. Tap for Web Audio.':'Audio paused. Tap to retry.');
};
mix.onclick=()=>show(true);
node('close').onclick=()=>show(false);
new MutationObserver(()=>{
  if(!ui.audioError.hidden) {
    status.textContent='Retry';
    show(false);
  }
}).observe(ui.audioError,{attributes:true,attributeFilter:['hidden']});
function receive(detail) {
  if(detail.pause) {
    resetHands(-1);
    active=false;
    closeIdle();
    sound.stop();
    show(false);
    return;
  }
  if(detail.place) {
    if(detail.channel!==channel) resetHands(detail.channel??0);
    reduced=!!detail.reduced;
    active=true;
    version=detail.version;
    if(replay!==detail.replay) sound.pause(true);
    replay=detail.replay;
    place=detail.place;
    sound.place(place);
    sound.focus(detail.inspect);
  }
  if(!active || detail.version!==version || detail.replay!==replay) return;
  if(detail.resetHands!==undefined) resetHands(detail.resetHands);
  if(detail.hand) acceptHand(detail.hand);
  if(!native() && detail.cue) sound.cue(detail.cue,detail.direction);
  if(detail.focus!==undefined) sound.focus(detail.focus);
  if(!native() && Number.isFinite(detail.audioClock))
    sound.frame(Number.isFinite(detail.soundTime)?detail.soundTime:detail.audioClock,
      detail.playing,detail.inspect,detail.turn,detail.soundPan,detail.soundLevels,detail.soundKind??place);
}
window.landscapeSound=receive;
window.addEventListener('pagehide',()=>receive({pause:true}));
window.webkit.messageHandlers.studio.postMessage({ready:true});
import { openBank } from '../web-dashboard/hologram/landscape-samples.js';
import { reels } from '../web-dashboard/hologram/recordings.js';
import { score } from '../web-dashboard/hologram/score.js';
import { playCue } from '../web-dashboard/hologram/cues.js';
import { landscapeMix } from '../web-dashboard/hologram/landscape-audio.js';

async function proof(kind,rate) {
  const ac=new OfflineAudioContext(2,Math.floor(rate*2.8),rate);
  const before=performance.now();
  const signal=new AbortController().signal;
  const song=await openBank(ac,'music',kind,signal);
  const music=performance.now();
  const field=await openBank(ac,'ambience',kind,signal);
  const weather=performance.now();
  const touch=await openBank(ac,'sounds',kind,signal);
  const interaction=performance.now();
  const scene=ac.createGain();
  const bus=ac.createGain();
  bus.connect(ac.destination);
  scene.connect(ac.destination);
  scene.gain.value=0;
  scene.gain.setValueAtTime(.76,.96);
  scene.gain.setValueAtTime(0,1.78);
  bus.gain.setValueAtTime(0,.92);
  const play=score(ac,scene,song,kind,.96);
  const clock={get currentTime(){return moment;},createGain:()=>ac.createGain(),createDelay:v=>ac.createDelay(v),createBiquadFilter:()=>ac.createBiquadFilter(),createBufferSource:()=>ac.createBufferSource(),createBuffer:(...args)=>ac.createBuffer(...args),createStereoPanner:()=>ac.createStereoPanner()};
  let moment=0;
  const layers=landscapeMix(clock,bus,kind,field);
  for (let i=0;i<29;i++) {
    moment=i/30;
    layers.frame(6+moment,true,0,0,[.22,-.24,.17,-.55],[1,1]);
  }
  playCue(ac,ac.destination,touch,'tap',1.9,1,kind);
  const sample=await ac.startRendering();
  function level(from,to) {
    let delta=0,energy=0;
    const left=sample.getChannelData(0),right=sample.getChannelData(1);
    for(let i=Math.floor(rate*from);i<Math.floor(rate*to);i++){
      delta+=(left[i]-right[i])**2;
      energy+=left[i]**2+right[i]**2;
    }
    return [Math.sqrt(energy/(2*rate*(to-from))),Math.sqrt(delta/(rate*(to-from)))];
  }
  const result={kind,rate,title:song.title,field:level(.14,.9),song:level(1.,1.77),tap:level(1.9,2.19),spans:[play.duration,field.clips.size,touch.clips.size],gap:level(1.80,1.89),ms:[music-before,weather-music,interaction-weather]};
  play.stop();
  layers.stop();
  return result;
}

async function checkAll() {
  let kind='',rate;
  const report=value=>window.webkit.messageHandlers.studio.postMessage({studioSound:value});
  try {
    for(rate of [48000,44100]){
      for(kind of Object.keys(reels.music)){
        report(await proof(kind,rate));
      }
    }
    report({complete:true});
  }catch(error){
    report({error:String(error).slice(0,180),kind,rate,stack:String(error.stack).slice(0,150)});
  }
}

if (globalThis.studioOffline) checkAll();

