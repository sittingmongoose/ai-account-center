import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { assembly, createWorld } from '../hologram/stage.js';
import { harbor } from '../hologram/worlds/harbor.js';
import { surface } from '../hologram/worlds/port-light.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { examples } from '../../scripts/hologram/metal/catalog.mjs';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { exhibit } from './browser/optics/samples.js';

function foldedHarbor(t) {
  const config = {...defaults,mode:'duo'};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,top:104,bottom:765};
  let scene, passes;
  const stage = createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(root){scene=root;}, measure:()=>size, begin(_,list){passes=list;},
    draw(){}, present(){}, dispose(){},
  });
  t.after(()=>stage.dispose());
  const chart = exhibit('beams');
  stage.resize();
  stage.set(chart,chart.items[3].id,'cinematic',true,'entry');
  const rows = scene.getObjectsByProperty('name','Mooring berth').map(node=>node.parent);
  assert.equal(rows.length,9);
  function frame(x,y,z,time=10) {
    assert.ok(stage.frame(config,{x,y,z},1,time,true));
    assert.equal(passes.length,2);
    return passes[1].camera;
  }
  return {scene,rows,frame};
}

test('Both signs fit the projected row pitch in the folded observer plane',t=>{
  const {rows,frame} = foldedHarbor(t);
  for(const x of [-70,0,70]) for(const [y,z] of [[180,490],[180,240],[260,350],[380,240]]) {
    const eye = frame(x,y,z).position;
    const normal = eye.clone().normalize();
    const across = new THREE.Vector3(0,1,0).cross(normal).normalize();
    const up = normal.clone().cross(across);
    for(const column of [1,2]) {
      let previous;
      for(const row of rows) {
        const sign = row.children[column];
        const {width,height} = sign.geometry.parameters;
        const edge = side=>[-.5,.5].map(end=>{
          const ray = sign.localToWorld(new THREE.Vector3(end*width,side*height,0)).sub(eye);
          return new THREE.Vector2(ray.dot(across),ray.dot(up)).multiplyScalar(-eye.length()/ray.dot(normal));
        });
        if(previous) {
          const [left,right] = previous;
          const along = right.sub(left).normalize();
          for(const corner of edge(.5)) {
            const gap = corner.sub(left).cross(along);
            assert.ok(gap>.15,`${row.name} gap ${gap} mm at ${x},${y},${z}`);
          }
        }
        assert.ok(sign.scale.y>.54);
        near(sign.scale.x,sign.scale.y);
        previous = edge(-.5);
      }
    }
  }
});

test('Head motion leaves the fleet fixed and clear of the chart on the lower panel',t=>{
  const {scene,rows,frame} = foldedHarbor(t);
  const ship = scene.getObjectByName('Strait feeder');
  const tug = scene.getObjectByName('Harbor tug');
  const eye = scene.getObjectByName('Singapore Strait').material.uniforms.eye.value;
  const point = new THREE.Vector3(), part = new THREE.Matrix4();
  for(const seconds of [0,5.3,10,15,21.47,28.9]) {
    frame(0,260,350,seconds);
    const anchor = ship.matrixWorld.clone(), course = tug.matrixWorld.clone(), initial = eye.clone();
    for(const [x,y,z] of [[70,180,490],[-70,380,240],[0,180,490]]) {
      const camera = frame(x,y,z,seconds);
      assert.ok(!initial.equals(eye));
      assert.ok(anchor.equals(ship.matrixWorld));
      assert.ok(course.equals(tug.matrixWorld));
      const pier = rows.at(-1).localToWorld(new THREE.Vector3(0,.58,1.55)).project(camera).y;
      for(const vessel of [ship,tug]) {
        const {position,section} = vessel.geometry.attributes;
        let low = Infinity, high = -Infinity;
        for(let i=0;i<(vessel.count??1);i++) {
          if(section?.getX(i)===surface.horizon) continue;
          if(vessel.isInstancedMesh) vessel.getMatrixAt(i,part);
          else part.identity();
          part.premultiply(vessel.matrixWorld);
          for(let j=0;j<position.count;j++) {
            point.fromBufferAttribute(position,j).applyMatrix4(part);
            point.y = Math.max(0,point.y);
            point.project(camera);
            low = Math.min(low,point.y);
            high = Math.max(high,point.y);
          }
        }
        assert.ok(low> -1 && low<high && high<pier,`${vessel.name} spans ${low} to ${high}, pier at ${pier}`);
      }
    }
  }
});

