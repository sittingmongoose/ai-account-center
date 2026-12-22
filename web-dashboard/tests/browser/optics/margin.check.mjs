import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const dim=64;
const airy=new Set(['skyline','heat','columns','ribbon','deck','ring']);
const covered=new Set(['columns','stack','ribbon']);
const moments=[0,4,8,12,16,20,26];
const risers={columns:{name:'funnel',part:'body',wide:.1,trace:0},ring:{name:'smoke',part:'smoke',wide:.3,trace:1}};
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/margin.js'));";
let script;
async function open(t) {
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/margin.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/margin.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/margin.html');
}

export const tests={
  'Aperture depth on the crease and rounded corners':async t=>{
    await open(t);
    const probe=await t.page.evaluate(async ()=>(await import('/margin.js')).apertureProbe());
    console.log(JSON.stringify(probe));
    const {ground,airborne,hero,standing}=probe.tally;
    await t.check('Ground ends at the opening, heroes cross it whole, feet end at their floor and airborne things cross at the line where a tap finds them',
      probe.samples===6912 && !probe.failed,JSON.stringify(probe));
    await t.check('The probe saw every kind on both sides of its own rule',!ground.over && ground.under>0 && hero.over>0 && !hero.under
      && [airborne,standing].every(({over,under})=>over>0 && under>0),JSON.stringify(probe.tally));
    await t.check('The edge has a neutral raised shoulder fading to near-black',probe.peak>=10 && probe.peak<=24 && probe.chroma<=4 && probe.outer<=2,JSON.stringify(probe));
  },
};
for(const kind of ['skyline','heat','columns','stack','beams','ribbon','deck','ring']) {
  tests['Folded margin in '+kind]=async t=>{
    await open(t);
    await t.page.evaluate(async kind=>{
      window.margin=(await import('/margin.js')).marginView(kind);
      await window.margin.ready();
    },kind);
    try {
      for(const close of [false,true]) {
        const result=await t.page.evaluate(close=>window.margin.sample(close),close);
        const id=kind+(close?' close':' normal');
        console.log(JSON.stringify(result));
        await t.check(id+' has a clean dark border once the crossing parts are taken away',result.clean>.995,JSON.stringify(result));
        if(!covered.has(kind)) await t.check(id+' sends something solid over the border at the usual seat',
          result.solid>.004 && result.solid+result.air>.015,JSON.stringify(result));
        await t.check(id+' never lights the edge of the screen',result.edge<dim,JSON.stringify(result));
        await t.check(id+' draws the border the same twice',result.steady===0,JSON.stringify(result));
        if(close && airy.has(kind)) await t.check(id+' sends airborne things over the border',result.air>0,JSON.stringify(result));
        await t.check(id+' keeps the lit subject and interior intact',result.detail>.15 && result.changed<.01,JSON.stringify(result));
        await t.check(id+' preserves the readings under each tap',!result.mismatches && (close?result.readings===0:result.readings>0),JSON.stringify(result));
        if(t.args.shots) await t.crop(id,t.page.locator('canvas'),'Check foreground silhouettes and edge continuity at the fold');
      }
      const floor=await t.page.evaluate(()=>window.margin.floor());
      const [sky,most,least]=[Math.max(...floor.map(({sky})=>sky)),Math.max(...floor.map(({border})=>border)),Math.min(...floor.map(({border})=>border))];
      console.log(JSON.stringify({kind,poses:floor.length,sky,most,least}));
      if(covered.has(kind)) await t.check(kind+' fills the lower pane with land to the edges of the screen from every seat, through the zoom and at every turn',
        floor.length===27 && sky===0 && most<.001,JSON.stringify(floor.filter(({sky,border})=>sky>0 || border>=.001)));
      else await t.check(kind+' keeps its dark border around the lower pane from every seat, through the zoom and at every turn',
        floor.length===27 && least>.2,JSON.stringify(floor.filter(({border})=>border<=.2)));
      const riser=risers[kind];
      if(riser) for(const close of [true,false]) {
        const rows=[];
        for(const clock of moments) rows.push(await t.page.evaluate(params=>window.margin.rises(...params),[riser.part,clock,close]));
        console.log(JSON.stringify(rows));
        await t.check('The '+riser.name+' rises over the top border without a cut and is gone before the edge of the screen '+(close ? 'close up' : 'in the wide view'),
          rows.every(({columns,match,top})=>columns>riser.wide && match>.6 && match<1.4 && top<=riser.trace),JSON.stringify(rows));
        if(!close) await t.check('In the wide view the '+riser.name+' stands over the side border too',rows.some(({beside})=>beside>.002),JSON.stringify(rows));
      }
      if(kind==='columns') {
        const rows=[];
        for(const pose of [[315,0],[330,0],[345,0],[270,1],[290,1]]) rows.push(await t.page.evaluate(params=>window.margin.seam(...params),pose));
        console.log(JSON.stringify(rows));
        await t.check('Beside the fold the funnel is as dense over the border as it is without one',
          rows.every(({area,ratio})=>area>1 && ratio>.8 && ratio<1.25),JSON.stringify(rows));
      }
    } finally {
      await t.page.evaluate(()=>window.margin.dispose());
    }
  };
}
