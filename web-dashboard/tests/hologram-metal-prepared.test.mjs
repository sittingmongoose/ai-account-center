import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { defaults } from '../hologram/projection.js';
import { sampleTour } from '../../ios-app/Checks/Metal/Samples.mjs';

const lib=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const tour=JSON.parse(JSON.stringify(sampleTour(JSON.parse(readFileSync(new URL('../../KitSource/reel.json',import.meta.url),'utf8')))));
const size={width:626, height:890, bufferWidth:1252, bufferHeight:1780, outputWidth:1878, outputHeight:2670, top:80, bottom:745};
const layout=JSON.stringify({size,config:{...defaults,mode:'duo',angle:134.06,tabletop:true}});

const swiftStyle=style=>JSON.stringify([
  style.key,
  style.attributes.map(({location,size,instance,bytes})=>[location,size,instance,bytes??null]),
  style.blend, style.depthTest, style.writesDepth, style.depthFunc??3, style.primitive, style.volume??false,
]);

function replayBuilds(catalog) {
  const prepared=new Set(catalog.map(swiftStyle));
  const builds=[], misses=[];
  const open=(label,built)=>{
    const record={label,draws:0};
    if (built) builds.push(record);
    globalThis.__aacBind=(kind,id,text)=>{
      if (kind!==3) return;
      record.draws++;
      const {style}=JSON.parse(text);
      if (!prepared.has(swiftStyle(style))) misses.push(label+' '+style.key);
    };
    return globalThis.__aacOpen(lib.layouts);
  };
  const draw=(world,progress,delta=8,time=4)=>world.frame(1252,1780,1878,2670,1,0,0,progress,time,true,delta,1000+time*1000,false);
  const build=(label,json,state,progress)=>{
    assert.ok(state,label+' has a captured state');
    const next=open(label,true);
    next.set(json);
    next.restore(state);
    draw(next,progress,500);
    return next;
  };
  const payload=(kind,reason)=>JSON.stringify({...tour.samples[kind],reason,direction:-1});
  const kinds=tour.scenes.map(scene=>scene.kind);
  let current=open(kinds[0],false);
  current.configure(layout);
  let pages=current.set(payload(kinds[0],'exhibit'));
  draw(current,1);
  for (let i=0;i<kinds.length;i++) {
    const kind=kinds[i], target=kinds[(i+1)%kinds.length];
    if (pages) {
      const {target:page,there}=JSON.parse(pages);
      const neighbor=build(kind+' page',current.neighboringPage(page),current.capture(true),1);
      neighbor.restore(current.capture(true));
      neighbor.set(JSON.stringify({selected:there[0],reason:'selection'}));
      draw(neighbor,1,8,5);
      neighbor.dispose();
    }
    const refreshed=build(kind+' refresh',JSON.stringify(tour.updates[0][kind]),current.capture(),1);
    refreshed.restore(current.capture());
    current.dispose();
    current=refreshed;
    draw(current,1,8,5);
    const json=payload(target,'exhibit');
    const cut=current.depart(json);
    assert.ok(cut>0,kind+' departs to '+target);
    const next=build(target+' arrival',json,current.capture(false,true),1);
    draw(current,cut/2,8,6);
    next.restore(current.capture(false,true));
    current.dispose();
    current=next;
    for (const progress of [cut,.5,1]) draw(current,progress,8,7);
    pages=current.set(payload(target,'refresh'));
    draw(current,1,8,8);
  }
  current.dispose();
  return {builds,misses};
}

test('every style bound by the opening scene and each background build is already prepared, so no build needs a compiler',async t=>{
  await import('../../ios-app/Renderer/entry.js');
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
  const {builds,misses}=replayBuilds(lib.styles);
  assert.deepEqual(misses,[]);
  const kinds=new Set(tour.scenes.map(scene=>scene.kind));
  for (const kind of kinds) {
    for (const path of ['refresh','arrival']) {
      const done=builds.find(record=>record.label===kind+' '+path);
      assert.ok(done && done.draws>0,kind+' '+path+' binds draws');
    }
  }
  assert.ok(builds.some(record=>record.label.endsWith(' page') && record.draws>0),'a neighbor page is built');
});
