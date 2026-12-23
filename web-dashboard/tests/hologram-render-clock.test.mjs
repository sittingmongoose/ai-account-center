import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { DataTexture, Mesh, MeshBasicMaterial, PlaneGeometry } from 'three';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';

const seat={x:0,y:224,z:162};
const chart=exhibit('beams');

test('The shared stage draws a whole folded view without a native timing bridge', t=>{
  const view=foldedWorld(t, chart);
  view.frame(seat);
  view.frame({...seat,x:12},22);
});

test('Only a clocked renderer owns the four timing marks and the marks stay in frame order', t=>{
  const {layouts}=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
  const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:124,bendRadius:6};
  const marks=[];
  const label=(text,w,h)=>{
    const map=new DataTexture(new Uint8Array([211,169,14,255]),1,1);
    const mesh=new Mesh(new PlaneGeometry(w,h),new MeshBasicMaterial({map,transparent:true,depthWrite:false}));
    mesh.userData.text=text;
    return mesh;
  };
  const original=Object.getOwnPropertyDescriptor(globalThis,'__aacClock');
  t.after(()=>{
    if(original) Object.defineProperty(globalThis,'__aacClock',original);
    else delete globalThis.__aacClock;
  });
  globalThis.__aacClock=edge=>marks.push(edge);
  const active=metalWorld(layouts,label,()=>{});
  t.after(()=>active.dispose());
  const browser=foldedWorld(t,chart);
  browser.frame(seat);
  assert.deepEqual(marks,[]);
  active.set(chart,chart.items[0].id,'cinematic',true,'entry');
  for(const time of [1,1.02]){
    active.frame({size,config,eye:seat,time,progress:1,effects:true,delta:20,quality:.60,control:{angle:0}});
    assert.deepEqual(marks.splice(0),[0,1,2,3]);
  }
});
