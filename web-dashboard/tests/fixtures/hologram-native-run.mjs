import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { defaults } from '../../hologram/projection.js';
import { sampleTour } from '../../../ios-app/Checks/Metal/Samples.mjs';
import '../../../ios-app/Renderer/entry.js';

const {layouts}=JSON.parse(gunzipSync(readFileSync(new URL('../../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const tour=JSON.parse(JSON.stringify(sampleTour(JSON.parse(readFileSync(new URL('../../../KitSource/reel.json',import.meta.url),'utf8')))));
export const kinds=tour.scenes.map(scene=>scene.kind);
const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
const layout=JSON.stringify({size,config:{...defaults,mode:'duo',angle:134.06,tabletop:true}});
export const step=1000/60;

export function open(t) {
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  return ()=>{
    const styles=new Map();
    globalThis.__aacBind=(kind,id,text)=>{ if (kind===3) styles.set(id,JSON.parse(text).style.key); };
    const world=globalThis.__aacOpen(layouts);
    const bind=globalThis.__aacBind;
    t.after(()=>world.dispose());
    return {
      world,
      draw(progress,{delta=step,time=4+progress,effects=true,head}={}) {
        const now=1000+time*1000;
        globalThis.__aacBind=bind;
        if (head) world.pose(now,...head,true,now);
        return drawn(world.frame(1252,1780,1878,2670,1,0,0,progress,time,effects,delta,now,!!head),styles);
      },
      swap(json) { globalThis.__aacBind=bind; return world.set(json); },
    };
  };
}

function used({type,offset,count}) {
  const start=offset/4, width=type==='float' || type==='int' ? 1 : +type.at(-1);
  if (type==='mat4') return Array.from({length:16},(_,i)=>start+i);
  if (type==='mat3') return Array.from({length:9},(_,i)=>start+i+Math.floor(i/3));
  return Array.from({length:count*width},(_,i)=>start+Math.floor(i/width)*4+i%width);
}

function drawn(words,styles) {
  assert.ok(words);
  const floats=new Float32Array(words.buffer,words.byteOffset,words.length), shown=[];
  let pass=4;
  for (let i=0;i<words[0];i++) {
    let at=pass+24;
    for (let j=0;j<words[pass+4];j++) {
      const key=styles.get(words[at]), {textures,bytes,uniforms}=layouts[key];
      const constants=(at+6+textures.length+3)&~3;
      const values=uniforms.map(field=>[field.name,...used(field).map(k=>(field.type==='int' ? words : floats)[constants+k])]);
      shown.push({key,geometry:[...words.subarray(at+1,at+6)],values});
      at=constants+bytes/4;
    }
    pass=words[pass+7];
  }
  return {shown,dissolve:words.dissolve,defocus:words.defocus,retain:words.retainField,sound:words.soundTime};
}

export function settle(run,json) {
  run.world.configure(layout);
  run.swap(json);
  run.draw(1);
}

export const arrival=kind=>JSON.stringify({...tour.samples[kind],reason:'exhibit',direction:1});
export const refresh=kind=>JSON.stringify(tour.updates[0][kind]);
