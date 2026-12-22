import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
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

test('the full fitted share plates accept taps up to their rounded edges and leave gaps open',t=>{
  const {kit,guides,frame,targets}=lagoon(t,[41,22,13,12,12],3);
  const cards=[kit.root.getObjectByName('Lagoon readout'),...kit.root.children.filter(node=>node.name==='Model share')];
  const panels=guides.material.uniforms.panels.value;
  for(const scale of [.61,1]) for (const folded of [true,false]) for(let i=0;i<24;i++) {
    const a=i*Math.PI/12;
    const eye=new THREE.Vector3(223*Math.sin(a),314,223*Math.cos(a));
    kit.phase.fitSigns=()=>scale;
    frame(eye,folded);
    for(const [index,card] of cards.entries()) {
      const item=targets.get(card.children[0]);
      const {x,y,z,w}=panels[index];
      function tap(dx,dy,near=0,far=Infinity) {
        const end=guides.localToWorld(new THREE.Vector3(x+dx,y+dy,0));
        const ray=new THREE.Raycaster(eye,end.sub(eye).normalize(),near,far);
        const [hit]=ray.intersectObject(card,false);
        return hit && targets.get(hit.object);
      }
      for (const sign of [1,-1]) {
        assert.equal(tap(sign*(z-.03),0),item);
        assert.equal(tap(0,sign*(w-.03)),item);
        assert.equal(tap(sign*(z-.03),w-.03),undefined);
        assert.equal(tap(sign*(z+.03),0),undefined);
      }
      assert.equal(tap(0,0,0,1),undefined);
      assert.equal(tap(0,0,1000),undefined);
    }
  }
  frame(new THREE.Vector3(0,314,223),true,0);
  assert.ok(cards.every(card=>!card.visible));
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

test('folded callout edges resolve the reading through turns, seat changes and the physical bend',t=>{
  const chart=exhibit('ring');
  const {scene,stage,frame,display}=foldedWorld(t,chart);
  const guides=scene.getObjectByName('Lagoon callouts');
  const panels=guides.material.uniforms.panels.value;
  const low={x:-90,y:180,z:410};
  frame(low);
  assert.equal(stage.point(.4910214937522,.4574705295792)?.item,chart.items[0]);
  frame(low,0,101);
  assert.equal(stage.point(.4841812002812,.4622494772938)?.item,chart.items[0]);
  for (const eye of [{x:0,y:314,z:223},{x:90,y:420,z:240},{x:-90,y:180,z:410}]) {
    for (const opening of [134.06,111.13]) for (let turn=0;turn<360;turn+=20) {
      frame(eye,turn,opening);
      for (const [index,{x,y,z,w}] of panels.entries()) {
        if (!z) continue;
        for (const [a,b] of [[0,0],[0,-.97],[0,.97],[-.98,0],[.98,0]]) {
          const point=guides.localToWorld(new THREE.Vector3(x+a*z,y+b*w,0));
          const pick=stage.point(...display(point));
          assert.equal(pick?.item,chart.items[index],[eye.x,turn,opening,index,a,b].join('/'));
        }
      }
    }
  }
});
test('a seated lean exposes the sides of the share cards without turning their faces',t=>{
  const chart=exhibit('ring');
  const {scene,stage,frame,display}=foldedWorld(t,chart);
  const guides=scene.getObjectByName('Lagoon callouts');
  const seat={x:0,y:314,z:223};
  for(const turn of [0,35,95,161,180,225,270,312]) {
    frame(seat,turn);
    const face=guides.getWorldQuaternion(new THREE.Quaternion());
    for(const x of [-90,-44,0,44,90]) {
      frame({x,y:314+x*.2,z:223+x*.11},turn,134.06,0,seat);
      assert.ok(1-Math.abs(face.dot(guides.getWorldQuaternion(new THREE.Quaternion())))<1e-9);
      for(const [index,panel] of guides.material.uniforms.panels.value.entries()) {
        if(!panel.z) continue;
        const point=guides.localToWorld(new THREE.Vector3(panel.x,panel.y,0));
        assert.equal(stage.point(...display(point))?.item,chart.items[index]);
      }
    }
  }
});

test('embedded gold covers adjacent samples in both directions without blurring the mineral pattern',t=>{
  const {ring}=lagoon(t,[33,28,25,14]);
  const {data,width,height}=ring.material.uniforms.grain.value.image;
  const shimmer=(x,y)=>data[4*((x%width)+(y%height)*width)+3]/255;
  for (const [dx,dy] of [[1,0],[0,1]]) {
    let seam=0,local=0,far=0;
    for(let y=0;y<height;y++)for(let x=0;x<width;x++){
      const here=shimmer(x,y);
      const adjacent=Math.abs(here-shimmer(x+dx,y+dy));
      if (x+dx===width || y+dy===height) seam+=adjacent;
      local+=adjacent;
      far+=Math.abs(here-shimmer(x+dx*6,y+dy*6));
    }
    assert.ok(far/(width*height)>.23,'Lost large flakes');
    assert.ok(local<far*.67,'Single-texel sparkle '+(local/far).toFixed(3));
    assert.ok(seam*(dx?width:height)<1.3*local,'Visible tile seam');
  }
});
