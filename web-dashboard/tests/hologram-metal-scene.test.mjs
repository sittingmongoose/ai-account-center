import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { PlaneGeometry, Mesh, MeshBasicMaterial, DataTexture } from 'three';
import { exhibit } from './browser/optics/samples.js';
import { nativeCaption } from '../../ios-app/Renderer/labels.js';
import { assets } from '../../ios-app/Renderer/assets.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { defaults } from '../hologram/projection.js';

const lib=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const size = {width:626, height:890, bufferWidth:1252, bufferHeight:1780, outputWidth:1878, outputHeight:2670, top:80, bottom:745};

test('the Metal archive samples interpolated materials at a stable pixel center under MSAA',()=>{
  assert.match(lib.metal,/float3 spike \[\[user\(locn0\)\]\]/);
  assert.doesNotMatch(lib.metal,/centroid_perspective|centroid_no_perspective/);
});

test('native read-ahead matches the next visible captions without speculative foreground painting', async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption,__aacWarmCaptions:globalThis.__aacWarmCaptions};
  t.after(()=>Object.assign(globalThis,saved));
  const calls=[];
  let pending;
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    calls.push(key);
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  globalThis.__aacWarmCaptions=batch=>{
    pending=JSON.parse(batch);
    assert.ok(pending.length<=12);
    assert.equal(new Set(pending).size,pending.length);
  };
  for(const name of ['heat','ribbon','beams','ring','cache']) {
    for(const direction of [1,-1]) {
      const chart=exhibit(name==='cache' ? 'ring' : name);
      if (name==='cache') {
        chart.id='cache';
        for (const item of chart.items) delete item.share;
      }
      chart.items.forEach(item=>{
        item.label=name+direction+' · '+item.label;
        item.text=direction+' · '+item.text;
        if(item.share) item.share=direction+' · '+item.share;
      });
      const world=globalThis.__aacOpen(lib.layouts);
      try {
        world.configure(JSON.stringify({size,config:{...defaults,mode:'duo'}}));
        world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true,direction}));
        world.frame(1252,1780,1878,2670,1,0,0,1,12,true,8,1040,false);
        const warmed=pending;
        assert.ok(warmed.length>0,name);
        assert.ok(warmed.every(key=>!calls.includes(key)),name);
        calls.length=0;
        const selected=chart.items.at(direction);
        world.set(JSON.stringify({selected:selected.id,reason:'selection',direction}));
        world.frame(1252,1780,1878,2670,1,0,0,1,12,true,8,1048,false);
        assert.ok(calls.length>0,name);
        for(const key of calls) assert.ok(warmed.includes(key),name+' missed '+key);
        if (name==='ring') {
          const wrap=pending;
          calls.length=0;
          world.set(JSON.stringify({selected:chart.items[0].id,reason:'selection',direction:-direction}));
          for(const key of calls) assert.ok(wrap.includes(key),name+' missed on return '+key);
        }
        world.set(JSON.stringify({chart:null,finish:'cinematic',reason:'filter',dark:true}));
        assert.deepEqual(pending,[]);
        calls.length=0;
      } finally { world.dispose(); }
    }
  }
});

