import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/styles.js'));";
const kinds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
let script;

async function opened(t) {
  script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/styles.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/styles.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
  await t.goto('/styles.html');
}

const differ=(kind,close)=>async t=>{
  await opened(t);
  const pairs=await t.page.evaluate(async ({kind,close})=>{
    const {openStyles,styles}=await import('/styles.js'), shown=await openStyles(kind,'Duo',.5);
    const share=(a,b)=>{
      let apart=0;
      for (let i=0;i<a.length;i+=4) apart+=Math.max(...[0,1,2].map(c=>Math.abs(a[i+c]-b[i+c])))>24;
      return 4*apart/a.length;
    };
    const worn=[],pairs={};
    for (const style of styles) {
      await shown.dress(style);
      worn.push(shown.pixels({close}));
    }
    worn.forEach((picture,i)=>worn.slice(0,i).forEach((other,j)=>{ pairs[`${styles[j]} ${styles[i]} ${close ? 'close' : 'wide'}`]=share(picture,other); }));
    return pairs;
  },{kind,close});
  console.log(kind,JSON.stringify(pairs));
  await t.equal('every pair of looks is compared',Object.keys(pairs).length,6);
  for (const [pair,share] of Object.entries(pairs)) await t.check(pair+' are told apart at first sight',share>.25,String(share));
};

const change=kind=>async t=>{
  await opened(t);
  const glides=await t.page.evaluate(async kind=>{
    const {openStyles}=await import('/styles.js'), shown=await openStyles(kind,'Duo',.5);
    return [['cinematic','sculpted'],['sculpted','holographic'],['mechanical','cinematic']].map(([from,to])=>{
      const means=shown.exchange(from,to,[0,.4]).map(([r,g,b])=>.3*r+.59*g+.11*b), first=means[0], last=means.at(-1);
      const steps=means.slice(1).map((mean,i)=>Math.abs(mean-means[i]));
      return {from,to,first,last,lowest:Math.min(...means),highest:Math.max(...means),step:Math.max(...steps)};
    });
  },kind);
  console.log(kind,JSON.stringify(glides));
  for (const {from,to,first,last,lowest,highest,step} of glides) {
    await t.check(`${from} turns into ${to} without a flash`,lowest>Math.min(first,last)-3 && highest<Math.max(first,last)+3 && step<.1*Math.abs(last-first)+1.5,
      JSON.stringify({first,last,lowest,highest,step}));
  }
};

export const tests=Object.fromEntries(kinds.flatMap(kind=>[
  [`Four looks of ${kind} from afar`,differ(kind,false)],
  [`Four looks of ${kind} close up`,differ(kind,true)],
  [`Changing the look of ${kind}`,change(kind)],
]));
