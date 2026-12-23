import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync, readdirSync } from 'node:fs';
import { PlaneGeometry, Mesh, MeshBasicMaterial, DataTexture, Raycaster, Vector3, Material } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { nativeCaption } from '../../ios-app/Renderer/labels.js';
import { assets } from '../../ios-app/Renderer/assets.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { defaults } from '../hologram/projection.js';

const lib=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const size = {width:626, height:890, bufferWidth:1252, bufferHeight:1780, outputWidth:1878, outputHeight:2670, top:80, bottom:745};

const weights={cinematic:[0,0,0],sculpted:[1,0,0],mechanical:[0,1,0],holographic:[0,0,1]};
const lookOn=({costume})=>costume ? [...costume.subarray(32,35)] : weights.cinematic;
const between=(from,to,share)=>from.map((value,i)=>value+(to[i]-value)*share);
const alike=(look,other,text)=>assert.ok(look.every((value,i)=>Math.abs(value-other[i])<1e-6),`${text}: ${look} instead of ${other}`);

test('draws keep 16-bit index streams compact and rebind 32-bit replacements without truncation',()=>{
  const draws=new Map(), buffers=new Map();
  const cache=assets(lib.layouts,(kind,id,text,array)=>{
    if (kind===3) draws.set(id,JSON.parse(text));
    if (kind===1) buffers.set(id,array);
  });
  const plane=new PlaneGeometry(), mesh=new Mesh(plane,new MeshBasicMaterial({depthWrite:false}));
  plane.setDrawRange(3,3);
  const small=draws.get(cache.draw(mesh).id);
  assert.equal(small.indexBytes,2);
  assert.equal(buffers.get(small.index),plane.index.array);
  assert.equal(buffers.get(small.index).byteLength,12);
  cache.next();
  const wide = new PlaneGeometry(1,1,256,256);
  plane.setIndex(wide.index);
  const large=draws.get(cache.draw(mesh).id);
  assert.equal(large.indexBytes,4);
  const indices=buffers.get(large.index);
  assert.equal(indices,wide.index.array);
  assert.ok(indices.some(x=>x>65535));
  cache.next();
  plane.setIndex(null);
  const plain=draws.get(cache.draw(mesh).id);
  assert.equal(plain.indexBytes,0);
  assert.equal(plain.index,0);
  cache.dispose();
  plane.dispose();
  mesh.material.dispose();
  wide.dispose();
});

test('unchanged Metal streams survive trimming while edits and replacements reach the next draw',()=>{
  const plane=new PlaneGeometry(), mesh=new Mesh(plane,new MeshBasicMaterial({depthWrite:false}));
  const other=new Mesh(plane,mesh.material);
  const uploads=[], removed=[];
  const cache=assets(lib.layouts,(kind,id,text,data)=>{
    if(kind===1)uploads.push({id,data});
    if(kind===0)removed.push(id);
  });
  const position=plane.getAttribute('position');
  const slot=cache.draw(mesh);
  const first=slot.id;
  const initial=uploads.find(x=>x.data===position.array).id;
  const companion=cache.draw(other).id;
  uploads.length=0;
  for(let frame=0;frame<6;frame++) {
    cache.next();
    assert.equal(cache.draw(mesh).id,first);
    assert.equal(cache.draw(other).id,companion);
    cache.trim();
  }
  assert.deepEqual(removed,[]);
  assert.deepEqual(uploads,[]);
  cache.next();
  position.setY(1,.88);
  position.needsUpdate=true;
  assert.equal(cache.draw(mesh).id,first);
  assert.equal(cache.draw(other).id,companion);
  assert.deepEqual(uploads,[{id:initial,data:position.array}]);
  position.setY(1,.57);
  position.needsUpdate=true;
  const changed=cache.draw(other);
  assert.notEqual(changed.id,companion);
  assert.equal(uploads.length,2);
  const fresh=uploads[1].id;
  assert.notEqual(fresh,initial);
  assert.ok(changed.buffers.includes(fresh));
  cache.next();
  const rebound=cache.draw(mesh);
  assert.notEqual(rebound.id,first);
  assert.ok(rebound.buffers.includes(fresh));
  const clone=position.clone();
  plane.setAttribute('position',clone);
  const switched=cache.draw(mesh);
  assert.notEqual(switched.id,rebound.id);
  assert.equal(uploads[2].data,clone.array);
  assert.ok(switched.buffers.includes(uploads[2].id));
  for(let i=0;i<3;i++) {
    cache.next();
    assert.equal(cache.draw(mesh).id,switched.id);
    cache.trim();
  }
  for(const id of [initial,fresh,companion,first,rebound.id])assert.ok(removed.includes(id));
  for(const id of [switched.id,switched.index,...switched.buffers])assert.ok(!removed.includes(id));
  cache.dispose();
  assert.equal(removed.length,new Set(removed).size);
  plane.dispose();
  mesh.material.dispose();
});

