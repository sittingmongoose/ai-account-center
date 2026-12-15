import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { reel } from './samples.js';

const directory=new URL('../../../../target/holo-work/',import.meta.url);

function recordedTour(name) {
  if (!name) return;
  if (!/^[a-zA-Z0-9-]+$/.test(name)) throw new Error('Invalid tour identifier');
  const trace=JSON.parse(readFileSync(new URL(name+'.json',directory),'utf8'));
  if (trace.reel) {
    const {scenes,seconds}=trace.reel;
    const {moments,rate}=trace;
    const channels=(value,count=2)=>Array.isArray(value) && value.length===count && value.every(p=>Number.isFinite(p) && Math.abs(p)<=1);
    if (!(Number.isInteger(rate) && rate>=24 && rate<=120 && seconds===reel.seconds &&
      scenes.length===reel.scenes.length && scenes.every((scene,i)=>
        Object.entries(reel.scenes[i]).every(([key,value])=>scene[key]===value)) &&
      moments.length===rate*seconds*scenes.length)) throw new Error('Incomplete native audio recording');
    moments.forEach(({kind,clock,pan,levels},i)=>{
      const shot=Math.floor(i/(seconds*rate));
      const t=i%(seconds*rate)/rate;
      const outgoing=shot>0 && t<.22*1.8;
      const current=scenes[outgoing ? shot-1 : shot];
      const expected=current.clock+t+(outgoing ? seconds-1/rate : 0);
      if (kind!==current.kind || !Number.isFinite(clock) || Math.abs(clock-expected)>.00001 ||
        !channels(pan,({columns:4,beams:4,stack:3,heat:3,ribbon:3})[kind]??2) || ((kind==='heat'||kind==='skyline'||levels!==undefined) && !channels(levels))) {
        throw new Error('Invalid presented location sound at frame '+i+' of '+current.kind);
      }
    });
    return {scenes,seconds,moments,rate};
  }
  const {scenes,seconds}=trace;
  const frames=seconds*60;
  if ((seconds!==reel.seconds && seconds!==8) || scenes.length!==reel.scenes.length ||
      !scenes.every(({kind,pan,clock,turn},i)=>kind===reel.scenes[i].kind && Number.isFinite(clock) &&
        Number.isFinite(turn) && pan.length===frames && pan.every((pair,frame)=>
          pair===null ? i>0 && frame<.4*60 :
          Array.isArray(pair) && pair.length===2 && pair.every(p=>Number.isFinite(p) && Math.abs(p)<=1)))) {
    throw new Error('Expected a complete stereo position trace for each rendered scene');
  }
  return {scenes,seconds};
}

async function writeMix(t,filename) {
  const count=await t.page.evaluate(()=>window.stereoMix.length);
  const parts=[];
  for(let i=0;i<count;i+=524288){
    const encoded=await t.page.evaluate(i=>window.stereoMix.subarray(i,i+524288).toBase64(),i);
    parts.push(Buffer.from(encoded,'base64'));
  }
  mkdirSync(directory,{recursive:true});
  writeFileSync(new URL(filename,directory),Buffer.concat(parts));
}

async function openStudio(t) {
  const cwd=fileURLToPath(new URL('.',import.meta.url));
  const body=execFileSync('bun',['build','./soundtrack.js','--target=browser'],{cwd,maxBuffer:5_000_000});
  await t.page.route('**/soundtrack.js',route=>route.fulfill({body,contentType:'text/javascript'}));
  await t.page.route('**/pkg/*/*.mp3',route=>{
    const {pathname}=new URL(route.request().url());
    const file=pathname.split('/').at(-1);
    if(!/^(?:touch|(?:field|score)-[a-z]+)\.mp3$/.test(file)) return route.abort();
    const body=readFileSync(new URL('../../../hologram/recordings/'+file,import.meta.url));
    const hash=createHash('sha256').update(body).digest('hex').slice(0,12);
    if(pathname!=='/pkg/'+hash+'/'+file) return route.abort();
    return route.fulfill({body,contentType:'audio/mpeg'});
  });
  await t.goto('/');
  return t.args.mixdown==='1'||t.args.mixdown===1;
}

