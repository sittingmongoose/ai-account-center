import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { assembly, createWorld } from '../hologram/stage.js';
import { harbor } from '../hologram/worlds/harbor.js';
import { surface, transferReach } from '../hologram/worlds/port-light.js';
import { transferMotion } from '../hologram/worlds/port-channel.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { examples } from '../../scripts/hologram/metal/catalog.mjs';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { exhibit } from './browser/optics/samples.js';
import { terminal as wholeTerminal } from './fixtures/harbor-terminal.mjs';

function foldedHarbor(t,tabletop=false) {
  const config = {...defaults,mode:'duo',tabletop,angle:tabletop?134.06:defaults.angle};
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
  function frame(x,y,z,time=10,angle=0,progress=1) {
    assert.ok(stage.frame(config,{x,y,z},progress,time,true,16,{angle}));
    assert.equal(passes.length,2);
    return passes[1].camera;
  }
  return {scene,rows,frame,stage,chart,panels:()=>passes};
}

test('The nine lifting platforms clear the water, carry both readings and keep their picks around the folded harbor',t=>{
  const {scene,rows,frame,stage,chart,panels}=foldedHarbor(t,true);
  const sea=scene.getObjectByName('Singapore Strait').material.uniforms;
  const crane=scene.getObjectByName('Lattice crane');
  let last=-1;
  for(let i=0;i<=8;i++) {
    frame(0,314,223,i,0,i/8);
    assert.ok(sea.hoist.value>=last);
    for(const row of rows) {
      near(row.position.y,sea.hoist.value);
      const post=new THREE.Matrix4();
      row.children[0].getMatrixAt(2,post);
      near(row.position.y+post.elements[13]-post.elements[5]/2,-.23);
    }
    last=sea.hoist.value;
  }
  near(last,16.9);
  near(crane.scale.y,1.24);
  const yard=wholeTerminal(scene);
  const origin=yard.position.clone();
  const gantry=crane.position.clone();
  const first=yard.instanceMatrix.array.slice(0,16);
  for(const x of [-60,0,60]) for(let i=0;i<24;i++){
    frame(x,314,223,8+i*.2,i*Math.PI/12);
    assert.deepEqual(yard.position,origin);
    assert.deepEqual(crane.position,gantry);
    assert.deepEqual(yard.instanceMatrix.array.slice(0,16),first);
    for(const [j,row] of rows.entries()) {
      for(const label of row.children.slice(1)) {
        const p=label.getWorldPosition(new THREE.Vector3());
        const upper=p.clone().project(panels()[0].camera).y>=-1;
        p.project(panels()[upper?0:1].camera);
        const hit=stage.point((p.x+1)*.5,(upper?1:3)*.25-p.y*.25);
        assert.equal(hit?.item.id,chart.items[j].id,[x,i,j,label.name,p.x,p.y].join('/'));
      }
    }
  }
});

test('Looking around a turned flat port leaves the steel, the tackle and both shadows still',t=>{
  const {scene,stage,panels}=foldedHarbor(t);
  const config={...defaults,mode:'flat'};
  const cranes=scene.getObjectsByProperty('name','Lattice crane');
  const water=scene.getObjectByName('Pasir Panjang terminal').material.uniforms;
  for(const angle of [Math.PI,Math.PI/2,2.3,0]){
    let fixed, previous;
    for(const x of [15,47,0,-40]){
      stage.frame(config,{x,y:140,z:280},1,6.7,true,16,{angle});
      const camera=panels()[0].camera.position.clone();
      const state=[water.setback.value.toArray(),...water.hoists.value.map(v=>v.toArray()),
        ...cranes.map(c=>c.getWorldPosition(new THREE.Vector3()).toArray())];
      if(previous){
        assert.ok(camera.distanceTo(previous)>1);
        assert.deepEqual(state,fixed);
      }
      previous=camera;
      fixed=state;
    }
  }
});

