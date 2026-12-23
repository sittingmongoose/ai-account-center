import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/airborne.js'));";
const edges={L:'left',R:'right',T:'top',B:'bottom'};
const minute=count=>Array.from({length:count},(_,i)=>3+i*60/count);
const moments=minute(48);
const grid=[4,6];
const all={Duo:['LRTB','LRTB'],Mac:['LRTB','LRTB']};
const weather={
  skyline:['Cloudburst','Large raindrops'],
  deck:['Rain across Gion','Large raindrops'],
  ribbon:['Spindrift'],
};
const aloft={
  skyline:{},
  deck:{'Fallen and drifting momiji':{Duo:['',''],Mac:['LRTB','LRTB']},'Momiji on the wind':{Duo:['LRT','RT'],Mac:['','']}},
  ribbon:{},
  beams:{'Harbor gulls':{Duo:['LRT','LRT'],Mac:['LRT','LRT']}},
  heat:{'Gulls around the frame':{Duo:['LRT','LRT'],Mac:['LRT','LRT']},'Flung spray':{Duo:['RB','RB'],Mac:['RB','RB']}},
  columns:{'Supercell over the border':{Duo:['RT','LT'],Mac:['T','RT']},'Chaff on the inflow':{Duo:['LRB','LRB'],Mac:['LRB','LRB']}},
  stack:{'Red-tailed hawk':{Duo:['LRT','LRT'],Mac:['RT','LT']},'Windblown leaves':{Duo:['LRB','LRB'],Mac:['LRTB','LRTB']}},
  ring:{'Drifting embers':{Duo:['LRB','LRB'],Mac:['RTB','LRTB']},'Airborne cinders':{Duo:['','RT'],Mac:['RT','']}},
};
let script;

async function open(t,kind,device) {
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/airborne.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/airborne.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/airborne.html');
  await t.page.evaluate(async([kind,device])=>{
    window.air=(await import('/airborne.js')).airView(kind,device);
    await window.air.ready();
  },[kind,device]);
}

export const tests={};
for(const [kind,flyers] of Object.entries(aloft)) for(const device of ['Duo','Mac']) {
  const layers=weather[kind] ?? [];
  for(const [name,wanted] of [...layers.map(name=>[name,all]),...Object.entries(flyers)]) for(const [i,view] of ['wide','close'].entries())
    tests[name+' in the air over the border in '+kind+' on the '+device+', '+view]=async t=>{
      await open(t,kind,device);
      try {
        const {pixels,painted,stray,frames}=await t.page.evaluate(([name,close,clocks])=>window.air.border([name],close,clocks),[name,view==='close',moments]);
        const id=name+' '+view,least=layers.includes(name) ? Math.floor(frames/3) : 1,sum=Object.values(pixels).reduce((a,b)=>a+b);
        console.log(JSON.stringify({kind,device,id,painted,stray,sum}));
        for(const edge of wanted[device][i]) await t.check(id+' paints the '+edges[edge]+' border',painted[edges[edge]]>=least,JSON.stringify(painted));
        await t.check(id+' paints nothing there from behind the glass',stray<=.002*sum,JSON.stringify({stray,sum}));
      } finally {
        await t.page.evaluate(()=>window.air.close());
      }
    };
  if(device==='Mac') for(const name of [...layers,...Object.keys(flyers)]) for(const view of ['wide','close'])
    tests['The land edge hides nothing of '+name+' in front of the glass in '+kind+', '+view]=async t=>{
      await open(t,kind,device);
      try {
        const {open:free,shown}=await t.page.evaluate(([name,close,clocks])=>window.air.besideTheLand([name],close,clocks),[name,view==='close',moments]);
        console.log(JSON.stringify({kind,view,name,open:free,shown}));
        if(layers.includes(name)) await t.check(name+' '+view+' falls beside the land',free>0);
        await t.check(name+' '+view+' stays in front beside the land',shown>=.95*free,JSON.stringify({open:free,shown}));
      } finally {
        await t.page.evaluate(()=>window.air.close());
      }
    };
  if(layers.length) tests['Weather fills the opening in '+kind+' on the '+device]=async t=>{
    await open(t,kind,device);
    try {
      for(const name of layers) for(const view of ['wide','close']) {
        const {cells,border}=await t.page.evaluate(([name,close,clocks,grid])=>window.air.coverage(name,close,clocks,grid),[name,view==='close',moments,grid]);
        const id=name+' '+view,mean=cells.reduce((a,b)=>a+b)/cells.length,half=cells.length/2;
        const upper=cells.slice(0,half).reduce((a,b)=>a+b),lower=cells.slice(half).reduce((a,b)=>a+b),least=Math.min(...cells)/mean;
        console.log(JSON.stringify({kind,device,id,mean,least,upper,lower,border}));
        await t.check(id+' reaches every part of the opening',least>.08,JSON.stringify(cells));
        await t.check(id+' falls through the top half as well as through the bottom half',upper>.5*lower,JSON.stringify({upper,lower}));
        await t.check(id+' crosses all four sides of the border',Object.values(border).every(count=>count>0),JSON.stringify(border));
      }
    } finally {
      await t.page.evaluate(()=>window.air.close());
    }
  };
}
