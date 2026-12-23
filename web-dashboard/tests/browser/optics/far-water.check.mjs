import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/far-water.js'));";
const millimetresPerSecond=[
  {belowTop:[55,60],slowest:.45,fastest:.75},
  {belowTop:[60,65],slowest:1.1,fastest:1.7},
  {belowTop:[65,70],slowest:1.8,fastest:2.5},
];
const views=[{hour:0,from:6},{hour:0,from:137},{hour:12,from:6},{hour:18,from:61}];

export const tests={
  'The far sea of the lighthouse rolls towards the viewer at its own calm pace in the upper half of the Duo':async t=>{
    const script=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
    await t.page.route('**/far-water.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
    await t.page.route('**/far-water.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
    await t.goto('/far-water.html');
    await t.page.evaluate(async()=>{
      window.sea=(await import('/far-water.js')).waterView('Duo');
      await window.sea.ready();
    });
    try {
      for(const {hour,from} of views) {
        const rows=await t.page.evaluate(async([hour,options])=>{
          await window.sea.hour(hour);
          return window.sea.drift(options);
        },[hour,{from,count:16,lag:.4,pairs:3.7,bands:millimetresPerSecond.map(({belowTop})=>belowTop),reach:4}]);
        console.log(JSON.stringify({hour,from,rows}));
        for(const [i,{belowTop:[high,low],slowest,fastest}] of millimetresPerSecond.entries()) {
          const {cover,score,speed}=rows[i],id=`At hour ${hour} from second ${from}, ${high} to ${low} mm below the top edge`;
          await t.check(id+' is all sea with a pattern that can be followed',cover===1 && score>.4,JSON.stringify(rows[i]));
          await t.check(id+` the swell moves ${slowest} to ${fastest} mm/s`,speed>=slowest && speed<=fastest,String(speed));
        }
      }
    } finally {
      await t.page.evaluate(()=>window.sea.close());
    }
  },
};
