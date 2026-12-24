import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/surface-contacts.js'));";
let script;

async function open(t){
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/contacts.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.goto('/');
}

export const tests={
  'The lighthouse footprint stays on the top of the cape through a turn':async t=>{
    await open(t);
    const result=await t.page.evaluate(async ()=>(await import('/contacts.js')).footings());
    console.log('Beacon contacts',JSON.stringify(result));
    await t.check('The level base stays on the shelf and the tapered tower stays above it',
      result.feet>10000 && result.missed===0 && result.buried===0 && result.drift<.0001,JSON.stringify(result));
    await t.check('The beacon and the top continue to follow the tilted center line',
      result.upper>10000 && result.tip<.0001,JSON.stringify(result));
  },
  'Boulevard shadows land on the road and stay behind a raised receiver':async t=>{
    await open(t);
    const result=await t.page.evaluate(async ()=>(await import('/contacts.js')).pavement());
    console.log('Road contacts',JSON.stringify(result));
    await t.check('The road receives the complete footprint at rest and in motion',
      result.reference>10000 && result.loss===0,JSON.stringify(result));
    await t.check('The raised surface occludes every shadow pixel',result.leaks===0,JSON.stringify(result));
  },
};
for(const name of ['ring','deck','stack','heat','skyline','columns','ribbon','beams']){
  tests['Ground sweep in '+name]=async t=>{
    await open(t);
    const rows=await t.page.evaluate(async name=>(await import('/contacts.js')).sweep(name),name);
    console.log('GroundSweep',JSON.stringify({name,rows}));
    for(const row of rows){
      const label=name+(row.enhanced?' with pane shadows and contact shading':' at defaults');
      await t.check(label+' keeps every pixel on a frozen clock and recovers it on return',
        row.frozen===0 && row.returned===0,JSON.stringify(row));
      await t.check(label+' responds to every change of viewpoint and clock',
        row.minimumChanged>100 && row.moved>100,JSON.stringify(row));
    }
  };
}
