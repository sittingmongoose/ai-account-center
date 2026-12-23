import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caldera } from '../hologram/worlds/caldera.js';
import { polar, turn } from '../hologram/worlds/basalt.js';
import { coveCliffs } from '../hologram/worlds/cove-cliffs.js';

function chart(t,values,selected=-1) {
  const root=new THREE.Group(), frames=[], views=[], targets=new Map(), phase={enabled:true};
  const items=values.map((value,id)=>({id,value,text:String(value),label:'Model '+id,share:value.toFixed(2)+'%'}));
  const colors=[0x2187ed,0x1ad8c2,0x967ffc,0xff9934,0xea5d8e,0x81b9fb,0xf3a1de];
  caldera({
    root,selected,phase,style:'cinematic',exhibit:{items,max:100,unit:'tokens'},
    animate:fn=>frames.push(fn),tick(){},release:fn=>t.after(fn),prepareView:fn=>views.push(fn),
    color:(_,i)=>colors[i%colors.length],pick:(m,fn)=>targets.set(m,fn),
    label:(text,w,h)=>{
      const label=new THREE.Mesh(new THREE.PlaneGeometry(w,h));
      label.name=text;
      return label;
    },
  });
  const ring=root.getObjectByName('Caldera');
  function frame(time) {
    frames.forEach(fn=>fn(time));
    views.forEach(fn=>fn(new THREE.Vector3(0,38,62)));
    root.updateMatrixWorld(true);
  }
  function hit(fraction,radius) {
    const origin=new THREE.Vector3(...polar(fraction*turn,radius,25));
    const ray=new THREE.Raycaster(origin,new THREE.Vector3(0,-1,0));
    const [first]=ray.intersectObject(ring);
    return first && targets.get(ring)(first).id;
  }
  frame(1);
  return {root,ring,colors,items,phase,frame,hit,targets};
}

test('adjacent tiny sectors retain both endpoints, full width, tint and owner during replay',t=>{
  const values=[41.6,21,15.2,6.5,.01,.01,15.68];
  const radii=[13.25,17,18.25,19.55,20.63];
  for (const selected of [4,5]) {
    const {ring,colors,frame,hit}=chart(t,values,selected);
    const {position,surface,dye,edges}=ring.geometry.attributes;
    let start=0;
    for (const [id,value] of values.entries()) {
      const end=start+value/100;
      const rows=new Map();
      for (let i=0;i<position.count;i++) {
        if (surface.getZ(i)!==1 || Math.abs(edges.getZ(i)-edges.getX(i)-start*turn)>1e-6) continue;
        const angle=edges.getZ(i);
        const row=rows.get(angle) ?? [];
        row.push(Math.hypot(position.getX(i),position.getZ(i)));
        rows.set(angle,row);
        assert.equal(surface.getW(i),Number(id===selected));
        assert.equal(new THREE.Color().fromBufferAttribute(dye,i).getHex(),colors[id]);
        assert.equal(position.getY(i),Math.fround(4.15));
        assert.ok(Math.abs(Math.sin((Math.atan2(position.getX(i),-position.getZ(i))-angle)*.5))<1e-6);
      }
      assert.equal(Math.min(...rows.keys()),Math.fround(start*turn));
      assert.equal(Math.max(...rows.keys()),Math.fround(end*turn));
      for (const [inner,outer] of rows.values()) {
        assert.ok(Math.abs(inner-18.1792)<1e-5 && Math.abs(outer-21.0128)<1e-5);
      }
      for (const radius of radii) {
        for (const angle of [start+.000001,(start+end)/2,end-.000001]) assert.equal(hit(angle,radius),id);
      }
      start=end;
    }
    for (const progress of [.84305,.84315,.92,.84315,.84305,0,1]) {
      frame(.62*progress);
      for (const radius of radii) for (const [fraction,id] of [
        [.843025,4],[.843075,4],[.843125,5],[.843175,5],[.843225,6],
      ]) assert.equal(hit(fraction,radius),progress>fraction ? id : undefined);
    }
  }
});

test('percentages preserve precision, zero stays selectable and overlays replay without inventing a slice',t=>{
  for (const selected of [0,1,2]) {
    const {root,items,phase,targets,frame,hit}=chart(t,[0,.01,99.99],selected);
    const face=root.getObjectByName('Lagoon readout');
    const item=items[selected];
    assert.deepEqual(face.children.map(m=>m.name),[item.share,item.label,item.text+' tokens']);
    for (const word of face.children) {
      assert.equal(targets.get(word),item);
      assert.ok(!word.material.depthTest && !word.material.depthWrite && word.userData.overlay);
    }
    for (const time of [0,.72,1,.72,0,1]) {
      frame(time);
      assert.equal(face.visible,time>.57);
      for (const word of face.children) assert.equal(word.material.opacity,THREE.MathUtils.smoothstep(time,.57,.94));
    }
    phase.expanded=true;
    frame(1);
    assert.equal(face.visible,false);
    assert.equal(hit(.00005,17),1);
    assert.equal(hit(.00011,17),2);
    assert.equal(hit(.99999,17),2);
  }
  const {root,ring,items,targets}=chart(t,[0,0],1);
  assert.equal(ring,undefined);
  assert.equal(root.getObjectByName('Leading edge'),undefined);
  assert.equal(targets.get(root.getObjectByName('0.00%')),items[1]);
});

test('asymmetric headlands and rooted palms frame an open inlet at several depths',t=>{
  const root=new THREE.Group();
  coveCliffs({root,release:fn=>t.after(fn)},{});
  const stone=root.getObjectByName('Cove limestone and sand');
  const forest=root.getObjectByName('Cove rainforest');
  const probe=new THREE.Mesh(stone.geometry,stone.material);
  const {position,traits}=forest.geometry.attributes;
  const banks=[];
  for (const side of [-1,1]) {
    const coast=new Map(), foliage=new Map();
    for (let i=0;i<96;i++) {
      const dir=new THREE.Vector3(...polar(side*i*turn/192,1,0));
      const [hit]=new THREE.Raycaster(new THREE.Vector3(0,.2,0),dir,0,130).intersectObject(probe);
      if (hit) coast.set(i,hit.distance);
    }
    assert.ok(coast.size>=28 && coast.size<40);
    assert.ok(Math.min(...coast.keys())>=12 && Math.max(...coast.keys())<48);
    assert.ok(new Set([...coast.values()].map(d=>Math.floor(d/2))).size>=6);
    let roots=0;
    for (let i=0;i<position.count;i++) {
      const point=new THREE.Vector3().fromBufferAttribute(position,i);
      if (point.x*side<0) continue;
      if (traits.getW(i)===-1 && traits.getY(i)===0) {
        const ray=new THREE.Raycaster(point,new THREE.Vector3(0,1,0),0,3);
        assert.ok(ray.intersectObject(probe).length,'unsupported palm at '+point.toArray());
        roots++;
      }
      const bin=Math.floor(Math.abs(point.x));
      foliage.set(bin,Math.max(point.y,foliage.get(bin) ?? 0));
    }
    assert.ok(roots>=25);
    banks.push({coast,foliage});
  }
  for (const key of ['coast','foliage']) {
    const left=banks[0][key], right=banks[1][key];
    const different=[...left].filter(([bin,height])=>Math.abs(right.get(bin)-height)>1);
    assert.ok(different.length>=10,key+' is too symmetric');
  }
});
