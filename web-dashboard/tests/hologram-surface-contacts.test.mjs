import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, Matrix4, Vector3 } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

const seat=new Vector3(-18,400,382);
const eyes=[[-90,180,240],[-90,420,240],[-90,420,490],[-90,180,490],[-90,180,240]].map(p=>new Vector3(...p));

test('Kyoto seats both rims of each leaning standard on the paving at its shadow socket',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('deck'));
  const rig=scene.getObjectByName('Braided hemp');
  const floor=scene.getObjectByName('Rain polished flagstones');
  const {supports,sockets}=floor.material.uniforms;
  const points=rig.geometry.attributes.position;
  const part=new Matrix4(),v=new Vector3();
  let error=0,radiusError=0,lean=0,vertices=0;
  for(const strip of [0,6]) for(const angle of [0,34,90,180,270]) for(const eye of eyes) {
    frame(eye,angle,111.13,strip,seat,7.4);
    const {x:c,y:s,z:extension}=supports.value;
    lean=Math.max(lean,Math.abs(extension-sockets.value));
    for(const side of [-1,1]) {
      const center=new Vector3(side*42*c-s*sockets.value,0,-side*42*s-c*sockets.value);
      const start=rig.count-(side<0?14:7);
      for(const k of [start,start+1]) {
        rig.getMatrixAt(k,part);
        for(let j=0;j<points.count;j++) if(points.getY(j)<0) {
          v.fromBufferAttribute(points,j).applyMatrix4(part);
          floor.worldToLocal(rig.localToWorld(v));
          error=Math.max(error,Math.abs(v.y));
          const radius=.13*(k===start?4.7:9.34);
          radiusError=Math.max(radiusError,Math.abs(Math.hypot(v.x-center.x,v.z-center.z)-radius));
          vertices++;
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({vertices,error,radiusError,lean}));
  assert.ok(vertices>=1200 && lean>0 && error<1e-5 && radiusError<1e-5);
});

test('Harbor cargo tiers meet their actual roofs, pavement and neighbors, and haulers meet the apron',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('beams'));
  const yard=terminal(scene);
  const matrix=new Matrix4();
  const {section}=yard.geometry.attributes;
  let counts;
  for(const [i,eye] of eyes.entries()){
    frame(eye,15,125,0,seat,1.3*i);
    const solids=[];
    for(let j=0;j<yard.count;j++) {
      yard.getMatrixAt(j,matrix);
      const e=matrix.elements;
      const type=section.getX(j);
      const cargo=Math.abs(e[0]-3.98)<1e-5 && Math.abs(e[10]-1.82)<1e-5;
      const wheel=Math.abs(e[5]-.58)<1e-5 && Math.abs(Math.hypot(e[0],e[2])-.53)<1e-5;
      const tower=Math.abs(e[0]-1.23)<1e-5 && Math.abs(e[5]-.65)<1e-5;
      const shuttle=type===54||type===56;
      const shift=yard.material.uniforms.transfer.value;
      const x=e[12]+(shuttle?(e[14]>-29.94?shift.x:shift.y):0);
      solids.push({x,z:e[14],w:Math.abs(e[0])/2,d:Math.abs(e[10])/2,
        bottom:e[13]-e[5]/2,top:e[13]+e[5]/2,cargo,wheel,tower,shuttle});
    }
    const bases=solids.filter(q=>q.cargo||q.w>8 && q.d>5);
    counts={cargo:0,towers:0,fixed:0,moving:0,gaps:0,worst:0};
    for(const part of solids) {
      if(!part.cargo&&!part.wheel&&!part.tower) continue;
      counts[part.cargo?'cargo':part.tower?'towers':part.shuttle?'moving':'fixed']++;
      let top=-Infinity;
      for(const q of bases) if(q!==part && Math.abs(part.x-q.x)<q.w && Math.abs(part.z-q.z)<q.d && q.top<part.top)
        top=Math.max(top,q.top);
      const gap=Math.abs(part.bottom-top);
      if(gap>1e-5) counts.gaps++;
      counts.worst=Math.max(counts.worst,gap);
    }
    assert.equal(counts.gaps,0,JSON.stringify(counts));
  }
  t.diagnostic(JSON.stringify(counts));
  assert.ok(counts.cargo>800 && counts.towers===12 && counts.moving===16 && counts.fixed===64);
});

test('Skyline tire shadows project from the actual axle tracks onto the pavement while moving and at rest',t=>{
  const {scene,frame,display,size}=foldedWorld(t,exhibit('skyline'));
  const shade=scene.getObjectByName('Boulevard shadows'),cars=scene.getObjectByName('Grand touring cars');
  const {position,part}=shade.geometry.attributes;
  const {traffic}=shade.material.uniforms;
  const matrix=new Matrix4(),inverse=new Matrix4(),center=new Vector3(),target=new Vector3();
  const tires=[cars,scene.getObjectByName('Distant traffic')].map(mesh=>{
    const p=mesh.geometry.attributes.position,tracks=Array.from({length:4},()=>new Box3());
    for(let i=0;i<p.count;i++) if(p.getY(i)===0){
      const slot=(p.getX(i)>0?2:0)+(p.getZ(i)>0?1:0);
      tracks[slot].expandByPoint(target.fromBufferAttribute(p,i));
    }
    assert.ok(tracks.every(box=>!box.isEmpty()));
    return {mesh,feet:tracks.map(box=>box.getCenter(new Vector3())),pixels:0};
  });
  let error=0,pixels=0,samples=0;
  const ids=new Set();
  for(const clock of [0,4.5,11,17.2,23.9]) for(const eye of eyes) {
    frame(eye,10,125,0,seat,clock,clock!==0);
    for(let i=0;i<position.count;i+=4) {
      const id=part.getX(i);
      if(!id||!traffic.value[id].z) continue;
      center.fromBufferAttribute(position,i);
      target.fromBufferAttribute(position,i+2);
      if(center.distanceTo(target)>2) continue;
      center.lerp(target,.5);
      cars.getMatrixAt(id-1,matrix);
      target.copy(center).applyMatrix4(inverse.copy(matrix).invert());
      const slot=(target.x>0?2:0)+(target.z>0?1:0);
      target.set(target.x>0?1.435:-1.415,0,Math.sign(target.z)*.8).applyMatrix4(matrix);
      const {x,y}=traffic.value[id];
      for(const v of [center,target]) {v.x+=x;v.z+=y;}
      shade.localToWorld(center);
      cars.localToWorld(target);
      ids.add(id);
      error=Math.max(error,center.distanceTo(target));
      const [u,v]=display(center),[a,b]=display(target);
      pixels=Math.max(pixels,Math.hypot((u-a)*size.bufferWidth,(v-b)*size.bufferHeight));
      for(const tire of tires){
        tire.mesh.getMatrixAt(id-1,matrix);
        target.copy(tire.feet[slot]).applyMatrix4(matrix);
        target.x+=x;
        target.z+=y;
        const [tx,ty]=display(tire.mesh.localToWorld(target));
        tire.pixels=Math.max(tire.pixels,Math.hypot((u-tx)*size.bufferWidth,(v-ty)*size.bufferHeight));
      }
      samples++;
    }
  }
  t.diagnostic(JSON.stringify({samples,error,pixels,tirePixels:tires.map(t=>t.pixels)}));
  assert.equal(ids.size,cars.count);
  assert.ok(tires.every(t=>t.pixels<.1));
  assert.ok(samples>600 && error<1e-5 && pixels<.001);
});