function dock(values,style='cinematic',textures) {
  const root = new THREE.Group();
  const phase = { time: { value: 0 }, enabled: true };
  const items = values.map((value,i)=>({
    label: 'Model '+i, text: value===null ? 'Unavailable' : '$'+value,
    id: 'id'+i, value, state: value===null ? 'unavailable' : 'measured',
  }));
  const frames = [], views = [], ticks = [], cleanup = [], rows = new Map();
  harbor({
    phase, root, style, textures, selected: items[0].id, exhibit: {items,max:100},
    color: ()=> '#45b7ac',
    pick: (mesh,item)=>rows.set(mesh,item),
    release: fn=>cleanup.push(fn),
    tick: fn=>ticks.push(fn),
    animate: fn=>frames.push(fn),
    prepareView: fn=>views.push(fn),
    label(text,w,h) {
      const sign = new THREE.Mesh(new THREE.PlaneGeometry(w,h));
      sign.name = text;
      return sign;
    },
  });
  function frame(t,seconds=0,eye=new THREE.Vector3(0,126,89)) {
    phase.time.value = seconds;
    for(const tick of ticks) tick(seconds);
    for(const reveal of frames) reveal(t);
    root.updateMatrixWorld(true);
    for(const view of views) view(eye);
    root.updateMatrixWorld(true);
  }
  function hit(x,z) {
    const ray = new THREE.Raycaster(new THREE.Vector3(x,100,z),new THREE.Vector3(0,-1,0));
    let node = ray.intersectObject(root,true)[0]?.object;
    while(node && !rows.has(node)) node=node.parent;
    return rows.get(node);
  }
  frame(1);
  return {root,frame,rows,hit,cleanup};
}

function bodies(mesh) {
  const boxes = [];
  for(let i=0;i<mesh.count;i++) {
    const m = new THREE.Matrix4();
    mesh.getMatrixAt(i,m);
    if(Math.abs(m.elements[5]-1.46)<.0001 && Math.abs(m.elements[10]-1.9)<.0001) {
      boxes.push([m.elements[12]-m.elements[0]/2,m.elements[12]+m.elements[0]/2]);
    }
  }
  return boxes;
}

const near = (a,b)=>assert.ok(Math.abs(a-b)<.000003,a+' != '+b);

function harborFrames(chart,style) {
  const rig = assembly(chart,chart.items[0].id,style,true,(text,w,h)=>{
    const label = new THREE.Mesh(new THREE.PlaneGeometry(w,h));
    label.name = text;
    return label;
  });
  try {
    const sea = rig.root.getObjectByName('Singapore Strait').material.uniforms;
    const steel = rig.root.getObjectByName('Lattice crane').material.uniforms;
    const frames = [];
    for(const [t,time,x,y,z] of [[0,0,0,126,89],[.48,6.7,-97,42,-85],[1,14,102,51,180],[1,0,0,126,89]]) {
      if(time===6.7) assert.ok(rig.retarget(chart,chart.items.at(-1).id));
      rig.phase.time.value = time;
      rig.tick();
      rig.frame(t);
      rig.prepareView(new THREE.Vector3(x,y,z));
      rig.root.updateMatrixWorld(true);
      const frame = [steel.ends.value.slice(),sea.setback.value.toArray(),sea.trail.value.map(p=>p.toArray())];
      rig.root.traverse(node=>{
        if(!node.isMesh) return;
        frame.push(node.name,node.matrixWorld.toArray());
        if(node.isInstancedMesh) frame.push(node.instanceMatrix.array.slice(),node.instanceColor.array,
          node.geometry.attributes.section.array,node.instanceMatrix.updateRanges.map(r=>[r.start,r.count]));
      });
      frames.push(frame);
    }
    return {frames,shadow:sea.yard.value.image.data,noise:sea.sea.value.image.data};
  } finally {
    rig.dispose();
  }
}

test('native Harbor scenery preserves every instance and both maps across chart, selection, clock and setback changes',t=>{
  t.after(()=>scenerySource(undefined));
  const charts = [...examples('beams')];
  const {directory,bytes} = bakeScenery(()=>charts.forEach(chart=>harborFrames(chart,'cinematic')));
  for(const key of ['shadow','noise','yard/0','lattice/0','feeder/0','rail-1/0','rail1/0']) {
    assert.ok(directory['port/'+key],key);
  }
  const expected = charts.map(chart=>harborFrames(chart,'holographic'));
  installScenery(directory,(start,size)=>new Uint8Array(bytes.subarray(start,start+size)));
  for(const [i,chart] of charts.entries()) assert.deepEqual(harborFrames(chart,'holographic'),expected[i]);
  const shadow = directory['port/shadow'];
  bytes.fill(17,shadow.start,shadow.start+shadow.size);
  assert.ok(harborFrames(charts[0],'sculpted').shadow.every(pixel=>pixel===17));
});