test('the Metal archive samples interpolated materials at a stable pixel center under MSAA',()=>{
  assert.equal(lib.metal.match(/float2 spike \[\[user\(locn0\)\]\]/g)?.length,2);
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

test('a staged entrance holds hidden lighthouse maps through the reveal and releases both scenes',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const active=new Set();
  const uploads=[];
  const rasters=new Set();
  const duplicates=[];
  let switched=false;
  const layout=JSON.stringify({size,config:{...defaults,mode:'duo',angle:134.06,tabletop:true}});
  const payload=(name,reason='exhibit')=>{
    const chart=exhibit(name);
    return JSON.stringify({chart,selected:chart.items[0].id,finish:name==='columns' ? 'cinematic' : 'mechanical',dark:true,reason,direction:-1});
  };
  function open(name) {
    globalThis.__aacBind=(kind,id,text,bytes)=>{
      const key=name+'/'+id;
      if (kind) active.add(key);
      else assert.ok(active.delete(key));
      if (name==='heat' && kind===2) {
        const asset=JSON.parse(text).name;
        if (asset) uploads.push(asset);
        if (bytes) {
          if (switched && rasters.has(bytes)) duplicates.push(id);
          rasters.add(bytes);
        }
      }
    };
    const world=globalThis.__aacOpen(lib.layouts);
    world.configure(layout);
    return world;
  }
  const prior=open('columns'), next=open('heat');
  t.after(()=>{
    prior.dispose();
    next.dispose();
    Object.assign(globalThis,saved);
  });
  const draw=(model,p,delta=8)=>model.frame(1252,1780,1878,2670,.68,0,0,p,4,true,delta,1000+p*1500,false);
  prior.set(payload('columns','entry'));
  draw(prior,1);
  const json=payload('heat');
  for(const reason of ['filter','refresh','selection']) assert.equal(prior.depart(payload('heat',reason)),0);
  const cut=prior.depart(payload('deck'));
  assert.equal(cut,.22);
  draw(prior,.08);
  assert.equal(prior.depart(json),cut);
  assert.equal(prior.capture(),'');
  next.set(json);
  next.restore(prior.capture(false,true));
  draw(next,1);
  assert.ok(uploads.includes('lime-relief'));
  const staged=uploads.slice();
  const leaving=draw(prior,.215);
  assert.equal(leaving.dissolve,-1);
  assert.equal(leaving.costume,undefined);
  assert.equal(prior.point(.5,.5),'null');
  next.restore(prior.capture(false,true));
  const choice=JSON.stringify({selected:'test-1',reason:'selection'});
  prior.set(choice,json);
  draw(prior,1);
  assert.equal(JSON.parse(prior.capture()).config.angle,134.06);
  prior.dispose();
  for (const t of [cut,.226,.232,.248,.28,.5,.75,.93,1]) {
    if(t===.226) {
      switched=true;
      next.set(choice);
    }
    const packet=draw(next,t), {dissolve:amount}=packet;
    if (t<.337) assert.ok(Math.abs(amount-(1-(t-cut)/(1-cut)/.15))<1e-7);
    else assert.equal(amount,undefined);
    alike(lookOn(packet),between(weights.mechanical,weights.cinematic,amount ?? 0),'the look at '+t);
  }
  draw(next,1,500);
  assert.ok(rasters.size>2);
  assert.deepEqual(duplicates,[]);
  assert.deepEqual(uploads,staged);
  assert.equal(JSON.parse(next.capture()).config.angle,134.06);
  next.dispose();
  assert.equal(active.size,0);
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
  assert.equal(JSON.parse(world.capture()).pose.current,.33);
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
        assert.equal(JSON.parse(next.capture()).pose.inspection.progress,Number(!close));
      }
    }
  }
});