test('a delayed first raster cannot block later caption uploads or force a second upload on a tap', async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const names=['__aacBind','__aacCaption','__aacWarmCaptions','__aacPreparedCaption'];
  const saved=Object.fromEntries(names.map(name=>[name,globalThis[name]]));
  const store=new Map(), staged=new Map(), live=new Map(), uploads=[];
  const foreground=[];
  const pixels=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  let batch, delay=true;
  globalThis.__aacBind=(kind,id,text,bytes)=>{
    if (!kind) {
      store.delete(id);
      live.delete(id);
      return;
    }
    store.set(id,kind===1 ? bytes : JSON.parse(text));
    if (kind===2 && staged.has(bytes)) {
      const key=staged.get(bytes);
      live.set(id,key);
      uploads.push(key);
    }
  };
  globalThis.__aacCaption=key=>{
    foreground.push(key);
    return pixels(key);
  };
  globalThis.__aacWarmCaptions=json=>{batch=JSON.parse(json);};
  globalThis.__aacPreparedCaption=key=>{
    assert.ok(batch.includes(key));
    if(delay && key===batch[0]) return null;
    const bytes=pixels(key);
    staged.set(bytes,key);
    return bytes;
  };
  const world=globalThis.__aacOpen(lib.layouts);
  t.after(()=>{
    world.dispose();
    Object.assign(globalThis,saved);
  });
  const chart=exhibit('heat');
  chart.items.forEach((item,i)=>{item.text='£'+i+'.37';});
  world.configure(JSON.stringify({size,config:{...defaults,mode:'duo'}}));
  world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true}));
  const first=batch;
  assert.equal(first.length,4);
  function draw() {
    const before=uploads.length;
    const result=world.frame(1252,1780,1878,2670,1,0,0,1,12,true,8,1000,false);
    assert.ok(uploads.length-before<=1);
    return inspect(result,store,true).flatMap(draw=>draw.images);
  }
  draw();
  draw();
  assert.deepEqual(uploads,[first[1]]);
  delay=false;
  for(let i=0;i<4;i++) draw();
  assert.deepEqual(uploads,[...first.slice(1),first[0]]);
  const expected=[...live].find(([,key])=>key===first[0])[0];
  foreground.length=0;
  world.set(JSON.stringify({selected:chart.items[1].id,reason:'selection'}));
  assert.ok(draw().includes(expected));
  assert.deepEqual(foreground,[]);
  assert.equal(uploads.filter(key=>key===first[0]).length,1);
  world.set(JSON.stringify({chart:null,finish:'cinematic',reason:'filter',dark:true}));
  assert.deepEqual(batch,[]);
  world.dispose();
  assert.equal(live.size,0);
});

test('a harbor preview preserves reveal timing and rejects a moving or replaced exhibit',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const world=globalThis.__aacOpen(lib.layouts);
  t.after(()=>{
    world.dispose();
    Object.assign(globalThis,saved);
  });
  const chart=exhibit('beams');
  const payload={chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true};
  world.configure(JSON.stringify({size,config:{...defaults,mode:'duo'}}));
  assert.equal(world.set(JSON.stringify(payload)),'');
  chart.items=Array.from({length:22},(_,i)=>({...chart.items[i%9],id:'model-'+i,col:i}));
  payload.selected=chart.items[0].id;
  const metadata=JSON.parse(world.set(JSON.stringify(payload)));
  assert.deepEqual(metadata.here,chart.items.slice(0,9).map(item=>item.id));
  assert.deepEqual(metadata.there,chart.items.slice(18).map(item=>item.id));
  assert.equal(metadata.target,'model-21');
  const request=JSON.stringify({selected:metadata.target,reason:'selection',direction:-1});
  const next=JSON.parse(world.neighboringPage(metadata.target));
  assert.equal(next.reason,'refresh');
  assert.deepEqual(next.chart,JSON.parse(JSON.stringify(chart)));
  assert.equal(next.selected,metadata.target);
  const draw=p=>world.frame(1252,1780,1878,2670,1,0,0,p,12,true,8,1040,false);
  draw(.33);
  assert.equal(world.capture(),'');
  assert.equal(JSON.parse(world.capture(true)).pose.current,.33);
  assert.equal(world.crossing(request),metadata.target);
  for(const input of [{inspect:true},{spread:1}]) {
    world.control(JSON.stringify(input));
    assert.equal(world.crossing(request),'');
    assert.equal(world.capture(true),'');
  }
  world.control('{}');
  const filtered=JSON.stringify({...payload,reason:'filter'});
  assert.equal(world.crossing(filtered),'');
  assert.equal(world.crossing(JSON.stringify({...payload,reason:'selection'})),'');
  draw(1);
  world.set(JSON.stringify({...payload,reason:'exhibit',direction:-1}));
  draw(.04);
  assert.equal(world.crossing(request),'');
  draw(.46);
  const pose=JSON.parse(world.capture(true)).pose;
  assert.ok(pose.cut>0 && pose.current<.46);
  assert.equal(pose.direction,-1);
  world.set(filtered);
  world.restore(JSON.stringify({...JSON.parse(world.capture(true)),pose}));
  draw(.46);
  assert.deepEqual(JSON.parse(world.capture(true)).pose,pose);
  assert.equal(JSON.parse(world.set(JSON.stringify({reason:'selection',selected:'model-8'}))).target,'model-9');
});

