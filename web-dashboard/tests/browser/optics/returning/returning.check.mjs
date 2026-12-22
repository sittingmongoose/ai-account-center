import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/returning/entry.js'));";
const worlds=['skyline','heat','columns','stack','beams','ribbon','deck','ring'];
const rounds=[worlds,worlds,worlds.map((_,i)=>worlds[i*3%worlds.length])];
let script;

export const tests={};
for(const device of ['Duo','Mac']) tests['Every world is the same after visiting the others on the '+device]=async t=>{
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/entry.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/entry.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/entry.html');
  await t.page.evaluate(async([kind,device])=>{
    window.back=(await import('/entry.js')).returningView(kind,device);
    await window.back.ready();
  },[worlds.at(-1),device]);
  try {
    const held={};
    for(const [round,order] of rounds.entries()) for(const kind of order) {
      const {memory,views,arrived,took}=await t.page.evaluate(args=>window.back.visit(...args),[kind,3,14.5,round>0]);
      console.log(JSON.stringify({device,round,kind,arrived,took,memory,views:Object.entries(views).map(([view,{nodes,draws,state,drawing,painted}])=>[view,nodes,draws,state?.length,drawing?.length,painted])}));
      if(round>1) {
        for(const [view,{state,drawing,painted}] of Object.entries(views)) {
          const id=`${kind} ${view} after the others`;
          await t.check(id+' has the same scene',state.length===0,JSON.stringify(state.slice(0,6)));
          await t.check(id+' draws the same list',drawing.length===0,JSON.stringify(drawing.slice(0,3)));
          await t.check(id+' paints the same picture',painted===0,String(painted));
        }
        await t.check(kind+' holds no more than on the visit before',Object.entries(memory).every(([name,count])=>count<=held[kind][name]),JSON.stringify([held[kind],memory]));
      }
      held[kind]=memory;
    }
  } finally {
    await t.page.evaluate(()=>window.back.close());
  }
};
