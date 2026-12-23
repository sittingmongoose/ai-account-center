import { once } from 'node:events';
import { createMemoryReader } from './renderer-memory.mjs';
import { reel } from './samples.js';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const dim=64;
const covered=new Set(['columns','stack','ribbon']);
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/surround.js'));";
let script;
async function open(t) {
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/surround.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/surround.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0;overflow:hidden}canvas{display:block}</style>',contentType:'text/html'}));
  await t.goto('/surround.html');
}

export const tests={
  'Occlusion of one continuous surface crossing both sides of the fold':async t=>{
    await open(t);
    const probe=await t.page.evaluate(async ()=>(await import('/surround.js')).crossing());
    const {rows,checks,bandChecks,covers,holes,held}=probe;
    const peak=(field,accept=()=>true)=>Math.max(...rows.filter(accept).map(row=>row[field]));
    const stats={checks,bandChecks,covers,holes,held,open:rows.filter(r=>r.open).length,thin:peak('thin'),thick:peak('thick'),bow:peak('bow'),asymmetry:peak('asymmetry'),physical:peak('physical'),rawBent:peak('raw',r=>r.bend),straight:peak('raw',r=>!r.bend),curved:peak('tap',r=>r.bend),
      tap:peak('tap'),residual:peak('residual'),clear:peak('raw',r=>!r.bend)};
    console.log('Joint',JSON.stringify(stats));
    if(t.args.data) writeFileSync(join(t.args.data,'joint.json'),JSON.stringify(probe));
    const message=JSON.stringify(stats);
    await t.check('Unbent glass blocks a distant plane at the same column',rows.length===240&&checks===960&&stats.clear===0,message);
    await t.check('Taps bracket the GPU edge within a pixel of the projected ray where the lip shows no wall',stats.open===96&&stats.residual<=1,message);
    await t.check('The wall of the lip looks as deep as it is on both sides of the crease',stats.thin<=1&&stats.thick<=1,message);
    await t.check('The full curve holds a tenth-width opening to half a physical pixel',bandChecks===20160&&stats.bow<=.5,message);
    await t.check('The two edges occlude a continuous sheet symmetrically',stats.asymmetry<=.5,message);
    await t.check('The GPU boundary maps to the same physical column to raster precision',stats.physical<=1.5,message);
    await t.check('The opening continues across both rows of the straight crease',stats.straight<=1,message);
    await t.check('The opening continues across the physical curved crease',stats.tap<=1,message);
    await t.check('A near sheet and a marked sheet cover the border on both sides of the crease without a gap',covers===120&&holes===0,message);
    if(t.args.shots) {
      await t.page.setViewportSize({width:320,height:220});
      await t.shot('joint','Inspect the two rows at the fold in the original 320 by 220 pixels');
    }
  },
};

async function renderer(t) {
  const session=await t.context.newCDPSession(t.page);
  const ids=new Set();
  session.on('Tracing.dataCollected',({value})=>{
    for(const event of value) if(event.name==='margin-renderer') ids.add(event.pid);
  });
  try {
    await session.send('Tracing.start',{categories:'blink.user_timing'});
    await t.page.evaluate(()=>performance.mark('margin-renderer'));
    const end=once(session,'Tracing.tracingComplete');
    await session.send('Tracing.end');
    await end;
    if(ids.size!==1) throw Error('Renderer identity unavailable');
    return [...ids][0];
  } finally {
    await session.detach();
  }
}

const layouts=[
  {width:626,height:890,flat:false},
  {width:720,height:408,flat:false},
  {width:412,height:932,flat:false},
  {width:960,height:624,flat:true},
];

for(const {kind} of reel.scenes) tests['Dark surround across views in '+kind]=async t=>{
  await open(t);
  const memory=createMemoryReader();
  try {
    const pid=await renderer(t);
    const before=await memory.read(pid);
    await t.page.evaluate(async name=>{
      window.probe=(await import('/surround.js')).sceneProbe(name);
      await window.probe.ready();
    },kind);
    const rows=[];
    for(const layout of layouts) for(const eyeIndex of layout.flat?[4]:[0,1,2,3]) for(const inspect of [false,true]) {
      const save=layout===layouts[0]&&eyeIndex===0&&inspect;
      const result=await t.page.evaluate(params=>window.probe.sample(...params),[layout,eyeIndex,inspect,save]);
      rows.push(result);
    }
    const loaded=await memory.read(pid);
    const timing=await t.page.evaluate(()=>window.probe.timing());
    const after=await memory.read(pid);
    const result={kind,rows,timing,before,loaded,after};
    if(t.args.data) writeFileSync(join(t.args.data,kind+'.json'),JSON.stringify(result));
    const bad=predicate=>rows.filter(predicate).map(({width,eyeIndex,inspect,clean,edge,detail,contrast,readings})=>({width,eyeIndex,inspect,clean,edge,detail,contrast,readings}));
    const fails=bad(r=>!r.flat&&(r.clean<=.995||r.edge>=dim));
    const unreadable=bad(r=>r.detail<=.15||!(r.contrast>0));
    console.log('Scenes',JSON.stringify({kind,views:rows.length,timing,after,fails,unreadable}));
    const bordered=covered.has(kind)?1:2;
    await t.check(kind+(bordered===1?' draws the border on the upper panel only':' retains both drawn panels')+' and leaves flat mode clear',rows.length===26&&rows.every(r=>r.draws===(r.flat?0:bordered)));
    await t.check(kind+' keeps a clean dark border under its crossing parts and never lights the edge of the screen',!fails.length,JSON.stringify(fails));
    await t.check(kind+' leaves the unobstructed subject intact',rows.every(r=>r.changed<.01),JSON.stringify(rows.map(r=>r.changed)));
    await t.check(kind+' retains light and detail inside the aperture',!unreadable.length,JSON.stringify(unreadable));
    await t.check(kind+' keeps readings in overview and clears selection during inspection',rows.some(r=>r.readings>0)&&rows.every(r=>!r.inspect||r.readings===0));
    await t.check(kind+' outputs a native 1878 by 2670 image with highlight support',rows[0].pixels[2]===1878&&rows[0].pixels[3]===2670&&rows.every(r=>r.hdr));
    await t.check(kind+' completes timed renders with a resident memory measurement',timing.batches.every(b=>b.submit>0&&b.complete>=b.submit)&&after.highWaterKiB>=loaded.rssKiB,JSON.stringify({batches:timing.batches,before,loaded,after}));
    if(t.args.shots) {
      const {width,height}=rows.find(r=>r.crop).crop;
      await t.page.setViewportSize({width,height});
      const native=await t.page.evaluate(()=>window.probe.show());
      if(t.args.data) writeFileSync(join(t.args.data,kind+'.png'),Buffer.from(native.split(',')[1],'base64'));
      await t.shot(kind+'-native','Inspect the native right-hand crease in a low left close-up');
    }
  } finally {
    await t.page.evaluate(()=>window.probe?.close());
    await memory.close();
  }
};