test('Raised prices clear the working cranes at the rear of a tabletop turn',t=>{
  const {scene,rows,frame}=foldedHarbor(t,true);
  const cranes=scene.getObjectsByProperty('name','Lattice crane');
  assert.equal(cranes.length,2);
  for(const crane of cranes){
    delete crane.raycast;
    crane.geometry.setDrawRange(0,36);
  }
  for(const [x,y,z] of [[0,314,223],[60,286,211],[0,180,490],[-90,180,490],[-90,150,650],[115,150,680]]) {
    for(const angle of [115,135,150,155,160,165,170,173,175,180,185,190,195,200,205,210,225,245]){
      const eye=frame(x,y,z,10,angle*Math.PI/180).position;
      for(const row of rows.slice(0,3)) for(const sign of row.children.slice(1)) {
        for(const u of [-.42,0,.42]){
          const point=sign.localToWorld(new THREE.Vector3(u*sign.geometry.parameters.width,-.81,0));
          const ray=new THREE.Raycaster(eye,point.clone().sub(eye).normalize(),0,eye.distanceTo(point));
          assert.equal(ray.intersectObjects(cranes,false).length,0,[x,y,z,angle,row.name,u].join('/'));
        }
      }
    }
  }
});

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

test('the terminal keeps one enclosing sphere as the camera sweeps the channel',t=>{
  const {root,frame,cleanup}=dock([100,42]);
  t.after(()=>cleanup.forEach(fn=>fn()));
  const yard=root.getObjectByName('Pasir Panjang terminal');
  const bounds=yard.boundingSphere;
  assert.ok(bounds?.radius>0);
  let previous=0, changes=0;
  const matrix=new THREE.Matrix4();
  const point=new THREE.Vector3();
  for(const x of [0,62,82,117,-147,148,76,0]) {
    frame(1,10,new THREE.Vector3(x,43,-85));
    assert.equal(yard.boundingSphere,bounds);
    if(bounds.radius!==previous) changes++;
    previous=bounds.radius;
    for(let i=0;i<yard.count;i++) {
      yard.getMatrixAt(i,matrix);
      for(let c=0;c<8;c++) {
        point.set((c&1)-.5,((c>>1)&1)-.5,(c>>2)-.5).applyMatrix4(matrix);
        assert.ok(bounds.containsPoint(point));
      }
    }
  }
  assert.ok(changes>=5);
});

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
  for(const key of ['shadow','noise','yard/0','lattice/0','outerLattice/0','feeder/0','rail-1/0','rail1/0']) {
    assert.ok(directory['port/'+key],key);
  }
  const expected = charts.map(chart=>harborFrames(chart,'holographic'));
  installScenery(directory,(start,size)=>new Uint8Array(bytes.subarray(start,start+size)));
  for(const [i,chart] of charts.entries()) assert.deepEqual(harborFrames(chart,'holographic'),expected[i]);
  const shadow = directory['port/shadow'];
  bytes.fill(17,shadow.start,shadow.start+shadow.size);
  assert.ok(harborFrames(charts[0],'sculpted').shadow.every(pixel=>pixel===17));
});

function priceTag(text,w,h,options) {
  const sign = new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({
    map:new THREE.Texture(),transparent:true,depthWrite:false,
  }));
  sign.material.map.userData = {text,options};
  return sign;
}

function berths(rig) {
  return rig.root.getObjectsByProperty('name','Mooring berth');
}

function streams(mesh) {
  return [mesh.instanceMatrix,mesh.instanceColor,mesh.geometry.attributes.section];
}

function parts(mesh) {
  return [mesh.parent,...mesh.parent.children,mesh.geometry,...streams(mesh)];
}

