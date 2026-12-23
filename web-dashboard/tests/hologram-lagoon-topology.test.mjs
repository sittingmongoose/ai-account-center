import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caldera } from '../hologram/worlds/caldera.js';
import { coveCliffs } from '../hologram/worlds/cove-cliffs.js';

function cliffs(t) {
  const root=new THREE.Group();
  const eye=new THREE.Vector3(0,11+72*Math.sin(.378),72*Math.cos(.378));
  coveCliffs({root,release:fn=>t.after(fn)},{eye:{value:eye}});
  return {eye,wall:root.getObjectByName('Cove limestone and sand'),
    forest:root.getObjectByName('Cove rainforest'),falls:root.getObjectByName('Cove stepped waterfalls')};
}

function lagoon(count,selected=-1) {
  const root=new THREE.Group(), frames=[], cleanup=[];
  const items=Array.from({length:count},(_,id)=>({value:100/count,id,label:'Model '+id,share:100/count+'%',text:String(id)}));
  caldera({
    root,exhibit:{items,max:100},phase:{enabled:true},style:'cinematic',selected,
    prepareView(){},label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    color:()=>0x3885dc,pick(){},tick(){},animate:fn=>frames.push(fn),release:fn=>cleanup.push(fn),
  });
  return {root,frame:t=>frames.forEach(fn=>fn(.62*t)),close:()=>cleanup.forEach(fn=>fn())};
}

test('advancing shelf and entire cut face match the uploaded float32 sweep exactly on replay',()=>{
  for (const count of [1,2,8,128]) {
    const {root,frame,close}=lagoon(count);
    const shelf=root.getObjectByName('Caldera'), tip=root.getObjectByName('Leading edge');
    const {position,edges:limits}=shelf.geometry.attributes;
    const original=position.array.slice(), boundaries=limits.array.slice();
    assert.doesNotMatch(tip.material.fragmentShader,/\bdiscard\b/);
    for (const fraction of [.009,.31,.00031,.79,.019,.009]) {
      frame(fraction);
      const expected=Math.fround(shelf.material.uniforms.sweep.value);
      assert.equal(expected,Math.fround(Math.PI*2*fraction));
      assert.ok(tip.visible);
      assert.equal(tip.geometry.drawRange.count,tip.geometry.index.count);
      const {edges}=tip.geometry.attributes;
      for (let i=0;i<edges.count;i++) assert.equal(edges.getZ(i),expected);
      const {index,attributes,drawRange}=shelf.geometry;
      const last=index.getX(drawRange.count-2);
      const length=edges.count/2+1;
      for (let i=0;i<length;i++) {
        const k=last-length+1+i;
        assert.equal(attributes.edges.getZ(k),expected);
        const point=new THREE.Vector3().fromBufferAttribute(position,k);
        assert.ok(point.equals(new THREE.Vector3().fromBufferAttribute(tip.geometry.attributes.position,i)));
      }
    }
    for (const fraction of [0,1]) {
      frame(fraction);
      assert.equal(tip.visible,false);
      assert.equal(tip.geometry.drawRange.count,0);
      assert.equal(shelf.geometry.drawRange.count,fraction*shelf.geometry.index.count);
      assert.deepEqual(position.array,original);
      assert.deepEqual(limits.array,boundaries);
    }
    close();
  }
});

test('each stepped chute has a hanging bank and an open sightline through the stone',t=>{
  const {wall,forest,falls,eye}=cliffs(t);
  const {position:wood,traits:leaves}=forest.geometry.attributes;
  const vines=[];
  for (let i=0;i<wood.count;i++) {
    if (leaves.getW(i)===3 && leaves.getY(i)===0) vines.push(new THREE.Vector3().fromBufferAttribute(wood,i));
  }
  const {position,traits}=falls.geometry.attributes;
  const channels=new Map();
  for (let i=0;i<position.count;i++) {
    if (traits.getW(i)<0) continue;
    const phase=traits.getZ(i);
    if (!channels.has(phase)) channels.set(phase,{bank:false,open:0,samples:0});
    const channel=channels.get(phase), point=new THREE.Vector3().fromBufferAttribute(position,i);
    if (traits.getY(i)===0 && vines.some(v=>v.distanceTo(point)<2.5)) channel.bank=true;
    if (Math.abs(traits.getX(i)-.5)>.18 || Math.abs(traits.getY(i)-.5)>.36) continue;
    const ray=new THREE.Raycaster(eye,point.clone().sub(eye).normalize(),0,eye.distanceTo(point)-.05);
    const hits=[];
    THREE.Mesh.prototype.raycast.call(wall,ray,hits);
    if (!hits.length) channel.open++;
    channel.samples++;
  }
  assert.equal(channels.size,27);
  for (const [phase,{bank,open,samples}] of channels) {
    assert.ok(bank && samples>0 && open>=samples/2,'blocked or bare chute '+phase);
  }
});

test('four distinct leaf silhouettes share a mipmapped atlas released once',t=>{
  const {forest}=cliffs(t);
  const atlas=forest.material.uniforms.foliage.value;
  assert.ok(atlas.generateMipmaps);
  assert.equal(atlas.minFilter,THREE.LinearMipmapLinearFilter);
  const {traits}=forest.geometry.attributes;
  const species=new Set();
  for (let i=0;i<traits.count;i++) if (traits.getW(i)>=0) species.add(traits.getW(i));
  assert.deepEqual(species,new Set([0,1,2,3]));
  const areas=new Set();
  const {width,data}=atlas.image;
  const side=width/2;
  for (const tile of species) {
    let cuts=0, covered=0;
    for (let y=0;y<side;y++) {
      let last=0;
      for (let x=0;x<side;x++) {
        const alpha=data[4*(x+side*(tile%2)+width*(y+side*Math.floor(tile/2)))+3];
        if (alpha!==last) cuts++;
        if (alpha) covered++;
        last=alpha;
      }
    }
    assert.ok(covered>side*side*.25 && covered<side*side*.8);
    assert.ok(cuts>side*2);
    areas.add(covered);
  }
  assert.equal(areas.size,4);
  let disposed=0;
  atlas.addEventListener('dispose',()=>disposed++);
  t.after(()=>assert.equal(disposed,1));
});

test('the chart including selected labels, pins and all instances fits in 19,000 triangles',()=>{
  for (const count of [1,8,128]) {
    const {root,frame,close}=lagoon(count,0);
    frame(1);
    assert.ok(root.getObjectByName('Lagoon readout'));
    let triangles=0, draws=0;
    root.traverse(mesh=>{
      if (!mesh.isMesh) return;
      draws++;
      triangles+=mesh.count*(mesh.geometry.index?.count ?? mesh.geometry.attributes.position.count)/3;
    });
    assert.ok(draws<=11);
    assert.ok(triangles<19000,count+' shares drew '+triangles+' triangles');
    close();
  }
});