for(const style of ['cinematic','mechanical','sculpted','holographic']) {
  test(style+' preserves spend and endpoint picks for every berth',()=>{
    const {rows,hit,frame} = dock([100,73.5,.0001,0,null,35,21.4,95,4],style);
    assert.equal(rows.size,9);
    for(const t of [.46,1]) {
      frame(t);
      for(const [row,item] of rows) {
        const [mesh,model,cost] = row.children;
        const z = row.position.z;
        const end = cost.position.x-6.03;
        const boxes = bodies(mesh);
        assert.equal(model.name,item.label);
        assert.equal(cost.name,item.text);
        assert.equal(hit(end,z),item);
        assert.equal(hit(model.position.x,z),item);
        assert.equal(hit(cost.position.x,z),item);
        if(t===1) near(end,-15+40*(item.value??0)/100);
        if(!item.value) assert.equal(boxes.length,0);
        else {
          near(boxes[0][0],-15);
          near(boxes.at(-1)[1],end);
          for(let j=1;j<boxes.length;j++) near(boxes[j-1][1],boxes[j][0]);
        }
      }
    }
    const [, ,tiny,zero,missing] = [...rows.keys()];
    assert.equal(new Set([tiny,zero,missing].map(row=>row.children[0].count)).size,3);
    assert.equal(hit(0,24),undefined);
  });
}

test('a full terminal fits the scene budget and leaves a navigable channel',()=>{
  const {root,frame,cleanup} = dock(Array(9).fill(100));
  let draws=0, triangles=0;
  root.traverse(node=>{
    if(!node.isMesh) return;
    draws++;
    triangles += Math.min(node.geometry.index.count,node.geometry.drawRange.count)/3*(node.count??1);
    if(node.material.isShaderMaterial) {
      assert.match(node.material.fragmentShader,/tonemapping_fragment/);
      assert.match(node.material.fragmentShader,/colorspace_fragment/);
    }
  });
  assert.ok(draws<35,String(draws));
  assert.ok(triangles<70000,String(triangles));
  const sea = root.getObjectByName('Singapore Strait');
  const tug = root.getObjectByName('Harbor tug');
  const crane = root.getObjectByName('Lattice crane');
  const angle = crane.rotation.y;
  assert.equal(tug.geometry.drawRange.count,tug.geometry.userData.farCount);
  assert.ok(tug.geometry.index.count/3>26000);
  assert.ok(triangles+(tug.geometry.index.count-tug.geometry.drawRange.count)/3<90000);
  const previous = tug.position.clone();
  for(let i=1;i<=700;i++) {
    frame(1,i/10);
    assert.ok(previous.distanceTo(tug.position)<.22);
    assert.ok(Math.abs(tug.position.x)<33 && tug.position.z>23);
    assert.equal(sea.material.uniforms.boat.value,tug.position);
    previous.copy(tug.position);
  }
  assert.notEqual(crane.rotation.y,angle);
  let disposed=false;
  sea.material.uniforms.sea.value.addEventListener('dispose',()=>{disposed=true;});
  for(const fn of cleanup) fn();
  assert.ok(disposed);
});

test('the last page keeps the global cost scale and centers a single row',()=>{
  const {rows} = dock([12.5]);
  const [row] = rows.keys();
  near(row.position.z,0);
  near(bodies(row.children[0]).at(-1)[1],-10);
});

test('overhead sightlines reach all nine labels and endpoints without interference',()=>{
  const {root,rows} = dock([100,99,42,0,null,2,.0001,1,72]);
  const eye = new THREE.Vector3(0,154*Math.sin(.95),154*Math.cos(.95));
  for(const [row,item] of rows) {
    const [,model,cost] = row.children;
    const end = cost.position.x-6.03;
    const points = [
      model.getWorldPosition(new THREE.Vector3()),
      cost.getWorldPosition(new THREE.Vector3()),
      new THREE.Vector3(end,item.value ? 2.19 : .77,row.position.z),
    ];
    for(const point of points) {
      const ray = new THREE.Raycaster(eye,point.sub(eye).normalize());
      const hit = ray.intersectObject(root,true)[0];
      assert.equal(rows.get(hit?.object.parent),item);
    }
  }
});

