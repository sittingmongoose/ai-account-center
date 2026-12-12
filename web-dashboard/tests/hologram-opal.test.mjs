import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caldera } from '../hologram/worlds/caldera.js';
import { sectors } from '../hologram/worlds/basalt.js';

function lagoon(t,values,selected=0) {
  const root=new THREE.Group(),views=[],frames=[],targets=new Map();
  const palette=['#469aff','#29dfc2','#a194ff','#ffae62','#fa739b'];
  const items=values.map((value,id)=>({
    id,value,share:value.toFixed(2)+'%',text:String(value),label:['Atlas','Iris','Summit','Long model label','Sky'][id],
  }));
  const maps=new Map();
  const kit={
    root,selected,exhibit:{items,max:100,unit:'tokens'},phase:{enabled:true},style:'cinematic',
    color:(_,i)=>palette[i],prepareView:fn=>views.push(fn),animate:fn=>frames.push(fn),
    pick:(mesh,item)=>targets.set(mesh,item),release:fn=>t.after(fn),tick(){},
    label:(text,w,h)=>{
      const mesh=new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({transparent:true}));
      mesh.userData.text=text;
      return mesh;
    },
    textures:{acquire(name){
      if (!maps.has(name)) maps.set(name,new THREE.Texture());
      return maps.get(name);
    }},
  };
  caldera(kit);
  const ring=root.getObjectByName('Caldera'),guides=root.getObjectByName('Lagoon callouts');
  function frame(eye,folded,time=1) {
    kit.phase.folded=folded;
    frames.forEach(fn=>fn(time));
    views.forEach(fn=>fn(eye));
    root.updateMatrixWorld(true);
  }
  return {kit,ring,guides,frame,arcs:sectors(kit),targets,maps};
}

test('gemstone and moving cap share the refracted light maps, track width and exact shore colors',t=>{
  for (const values of [[41,22,13,13,11],[123,32,45]]) {
    const {kit,ring,maps,arcs,frame}=lagoon(t,values,1);
    frame(new THREE.Vector3(0,35,60),false,.34);
    const cap=kit.root.getObjectByName('Leading edge');
    assert.ok(cap.visible);
    assert.equal(cap.material,ring.material);
    const {span,grain,shore,caustic,mineral,opalSky}=ring.material.uniforms;
    assert.equal(span.value,arcs[0].outer-arcs[0].inner);
    assert.equal(caustic.value,maps.get('caustic'));
    assert.equal(mineral.value,maps.get('northsea'));
    assert.equal(opalSky.value,maps.get('violet'));
    assert.equal(grain.value.image.data.length,256*256*4);
    assert.ok(grain.value.generateMipmaps);
    for (const arc of arcs.filter(arc=>arc.lane===arcs.at(-1).lane)) {
      const k=4*Math.floor(shore.value.image.width*(arc.start+arc.width*.5)/(2*Math.PI));
      assert.deepEqual([...shore.value.image.data.slice(k,k+4)],
        [...arc.color.toArray().map(channel=>Math.floor(255*channel)),arc.active?255:155]);
    }
  }
});

test('all three leaders land on their own selectable sectors and tags stay separated around a full turn',t=>{
  for (const selected of [0,1,3,4]) {
    const {kit,ring,guides,frame,targets}=lagoon(t,[41,22,13,12,12],selected);
    const cards=kit.root.children.filter(node=>node.name==='Model share');
    const face=kit.root.getObjectByName('Lagoon readout');
    const {pins,panels,tint}=guides.material.uniforms;
    assert.equal(cards.length,2);
    assert.ok(!targets.has(guides));
    assert.ok(guides.userData.overlay && !guides.material.depthTest && !guides.material.depthWrite);
    const hits=[];
    guides.raycast(null,hits);
    assert.deepEqual(hits,[]);
    const eye=new THREE.Vector3();
    for (const folded of [false,true]) for (let i=0;i<72;i++) {
      const theta=i*Math.PI/36;
      eye.set(Math.sin(theta),0,Math.cos(theta)).multiplyScalar(folded?410:60).setY(folded?321:34);
      frame(eye,folded);
      const [,a,b]=panels.value;
      assert.ok(Math.abs(a.x-b.x)>a.z+b.z || Math.abs(a.y-b.y)>a.w+b.w);
      for (const [j,card] of [face,...cards].entries()) {
        const expected=targets.get(card.children[0]);
        assert.equal(tint.value[j].getHexString(),kit.color(expected,expected.id).slice(1));
        const {x,y}=pins.value[j];
        const point=guides.localToWorld(new THREE.Vector3(x,y,0));
        const ray=new THREE.Raycaster(eye,point.sub(eye).normalize());
        const [hit]=ray.intersectObject(ring);
        assert.ok(hit);
        assert.equal(targets.get(ring)(hit),expected);
        for (const label of card.children) {
          assert.equal(targets.get(label),expected);
          assert.ok(label.material.forceSinglePass && label.renderOrder>guides.renderOrder);
          assert.ok(!label.material.depthTest && !label.material.depthWrite);
        }
      }
    }
  }
});

test('zero shares get no invented pin and the backdrops and connectors follow replay and expansion',t=>{
  const {kit,guides,frame}=lagoon(t,[0,58,42]);
  const face=kit.root.getObjectByName('Lagoon readout');
  assert.equal(guides.geometry.index.count,5*6);
  const eye=new THREE.Vector3(0,35,60);
  for (const expanded of [false,true,false]) for (const time of [0,.74,1,.74,0]) {
    kit.phase.expanded=expanded;
    frame(eye,false,time);
    assert.equal(guides.visible,face.visible);
    assert.equal(guides.visible,!expanded && time>.57);
    assert.equal(guides.material.uniforms.opacity.value,face.children[0].material.opacity);
  }
});
