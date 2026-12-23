import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/styles.js'));";
const kinds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
const positions=['Duo','Unfolded','Closed','Phone','Mac'];
let script;

export const tests=Object.fromEntries(kinds.flatMap(kind=>positions.map(position=>[`Grid on the ground of ${kind}, ${position}`,async t=>{
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/styles.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/styles.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/styles.html');
  const seen=await t.page.evaluate(async ([kind,position])=>{
    const shown=await (await import('/styles.js')).openStyles(kind,position,.6);
    await shown.dress('cinematic');
    const plain=shown.pixels({lines:'off'}), size=plain.length/4;
    const share=lines=>{
      const inked=shown.pixels({lines});
      let changed=0;
      for (let i=0;i<inked.length;i+=4) changed+=Math.max(...[0,1,2].map(c=>Math.abs(inked[i+c]-plain[i+c])))>5;
      return changed/size;
    };
    return {lines:share('lines'),dots:share('dots'),off:share('off')};
  },[kind,position]);
  console.log(kind,position,JSON.stringify(seen));
  await t.check('The lines are there, and thin',seen.lines>.004 && seen.lines<.2,JSON.stringify(seen));
  await t.check('The dots are there, and small',seen.dots>.001 && seen.dots<.1,JSON.stringify(seen));
  await t.check('Without the grid the picture is untouched',seen.off===0,JSON.stringify(seen));
}])));