test('the foreground fleet and rear trusses leave the measured rows visible even with picking disabled',()=>{
  const {root,rows,frame} = dock([100,93,47,0,null,8,.001,5,23]);
  const decor = [];
  root.traverse(node=>{
    if(!node.isMesh || !node.userData.light || node.geometry.type==='PlaneGeometry') return;
    delete node.raycast;
    decor.push(node);
  });
  assert.ok(decor.includes(root.getObjectByName('Strait feeder')));
  const samples = [
    [0,-2.7,128,89], [4,70,180,464], [8,-70,180,214], [16,0,91,-125], [24,0,54,144],
  ];
  for(const [seconds,x,y,z] of samples) {
    const eye = new THREE.Vector3(x,y,z);
    frame(1,seconds,eye);
    for(const row of rows.keys()) {
      const [,name,price] = row.children;
      const points = [new THREE.Vector3(price.position.x-6.03,2.19,row.position.z)];
      for(const sign of [name,price]) {
        for(const dx of [-.45,0,.45]) {
          points.push(sign.localToWorld(new THREE.Vector3(sign.geometry.parameters.width*dx,-1.01,0)));
        }
      }
      for(const point of points) {
        const ray = new THREE.Raycaster(eye,point.clone().sub(eye).normalize(),0,eye.distanceTo(point));
        const hit = ray.intersectObjects(decor,false)[0];
        assert.ok(!hit,hit?.object.name+' obscured '+row.name+' at '+seconds+' seconds');
      }
    }
  }
});

test('the same clock and shared pose reproduce the working cranes, tug, water and berth shadows',()=>{
  const {root,rows,frame} = dock([100,92,47,0,null,8,.001,5,23]);
  const crane = root.getObjectByName('Lattice crane');
  const tug = root.getObjectByName('Harbor tug');
  const ship = root.getObjectByName('Strait feeder');
  const water = root.getObjectByName('Singapore Strait').material.uniforms;
  const steel = crane.material.uniforms;
  const load = crane.instanceMatrix.array.slice();
  const home = tug.position.clone();
  const berth = ship.position.clone();
  assert.equal(water.feeder.value,ship.position);
  assert.equal(water.setback.value,steel.setback.value);
  assert.equal(water.clock,steel.clock);
  frame(.49,5,new THREE.Vector3(70,180,464));
  assert.notDeepEqual(crane.instanceMatrix.array,load);
  assert.notDeepEqual(tug.position,home);
  assert.deepEqual(ship.position,berth);
  for(const [i,row] of [...rows.keys()].entries()) {
    near(steel.ends.value[i],row.children[2].position.x-6.03);
  }
  root.rotation.y = .32;
  root.scale.setScalar(.61);
  frame(1,0);
  const world = new THREE.Vector3(3,9,21).applyMatrix4(root.matrixWorld);
  near(world.applyMatrix4(steel.fromWorld.value).distanceTo(new THREE.Vector3(3,9,21)),0);
  assert.deepEqual(crane.instanceMatrix.array,load);
  assert.deepEqual(tug.position,home);
  assert.deepEqual(ship.position,berth);
  assert.equal(water.clock.value,0);
});

test('the port owns its shadow and wave maps and borrows the shared asphalt and sunrise',()=>{
  const asphalt = new THREE.Texture(), sunrise = new THREE.Texture();
  const {root,cleanup} = dock([90,0,null],'cinematic',{acquire:name=>({asphalt,sunrise})[name]});
  const yard = root.getObjectByName('Pasir Panjang terminal').material.uniforms;
  const sea = root.getObjectByName('Singapore Strait').material.uniforms;
  assert.equal(yard.asphalt.value,asphalt);
  assert.equal(sea.sunrise.value,sunrise);
  assert.equal(yard.grit.value,sea.sea.value);
  assert.equal(yard.yard.value,sea.yard.value);
  const shadow = yard.yard.value.image.data;
  assert.ok(shadow.includes(255));
  assert.ok(shadow.includes(0));
  const disposed = [];
  for(const texture of [yard.yard.value,sea.sea.value,asphalt,sunrise]) {
    texture.addEventListener('dispose',()=>disposed.push(texture));
  }
  for(const release of cleanup) release();
  assert.equal(disposed.length,2);
  assert.ok(disposed.includes(yard.yard.value));
  assert.ok(disposed.includes(sea.sea.value));
});
