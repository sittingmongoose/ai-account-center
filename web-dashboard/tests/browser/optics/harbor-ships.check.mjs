import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { slipways } from '../../../hologram/worlds/port-current.js';
import { surface } from '../../../hologram/worlds/port-light.js';
import { reel } from './samples.js';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/devices.js'));";
const least={inPlace:1500,moored:12000};

export const tests={
  'Every ship in the harbor stands on its own reflection with its hull and all that it carries on the half folded Duo':async t=>{
    const body=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
    await t.page.route('**/scene.js',route=>route.fulfill({body,contentType:'text/javascript'}));
    await t.goto('/');
    const {clock}=reel.scenes.find(scene=>scene.kind==='beams');
    const seen=await t.page.evaluate(async({clock,sailing,between})=>{
      const {openDevice}=await import('/scene.js');
      let root;
      const {page,show}=openDevice('beams','Duo',1,({rig})=>{root=rig?.root ?? root;}),{gl}=page;
      const picture=()=>{
        show(clock);
        const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
        gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
        return new Uint32Array(data.buffer);
      };
      const differ=(one,other)=>one.map((value,i)=>Number(value!==other[i])),count=mask=>mask.reduce((sum,value)=>sum+value,0);
      try {
        await page.ready(()=>show(clock,{delta:500}));
        const [yard,sea,feeder]=['Pasir Panjang terminal','Singapore Strait','Strait feeder'].map(name=>root.getObjectByName(name));
        const {instanceMatrix,geometry:{attributes:{section}}}=yard,{array}=instanceMatrix,{uniforms}=sea.material,{fleet}=uniforms;
        const upload=()=>{
          instanceMatrix.clearUpdateRanges();
          instanceMatrix.needsUpdate=true;
        };
        function without(chosen) {
          const kept=array.slice();
          for (let i=0;i<section.count;i++) if (Math.abs(section.getX(i)+.5)-.5===sailing && array[i*16+14]<0 && chosen(Number(array[i*16+12]<between),section.getY(i)<0)) array.fill(0,i*16,i*16+12);
          upload();
          const left=picture();
          array.set(kept);
          upload();
          return left;
        }
        function calm(ship) {
          uniforms.fleet={value:fleet.value.map((pose,i)=>i===ship ? pose.clone().setY(1e4) : pose)};
          const left=without(()=>true);
          uniforms.fleet=fleet;
          return left;
        }
        const whole=picture(),empty=without(()=>true);
        const ships=fleet.value.map((_,ship)=>{
          const reflection=differ(empty,calm(ship));
          const painted=carried=>{
            const mask=differ(whole,without((at,load)=>at===ship && load===carried));
            return {pixels:count(mask),inPlace:count(mask.map((value,i)=>value*reflection[i]))};
          };
          return {reflection:count(reflection),hull:painted(false),load:painted(true)};
        });
        feeder.visible=false;
        const moored=count(differ(whole,picture()));
        feeder.visible=true;
        return {ships,moored,changed:count(differ(whole,picture()))};
      } finally {
        page.close();
      }
    },{clock,sailing:surface.horizon,between:(slipways[0][0]+slipways[1][0])/2});
    console.log('HarborShips',JSON.stringify(seen));
    await t.check('The picture is whole again after each ship was taken out',seen.changed===0,String(seen.changed));
    await t.check(`The freighter moored at the landing covers at least ${least.moored} pixels`,seen.moored>=least.moored,String(seen.moored));
    for (const [i,name] of ['container ship','tanker'].entries()) for (const part of ['hull','load'])
      await t.check(`The ${part} of the ${name} covers at least ${least.inPlace} pixels of its own reflection`,seen.ships[i][part].inPlace>=least.inPlace,JSON.stringify(seen.ships[i]));
  },
};
