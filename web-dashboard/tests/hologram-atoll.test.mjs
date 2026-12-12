import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaultEye, defaults, landscapeScale } from '../hologram/projection.js';
import { polar, turn } from '../hologram/worlds/basalt.js';
import { volcanic } from '../hologram/worlds/volcanic.js';

function build(t,values=Array(8).fill(12.5)) {
  const root=new THREE.Group(), targets=new Map(), phase={enabled:true};
  const items=values.map((value,id)=>({value,id,text:String(value),label:'Model '+id,share:value+'%'}));
  const frames=[], ticks=[], views=[], cleanup=[];
  const kit={
    root, phase, exhibit:{items,max:100}, selected:-1, style:'cinematic',
    animate:fn=>frames.push(fn), tick:fn=>ticks.push(fn), prepareView:fn=>views.push(fn),
    pick:(mesh,resolve)=>targets.set(mesh,resolve), release:fn=>cleanup.push(fn),
    color:()=>0x2dc0d3,
  };
  volcanic(kit);
  t.after(()=>cleanup.forEach(fn=>fn()));
  function frame(time,angle=0,folded=false) {
    phase.folded=folded;
    root.rotation.y=angle;
    for (const fn of frames) fn(time);
    const {x,y,z}=defaultEye();
    const eye=folded ? new THREE.Vector3(x,y,z).divideScalar(landscapeScale({ ...defaults, mode:'duo' }, {kind:'ring'}, { bottom: 860, height: 1000 })).sub(new THREE.Vector3(0,0,26))
      : new THREE.Vector3(0,11+72*Math.sin(.378),72*Math.cos(.378));
    const local=root.worldToLocal(eye.clone());
    for (const fn of views) fn(local);
    root.updateMatrixWorld(true);
    return eye;
  }
  frame(1);
  return {root,targets,phase,frame,kit,tick:time=>ticks.forEach(fn=>fn(time))};
}

test('volcano, jungle, reef and water have separate geometry budgets and stay out of chart picks',t=>{
  const budgets=[
    [60000,0,['Stratovolcano and lava deltas','Distant volcanic ridges']],
    [14000,10000,['Molten fountain','Spinning lava clots','Airborne cinders','Volcanic lightning','Ionized air']],
    [36,0,['Eruption column','Eastern steam','Western steam']],
    [24000,0,['Volcano sea stacks','Volcano coconut grove','Volcano shore break']],
    [30000,1000,['Cove limestone and sand','Cove rainforest','Cove stepped waterfalls','Cove waterfall spray']],
    [19000,0,['Cove coral gardens','Cove reef fish']],
    [15000,0,['Cove shallows','Cove surface']],
    [8900,0,['Sunset tide pools']],
  ];
  for (const count of [8,128]) {
    const {root,targets,phase,tick,kit}=build(t,Array(count).fill(100/count));
    const scenery=[];
    root.getObjectByName('Crater Cove').traverse(m=>{if (m.geometry) scenery.push(m);});
    assert.deepEqual(scenery.map(m=>m.name).sort(),budgets.flatMap(b=>b[2]).sort());
    for (const [limit,particles,names] of budgets) {
      let triangles=0, points=0;
      for (const name of names) {
        const mesh=root.getObjectByName(name);
        const {geometry,material}=mesh;
        const vertices=(geometry.index?.count ?? geometry.attributes.position.count)*(mesh.count ?? 1);
        if (mesh.isPoints) points+=vertices;
        else triangles+=vertices/3;
        assert.ok(vertices>0 && !Array.isArray(material),name);
        assert.ok(!material.transparent || material.side!==THREE.DoubleSide || material.forceSinglePass,name);
        assert.ok(!targets.has(mesh) && mesh.userData.light,name);
        const hits=[];
        mesh.raycast(null,hits);
        assert.deepEqual(hits,[],name);
        assert.equal(material.uniforms.seconds,kit.sky.uniforms.seconds,name);
      }
      assert.ok(triangles>0 && triangles<=limit,names[0]+' group drew '+triangles+' triangles');
      assert.ok(points<=particles && !!points===!!particles,names[0]+' group drew '+points+' points');
    }
    for (const enabled of [true,false,true]) {
      phase.enabled=enabled;
      tick(7.2);
      assert.equal(kit.sky.uniforms.seconds.value,enabled ? 7.2 : 0);
    }
  }
});