function checkSelection(rig,chart,style,index,t) {
  const fresh = assembly(chart,chart.items[index].id,style,true,priceTag);
  try {
    const eye = new THREE.Vector3(30,115,t<.5?-122:160);
    for(const model of [rig,fresh]) {
      model.frame(t);
      model.prepareView(eye);
      model.root.updateMatrixWorld(true);
    }
    const expected = berths(fresh);
    const start = index-index%9;
    assert.equal(expected.length,Math.min(9,chart.items.length-start));
    const rows = berths(rig);
    assert.equal(rows.length,expected.length);
    for(const [j,mesh] of rows.entries()) {
      const other = expected[j];
      const item = chart.items[start+j];
      const chosen = start+j===index;
      assert.equal(mesh.parent.name,item.label);
      assert.equal(mesh.count,other.count);
      assert.deepEqual(mesh.matrixWorld,other.matrixWorld);
      assert.deepEqual(mesh.instanceMatrix.array,other.instanceMatrix.array);
      assert.deepEqual(mesh.instanceColor.array,other.instanceColor.array);
      assert.deepEqual(mesh.geometry.attributes.section.array,other.geometry.attributes.section.array);
      const {section}=mesh.geometry.attributes;
      assert.equal(section.getX(1),surface.pier+j);
      const rails=[], deck=new THREE.Matrix4();
      mesh.getMatrixAt(1,deck);
      for(let id=0;id<mesh.count;id++){
        if(section.getX(id)!==surface.guard) continue;
        const m=new THREE.Matrix4();
        mesh.getMatrixAt(id,m);
        if(m.elements[0]===deck.elements[0]) rails.push(new THREE.Box3().setFromCenterAndSize(
          new THREE.Vector3().setFromMatrixPosition(m),new THREE.Vector3().setFromMatrixScale(m),
        ));
      }
      assert.equal(rails.length,chosen?4:2);
      if(chosen) for(const [a,b] of [[0,1],[2,3]]){
        const overlap=rails[a].intersect(rails[b]).getSize(new THREE.Vector3());
        assert.ok(overlap.z>.01 && overlap.y>.005,'The luminous rail must meet its raised cap without an air gap');
      }
      const [,name,price] = mesh.parent.children;
      assert.equal(price.material.map.userData.options.background,chosen?'#f8eac8':'#0d202c');
      for(const k of [1,2]) {
        const sign = mesh.parent.children[k], target = other.parent.children[k];
        assert.deepEqual(sign.matrixWorld,target.matrixWorld);
        assert.deepEqual(sign.material.map.userData,target.material.map.userData);
      }
      const end = price.position.x-6.03;
      near(mesh.material.uniforms.ends.value[j],end);
      for(const x of [name.position.x,end,price.position.x]) {
        const ray = new THREE.Raycaster(mesh.localToWorld(new THREE.Vector3(x,100,0)),new THREE.Vector3(0,-1,0));
        assert.equal(rig.pick({pick:(_,__,roots)=>ray.intersectObjects(roots,true)[0]}),item);
      }
    }
  } finally {
    fresh.dispose();
  }
}

for(const style of ['cinematic','mechanical','sculpted','holographic']) {
  test(style+' taps keep row order, uploads and signs stable through reveal and on a short second page',()=>{
    const chart = exhibit('beams');
    chart.items = [100,0,null,.0001,34,42,1,72,99,0,100,.03,null].map((value,i)=>({
      id:'m'+i, label:'Reading '+i, text:value===null?'No data':'$'+value,
      state:value===null?'unavailable':'measured', value,
    }));
    for(const taps of [[0,1,3,2,8,0,8,8],[12,9,10,11,9,12,9,9]]) {
      const live = new Set();
      function label(...args) {
        const sign = priceTag(...args);
        for(const resource of [sign.geometry,sign.material,sign.material.map]) {
          live.add(resource);
          resource.addEventListener('dispose',()=>assert.ok(live.delete(resource)));
        }
        return sign;
      }
      let previous = taps[0];
      const rig = assembly(chart,chart.items[previous].id,style,true,label);
      const rows = berths(rig);
      const nodes = rows.map(parts);
      try {
        assert.equal(rig.retarget(chart,chart.items[previous<9?9:8].id),false);
        const toggled = new Set();
        for(const [step,index] of taps.entries()) {
          const t = [0,.25,.53,.72,1,1,.4,1][step];
          rig.frame(t);
          const versions = rows.map(mesh=>streams(mesh).map(attr=>attr.version));
          assert.ok(rig.retarget(chart,chart.items[index].id));
          checkSelection(rig,chart,style,index,t);
          for(const [j,mesh] of berths(rig).entries()) {
            const row = index-index%9+j;
            const changed = (row===previous)!==(row===index);
            if(changed) toggled.add(row);
            parts(mesh).forEach((node,k)=>assert.equal(node,nodes[j][k]));
            for(const [k,attr] of streams(mesh).entries()) {
              assert.equal(attr.version,versions[j][k]+Number(changed));
            }
          }
          assert.equal(live.size,6*(rows.length+toggled.size));
          previous = index;
        }
      } finally {
        rig.dispose();
      }
      assert.equal(live.size,0);
    }
  });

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
    triangles += Math.min(node.geometry.index.count,node.geometry.drawRange.count)/3*(node.count??node.geometry.instanceCount??1);
    if(node.material.isShaderMaterial) {
      assert.match(node.material.fragmentShader,/tonemapping_fragment/);
      assert.match(node.material.fragmentShader,/colorspace_fragment/);
    }
  });
  assert.equal(root.getObjectsByProperty('name','Harbor landing').length,1);
  assert.ok(draws-1<36,String(draws));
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

