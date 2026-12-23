import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/styles.js'));";
const kinds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
const positions=['Duo','Unfolded','Closed','Phone','Mac'];
let script;

async function open(t) {
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/styles.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/styles.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/styles.html');
}

export const tests=Object.fromEntries(kinds.flatMap(kind=>positions.map(position=>[`Grid on the ground of ${kind}, ${position}`,async t=>{
  await open(t);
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

for (const kind of kinds) tests[`On the page in ${kind} a style and the grid look the same whichever comes first`]=async t=>{
  await open(t);
  const seen=await t.page.evaluate(async kind=>{
    const shown=await (await import('/styles.js')).openStyles(kind,'Page',.6);
    const picture=async (...steps)=>{
      await shown.dress('cinematic');
      let last=shown.pixels({lines:'off'});
      for (const {style,lines} of steps) {
        if (style) shown.wear(style);
        last=shown.pixels({lines});
      }
      return last;
    };
    const plain=await picture();
    const worn=await picture({style:'sculpted',lines:'off'});
    const styleFirst=await picture({style:'sculpted',lines:'off'},{lines:'lines'});
    const gridFirst=await picture({lines:'lines'},{style:'sculpted',lines:'lines'});
    const share=(a,b,least=0)=>{
      let changed=0;
      for (let i=0;i<a.length;i+=4) changed+=Number([0,1,2,3].some(c=>Math.abs(a[i+c]-b[i+c])>least));
      return 4*changed/a.length;
    };
    return {style:share(plain,worn,5),grid:share(worn,gridFirst,5),order:share(gridFirst,styleFirst)};
  },kind);
  console.log(kind,'Page',JSON.stringify(seen));
  await t.check('The style is worn',seen.style>.05,JSON.stringify(seen));
  await t.check('The grid is there, and thin',seen.grid>.004 && seen.grid<.2,JSON.stringify(seen));
  await t.check('The order leaves no trace',seen.order===0,JSON.stringify(seen));
};