test('native activation restores the last displayed inspection pose in both directions', async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  const resources=new WeakMap();
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const chart=exhibit('columns');
  const json=JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'refresh',dark:true});
  function open(mode) {
    const store=new Map();
    globalThis.__aacBind=(kind,id,text,bytes)=>{
      if (!kind) store.delete(id);
      else store.set(id,kind===1 ? bytes : JSON.parse(text));
    };
    const world=globalThis.__aacOpen(lib.layouts);
    resources.set(world,store);
    t.after(()=>world.dispose());
    world.configure(JSON.stringify({size,config:{...defaults,mode}}));
    world.set(json);
    return world;
  }
  function draw(world,close,delta){
    world.control(JSON.stringify({inspect:close}));
    return world.frame(1252,1780,1878,2670,1,0,0,1,12,true,delta,1040,false).slice();
  }
  for (const mode of ['flat','duo']) {
    const current=open(mode),next=open(mode);
    const styles=(world,data)=>inspect(data,resources.get(world),mode==='duo').map(d=>d.style.key);
    for (const close of [true,false]) {
      draw(current,close,500);
      next.restore(current.capture());
      draw(next,close,500);
      const target=draw(current,!close,500);
      const expected=styles(current,target);
      next.restore(current.capture());
      for (const delta of [0,16,16]) {
        const result=draw(next,!close,delta);
        assert.equal(result[2],0);
        assert.deepEqual(result.slice(12,28),target.slice(12,28));
        assert.deepEqual(styles(next,result),expected);
        assert.equal(JSON.parse(next.capture()).inspected,Number(!close));
      }
    }
  }
});

test('native captions can reuse a live upload across refreshes with independent texture state',t=>{
  const previous=globalThis.__aacCaption;
  t.after(()=>{
    if (previous) globalThis.__aacCaption=previous;
    else delete globalThis.__aacCaption;
  });
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const caption=(text='Same changed account')=>nativeCaption(text,8,2).material.map;
  const commands=[];
  const cache=assets({},(kind,id)=>commands.push([kind,id]));
  const first=caption();
  const id=cache.texture(first);
  cache.next();
  const again=caption();
  assert.notEqual(first,again);
  assert.equal(cache.texture(again),id);
  assert.deepEqual(commands,[[2,id]]);
  const alternate=caption();
  alternate.anisotropy=1;
  assert.notEqual(cache.texture(alternate),id);
  assert.notEqual(cache.texture(caption('Different account')),id);
  first.needsUpdate=true;
  assert.notEqual(cache.texture(first),id);
  assert.equal(cache.texture(again),id);
  const elsewhere=assets({},()=>{});
  assert.equal(elsewhere.texture(again),1);
  elsewhere.dispose();
  cache.next();
  cache.trim();
  assert.ok(!commands.some(([kind])=>kind===0));
  cache.next();
  cache.trim();
  assert.equal(commands.filter(([kind,handle])=>kind===0 && handle===id).length,1);
  assert.notEqual(cache.texture(again),id);
  cache.dispose();
  assert.deepEqual(commands.filter(([kind])=>kind===0).map(c=>c[1]).sort(),commands.filter(([kind])=>kind===2).map(c=>c[1]).sort());
});

