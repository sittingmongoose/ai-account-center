import { readFileSync } from 'node:fs';
import { axlePressure,roadWater } from '../../../hologram/worlds/tyre-water.js';
import { routes } from '../../../hologram/worlds/traffic-routes.js';

export const tests = {
  async 'Passing tyres and airborne spray follow the GPU water depth in both directions'(t) {
    await t.goto('/');
    const path=new URL('../../../hologram/worlds/maps/grain.webp',import.meta.url);
    const source='data:image/webp;base64,'+readFileSync(path).toString('base64');
    const lanes=routes.map(row=>row.slice(0,3));
    const pixels=await t.page.evaluate(params=>window.pavement(params),{source,depth:roadWater,lanes});
    const errors=[];
    let airborne=0,missed=0;
    for(let i=0;i<8192;i++) {
      const path=Math.floor(i/2048);
      const [dx,dz]=routes[path];
      const s=(i%1024+.5)/1024;
      const along=(s-.5)*(dx?103:66);
      const car={path,dx,dz,x:along,z:along+6};
      const sound=axlePressure(car,(i>>10)&1,1+27*(s*31%1))*.5;
      const [now,crest,fan]=pixels.slice(i*4,i*4+3).map(n=>n/255);
      const expected=Math.max(now,crest*.89,fan*.68);
      errors.push(Math.abs(sound-expected));
      if(now<.05 && expected>.25) {
        airborne++;
        if(sound<.18) missed++;
      }
    }
    errors.sort((a,b)=>a-b);
    const mean=errors.reduce((sum,n)=>sum+n,0)/errors.length;
    const summary=JSON.stringify({mean,p99:errors[8110],max:errors.at(-1),airborne,missed});
    await t.check('All four lanes have aligned spray activity',mean<.012 && errors[8110]<.055,summary);
    await t.check('Airborne splash tails are still audible after leaving deep water',airborne>80 && !missed,summary);
  },
  async 'A landscape dissolves from the far sky to the foreground without showing a prior filter'(t) {
    await t.goto('/');
    for (const strip of [0,3]) {
      const {values:samples,exit,cut,again,second}=await t.page.evaluate(gap=>window.exhibitLight(gap),strip);
      const retained=(a,b)=>!a.bleed && !b.bleed && ['sky','floor'].every(pane=>
        a[pane][1]>5 && a[pane].every((value,i)=>Math.abs(value-b[pane][i])<=1));
      await t.check('Two redirects keep the mixed light on each side of '+strip+' hidden rows',
        retained(exit,cut) && retained(again,second),JSON.stringify({exit,cut,again,second}));
      const [last,first,middle,...clear]=samples;
      const detail=JSON.stringify(samples);
      await t.check('Each old pane stays on its side of the '+strip+' row gap across a resolution change',
        samples.every(v=>!v.bleed) && first.sky[0]>130 && first.floor[2]>130 &&
        Math.abs(first.sky[0]-last.sky[0])<=1 && Math.abs(first.floor[2]-last.floor[2])<=1,detail);
      await t.check('The new sky clears before the ground with '+strip+' hidden rows',
        middle.sky[1]>middle.floor[1]+8 && middle.sky[0]>5 && middle.floor[1]>5 &&
        middle.sky[3]===255 && middle.floor[3]===255,detail);
      await t.check('Landing or replacing a filter releases both old colors for gap '+strip,
        clear.every(v=>[v.floor,v.sky].every(([r,g,b,a])=>r<=1 && b<=1 && g>130 && a===255)),detail);
    }
  },
  async 'Weather at the high folded eye and across the back of the panorama'(t) {
    await t.goto('/');
    const targets=[.439,.098,.290];
    const result=await t.page.evaluate(list=>window.weatherPixels(list),targets);
    const {left,right,join,forward,density}=result;
    await t.check('The outbound wake stays with the bow through 192 phases of motion and yaw',result.wake,JSON.stringify(result));
    await t.check('Crossing cutter routes leave the full sailboat wash visible at 321 seconds',
      result.wash.every(([foam,expected])=>expected>10 && Math.abs(foam-expected)<=1),JSON.stringify(result.wash));
    await t.check('The current pilot wake survives an overlapping earlier route across the entire strip',
      result.both.length===16&&result.both.every(n=>n===2)&&result.pilotWash.length===16&&
      result.pilotWash.every(([foam,expected])=>expected>10&&Math.abs(foam-expected)<=1),JSON.stringify([result.both,result.pilotWash]));
    await t.check('The current sailboat wash follows the moved boat and clears the previous route',
      result.sailWash.length===16&&result.sailWash.every(([foam,expected])=>expected>10&&Math.abs(foam-expected)<=1)&&
      result.clearWater.length===16&&result.clearWater.every(([foam,expected])=>expected<3&&Math.abs(foam-expected)<=1),
      JSON.stringify([result.sailWash,result.clearWater]));
    await t.check('A shuttle roof casts a continuous shadow across the two lanes at the terminal',
      result.shadows.every(value=>Math.abs(value-56)<=1),JSON.stringify(result.shadows));
    await t.check('Rear reflections join opposite edges without sampling the center of the photograph',
      left[0]>250 && right[2]>250 &&
      join.every(([r,g,b])=>Math.abs(r-127.5)<3 && Math.abs(b-127.5)<3 && g<3),JSON.stringify(result));
    await t.check('The front bearing uses the signed gradient to resolve a fine checkerboard',
      forward.every(value=>Math.abs(value-127.5)<3),JSON.stringify(forward));
    for (const {steps,opacities} of density) for (const {target,rays,bias,mean,p95} of opacities) {
      const id='The storm seen from high at opacity '+target+' with '+steps+' samples';
      await t.check(id+' settles over each block of four pixels',rays>20 && mean<.025 && p95<.085 && Math.abs(bias)<.0125,JSON.stringify({rays,bias,mean,p95}));
    }
  },
  async 'Folding screen reconstruction keeps each side of the joint separate'(t) {
    await t.goto('/');
    for (const strip of [0,3]) {
      const result=await t.page.evaluate(gap=>window.crease(gap),strip);
      await t.check('Two distinct half images survive the '+strip+' row hinge strip',
        result.mixed===0 && result.empty===result.expected && result.missing===0,
        JSON.stringify(result));
    }
  },
};