test('a Metal caption shares only its plane and compatible commands, never its measurement or pixel state', t => {
  const prior=globalThis.__aacCaption;
  t.after(()=>{
    if(prior) globalThis.__aacCaption=prior;
    else delete globalThis.__aacCaption;
  });
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const live=new Set();
  const cache=assets(lib.layouts,(kind,id)=>{
    if(kind) live.add(id);
    else assert.equal(live.delete(id),true);
  });
  const first=nativeCaption('Reading 33',8,2);
  const another=nativeCaption('Reading 72',8,2);
  const wider=nativeCaption('Reading 74',9,2);
  const taller=nativeCaption('Reading 75',8,3);
  assert.equal(first.geometry,another.geometry);
  assert.notEqual(first.material,another.material);
  assert.notEqual(first.geometry,wider.geometry);
  assert.notEqual(first.geometry,taller.geometry);
  const draw=cache.draw(first);
  assert.equal(cache.draw(another).id,draw.id);
  assert.notEqual(cache.texture(first.material.map),cache.texture(another.material.map));
  assert.notEqual(cache.draw(wider).id,draw.id);
  assert.notEqual(cache.draw(taller).id,draw.id);
  another.material.depthTest=false;
  const overlay=cache.draw(another);
  assert.notEqual(overlay.id,draw.id);
  assert.equal(cache.draw(first).id,draw.id);
  assert.equal(cache.draw(another).id,overlay.id);
  another.material.depthTest=true;
  assert.equal(cache.draw(another).id,draw.id);
  first.geometry.dispose();
  first.material.map.dispose();
  assert.equal(cache.draw(another).id,draw.id);
  for(let i=0;i<64;i++) nativeCaption('Reading 80',10+i/100,2);
  const again=nativeCaption('Reading 33',8,2);
  assert.notEqual(again.geometry,first.geometry);
  cache.next();
  cache.trim();
  assert.ok(live.has(draw.id));
  cache.next();
  cache.trim();
  assert.equal(live.size,0);
  assert.notEqual(cache.draw(another).id,draw.id);
  cache.dispose();
  assert.equal(live.size,0);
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

test('the Atlantic horizon clips before fragment shading and both lava flows keep full-precision speed',()=>{
  const sources=(stage,...names)=>Object.entries(lib.layouts)
    .filter(([,layout])=>names.every(name=>layout.textures.some(t=>t.name===name)))
    .map(([key])=>lib.metal.split(`namespace aac_${key}_${stage} {`)[1].split('namespace aac_')[0]);
  const [sea]=sources('v','polar','northsea');
  assert.match(sea,/\[\[clip_distance\]\]/);
  assert.doesNotMatch(sources('f','polar','northsea')[0],/discard_fragment\(/);
  const cone=sources('f','basalt').find(source=>source.includes('in.path'));
  const speeds=[...cone.matchAll(/\.seconds \* \(([.\d]+) \+ \(([.\d]+) \* in\.path\.y\)\)/g)];
  assert.equal(speeds.length,2);
  for(const [i,[,base,gain]] of speeds.entries()){
    const [initial,rate]=i===0?[.62,1.26]:[.34,.74];
    for(const seconds of [321,1200,3600]) for(const power of [.14721,.73647,.99833]){
      const phase=seconds*(Number(base)+Number(gain)*power);
      assert.ok(Math.abs(phase-seconds*(initial+rate*power))<.001);
    }
  }
});

test('the shipped storm shaders, inside the glass, over the border of the folded phone and over the border of an upright pane, integrate each view ray without borrowing opacity from another pixel', () => {
  const storms=Object.keys(lib.layouts).filter(key=>lib.layouts[key].textures.some(t=>t.name==='shadeMap')).map(key=>lib.metal.split(`namespace aac_${key}_f {`)[1].split('namespace aac_')[0]);
  assert.deepEqual(storms.map(source=>/\[\[depth\(any\)\]\]/.test(source)).sort(),[false,false,true]);
  for(const source of storms) {
    assert.match(source,/\bhalf[234]?\s/);
    assert.match(source,/profile\.sample\(/);
    assert.match(source,/field\.sample\(/);
    assert.match(source,/shadeMap\.sample\(/);
    assert.doesNotMatch(source,/\b(?:quad|simd)_(?:shuffle|broadcast|read|permute)\w*\b/);
  }
});

function label(text,w,h,options) {
  const map=new DataTexture(new Uint8Array([211,169,14,255]),1,1);
  const mesh=new Mesh(new PlaneGeometry(w,h),new MeshBasicMaterial({map,transparent:true,depthWrite:false}));
  mesh.userData.text=text;
  mesh.userData.secondary=options?.secondary;
  return mesh;
}

test('native cinematic close-ups carry the same theme brightness as the browser through both packet clocks',t=>{
  const chart=exhibit('skyline');
  const config={...defaults,mode:'flat',window:true,auto:true,eyeY:0,eyeZ:550,widthMm:290.53,heightMm:188.93};
  const eye={x:0,y:0,z:550};
  for(const clock of [false,true]) {
    const prior=globalThis.__aacClock, edges=[];
    let world;
    try {
      if(clock) globalThis.__aacClock=n=>edges.push(n);
      else delete globalThis.__aacClock;
      world=metalWorld(lib.layouts,label,()=>{});
      const sample=(effects,inspect)=>world.frame({size,config,eye,time:8,progress:1,delta:500,effects,control:{inspect,angle:.24}});
      for(const dark of [true,false,true]) {
        world.set(chart,chart.items[0].id,'cinematic',dark,'refresh');
        for(const inspect of [false,true]) {
          assert.equal(sample(true,inspect).brightness,dark?.64:.36);
          assert.equal(sample(false,inspect).brightness,0);
        }
      }
      assert.deepEqual(edges,clock?Array.from({length:12},()=>[0,1,2,3]).flat():[]);
    } finally {
      world?.dispose();
      if(prior===undefined) delete globalThis.__aacClock;
      else globalThis.__aacClock=prior;
    }
  }
});

test('only an exhibit or style borrows light from the departing world, never a changed filter',t=>{
  const world=metalWorld(lib.layouts,label,()=>{});
  t.after(()=>world.dispose());
  const eye={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',tabletop:true,angle:134.06};
  const show=(kind,reason)=>{
    const chart=exhibit(kind);
    world.set(chart,chart.items[0].id,'cinematic',true,reason);
  };
  const sample=(progress,effects=true)=>world.frame({size,config,eye,time:2,progress,delta:8,effects,control:{}});
  const light=(progress,effects=true)=>sample(progress,effects).dissolve;
  show('skyline','entry');
  assert.equal(light(.15),undefined);
  light(1);
  for(const reason of ['style','exhibit']){
    show('heat',reason);
    assert.equal(light(.19),-1);
    assert.equal(light(.22),1);
    assert.ok(light(.26)>.6);
    assert.equal(light(.28,false),undefined);
    show('ring','filter');
    assert.equal(light(.3),undefined);
    assert.equal(light(1),undefined);
  }
  for(const interruption of [.22,.221,.25,.27265,.29,.32]){
    show('columns','filter');
    light(1);
    show('skyline','exhibit');
    assert.equal(light(.21),-1);
    const previous=light(interruption);
    assert.ok(previous>0);
    show('ring','exhibit');
    assert.equal(light(0),previous);
    assert.equal(world.point(.5,.5),null);
    let level=0;
    for(const time of [.02,.055,.091,.104]){
      const packet=sample(time);
      assert.equal(packet.dissolve,previous);
      assert.ok(packet.defocus>=level);
      level=packet.defocus;
      assert.equal(packet.retainField,undefined);
    }
    assert.equal(level,1);
    const cut=sample(.105);
    assert.equal(cut.dissolve,1);
    assert.equal(!!cut.retainField,previous<.99);
    assert.equal(sample(.106).retainField,undefined);
    assert.equal(light(1),undefined);
  }
  for(const interruption of [.241,.278,.3]){
    show('columns','filter');
    light(1);
    show('skyline','exhibit');
    assert.equal(light(.19),-1);
    light(interruption);
    show('ring','exhibit');
    const prior=light(.09);
    show('heat','exhibit');
    assert.equal(light(0),prior);
    const further=light(.04);
    show('deck','style');
    assert.equal(light(0),further);
    assert.equal(world.point(.5,.5),null);
    assert.equal(light(.105),1);
    assert.equal(light(1),undefined);
  }
  show('skyline','exhibit');
  assert.equal(light(.16),-1);
  world.restart();
  assert.equal(light(.23),undefined);
  show('skyline','refresh');
  assert.equal(light(.25),undefined);
});

test('a picture keeps the look of the scene on it until the next one dissolves in, then glides to its look',t=>{
  const world=metalWorld(lib.layouts,label,()=>{});
  t.after(()=>world.dispose());
  const eye={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',tabletop:true,angle:134.06};
  const charts=['skyline','columns'].map(exhibit);
  const show=(finish,reason)=>{
    if(reason==='exhibit') charts.reverse();
    world.set(charts[0],charts[0].items[0].id,finish,true,reason);
  };
  const sample=(progress,delta=8,aligning=false)=>world.frame({size,config:{...config,instrument:aligning},eye,time:2,progress,delta,effects:true,control:{}});
  for(const [from,to] of [['cinematic','sculpted'],['holographic','cinematic'],['mechanical','sculpted'],['cinematic','cinematic']]){
    const before=weights[from], after=weights[to];
    show(from,'refresh');
    alike(lookOn(sample(1,500)),before,from);
    show(to,'exhibit');
    for(const progress of [0,.004,.11,.219]) alike(lookOn(sample(progress)),before,`${from} to ${to} at ${progress}`);
    let last=before;
    for(let progress=.22;progress<.36;progress+=1/216){
      const packet=sample(progress), look=lookOn(packet);
      alike(look,between(after,before,packet.dissolve ?? 0),`${from} to ${to} at ${progress}`);
      assert.ok(look.every((value,i)=>Math.abs(value-last[i])<.041),`${from} to ${to} at ${progress}: ${last} then ${look}`);
      last=look;
    }
    alike(last,after,to);
  }
  show('sculpted','refresh');
  alike(lookOn(sample(1,500)),weights.sculpted,'sculpted');
  assert.equal(sample(1,8,true).costume,undefined);
  show('cinematic','refresh');
  sample(1,500);
  show('sculpted','exhibit');
  const middle=lookOn(sample(.27));
  assert.ok(middle[0]>.1 && middle[0]<.7,`${middle}`);
  show('cinematic','exhibit');
  for(const progress of [0,.03,.104,.105]) alike(lookOn(sample(progress)),middle,'the interrupted look at '+progress);
  assert.equal(sample(1).costume,undefined);
});

test('Harbor, Alpine, Lighthouse and Cove sounds follow the same folded coordinates on both renderers',t=>{
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  for(const [kind,name] of [['beams','Harbor tug'],['ribbon','Glacier lift'],['heat','Western reef'],['ring','Eruption column']]){
    const chart=exhibit(kind);
    const {stage,scene,display,size:bounds}=foldedWorld(t,chart);
    const native=metalWorld(lib.layouts,label,()=>{});
    t.after(()=>native.dispose());
    const surface={...size,...bounds};
    native.set(chart,chart.items[0].id,'cinematic',true,'entry');
    const mesh=scene.getObjectByName(name);
    assert.ok(mesh,name);
    for(const x of [-90,0,90]) for(const angle of [0,1.57,3.14,-1.57]) for(const time of [0,4.15,7.5,13.1,23.5]){
      const eye={...seat,x};
      stage.frame(config,eye,1,time,true,16,{angle});
      const packet=native.frame({config,size:surface,eye,time,progress:1,effects:true,delta:16,control:{angle}});
      assert.equal(packet.soundKind,kind);
      assert.equal(packet.soundTime,time);
      assert.deepEqual(packet.soundPan,stage.soundPan);
      assert.deepEqual(packet.soundLevels,stage.soundLevels);
      if(kind==='skyline' || kind==='heat'){
        assert.equal(packet.soundLevels.length,kind==='heat' ? 3 : 2);
        assert.ok(packet.soundLevels.every(v=>Number.isFinite(v) && Math.abs(v)<=1));
        assert.notEqual(packet.soundLevels,stage.soundLevels);
      } else assert.equal(packet.soundLevels,undefined);
      const lift=mesh.material?.uniforms.tram?.value;
      const anchors=kind==='heat' ? [[11.21,1,-6.62],[14.56,.42,-5.38]] :
        kind==='ring' ? [[0,0,0],[38,23,-8]] :
        lift ? [[lift.x,lift.y,lift.z],[lift.x,lift.y-3.15,lift.z]] : [[0,1.7,0],[-3.31/mesh.scale.x,0,0]];
      for(const [i,xyz] of anchors.entries()){
        const [u]=display(mesh.localToWorld(new Vector3(...xyz)));
        assert.ok(Math.abs(Math.max(-1,Math.min(1,u*2-1))-packet.soundPan[i])<.0001);
      }
    }
  }
});

test('both panes locate the braking coach, wheel spray, funnel, bell and rain chain through a seated turn',t=>{
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  for (const kind of ['skyline','columns','deck']) {
    const chart=exhibit(kind);
    const {stage,scene,display,size:bounds}=foldedWorld(t,chart);
    const native=metalWorld(lib.layouts,label,()=>{});
    t.after(()=>native.dispose());
    const surface={...size,...bounds};
    native.set(chart,chart.items[0].id,'cinematic',true,'entry');
    const house=scene.getObjectByName('Machiya and shoji');
    const site=(x,h,z)=>{
      const ground=scene.getObjectByName('Prairie and wagon road');
      const surface=new Mesh(ground.geometry,ground.material);
      const ray=new Raycaster(new Vector3(x,100,z),new Vector3(0,-1,0));
      const [contact]=ray.intersectObject(surface,false);
      assert.ok(contact);
      return contact.point.add(new Vector3(0,h,0));
    };
    const field=kind==='columns'?[site(31.8,.88,-5),site(41.88,2.55,-5.6)]:[];
    const lip=new Vector3();
    if(kind==='deck'){
      const {position,surface}=house.geometry.attributes;
      let count=0;
      for(let i=0;i<position.count;i++){
        const p=new Vector3().fromBufferAttribute(position,i);
        if(surface.getX(i)===5 && p.x<-45 && p.x>-47 && p.z<-12 && p.z>-15 && Math.abs(p.y-12.61)<.001){
          lip.add(p);
          count++;
        }
      }
      assert.equal(count,8);
      lip.divideScalar(count);
    }
    for(const x of [-90,0,90]) for(const angle of [0,1.57,3.14,-1.57]) for(const time of [4.8,5.6,9.17,10.5,12.3]){
      const eye={...seat,x};
      stage.frame(config,eye,1,time,true,16,{angle});
      const packet=native.frame({config,size:surface,eye,time,progress:1,effects:true,delta:16,control:{angle}});
      assert.equal(packet.soundKind,kind);
      assert.equal(packet.soundTime,time);
      assert.deepEqual(packet.soundPan,stage.soundPan);
      assert.deepEqual(packet.soundLevels,stage.soundLevels);
      if(kind==='skyline' || kind==='heat'){
        assert.equal(packet.soundLevels.length,kind==='heat' ? 3 : 2);
        assert.ok(packet.soundLevels.every(v=>Number.isFinite(v) && Math.abs(v)<=1));
        assert.notEqual(packet.soundLevels,stage.soundLevels);
      } else assert.equal(packet.soundLevels,undefined);
      const expect=(i,node,p)=>{
        const [u]=display(node.localToWorld(p));
        const target=Math.max(-1,Math.min(1,u*2-1));
        assert.ok(Math.abs(target-packet.soundPan[i])<.0001,[kind,x,angle,time,i,target,packet.soundPan[i]].join());
      };
      if(kind==='skyline'){
        const line=scene.getObjectByName('West Hall platforms').parent;
        expect(0,line.children[3],new Vector3(0,1,0));
        const street=scene.getObjectByName('Boulevard');
        const cars=street.material.uniforms.traffic.value.slice(1,5);
        const near=cars.reduce((a,b)=>Math.abs(a.x)<Math.abs(b.x)?a:b);
        expect(1,street.parent,new Vector3(near.x,.08,near.y));
      }else if(kind==='columns'){
        const storm=scene.getObjectByName('Supercell');
        const {data,width}=storm.material.uniforms.profile.value.image;
        assert.equal(packet.soundPan.length,4);
        expect(2,storm.parent,field[0].clone());
        expect(3,storm.parent,field[1].clone());
        const lean=storm.material.uniforms.bank.value;
        assert.equal(lean,scene.getObjectByName('Wind damage').material.uniforms.bank.value);
        for(const [i,row] of [0,Math.round(.29*(width-1))].entries()){
          const h=82*row/(width-1);
          expect(i,storm.parent,new Vector3(4+28*data[row*4]/255,h,-36+8*data[row*4+1]/255).addScaledVector(lean,h));
        }
      }else{
        const temple=scene.getObjectByName('Hillside temple');
        const v=temple.material.uniforms.vista.value;
        const p=temple.geometry.boundingBox.getCenter(new Vector3());
        if(!temple.visible) p.multiplyScalar(-32/(v.x*p.x*temple.scale.x+v.y*p.z));
        const axis=new Vector3(v.x,0,v.y);
        const place=point=>{
          const distance=axis.dot(point);
          point.y*=1.18;
          return point.addScaledVector(axis,distance*v.w).divideScalar(1+distance*v.z);
        };
        expect(0,temple,place(p));
        expect(1,house,place(lip.clone()));
      }
    }
  }
});

test('rescue, hawk, pilot cutter and crane foley project from the posed subjects across the hinge', t => {
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  for(const [kind,name] of [['stack','Red-tailed hawk'],['ribbon','Air rescue'],['beams','Harbor tug'],['heat','Island cutters']]) {
    const chart=exhibit(kind);
    const {stage,scene,display,size:bounds}=foldedWorld(t,chart);
    const native=metalWorld(lib.layouts,label,()=>{});
    t.after(()=>native.dispose());
    const surface={...size,...bounds};
    native.set(chart,chart.items[0].id,'cinematic',true,'entry');
    const subject=scene.getObjectByName(name);
    let loads;
    scene.traverse(node=>{
      if(node.material?.uniforms?.hoists && node.material?.uniforms?.hoists.value.length===2) loads=node.material.uniforms.hoists.value;
    });
    const distinct=[new Set(),new Set()];
    for(const x of [-90,0,90]) for(const angle of [0,1.57,3.14,-1.57]) for(const time of [0,4.15,7.5,13.1,23.5,43.5]){
      const eye={...seat,x};
      stage.frame(config,eye,1,time,true,16,{angle});
      const packet=native.frame({config,size:surface,eye,time,progress:1,effects:true,delta:16,control:{angle}});
      assert.deepEqual(packet.soundPan,stage.soundPan,kind);
      assert.equal(packet.soundPan.length,kind==='beams'?4:3);
      function expect(slot,position){
        const [u]=display(position);
        const p=Math.max(-1,Math.min(1,u*2-1));
        assert.ok(Math.abs(p-packet.soundPan[slot+2])<.0001,[kind,time,x,angle,slot,p,packet.soundPan[slot+2]].join());
        distinct[slot].add(Math.round(p*100));
      }
      if(kind==='beams'){
        for(const [slot,load] of loads.entries()){
          expect(slot,subject.parent.localToWorld(new Vector3(load.x,load.z,load.y)));
        }
      } else if(kind==='heat'){
        const {fleet,balance}=subject.material.uniforms;
        const {x,y}=fleet.value[2];
        expect(0,subject.localToWorld(new Vector3(x,balance.value.x+1.96,y)));
      } else expect(0,subject.getWorldPosition(new Vector3()));
    }
    for(const slot of distinct.slice(0,kind==='beams'?2:1)) assert.ok(slot.size>10,kind);
  }
});

test('the native sound positions travel with the presented Canyon frame only',t=>{
  const world=metalWorld(lib.layouts,label,()=>{});
  t.after(()=>world.dispose());
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  const frame=(turn,x)=>world.frame({size,config,eye:{...seat,x},time:.13,progress:1,delta:16,effects:true,
    control:{angle:turn*Math.PI/180}});
  const canyon=exhibit('stack');
  world.set(canyon,canyon.items[0].id,'cinematic',true,'refresh');
  const first=frame(-50,90);
  const snapshot=[...first.soundPan];
  assert.ok(snapshot[0]<0 && snapshot[1]>0);
  assert.notDeepEqual(frame(50,-90).soundPan,first.soundPan);
  assert.deepEqual(first.soundPan,snapshot);
  const sky=exhibit('skyline');
  world.set(sky,sky.items[0].id,'cinematic',true,'exhibit');
  const during=(time,progress)=>world.frame({size,config,eye:seat,time,progress,delta:16,effects:true,control:{angle:0}});
  const departure=during(.13,.05);
  assert.equal(departure.soundKind,'stack');
  assert.equal(departure.soundTime,.13);
  assert.equal(departure.soundLevels,undefined);
  const last=during(.39,.218);
  assert.equal(last.soundKind,'stack');
  assert.equal(last.soundTime,.39);
  assert.equal(last.soundPan.length,3);
  assert.ok(last.soundPan.every(p=>Number.isFinite(p)&&Math.abs(p)<=1));
  assert.equal(last.defocus,1);
  const incoming=during(.4,.22);
  assert.equal(incoming.soundKind,'skyline');
  assert.equal(incoming.soundTime,.4);
  assert.equal(incoming.soundLevels.length,2);
  assert.equal(incoming.defocus,undefined);
  const street=frame(0,0).soundPan;
  assert.equal(street.length,2);
  assert.notDeepEqual(street,snapshot);
  assert.deepEqual(first.soundPan,snapshot);
});

function inspect(data,resources,folded) {
  const drawsSeen=[];
  const values=new Float32Array(data.buffer,data.byteOffset,data.length);
  let start=data[3]&2 ? 20 : 4;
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
      const { style, buffers, index, indexBytes, slots, bytes } = resources.get(id);
      assert.ok(cull<3 && flipped<2 && count>0 && instances>0);
      const layout=lib.layouts[style.key];
      const images=[];
      drawsSeen.push({id,style,layout,images});
      assert.ok(lib.styles.some(s => JSON.stringify(s)===JSON.stringify(style)),style.key);
      if (index) {
        const elements = resources.get(index);
        assert.ok(elements instanceof Uint16Array || elements instanceof Uint32Array);
        assert.equal(indexBytes,elements.BYTES_PER_ELEMENT);
        assert.ok(elements.byteLength >= (first+count)*indexBytes);
      } else assert.equal(indexBytes,0);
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
        assert.ok(bytes instanceof Uint32Array || bytes instanceof Uint16Array || bytes instanceof Float32Array ||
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
      assert.ok(draws.every(({style})=>style.depthTest===close && style.writesDepth===false));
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

function watchDepthState(sites) {
  const values = new WeakMap(), keys = ['depthTest','depthWrite'];
  for (const key of keys) Object.defineProperty(Material.prototype, key, {
    configurable: true,
    get() { return values.get(this)?.[key]; },
    set(value) {
      values.set(this, {...values.get(this), [key]: value});
      const site = new Error().stack.split('\n')[2].match(/((?:web-dashboard\/hologram|ios-app\/Renderer)\/[\w/.-]+\.js):(\d+)/);
      if (site) sites.add(site[1]+':'+site[2]+' '+key+'='+value);
    },
  });
  return () => { for (const key of keys) delete Material.prototype[key]; };
}

function depthAssignments() {
  const root = new URL('../../', import.meta.url);
  return ['web-dashboard/hologram','ios-app/Renderer'].flatMap(dir =>
    readdirSync(new URL(dir, root), {recursive: true}).filter(file => file.endsWith('.js'))
      .map(file => file.replaceAll('\\', '/')).flatMap(file =>
      readFileSync(new URL(`${dir}/${file}`, root), 'utf8').split('\n')
        .flatMap((line, i) => /\.(depthWrite|depthTest)\s*=(?!=)/.test(line) ? [`${dir}/${file}:${i+1}`] : []))).sort();
}

test('every runtime depth toggle draws a baked style on every frame into and out of the close-up, spread, turned, at evening and night, flat, folded and on the tabletop, so a depth writer without readable depth stops only the bake',()=>{
  const sites = new Set(), restore = watchDepthState(sites);
  const seat = {x:0,y:314,z:223};
  const configs = [{...defaults,mode:'flat'},{...defaults,mode:'duo'},
    {...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)},{...defaults,mode:'flat'}];
  const views = [{hour:8},{hour:8.5,inspect:true},{hour:9},{hour:10,spread:.5},{hour:10.5,spread:1},{hour:11,angle:2.4},{hour:19.2},{hour:23.5}];
  let styles = 0, writers = 0, closeUps = 0;
  try {
    for (const name of ['skyline','columns','ribbon','ring','deck','stack','beams','heat']) {
      for (const heatView of name==='heat'?['dial','day','city','map']:[undefined]) {
        const resources = new Map();
        const world = metalWorld(lib.layouts,label,(kind,id,text,bytes)=>{
          if (!kind) resources.delete(id);
          else resources.set(id,kind===1 ? bytes : JSON.parse(text));
        });
        const chart = {...exhibit(name),heatView};
        world.set(chart,chart.items[1].id,'cinematic',true,'entry');
        for (const config of configs) for (const {hour,inspect:close=false,...control} of views) {
          let frame = 0;
          do {
            const packet = world.frame({size,config,time:hour+frame/600,progress:1,delta:60,effects:true,quality:1,
              control:{angle:.2,spread:0,inspect:close,...control}});
            if (packet) for (const {style,layout} of inspect(packet,resources,config.mode==='duo')) {
              styles++;
              if (style.writesDepth) writers++;
              assert.ok(!style.writesDepth || layout.readableDepth, style.key);
            }
          } while ((++frame < 8 || world.entryPose?.inspection.progress !== Number(close)) && frame < 64);
          assert.equal(world.entryPose.inspection.progress, Number(close), `${name} ${config.mode} close-up settles at ${Number(close)}`);
          closeUps += close;
        }
        world.dispose();
      }
    }
  } finally {
    restore();
  }
  assert.equal(closeUps, 11*configs.length);
  assert.ok(writers > 0 && writers < styles);
  assert.deepEqual([...new Set([...sites].map(site => site.split(' ')[0]))].sort(), depthAssignments(),
    'every depth assignment in the renderer sources runs in these views');
  const toggled = name => [true,false].every(value => [...sites].some(site => site.includes(`/${name}.js:`) && site.endsWith('='+value)));
  assert.ok(toggled('alpine-trace') && toggled('skyline'), [...sites].join(', '));
  assert.deepEqual([...new Set([...sites].map(site => site.split(':')[0].split('/').pop()))].sort(),
    ['alpine-trace.js','constellation.js','lagoon-signs.js','lighthouse.js','mariner.js','skyline.js']);
  assert.ok([...sites].every(site => site.endsWith('=false') || /\/(alpine-trace|skyline)\.js:\d+ depthTest=true$/.test(site)), [...sites].join(', '));
});

test('the physical bend survives reflection, storm and ordinary draw packets and clears with the manual mount',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  const resources=new Map();
  globalThis.__aacBind=(kind,id,text,bytes)=>{
    if (kind) resources.set(id,kind===1 ? bytes : JSON.parse(text));
    else assert.equal(resources.delete(id),true);
  };
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  for(const [name,mirror,storm] of [['skyline',true,false],['columns',false,true],['stack',false,false]]) {
    const scene=globalThis.__aacOpen(lib.layouts);
    const chart=exhibit(name);
    const config={...defaults,mode:'duo',eyeX:15,eyeY:224,eyeZ:200,halfBendMm:3.1};
    scene.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'refresh',dark:true}));
    for(const [angle,auto] of [[111.13,true],[121.71,true],[121.71,false],[150,true]]) {
      scene.configure(JSON.stringify({size,config:{...config,auto,angle}}));
      const data=scene.frame(1252,1780,1878,2670,1,.18,-.27,1,8,true,16,1000,false);
      const start=auto?20:4;
      assert.equal(data[3],Number(storm)+(auto?2:0));
      assert.equal(data[0],mirror?3:2);
      assert.equal(data[start],Number(mirror));
      if(auto) {
        const values=new Float32Array(data.buffer,data.byteOffset,data.length);
        for(const offset of [4,12]) {
          assert.ok(Math.abs(values[offset]-3.1*360/Math.PI/(180-angle))<1e-5);
          assert.ok(Math.abs(values[offset+1]-3.1)<1e-5);
          assert.ok(Math.abs(values[offset+2]-config.heightMm/2)<1e-5);
          assert.ok(Math.abs(values[offset+4]-30/config.widthMm)<1e-5);
          assert.ok(values[offset+6]>0);
          assert.equal(values[offset+7],offset===4?1:-1);
        }
      }
      let next=start;
      for(let i=0;i<data[0];i++) {
        const [from,to,end]=data.subarray(next+5,next+8);
        if(from || to) assert.ok(storm && from>=next+24 && from<to && to<end);
        assert.ok(end>next);
        next=end;
      }
      assert.equal(next,data.length);
      inspect(data,resources,true);
    }
    scene.dispose();
    assert.equal(resources.size,0);
  }
});

test('native preparation preserves the depth instrument while the mechanism is rising',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const chart=exhibit('columns');
  const config={...defaults,mode:'duo',angle:125.28,eyeY:410,eyeZ:280};
  const draw=(scene,delta)=>scene.frame(1252,1780,1878,2670,1,0,0,1,12,true,delta,1500,false).slice();
  const show=(scene,raise)=>scene.configure(JSON.stringify({size,config:{...config,instrument:true,raise}}));
  function open(){
    const scene=globalThis.__aacOpen(lib.layouts);
    t.after(()=>scene.dispose());
    scene.configure(JSON.stringify({size,config}));
    scene.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'refresh',dark:true}));
    draw(scene,500);
    show(scene,1);
    return scene;
  }
  const first=open(),next=open();
  assert.equal(draw(next,500)[2],0);
  for(let i=0;i<14;i++) assert.equal(draw(first,60)[2],1);
  const state=first.capture();
  assert.equal(JSON.parse(state).rise.elapsed,840);
  next.restore(state);
  for(const step of [0,8,16,65]) {
    assert.deepEqual(draw(next,step),draw(first,step));
    assert.equal(JSON.parse(next.capture()).rise.elapsed,JSON.parse(first.capture()).rise.elapsed);
  }
  for(let i=0;i<19;i++) draw(next,60);
  const spinning=draw(next,30);
  assert.equal(spinning[2],1);
  assert.notDeepEqual(draw(next,60),spinning);
  for(let i=0;i<42;i++) draw(next,60);
  const settled=draw(next,60);
  assert.equal(settled[2],0);
  assert.deepEqual(draw(next,60),settled);
  show(next,2);
  assert.equal(draw(next,0)[2],1);
  assert.equal(JSON.parse(next.capture()).rise.elapsed,0);
  show(next,0);
  assert.equal(draw(next,0)[2],0);
});

test('stopping and restarting the seated camera leaves the floor and vault registered during manual drag',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved=globalThis.__aacBind;
  t.after(()=>{globalThis.__aacBind=saved;});
  globalThis.__aacBind=()=>{};
  for(const response of [{},{viewResponse:'window'}]) for(const [y,z] of [[224,199],[234,199],[244,199],[314,223],[414,246]]) {
    const config={...defaults,...response,mode:'duo',instrument:true,auto:true,angle:121.71};
    const model=globalThis.__aacOpen(lib.layouts);
    t.after(()=>model.dispose());
    const set=(eyeX)=>model.configure(JSON.stringify({size,config:{...config,eyeX}}));
    const draw=on=>model.frame(1252,1780,1878,2670,1,0,0,1,0,true,9,1000,on).slice();
    set(0);
    model.pose(974,0,y-260,z-350,true,1000);
    draw(true);
    const live=draw(true);
    model.pose(1000,0,0,0,false,1001);
    assert.deepEqual(draw(false),live);
    set(42);
    assert.notDeepEqual(draw(false),live);
    set(0);
    assert.deepEqual(draw(false),live);
    model.recenter();
    assert.deepEqual(draw(true),live);
    model.pose(998,0,y-260,z-350,true,1003);
    assert.deepEqual(draw(true),live);
  }
});

test('a manual Duo preview uses the same seat as a measured view before the first pose',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const chart=exhibit('ribbon');
  const config={...defaults,auto:true,mode:'duo',angle:130.78,tabletop:true,eyeX:34,eyeY:246,eyeZ:190,halfBendMm:3.1};
  function preview(seat) {
    const world=globalThis.__aacOpen(lib.layouts);
    t.after(()=>world.dispose());
    world.configure(JSON.stringify({size,config:{...config,seat}}));
    world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',dark:true,reason:'entry'}));
    const packet=world.frame(1252,1780,1878,2670,1,0,0,1,12,true,8,1000,false).slice();
    return {packet,seat:JSON.parse(world.capture()).config.seat};
  }
  const seat={x:0,y:246,z:190};
  const manual=preview();
  assert.deepEqual(manual.seat,seat);
  assert.deepEqual(manual.packet,preview(seat).packet);
  assert.deepEqual(preview({...seat,y:190}).seat,{...seat,y:190});
});