test('the shipped storm shader integrates each view ray without borrowing opacity from another pixel', () => {
  const storms=Object.keys(lib.layouts).filter(key=>lib.layouts[key].textures.some(t=>t.name==='shadeMap'));
  assert.equal(storms.length,1);
  const source=lib.metal.split(`namespace aac_${storms[0]}_f {`)[1].split('namespace aac_')[0];
  assert.match(source,/\bhalf[234]?\s/);
  assert.match(source,/profile\.sample\(/);
  assert.match(source,/field\.sample\(/);
  assert.match(source,/shadeMap\.sample\(/);
  assert.doesNotMatch(source,/\b(?:quad|simd)_(?:shuffle|broadcast|read|permute)\w*\b/);
});

function label(text,w,h,options) {
  const map=new DataTexture(new Uint8Array([211,169,14,255]),1,1);
  const mesh=new Mesh(new PlaneGeometry(w,h),new MeshBasicMaterial({map,transparent:true,depthWrite:false}));
  mesh.userData.text=text;
  mesh.userData.secondary=options?.secondary;
  return mesh;
}

function inspect(data,resources,folded) {
  const drawsSeen=[];
  const values=new Float32Array(data.buffer,data.byteOffset,data.length);
  let start=4;
  assert.equal(data.length,data[1]);
  let stages=0, lastY=0;
  for(let i=0;i<data[0];i++) {
    const [mirror, width,height,y,draws] = data.subarray(start,start+5);
    assert.ok(draws>0);
    for (let k=8;k<24;k++) assert.ok(Number.isFinite(values[start+k]));
    if (mirror) {
      assert.equal(i,0);
      assert.equal(width/height,1.6);
    } else {
      assert.equal(width,size.bufferWidth);
      assert.equal(y,lastY);
      lastY += height;
      stages++;
    }
    start+=24;
    for (let j=0;j<draws;j++) {
      const [id,first,count,instances,cull,flipped] = data.subarray(start,start+6);
      const { style, buffers, index, slots, bytes } = resources.get(id);
      assert.ok(cull<3 && flipped<2 && count>0 && instances>0);
      const layout=lib.layouts[style.key];
      const images=[];
      drawsSeen.push({id,style,layout,images});
      assert.ok(lib.styles.some(s => JSON.stringify(s)===JSON.stringify(style)),style.key);
      if (index) assert.ok(resources.get(index).length>=first+count);
      for (let k=0;k<buffers.length;k++) {
        const attr=style.attributes[k];
        const stream=resources.get(buffers[k]);
        if (attr.bytes) {
          assert.ok(attr.size===3 || (attr.bytes==='unorm' && attr.size===1));
          assert.ok(['snorm','unorm','uint'].includes(attr.bytes));
          assert.equal(stream.constructor,attr.bytes==='snorm'?Int8Array:Uint8Array);
        } else assert.ok(stream instanceof Float32Array);
        const vertices=stream.length/attr.size;
        assert.ok(vertices >= (attr.instance ? instances : index ? 1 : first+count), layout.attributes[k].name);
      }
      assert.equal(layout.bytes,bytes);
      start += 6;
      for (let k=0;k<slots.length;k++) {
        assert.equal(slots[k],layout.textures[k].slot);
        const handle=data[start++];
        images.push(handle);
        if (!handle) assert.equal(layout.textures[k].name,'planar');
        else assert.ok(resources.has(handle));
      }
      start=(start+3)&~3;
      for (const field of layout.uniforms) {
        const n=field.type==='mat4'?16:field.type==='mat3'?11:field.type.startsWith('vec') ? Number(field.type[3]) : 1;
        for (let k=0;k<field.count;k++) for(let m=0;m<n;m++) {
          assert.ok(Number.isFinite(values[start+(field.offset>>2)+4*k+m]),style.key+' '+field.name);
        }
      }
      start+=bytes/4;
    }
  }
  assert.equal(start,data.length);
  assert.equal(stages,folded?2:1);
  assert.equal(lastY,size.bufferHeight);
  return drawsSeen;
}

for (const name of ['skyline','columns','ribbon','ring','deck','stack','beams','heat']) {
  test('Signed Metal packet covers both views and releases all resources for '+name,()=>{
    const resources=new Map();
    const world=metalWorld(lib.layouts,label,(kind,id,text,bytes)=>{
      if (!kind) assert.equal(resources.delete(id),true);
      else if (kind===1) {
        assert.ok(bytes instanceof Uint32Array || bytes instanceof Float32Array ||
          bytes instanceof Uint8Array || bytes instanceof Int8Array);
        resources.set(id,bytes);
      } else {
        const descriptor=JSON.parse(text);
        if (kind===2 && !descriptor.name) {
          const {width,height,depth=1,channels}=descriptor;
          assert.equal(bytes.length,width*height*depth*channels);
        }
        resources.set(id,descriptor);
      }
    });
    for(const heatView of name==='heat'?['dial','day','city','map']:[undefined]) {
      const chart={...exhibit(name),heatView};
      world.set(chart,chart.items[1].id,'cinematic',true,'refresh');
      for(const [mode,progress,time,quality,spread] of [
        ['flat',.35,.5,.72,0],['duo',1,8,1,0],['duo',1,11,1,.95],['flat',1,11.2,1,0],
      ]) {
        const packet=world.frame({size,config:{...defaults,mode},time,progress,effects:true,delta:18,quality,
          control:{angle:.2,spread,pointer:{x:.45,y:.6}},jx:.31,jy:-.12});
        inspect(packet,resources,mode==='duo');
      }
      const original = new Set(resources.keys());
      for (const [i,spread] of [[0,0],[2,1],[1,1],[0,0],[1,0]]) {
        world.set(chart,chart.items[i].id,'cinematic',true,'selection');
        const next=world.frame({size,config:{...defaults,mode:'duo'},time:11.4,progress:1,effects:true,delta:24,quality:1,
          control:{angle:.2,spread},jx:.18,jy:-.11});
        inspect(next,resources,true);
        const shared=[...original].filter(key=>resources.has(key));
        assert.ok(shared.length>original.size*.42,'Landscape resources survive a tap: '+shared.length+'/'+original.size);
      }
    }
    assert.ok(resources.size>0);
    world.dispose();
    assert.equal(resources.size,0);
  });
}

for(const mode of ['flat','duo']) {
  test('Alpine trace changes Metal depth state on entering and leaving the cabin in '+mode,()=>{
    const resources=new Map();
    const world=metalWorld(lib.layouts,label,(kind,id,text,bytes)=>{
      if(!kind) resources.delete(id);
      else resources.set(id,kind===1 ? bytes : JSON.parse(text));
    });
    const chart=exhibit('ribbon');
    world.set(chart,chart.items[5].id,'cinematic',true,'entry');
    let time=8;
    const sample=(close, frames)=>{
      let packet;
      for(let i=0;i<frames;i++) {
        time+=.06;
        packet=world.frame({size,config:{...defaults,mode},time,progress:1,delta:60,effects:true,control:{inspect:close}});
      }
      const draws=inspect(packet,resources,mode==='duo')
        .filter(({layout})=>layout.uniforms.some(field=>field.name==='dominant'));
      assert.equal(draws.length,mode==='duo'?6:3);
      assert.ok(draws.every(({style})=>style.depthTest===close && !style.depthWrite));
      return new Set(draws.map(d=>d.id));
    };
    const normal=sample(false,1);
    const close=sample(true,8);
    for(const id of close) assert.ok(!normal.has(id));
    const returned=sample(false,26);
    for(const id of returned) assert.ok(!close.has(id));
    world.dispose();
    assert.equal(resources.size,0);
  });
}
