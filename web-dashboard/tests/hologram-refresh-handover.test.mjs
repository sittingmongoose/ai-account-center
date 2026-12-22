import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { defaults } from '../hologram/projection.js';
import { sampleTour } from '../../ios-app/Checks/Metal/Samples.mjs';
import '../../ios-app/Renderer/entry.js';

const {layouts}=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const tour=JSON.parse(JSON.stringify(sampleTour(JSON.parse(readFileSync(new URL('../../KitSource/reel.json',import.meta.url),'utf8')))));
const kinds=tour.scenes.map(scene=>scene.kind);
const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
const layout=JSON.stringify({size,config:{...defaults,mode:'duo',angle:134.06,tabletop:true}});
const step=1000/60;

function open(t) {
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
      draw(progress,{delta=step,time=4+progress}={}) {
        globalThis.__aacBind=bind;
        return drawn(world.frame(1252,1780,1878,2670,1,0,0,progress,time,true,delta,1000+time*1000,false),styles);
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
  return {shown,dissolve:words.dissolve,defocus:words.defocus,retain:words.retainField};
}

function settle(run,json) {
  run.world.configure(layout);
  run.swap(json);
  run.draw(1);
}

const arrival=kind=>JSON.stringify({...tour.samples[kind],reason:'exhibit',direction:1});
const refresh=kind=>JSON.stringify(tour.updates[0][kind]);

function handOver(t,control) {
  const start=open(t);
  for (const [index,kind] of kinds.entries()) {
    const shown=start(), direct=start(), before=kinds[(index+kinds.length-1)%kinds.length];
    for (const run of [shown,direct]) {
      settle(run,arrival(before));
      run.swap(arrival(kind));
      run.world.control(JSON.stringify(control));
      for (const progress of [0,.1,.24,.3]) run.draw(progress);
    }
    const state=shown.world.capture();
    assert.ok(state,kind+' has no state to hand over during its entrance');
    const built=start();
    built.swap(refresh(kind));
    built.world.restore(state);
    built.draw(1,{delta:500});
    for (const run of [shown,direct]) run.draw(.36);
    built.world.restore(shown.world.capture());
    direct.swap(refresh(kind));
    for (const progress of [.38,.5,.72,1]) {
      assert.deepEqual(built.draw(progress),direct.draw(progress),kind+' differs at '+progress);
    }
  }
}

test('a refresh built in the background part-way through an entrance shows the same frames as one applied on the spot',t=>{
  handOver(t,{angle:.53,lift:.17});
});

test('a refresh built in the background part-way through a close-up keeps its zoom and horizon',t=>{
  handOver(t,{inspect:true});
});

test('a replayed scene can be handed over from its first frame and a departing one only after its exit',t=>{
  const start=open(t), run=start();
  settle(run,arrival('skyline'));
  assert.equal(JSON.parse(run.world.capture()).pose.current,1);
  run.world.restart();
  run.draw(0);
  assert.equal(JSON.parse(run.world.capture()).pose.current,0);
  run.draw(1);
  run.swap(arrival('ribbon'));
  run.draw(.1);
  assert.equal(run.world.capture(),'');
  run.draw(.3);
  const {pose}=JSON.parse(run.world.capture());
  assert.ok(pose.cut>0 && pose.current>0 && pose.current<1);
});
