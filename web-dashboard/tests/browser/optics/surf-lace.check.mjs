import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/far-water.js'));";
const panelPixels=2007, flatGreyMm2=12;
const light={
  0:{water:110,white:180,wide:.22,close:.165},
  13:{water:140,white:215,wide:.27,close:.245},
};
let script;

export const tests=Object.fromEntries(Object.entries(light).map(([hour,{water,white,...least}])=>[
  `The lighthouse surf at hour ${hour} thins out as lace on the Duo, without flat grey plates`,async t=>{
    script??=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
    await t.page.route('**/surf-lace.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
    await t.page.route('**/surf-lace.html',route=>route.fulfill({body:'<!doctype html><style>body{margin:0}</style>',contentType:'text/html'}));
    await t.goto('/surf-lace.html');
    await t.page.evaluate(async hour=>{
      window.sea=(await import('/surf-lace.js')).waterView('Duo',2);
      await window.sea.ready();
      await window.sea.hour(hour);
    },Number(hour));
    try {
      for(const sharpness of [.6,1]) {
        const drawn=await t.page.evaluate(pixels=>window.sea.sharpen(pixels),panelPixels*sharpness);
        await t.check(`The panel draws ${sharpness} of its pixels`,Math.abs(drawn-panelPixels*sharpness)<2,String(drawn));
        for(const view of ['wide','close']) {
          const found=await t.page.evaluate(options=>window.sea.plates(options),
            {clock:14,inspect:view==='close',share:.45,water,white,level:5,window:5});
          const id=`${view} at ${sharpness}`,message=JSON.stringify(found);
          console.log(hour,id,message);
          await t.check(id+' holds the surf',found.foam>=least[view],message);
          await t.check(id+` leaves at most ${flatGreyMm2} mm2 of flat grey`,found.all<=flatGreyMm2,message);
        }
      }
    } finally {
      await t.page.evaluate(()=>window.sea.close());
    }
  },
]));