test('rotated outer walls and the water reflection follow the same sector through reverse assembly',t=>{
  const {root,frame,targets}=build(t,[25,37,10]);
  const dial=root.getObjectByName('Share dial'), wall=root.getObjectByName('Caldera');
  const water=root.getObjectByName('Cove surface').material.uniforms;
  assert.equal(water.shore,wall.material.uniforms.shore);
  assert.equal(water.sweep,wall.material.uniforms.sweep);
  for (const folded of [false,true]) for (const fraction of [0,.24,.66,1,.34,0,1]) {
    frame(.62*fraction,1.31,folded);
    const center=dial.getWorldPosition(new THREE.Vector3());
    assert.ok(center.distanceTo(new THREE.Vector3(0,0,water.circle.value.x))<1e-6);
    assert.deepEqual(dial.scale.toArray(),Array(3).fill(water.circle.value.y));
    assert.equal(water.turn.value,root.rotation.y);
    assert.ok(Math.abs(water.sweep.value-turn*fraction)<1e-6);
    for (const [angle,item] of [[.12,0],[.28,1],[.64,2],[.82,undefined]]) {
      const origin=dial.localToWorld(new THREE.Vector3(...polar(turn*angle,26,1)));
      const dir=center.clone().sub(origin).setY(0).normalize();
      const [hit]=new THREE.Raycaster(origin,dir,0,6).intersectObject(root);
      assert.equal(hit && targets.get(hit.object)(hit).id,angle<fraction ? item : undefined);
    }
  }
});

test('the cove leaves open water around every lane even with overage',t=>{
  for (const values of [[100],[115,27],[214,21]]) {
    const {root,frame}=build(t,values);
    const dial=root.getObjectByName('Share dial');
    const rim=root.getObjectByName('Caldera').geometry.attributes.position;
    let outer=0;
    for (let i=0;i<rim.count;i++) outer=Math.max(outer,Math.hypot(rim.getX(i),rim.getZ(i)));
    for (const folded of [false,true]) {
      frame(1,.76,folded);
      const inverse=dial.matrixWorld.clone().invert();
      const point=new THREE.Vector3();
      for (const name of ['Cove limestone and sand','Cove rainforest','Cove stepped waterfalls','Cove waterfall spray']) {
        const mesh=root.getObjectByName(name);
        const local=new THREE.Matrix4().multiplyMatrices(inverse,mesh.matrixWorld);
        const {position}=mesh.geometry.attributes;
        for (let i=0;i<position.count;i++) {
          point.fromBufferAttribute(position,i).applyMatrix4(local);
          assert.ok(Math.hypot(point.x,point.z)>outer,name+' at vertex '+i);
        }
      }
    }
  }
});

test('the entire ring stays in front of opaque terrain and foliage in flat and Duo views',t=>{
  const {root,frame}=build(t);
  const dial=root.getObjectByName('Share dial'), obstacles=[];
  root.getObjectByName('Crater Cove').traverse(m=>{
    if (!m.isMesh || m.material.transparent) return;
    m.geometry.computeBoundingBox();
    obstacles.push(m);
  });
  for (const folded of [false,true]) for (const angle of [0,1.3]) {
    const eye=frame(1,angle,folded);
    const bounds=obstacles.map(mesh=>new THREE.Box3().setFromObject(mesh));
    for (const radius of [19.55,21]) for (let i=0;i<96;i++) {
      const target=dial.localToWorld(new THREE.Vector3(...polar(turn*i/96,radius,4.15)));
      const ray=new THREE.Raycaster(eye,target.clone().sub(eye).normalize(),0,eye.distanceTo(target)-.05);
      const hits=[];
      const segment=new THREE.Box3().setFromPoints([eye,target]);
      for (const [index,mesh] of obstacles.entries()) {
        if (segment.intersectsBox(bounds[index])) THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
      }
      assert.equal(hits.length,0,(folded?'Duo':'Flat')+' turn '+angle+' radius '+radius+' sample '+i+' blocked by '+hits[0]?.object.name);
    }
  }
});

test('shared chart, canopy and plume maps and the sky are each released once',t=>{
  const {root,kit}=build(t);
  const resources=new Set([kit.sky]);
  root.traverse(m=>{
    for (const uniform of Object.values(m.material?.uniforms ?? {})) {
      if (uniform.value?.isTexture) resources.add(uniform.value);
    }
  });
  assert.equal(resources.size,8);
  assert.ok(resources.has(root.getObjectByName('Cove shallows').material.uniforms.shoals.value));
  for (const resource of resources) {
    let disposed=0;
    resource.addEventListener('dispose',()=>disposed++);
    t.after(()=>assert.equal(disposed,1,resource.type));
  }
});
