import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { defaults, defaultEye } from '../../../hologram/eye.js';
import { askedBy } from '../asked.mjs';

const names=['ring','heat','skyline','columns','beams','ribbon','deck','stack'];
const asked={cost:askedBy('scenes',names),glass:askedBy('references',names),still:askedBy('world',names,'all')};
const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/locations.js'));";
let script;

async function locationPage(t){
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/scene.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.goto('/');
}


export const tests=Object.fromEntries(names.map(name=>['Folded rendering cost for '+name,async t=>{
  if (!await asked.cost(t,name)) return;
  await locationPage(t);
  const scales=String(t.args.scales||'1,.84,.72').split(',').map(Number);
  const count=Math.min(240,Math.max(12,Number(t.args.batch||36)));
  const result=await t.page.evaluate(async params=>(await import('/scene.js')).measureLocation(params),{name,scales,count});
  await t.check(name+' completes both panel draws with local production textures and a GPU fence',
    result.length===scales.length&&result.every(r=>r.frames===count&&r.submitMs>0&&r.completedMs>=r.submitMs
      &&r.pixels[0]>955&&r.pixels[1]>1350&&r.pixels[2]===1878&&r.pixels[3]===2670&&r.assets>0),JSON.stringify(result));
  console.log('GPU batch (not display fps)',JSON.stringify(result,(_,v)=>typeof v==='number'?Number(v.toFixed(3)):v));
}]));

for(const name of names)tests['Live shadow and frozen surface agreement in '+name]=async t=>{
  await locationPage(t);
  const rows=await t.page.evaluate(async name=>(await import('/scene.js')).compareShadowFrames(name),name);
  await t.check(name+' covers full images, motion, hinge and close-up',rows.length===14&&rows.every(r=>r.pixels===540*768)
    &&rows.some(r=>r.x&&r.inspect)&&rows.some(r=>r.scheduled===1),JSON.stringify(rows));
  await t.check(name+' repeats every forced shadow render exactly',rows.every(r=>!r.drift),JSON.stringify(rows.filter(r=>r.drift)));
  await t.check(name+' shows the same pixels as a fresh map',rows.every(r=>!r.stale),JSON.stringify(rows.filter(r=>r.stale)));
};

for(const name of names)tests['Frozen folded frames and a returning eye in '+name]=async t=>{
  if (!await asked.still(t,name)) return;
  await locationPage(t);
  const [x,y,z,opening,yaw,clock]=String(t.args.station||'0,400,450,133,0,7.61').split(',').map(Number);
  const station={eye:{x,y,z},opening,yaw,clock};
  const frames=await t.page.evaluate(async params=>(await import('/scene.js')).measureLocation(params),
    {name,station,scales:[1,.6],count:18});
  console.log('StationGPU',JSON.stringify({name,station,frames}));
  for(const rec of frames){
    const id=name+' '+rec.scale+' ';
    await t.check(id+'changes on a real 12 mm lean',rec.pixels>0&&rec.lean>0);
    await t.check(id+'holds every channel still with a frozen scene and eye',rec.frozen===0,JSON.stringify(rec));
    await t.check(id+'returns exactly when the eye comes home',rec.returned===0,JSON.stringify(rec));
  }
};

for(const name of names)tests['Folded rendering cost of each glass reference for '+name]=async t=>{
  if (!await asked.glass(t,name)) return;
  await locationPage(t);
  const looks=['none','today','rim','lattice','margin'];
  const scale=Number(t.args.scale||.6), rounds=Math.max(1,Number(t.args.rounds||5));
  const count=Math.min(240,Math.max(12,Number(t.args.batch||60)));
  const closeup=t.args.closeup==='1';
  const result=await t.page.evaluate(async params=>(await import('/scene.js')).measureReference(params),{name,scale,count,rounds,looks,closeup});
  await t.check(name+' times every look in every round with a GPU fence',
    result.length===looks.length*rounds&&result.every(r=>r.frames===count&&r.submitMs>0&&r.completedMs>=r.submitMs&&r.draws>0
      &&(!closeup||r.detail===1)),JSON.stringify(result));
  await t.check(name+' draws the selected glass once per pane and no glass when absent',
    result.every(r=>r.glassDraws===(r.look==='none'||r.look==='today'&&closeup?0:2)),JSON.stringify(result));
  console.log('GPU reference batch (not display fps)',JSON.stringify(result,(_,v)=>typeof v==='number'?Number(v.toFixed(4)):v));
};

tests['First WebGL draw submits independent landscape programs together']=async t=>{
  await locationPage(t);
  const result=await t.page.evaluate(async({view,eye})=>{
    const {openPage}=await import('/scene.js');
    const page=openPage('skyline','display:block;width:1440px;height:900px');
    const {stage,gl}=page;
    const linked=new Set(), used=new Set();
    let batch;
    const link=gl.linkProgram, log=gl.getProgramInfoLog, use=gl.useProgram;
    gl.linkProgram=function(program){
      linked.add(program);
      return link.call(this,program);
    };
    gl.getProgramInfoLog=function(program){
      batch??=new Set(linked);
      return log.call(this,program);
    };
    gl.useProgram=function(program){
      if(batch?.has(program)) used.add(program);
      return use.call(this,program);
    };
    try {
      const draw=seat=>stage.frame(view,seat,1,0,true,500,{});
      await page.ready(()=>draw(eye));
      const first=linked.size, together=used.size;
      const moved=draw({...eye,x:eye.x+12});
      return {first,together,batch:batch?.size,moved,links:linked.size,error:gl.getError(),failed:page.failed};
    } finally {
      page.close();
    }
  },{view:defaults,eye:defaultEye()});
  await t.check('First draw uses multiple programs linked before the first status read',result.together>1,JSON.stringify(result));
  await t.check('Every batched program serves the first draw',result.together===result.batch,JSON.stringify(result));
  await t.check('A neighboring view reuses the same programs without errors',result.moved&&result.links===result.first&&!result.failed&&!result.error,JSON.stringify(result));
};
