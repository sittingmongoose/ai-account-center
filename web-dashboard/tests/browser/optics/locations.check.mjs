import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const names=['ring','heat','skyline','columns','beams','ribbon','deck','stack'];
const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/locations.js'));";
let script;

export const tests=Object.fromEntries(names.map(name=>['Folded rendering cost for '+name,async t=>{
  if (!t.args.scenes || t.args.scenes!=='all' && !String(t.args.scenes).split(',').includes(name)) return;
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/scene.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.goto('/');
  const scales=String(t.args.scales||'1,.84,.72').split(',').map(Number);
  const count=Math.min(240,Math.max(12,Number(t.args.batch||36)));
  const result=await t.page.evaluate(async params=>(await import('/scene.js')).measureLocation(params),{name,scales,count});
  await t.check(name+' completes both panel draws with local production textures and a GPU fence',
    result.length===scales.length&&result.every(r=>r.frames===count&&r.submitMs>0&&r.completedMs>=r.submitMs
      &&r.pixels[0]>955&&r.pixels[1]>1350&&r.pixels[2]===1878&&r.pixels[3]===2670&&r.assets>0),JSON.stringify(result));
  console.log('GPU batch (not display fps)',JSON.stringify(result,(_,v)=>typeof v==='number'?Number(v.toFixed(3)):v));
}]));
