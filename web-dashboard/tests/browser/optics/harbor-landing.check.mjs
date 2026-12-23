import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { examples } from '../../../../scripts/hologram/metal/catalog.mjs';
import { quay } from '../../../hologram/worlds/port-quay.js';
import { desktopConfig, desktopTrajectory } from './parallax.js';
import { reel } from './samples.js';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/locations.js'));";

export const tests={
  'Harbor close-up keeps the landing fixed as the tug passes on every data variant':async t=>{
    const body=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
    await t.page.route('**/scene.js',route=>route.fulfill({body,contentType:'text/javascript'}));
    await t.goto('/');
    const {poses}=desktopTrajectory();
    const {clock}=reel.scenes.find(s=>s.kind==='beams');
    for(const [variant,chart] of [...examples('beams')].entries()) {
      const result=await t.page.evaluate(async({view,poses,clock,chart,pile})=>{
        const {openPage}=await import('/scene.js');
        let root;
        const page=openPage('beams','display:block;width:960px;height:624px',(_scene,_passes,_config,_size,visible)=>{root=visible.root;});
        delete globalThis.aacNativeHinge;
        page.readings=chart;
        const {stage,gl}=page;
        function draw(pose,time,inspect=true) {
          if(!stage.frame(view,poses[pose].eye,1,time,true,500,{angle:0,inspect}))throw Error('Harbor frame rejected');
        }
        try {
          await page.ready(()=>draw('neutral',clock,false));
          draw('neutral',clock);
          const quays=['Pasir Panjang terminal','Harbor landing'].map(name=>root.getObjectByName(name)), tug=root.getObjectByName('Harbor tug');
          const {quayPose}=quays[0].material.uniforms;
          const {drawingBufferWidth:w,drawingBufferHeight:h}=gl;
          const data=new Uint8Array(w*h*4), pixels=new Uint32Array(data.buffer);
          const reference=quays.map(({instanceMatrix})=>instanceMatrix.array.slice()), initial=tug.position.clone();
          const still=()=>quays.every(({instanceMatrix:{array}},n)=>reference[n].every((v,i)=>array[i]===v));
          const tide=quayPose.value.clone();
          const read=()=>{
            gl.readPixels(0,0,w,h,gl.RGBA,gl.UNSIGNED_BYTE,data);
            if(gl.getError()||page.failed||gl.isContextLost())throw Error('Harbor GPU failure');
          };
          read();
          const image=pixels.slice();
          const changes=(pose,time)=>{
            draw(pose,time);
            read();
            let changed=0;
            for(let i=0;i<pixels.length;i++)if(pixels[i]!==image[i])changed++;
            return changed;
          };
          const near=changes('near',clock), far=changes('far',clock);
          const lean=changes('lowerLeft',clock);
          const fixed=still();
          const moved=changes('neutral',clock+.5);
          const travel=tug.position.distanceTo(initial);
          const heave=quayPose.value.distanceTo(tide);
          let seated=0;
          for(const [n,{count,geometry,instanceMatrix:{array}}] of quays.entries())
            for(let i=0;i<count;i++)if(geometry.attributes.section.getX(i)===pile) {
              const base=i*16;
              if(reference[n].subarray(base,base+16).every((v,k)=>array[base+k]===v))seated++;
            }
          const returned=changes('neutral',clock);
          const restored=still();
          return {rows:chart.items.length,near,far,lean,fixed,moved,travel,heave,seated,returned,restored,pixels:pixels.length,detail:stage.inspected};
        } finally {
          page.close();
        }
      },{view:desktopConfig,poses,clock,chart,pile:quay.pile});
      console.log('HarborLanding',variant,JSON.stringify(result));
      await t.check('Variant '+variant+' shifts the image while the pier stays put',result.detail===1&&result.fixed
        &&Math.min(result.near,result.far,result.lean)>.05*result.pixels,JSON.stringify(result));
      await t.check('Variant '+variant+' shows tug and tide motion and restores the frame',result.moved>.05*result.pixels
        &&result.travel>0&&result.heave>0&&result.seated===44&&result.restored&&result.returned===0,JSON.stringify(result));
    }
  },
};
