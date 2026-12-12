import { levels } from '../../../hologram/audio.js';
import { reel } from './samples.js';
import { scoreBar, barSeconds } from '../../../hologram/score.js';
import { playCue } from '../../../hologram/cues.js';
import { landscapeAudio } from '../../../hologram/landscape-audio.js';

export function sampleTiming() {
  const context=new OfflineAudioContext(2,48000,48000);
  const bus=context.createGain();
  const pass=()=>reel.scenes.map(({kind})=>{
    const start=performance.now();
    scoreBar(context,bus,.01,0,kind);
    return {kind,ms:Math.round((performance.now()-start)*100)/100};
  });
  return {fresh:pass(),cached:pass()};
}

export async function mixdown(save) {
  const rate=48000;
  const frames=rate*reel.seconds;
  const duration=frames*reel.scenes.length;
  const context=new OfflineAudioContext(2,duration,rate);
  const limiter=context.createDynamicsCompressor();
  limiter.threshold.value=-7;
  limiter.ratio.value=8;
  limiter.knee.value=5;
  limiter.connect(context.destination);
  let now=0;
  const clock={
    get currentTime(){return now;},
    createGain:()=>context.createGain(),
    createStereoPanner:()=>context.createStereoPanner(),
    createBufferSource:()=>context.createBufferSource(),
    createBuffer:(...options)=>context.createBuffer(...options),
  };
  for (const [i,shot] of reel.scenes.entries()) {
    const {kind}=shot;
    const start=i*reel.seconds, end=start+reel.seconds;
    now=start;
    function track(level) {
      const node=context.createGain();
      const gain=node.gain;
      gain.value=0;
      gain.setTargetAtTime(level,start,i===0?.042:.124);
      gain.setTargetAtTime(0,end-(i===reel.scenes.length-1?.64:0),.136);
      node.connect(limiter);
      return node;
    }
    const music=track(levels.music);
    const sounds=track(levels.sounds);
    const player=landscapeAudio(clock,track(levels.ambience),kind);
    for (let k=0; start+barSeconds*k<end; k++) scoreBar(context,music,start+.024+barSeconds*k,k,kind);
    const cue=(name,at)=>playCue(context,sounds,name,start+at+.008,1,kind);
    cue(i===0?'replay':'chart',0);
    if (shot.tap) cue('tap',shot.tap);
    if (shot.spread) { cue('expand',4.1); cue('collapse',6.64); }
    if (shot.detail) { cue('tap',3.24); cue('tap',6.58); }
    for (let step=0; step<reel.seconds*60; step++) {
      const time=step/60;
      now=start+time;
      player.frame(shot.clock+time,true,shot.detail && time>=3.24 && time<6.58?1:0);
    }
  }
  const audio=await context.startRendering();
  const result=[];
  const left=audio.getChannelData(0),right=audio.getChannelData(1);
  for (const [i,shot] of reel.scenes.entries()) {
    let peak=0,squares=0,difference=0;
    for (let j=i*frames;j<(i+1)*frames;j++){
      peak=Math.max(peak,Math.abs(left[j]),Math.abs(right[j]));
      squares+=left[j]**2+right[j]**2;
      difference+=(left[j]-right[j])**2;
    }
    result.push({kind:shot.kind,rms:Math.sqrt(squares/frames/2),peak,stereo:Math.sqrt(difference/frames)});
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
