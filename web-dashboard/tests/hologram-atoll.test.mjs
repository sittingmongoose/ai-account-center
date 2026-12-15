import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaultEye, defaults, landscapeScale } from '../hologram/projection.js';
import { polar, turn } from '../hologram/worlds/basalt.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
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
  function frame(time,angle=0,folded=false,viewer) {
    phase.folded=folded;
    root.rotation.y=angle;
    for (const fn of frames) fn(time);
    const {x,y,z}=viewer??defaultEye();
    const eye=folded ? new THREE.Vector3(x,y,z).divideScalar(landscapeScale({ ...defaults, mode:'duo' }, {kind:'ring'}, { bottom: 860, height: 1000 })).sub(new THREE.Vector3(0,0,26))
      : new THREE.Vector3(0,11+72*Math.sin(.378),72*Math.cos(.378));
    if (!folded && viewer) eye.set(x*.13,11+y*.1,32+z*.10);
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
    [2000,0,['Spotted eagle ray','Spotted eagle ray shadow']],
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

test('turning the dial and tracking an eye keep the whole mountain rooted to the coast',t=>{
  const {root,frame}=build(t);
  const anchors=['Stratovolcano and lava deltas','Molten fountain','Western steam',
    'Distant volcanic ridges','Cove rainforest','Cove surface'].map(name=>root.getObjectByName(name));
  const water=anchors.at(-1).material.uniforms;
  const dial=root.getObjectByName('Share dial');
  for (const folded of [true,false]) {
    frame(1,0,folded);
    const transforms=anchors.map(mesh=>mesh.matrixWorld.clone());
    const reflection=water.molten.value.clone();
    const origin=dial.localToWorld(new THREE.Vector3(16,0,0));
    const face=water.eye.value.clone();
    for (const angle of [.48,-.82,1.46,Math.PI,5.1]) {
      for (const x of [-70,0,70]) {
        frame(1,angle,folded,{x,y:310,z:287});
        for (const [index,node] of anchors.entries()) {
          assert.ok(node.matrixWorld.elements.every((v,i)=>Math.abs(v-transforms[index].elements[i])<1e-9),node.name);
        }
        assert.ok(water.molten.value.distanceTo(reflection)<1e-9);
        assert.ok(water.eye.value.distanceTo(face)>1);
        assert.ok(dial.localToWorld(new THREE.Vector3(16,0,0)).distanceTo(origin)>5);
      }
    }
  }
});

test('the seated cove has a deep crater with one stationary shoreline and a grounded plume',t=>{
  const {root,frame,phase}=build(t);
  const mount=root.getObjectByName('Volcanic island');
  const column=root.getObjectByName('Eruption column');
  const coast=root.getObjectByName('Cove surface').material.uniforms;
  const summit=root.getObjectByName('Erupting summit');
  const nodes=[mount,column,summit,root.getObjectByName('Distant volcanic ridges')];
  const eye={x:0,y:314,z:223};
  frame(1,0,true,eye);
  const legacy=nodes.map(n=>n.matrixWorld.clone());
  const landfall=coast.molten.value.clone();
  phase.config={tabletop:true,seat:eye};
  frame(1,0,true,eye);
  const fixed=nodes.map(n=>n.matrixWorld.clone());
  assert.ok(mount.scale.z/mount.scale.y>.6);
  assert.ok(mount.scale.z>2.5*legacy[0].elements[10]);
  assert.ok(column.scale.y<.8&&column.scale.y>.71);
  assert.equal(column.material.uniforms.unit.value,column.scale);
  for(const turn of [0,Math.PI/3,Math.PI/2,Math.PI,5.9]) {
    for(const x of [-100,0,100]) {
      frame(1,turn,true,{x,y:314+x*.45,z:223-x*.41});
      for(const [i,n] of nodes.entries()) {
        assert.ok(n.matrixWorld.elements.every((v,j)=>Math.abs(v-fixed[i].elements[j])<1e-8));
      }
      const land=summit.localToWorld(new THREE.Vector3(8,0,-27));
      const vent=summit.localToWorld(new THREE.Vector3(-20,42,-88));
      assert.ok(land.distanceTo(landfall)<1e-8);
      assert.ok(land.distanceTo(coast.molten.value)<1e-8);
      assert.ok(vent.distanceTo(column.getWorldPosition(new THREE.Vector3()))<1e-8);
    }
  }
  phase.closeup=1;
  frame(1,0,true,eye);
  for(const [i,n] of nodes.entries()) assert.ok(n.matrixWorld.equals(legacy[i]));
});

test('the seated summit rises in front of the upper glass with the shore and plume anchored through a lean',t=>{
  const {scene,frame,display,size,stage}=foldedWorld(t,exhibit('ring'));
  const cone=scene.getObjectByName('Erupting summit');
  const ash=scene.getObjectByName('Eruption column');
  const water=scene.getObjectByName('Cove surface').material.uniforms;
  const coast=scene.getObjectByName('Crater Cove');
  const seat={x:0,y:314,z:223};
  size.top=size.height*2/17;
  size.bottom=size.height*.86;
  stage.resize();
  let toe;
  for(const angle of [112,122,130,134.06,140,145]){
    const n=new THREE.Vector3(0,Math.sin((angle-90)*Math.PI/180),Math.cos((angle-90)*Math.PI/180));
    const shifts=[];
    let stable;
    for(const x of [-75,0,75]){
      frame({...seat,x},0,angle,0,seat);
      const crest=cone.localToWorld(new THREE.Vector3(-20,42,-88));
      const shore=cone.localToWorld(new THREE.Vector3(8,0,-27));
      assert.ok(shore.distanceTo(coast.localToWorld(water.molten.value.clone()))<1e-6);
      toe??=shore;
      assert.ok(shore.distanceTo(toe)<1e-6);
      assert.ok(crest.distanceTo(ash.getWorldPosition(new THREE.Vector3()))<1e-6);
      stable??=crest;
      assert.ok(crest.distanceTo(stable)<1e-6);
      assert.ok(Math.abs(crest.dot(n)-6.5)<1e-5);
      assert.ok(Math.abs(crest.distanceTo(shore)-50)<1);
      const [u,v]=display(crest);
      assert.ok(v>.14&&v<.255);
      shifts.push(u*defaults.widthMm);
    }
    const travel=150*6.5/(seat.y*n.y+seat.z*n.z-6.5);
    assert.ok(Math.abs(shifts[0]-shifts[2]-travel)<.01);
    assert.ok(Math.abs(shifts[0]+shifts[2]-2*shifts[1])<.001);
  }
});

function ashDensity({shape,low,span,field},point,time) {
  const {smoothstep,euclideanModulo}=THREE.MathUtils;
  function sample(texture,uv,channel=0) {
    const {width,height,depth,data}=texture.value.image;
    const texel=uv.clone().multiply(new THREE.Vector3(width,height,depth)).subScalar(.5);
    const start=texel.clone().floor();
    const frac=texel.sub(start);
    const stride=data.length/(width*height*depth);
    let sum=0;
    for(let i=0;i<8;i++){
      const x=i&1,y=(i>>1)&1,z=i>>2;
      const offset=(euclideanModulo(start.z+z,depth)*height+euclideanModulo(start.y+y,height))*width+euclideanModulo(start.x+x,width);
      const w=(1-Math.abs(frac.x-x))*(1-Math.abs(frac.y-y))*(1-Math.abs(frac.z-z));
      sum+=data[offset*stride+channel]*w/255;
    }
    return sum;
  }
  const m=sample(shape,point.clone().sub(low.value).divide(span.value));
  const flow=point.clone();
  flow.x-=.21*flow.y*smoothstep(flow.y,3,24);
  const uv=flow.clone().addScaledVector(new THREE.Vector3(1.1,2.25,-.34),-time).divideScalar(75);
  const swell=sample(field,uv)-.5;
  const turn=.28*flow.y-.72*time+.13*flow.x+swell*4.4;
  const curl=new THREE.Vector3(swell*1.25+.24*Math.cos(turn),.24*Math.sin(turn)-swell*.75,.16*Math.cos(turn*.65-.12*flow.z));
  const folds=point.clone().addScaledVector(new THREE.Vector3(1.95,1.24,-.32),-time).addScaledVector(curl,5.8).divideScalar(37);
  const fine=new THREE.Vector3(folds.z,folds.x,folds.y).multiplyScalar(2.67).addScaledVector(new THREE.Vector3(-.02,.032,.014),time);
  const bias=1.05*swell+1.25*(sample(field,folds)-.5)+.24*(sample(field,fine)-.5);
  return smoothstep(m+bias,.24,.61)*smoothstep(m,.025,.28)*smoothstep(Math.min(point.y,48-point.y),0,2);
}

test('a low seat fits windblown ash under the upper frame with the lightning still rooted in the cloud',t=>{
  const {scene,frame,size,stage}=foldedWorld(t,exhibit('ring'));
  const cloud=scene.getObjectByName('Eruption column');
  const core=scene.getObjectByName('Volcanic lightning');
  const glow=scene.getObjectByName('Ionized air');
  const {ceiling}=cloud.material.uniforms;
  const {chargeOffset}=core.material.uniforms;
  assert.equal(glow.material.uniforms.chargeOffset,chargeOffset);
  size.top=size.height*2/17;
  size.bottom=size.height*.86;
  stage.resize();
  const seat={x:0,y:240,z:340};
  frame(seat);
  const top=defaults.heightMm*defaults.hinge;
  assert.ok(Math.abs((1+ceiling.value)*top*.5-(top-6))<1e-7);
  const stationary=cloud.matrixWorld.clone();
  const root=new THREE.Vector3().fromBufferAttribute(core.geometry.attributes.position,0);
  assert.deepEqual(root,new THREE.Vector3().fromBufferAttribute(glow.geometry.attributes.position,0));
  assert.ok(cloud.scale.y<.754);
  for(const x of [-90,0,90]) {
    frame({...seat,x},0,134.06,0,seat);
    assert.ok(cloud.matrixWorld.equals(stationary));
    const bolt=core.localToWorld(root.clone().add(chargeOffset.value));
    const charge=cloud.worldToLocal(bolt);
    assert.ok(charge.distanceTo(new THREE.Vector3(38,23,-8))<1e-7);
    for(const start of [12.3,37.6,55.4]) for(let i=0;i<=30;i++) {
      const time=start+i/30;
      assert.ok(ashDensity(cloud.material.uniforms,charge,time)>.9);
    }
  }
});

test('the tabletop lifts the dial on fixed arches without lifting the island or an empty reading', t=>{
  const {frame,root,phase}=build(t);
  const dial=root.getObjectByName('Share dial');
  const arch=root.getObjectByName('Basalt springs');
  const summit=root.getObjectByName('Erupting summit');
  const springs=root.getObjectByName('Cove surface').material.uniforms.springs;
  for(const name of ['Cove surface','Cove shallows']){
    const {uniforms,fragmentShader}=root.getObjectByName(name).material;
    assert.equal(uniforms.rise,arch.material.uniforms.rise);
    assert.match(fragmentShader,/dialShadow\((bed|p\+g\*\.65),throughDial\)/);
  }
  phase.config={tabletop:true,seat:{y:314,z:223}};
  const eye={x:0,y:314,z:223};
  let previous=0;
  for (const time of [0,.14,.28,.52,.68,.83,1]) {
    frame(time,0,true,eye);
    const {x,y,z}=arch.material.uniforms.rise.value;
    assert.ok(x>=previous && x<=25.8);
    assert.equal(arch.visible,x>.01);
    assert.ok(Math.abs(x*1.005-dial.position.y)<1e-8);
    assert.ok(Math.abs(y*y+z*z-1)<1e-8);
    assert.ok(Math.abs(x-springs.value*25.8)<1e-8);
    previous=x;
  }
  assert.equal(previous,25.8);
  const baseline=[arch,summit].map(node=>node.matrixWorld.clone());
  const marker=dial.localToWorld(new THREE.Vector3(15,0,0));
  for(let step=0;step<32;step++) {
    const angle=step*Math.PI/16;
    frame(1,angle,true,{...eye,x:85*Math.sin(angle)});
    for(const [i,node] of [arch,summit].entries()) {
      assert.ok(node.matrixWorld.elements.every((n,j)=>Math.abs(n-baseline[i].elements[j])<1e-8));
    }
    const rotated=dial.localToWorld(new THREE.Vector3(15,0,0));
    assert.ok(Math.abs(rotated.distanceTo(marker)-30.15*Math.sin(angle/2))<1e-7);
  }
  phase.closeup=1;
  frame(1,0,true,eye);
  assert.equal(dial.position.y,0);
  assert.equal(arch.visible,false);
  phase.closeup=0;
  frame(1);
  assert.equal(springs.value,0);
  assert.equal(arch.visible,false);
  const empty=build(t,[0,0]);
  empty.phase.config=phase.config;
  empty.frame(1,0,true,eye);
  assert.equal(empty.root.getObjectByName('Basalt springs').visible,false);
  assert.equal(empty.root.getObjectByName('Share dial').position.y,0);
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