export const tests={
  async 'Hologram score preparation, handoffs and the acoustics of eight rooms'(t) {
    await openStudio(t);
    const timing=await t.page.evaluate(async ()=>(await import('/soundtrack.js')).sampleTiming());
    console.log('Music preparation times',JSON.stringify(timing));
    await t.check('First use and cached replay cover the same eight score openings',
      timing.cached.length===8 && timing.fresh.every(({kind,ms},i)=>kind===timing.cached[i].kind && ms>=0 && timing.cached[i].ms>=0 &&
        timing.fresh[i].rms>.004 && Math.abs(timing.fresh[i].rms-timing.cached[i].rms)<.00001));
    await t.check('Each prepared opening can play with its continuous room and recorded instruments',
      timing.prepared.length===8 && timing.prepared.every(({kind,ms,longest,duration},i)=>kind===timing.fresh[i].kind && ms>=0 && longest>=0 && duration>110));
    const {levels:bridge,steady,difference:redirectDelta,silent}=await t.page.evaluate(async ()=>(await import('/soundtrack.js')).downbeatHandoff());
    console.log('Skyline to Harbor near the downbeat',JSON.stringify({bridge,steady,redirectDelta,silent}));
    await t.check('Music carries the last 350 ms of Skyline into the first Harbor chord',
      bridge.length===13 && bridge[0]>.005 && Math.min(...bridge.slice(2))>.33*Math.min(...bridge.slice(0,2)),
      JSON.stringify(bridge));
    await t.check('The score crosses the bar with the same audible sustain as uninterrupted Skyline',
      steady.length===13 && Math.min(...bridge.slice(2))>.56*Math.min(...steady.slice(2)),JSON.stringify({bridge,steady}));
    await t.check('A silent intermediate scene leaves the same harmony as switching straight to the port',
      redirectDelta<.001,JSON.stringify(redirectDelta));
    await t.check('Leaving a page before the next chord cuts all music connections',silent<1e-6,JSON.stringify(silent));
    const response=await t.page.evaluate(async ()=>(await import('/soundtrack.js')).reuseTail());
    const [early,silence,overlap,drained,difference]=response;
    await t.check('A returning score leaks no previous notes and matches a fresh stereo decode',
      early>.001 && overlap>.0001 && Math.max(silence,drained,difference)<1e-6,JSON.stringify(response));
    const sites=await t.page.evaluate(async ()=>(await import('./soundtrack.js')).siteResponses());
    const peaks=sites.map(({channels})=>channels.map(c=>c.time));
    await t.check('Each setting has two distinct wall returns in the stereo field, silent when paused',
      sites.length===8 && new Set(peaks.map(pair=>pair.join())).size===8 &&
      sites.every(({channels:[l,r]})=>Math.abs(l.time-r.time)>.01 &&
        [l,r].every(c=>c.time>.012 && c.time<.22 && c.peak>.002 && c.peak<.15 && c.cross<c.peak*.22 && c.late<.0001)),
      JSON.stringify(sites));
    const times=kind=>peaks[sites.findIndex(scene=>scene.kind===kind)];
    await t.check('The alley sounds enclosed and the returning call spans the canyon',
      Math.max(...times('deck'))<.03 && Math.min(...times('stack'))>.11,JSON.stringify(peaks));
  },
  async 'Hologram score and timed weather stay balanced through eight animated scenes'(t) {
    const save=await openStudio(t);
    const tour=recordedTour(t.args.motion);
    const levels=await t.page.evaluate(async ({save,tour})=>
      (await import('/soundtrack.js')).mixdown(save,tour),{save,tour});
    await t.equal('All eight music and ambient arrangements rendered',levels.length,8);
    for(const {kind,rms,peak,stereo} of levels) {
      await t.check(kind+' has distinct stereo channels, audible sound and no overload',
        rms>.009 && rms<.17 && peak<.95 && peak>.03 && stereo>.002,JSON.stringify({rms,peak,stereo}));
    }
    await t.check('A mid-note entry never sends a single sample through at full gain',
      levels.every(scene=>scene.spike<.25),JSON.stringify(levels.map(({kind,spike})=>[kind,spike])));
    console.log('Stereo master levels',JSON.stringify(levels));
    if(save) await writeMix(t,'soundtrack.s16');
  },
  async 'Hologram score follows a complete train arrival and departure at West Hall'(t) {
    const save=await openStudio(t);
    const [train]=await t.page.evaluate(async save=>(await import('/soundtrack.js')).mixdown(save,
      {seconds:19,scenes:[{kind:'skyline',clock:0}]}),save);
    await t.check('West Hall arrival, boarding and departure stay within the stereo mix',
      train.rms>.009 && train.rms<.17 && train.peak<.95 && train.peak>.03 && train.stereo>.002,JSON.stringify(train));
    if(save) await writeMix(t,'west-hall.s16');
  },
};