test('The tug radar turns as one complete part and its deck shadows share the exact hull attitude',()=>{
  const {root,frame,cleanup}=dock([80,43]);
  const tug=root.getObjectByName('Harbor tug');
  const {hullPose,radar}=tug.material.uniforms;
  const {position,paint}=tug.geometry.attributes;
  const selected=i=>position.getY(i)>2.18 && position.getX(i)>.18 && paint.getX(i)>.97;
  const indices=tug.geometry.index.array;
  const center=new THREE.Vector3(.295,2.225,0);
  const radius=new THREE.Vector3();
  const spans=[new THREE.Box3(),new THREE.Box3()];
  let arm=0,far=0;
  for(let i=0;i<indices.length;i+=3) {
    const part=selected(indices[i]);
    assert.equal(part,selected(indices[i+1]));
    assert.equal(part,selected(indices[i+2]));
    if(!part) continue;
    arm++;
    if(i<tug.geometry.userData.farCount) far++;
    for(let j=0;j<3;j++) {
      radius.fromBufferAttribute(position,indices[i+j]).sub(center);
      spans[Number(i>=tug.geometry.userData.farCount)].expandByPoint(radius);
      assert.ok(Math.abs(radius.y)<.031 && Math.hypot(radius.x,radius.z)<.32);
    }
  }
  assert.ok(far>=12 && arm>far);
  for(const bounds of spans) {
    assert.ok(bounds.min.z<-.29 && bounds.max.z>.29);
    assert.ok(bounds.getCenter(radius).length()<.001);
    assert.ok(bounds.min.y<-.029 && bounds.max.y>.029);
  }
  assert.equal(hullPose.value,tug.matrix);
  const localPoint=new THREE.Vector3(.67,1.925,.56);
  for(const seconds of [0,.42,4.137,7.78,14.2,18,27.81,1e5,0]) {
    root.rotation.y=seconds*.05;
    root.scale.setScalar(1.65);
    frame(1,seconds);
    near(radar.value.x,Math.cos(2.51*seconds));
    near(radar.value.y,Math.sin(2.51*seconds));
    const world=tug.localToWorld(localPoint.clone());
    near(root.worldToLocal(world).distanceTo(localPoint.clone().applyMatrix4(hullPose.value)),0);
  }
  for(const fn of cleanup) fn();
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

const quayStart = -15, quayRun = 40, carried = surface.steel+transferMotion;

function terminal(readings) {
  const root = new THREE.Group();
  const phase = { time: { value: 0 }, enabled: true };
  const items = readings.map((value,i)=>({
    label: 'Model '+i, text: value===null ? 'Unavailable' : '$'+value,
    id: 'id'+i, value, state: value===null ? 'unavailable' : 'measured',
  }));
  const frames = [], views = [], ticks = [], cleanup = [], rows = new Map();
  harbor({
    phase, root, style: 'cinematic', selected: items[0].id, exhibit: { items, max: 100 },
    color: ()=>'#45b7ac', pick: (row,item)=>rows.set(row,item), release: fn=>cleanup.push(fn),
    tick: fn=>ticks.push(fn), animate: fn=>frames.push(fn), prepareView: fn=>views.push(fn),
    label: (text,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
  });
  function frame(t,seconds=0) {
    phase.time.value = seconds;
    for(const tick of ticks) tick(seconds);
    for(const reveal of frames) reveal(t);
    root.updateMatrixWorld(true);
    for(const view of views) view(new THREE.Vector3(0,126,89));
    root.updateMatrixWorld(true);
  }
  frame(1);
  return { root, rows, items, frame, cleanup };
}

function pieces(mesh) {
  const {section} = mesh.geometry.attributes, m = new THREE.Matrix4(), list = [];
  for(let i=0;i<mesh.count;i++) {
    mesh.getMatrixAt(i,m);
    list.push({ i, kind: section.getX(i), box: new THREE.Box3().setFromCenterAndSize(
      new THREE.Vector3().setFromMatrixPosition(m), new THREE.Vector3().setFromMatrixScale(m)) });
  }
  return list;
}

const readings = [100,92,47,0,null,8,.001,61,23];
const valueEnd = value=>quayStart+quayRun*(value ?? 0)/100;

test('long readings rise in staggered stacks that sit on the measured cargo and stop before the value end',t=>{
  const { rows, items, cleanup } = terminal(readings);
  t.after(()=>cleanup.forEach(fn=>fn()));
  const patterns = [], counts = new Map();
  for(const [row,item] of rows) {
    const list = pieces(row.children[0]);
    const bodies = list.filter(p=>p.kind===surface.cargo && Math.abs(p.box.max.y-2.05)<1e-6 && Math.abs(p.box.min.y-.59)<1e-6);
    const stacks = list.filter(p=>p.kind===surface.cargo && p.box.min.y>2);
    const tip = valueEnd(item.value);
    for(const {box} of stacks) {
      assert.ok(Math.abs(box.min.y-2.05)<1e-6, 'stack floats at '+box.min.y);
      assert.ok(box.max.y>3 && box.min.x>quayStart && box.max.x<tip, item.label);
      assert.ok(bodies.some(body=>body.box.min.x<box.min.x && body.box.max.x>box.max.x), 'unsupported stack '+item.label);
      assert.ok(box.max.z<.95 && box.min.z>-.95);
    }
    counts.set(item.label,stacks.length);
    if(stacks.length) {
      const last = Math.max(...bodies.map(b=>b.box.min.x));
      assert.ok(stacks.every(({box})=>box.max.x<=last+1e-6), item.label+' covers its value end');
    }
    patterns.push(stacks.map(({box})=>Math.round(box.min.x*10)).join());
  }
  for(const label of ['Model 0','Model 1']) assert.ok(counts.get(label)>=2, label+' has '+counts.get(label)+' stacks');
  assert.notEqual(patterns[0],patterns[1]);
  assert.ok(new Set(patterns.filter(Boolean)).size>=2);
});

test('stacks stay out of the sightline band of either neighbor price tag',t=>{
  const { rows, items, cleanup } = terminal(readings);
  t.after(()=>cleanup.forEach(fn=>fn()));
  const list = [...rows.keys()];
  list.forEach((row,i)=>{
    const stacks = pieces(row.children[0]).filter(p=>p.kind===surface.cargo && p.box.min.y>2);
    for(const neighbor of [items[i-1],items[i+1]]) {
      if(!neighbor) continue;
      const tag = valueEnd(neighbor.value)+6.03;
      for(const {box} of stacks) assert.ok(box.max.x<tag-4.71-3+.1+1e-6 || box.min.x>tag+4.71+3-.1-1e-6, items[i].label+' blocks '+neighbor.label);
    }
  });
});

test('the deck stands on an open trestle instead of a solid wall',t=>{
  const { rows, cleanup } = terminal(readings);
  t.after(()=>cleanup.forEach(fn=>fn()));
  for(const row of rows.keys()) {
    const list = pieces(row.children[0]);
    const deck = list[1].box;
    assert.equal(list[1].kind>=surface.pier,true);
    const below = list.filter(({box})=>box.min.y<deck.min.y && box.max.y>-.5 && box.max.x-box.min.x>=deck.max.x-deck.min.x && Math.abs(box.max.z+box.min.z)<1);
    assert.ok(below.length>=1);
    for(const {box} of below) assert.ok(box.max.z-box.min.z<=(deck.max.z-deck.min.z)/2, 'solid pier body '+(box.max.z-box.min.z));
  }
});

test('each berth decks only its working reach past the price and opens the slip beyond it to the water',t=>{
  const { rows, cleanup } = terminal(readings);
  t.after(()=>cleanup.forEach(fn=>fn()));
  const ends = [];
  for(const [row,item] of rows) {
    const list = pieces(row.children[0]);
    const deck = list[1].box;
    const price = row.children[2];
    const priceEnd = price.position.x+price.geometry.parameters.width*price.scale.x/2;
    const posts = list.filter(({box})=>Math.abs(box.max.x-box.min.x-.68)<1e-6 && Math.abs(box.max.y-box.min.y-.78)<1e-6)
      .map(({box})=>(box.min.x+box.max.x)/2);
    const columns = [...new Set(posts)].sort((a,b)=>a-b);
    const pitch = columns[1]-columns[0], last = columns.at(-1);
    assert.equal(deck.min.x,-36);
    assert.ok(priceEnd<=deck.max.x,item.label+' price '+priceEnd+' overhangs the deck end '+deck.max.x);
    assert.ok(last-pitch<priceEnd,item.label+' decks a whole bay past its price: post '+last+', price '+priceEnd);
    assert.ok(Math.abs(deck.max.x-last-(36-35))<1e-9,item.label+' deck end '+deck.max.x+' leaves the outer post '+last);
    for(const {box} of list) if(box.max.y>deck.min.y) assert.ok(box.max.x<=deck.max.x+1e-9,item.label+' fitting stands past the deck at '+box.max.x);
    if(deck.max.x<34.35) assert.ok(list.some(({box})=>box.min.x>deck.max.x && box.max.y<deck.min.y),item.label+' slip frame stops at the deck');
    ends.push(deck.max.x);
  }
  assert.equal(Math.max(...ends),36);
  assert.ok(Math.min(...ends)<=1);
});

test('a straddle carrier works every bar long enough for the transfer travel and stays inside the value',t=>{
  const { rows, items, frame, cleanup } = terminal([100,54.1,53.9,3.7,0,null,61,99,20]);
  t.after(()=>cleanup.forEach(fn=>fn()));
  for(const [row,item] of rows) {
    const mesh = row.children[0];
    const list = pieces(mesh);
    const carrier = list.filter(p=>p.kind===carried);
    const length = quayRun*(item.value ?? 0)/100;
    if(length<2*transferReach+1.8) {
      assert.equal(carrier.length,0,item.label);
      continue;
    }
    assert.ok(carrier.length>=8,item.label);
    const span = carrier.reduce((all,{box})=>all.union(box),new THREE.Box3());
    assert.ok(Math.abs((span.min.x+span.max.x)/2-(quayStart+length/2))<.31,item.label);
    assert.ok(span.min.x-transferReach>quayStart && span.max.x+transferReach<quayStart+length,item.label);
    assert.ok(span.max.y>3.6 && span.min.y>.5 && span.min.y<.7);
    assert.ok(list.filter(p=>p.kind===surface.cargo).every(({box})=>box.max.y<span.max.y),'carrier clears the stacks');
    const fixed = mesh.instanceMatrix.array.slice();
    for(const seconds of [1.7,15.25,124.5]) {
      frame(1,seconds);
      assert.deepEqual(mesh.instanceMatrix.array,fixed);
    }
    frame(.45);
    const early = pieces(mesh).filter(p=>p.kind===carried);
    assert.ok(early.every(({box})=>box.max.x-box.min.x<1e-9 && box.max.y-box.min.y<1e-9),'carrier waits for the bar');
    frame(1);
  }
});

test('taps through a moving carrier still pick the reading underneath',t=>{
  const { root, rows, cleanup } = terminal([100,80]);
  t.after(()=>cleanup.forEach(fn=>fn()));
  for(const [row,item] of rows) {
    const carrier = pieces(row.children[0]).filter(p=>p.kind===carried);
    assert.ok(carrier.length>=8,item.label);
    const top = carrier.reduce((all,{box})=>all.union(box),new THREE.Box3()).getCenter(new THREE.Vector3());
    for(const shift of [-transferReach,0,transferReach]) {
      const ray = new THREE.Raycaster(row.localToWorld(new THREE.Vector3(top.x+shift,40,0)),new THREE.Vector3(0,-1,0));
      const hit = ray.intersectObject(root,true)[0];
      assert.equal(hit?.object.parent,row);
      assert.notEqual(hit.instanceId,undefined);
      assert.notEqual(row.children[0].geometry.attributes.section.getX(hit.instanceId),carried);
      assert.equal(rows.get(hit.object.parent),item);
    }
  }
});

const seatStations = [[400,450],[330,440],[420,560]];

for(const count of [9,3,1]) test(`seated readers at the measured stations pick every ${count}-row price tag and model sign`,t=>{
  const chart = exhibit('beams');
  chart.items = chart.items.slice(0,count);
  const { frame, display, scene, stage } = foldedWorld(t,chart);
  const rows = scene.getObjectsByProperty('name','Mooring berth').map(n=>n.parent);
  assert.equal(rows.length,count);
  for(const opening of [125,133]) for(const [y,z] of seatStations) for(const yaw of (y===400 ? [0,28,-28] : [0])) {
    const a = yaw*Math.PI/180;
    const eye = { x: z*Math.sin(a), y, z: z*Math.cos(a) };
    frame(eye,0,opening,0,eye);
    rows.forEach((row,i)=>{
      for(const label of row.children.slice(1)) {
        const hit = stage.point(...display(label.getWorldPosition(new THREE.Vector3())));
        assert.equal(hit?.item.id,chart.items[i].id,[count,opening,y,z,yaw,i].join('/'));
      }
    });
  }
});

test('the water and the deck paint follow each berth\'s own deck reach for 1, 3 and 9 rows',t=>{
  for(const values of [readings,[8,61,23],[.001]]) {
    const { root, rows, cleanup } = terminal(values);
    t.after(()=>cleanup.forEach(fn=>fn()));
    const ocean = root.getObjectByName('Singapore Strait');
    const {reaches,pitch,edge} = ocean.material.uniforms;
    const water = ocean.material.fragmentShader;
    assert.equal(water.match(/deckSpan\(/g)?.length,5,'footprint, sun shadow, lamp glow and reflected lamps each read the row deck span');
    assert.doesNotMatch(water,/abs\(p\.x\)-36\.|-\.51\)-36\.|smoothstep\(35\.,36\./,'the water bakes a fixed pier end');
    const port = [...rows.keys()][0].children[0].material;
    assert.match(port.fragmentShader,/min\(p\.x\+36\.,reaches\[int\(kind-6\.\+\.5\)\]-p\.x\)/,'the deck end hatch reads the row deck reach');
    const rail = Number(/float rail = step\(([\d.]+),dims\.x\)/.exec(port.fragmentShader)[1]);
    const short = [];
    for(const [row,item] of rows) {
      const list = pieces(row.children[0]);
      const deck = list[1];
      const index = Math.round((row.position.z+edge.value)/pitch.value);
      assert.equal(reaches.value[index],deck.box.max.x,item.label+' water deck reach');
      assert.equal(port.uniforms.reaches.value[deck.kind-surface.pier],deck.box.max.x,item.label+' deck paint reach');
      for(const {kind,box} of list.filter(p=>p.kind===surface.guard)) {
        const width = box.max.x-box.min.x, along = box.min.x===deck.box.min.x;
        assert.equal(width>=rail,along,item.label+' guard '+width+' painted as '+(width>=rail?'rail':'fitting'));
      }
      if(deck.box.max.x<36) short.push(deck.box.max.x);
    }
    assert.ok(values.length===1 || short.length>0,'a short deck is traced');
  }
});
