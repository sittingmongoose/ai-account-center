import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { avenue } from '../hologram/worlds/boulevard-art.js';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { reflections } from '../hologram/worlds/mirror.js';

function scene() {
  const root = new THREE.Group(), time = { value:0 };
  const phase = {time,closeup:0};
  const details = [];
  let tick, animate;
  const street = boulevard({
    root, phase, tick:fn => tick = fn, animate:fn => animate = fn, detail:fn => details.push(fn),
  });
  function view(amount,quality=1,pixels=1600) {
    phase.closeup = amount;
    for (const fn of details) fn(quality,pixels);
  }
  return { ...street, root, time, animate, view, frame(t) { time.value = t; tick(t); } };
}

function submitted(root,layer) {
  let triangles = 0;
  const draws = [];
  root.traverse(mesh => {
    if (!mesh.isMesh || !mesh.layers.isEnabled(layer) || !mesh.material.visible) return;
    for (let node=mesh; node; node=node.parent) if (!node.visible) return;
    const { index, attributes, drawRange, instanceCount } = mesh.geometry;
    const count = Math.min((index?.count ?? attributes.position.count)-drawRange.start,drawRange.count);
    const instances = mesh.isInstancedMesh ? mesh.count : instanceCount ?? 1;
    const faces = count/3*instances;
    assert.ok(Number.isInteger(faces) && faces>0);
    assert.ok(mesh.material.forceSinglePass);
    triangles += faces;
    draws.push(mesh);
  });
  return { triangles, draws, fleet:draws.filter(mesh => mesh.isInstancedMesh) };
}

test('Four lanes clear the intersection and hide every wrap across a full traffic cycle', () => {
  const { cars, frame } = scene();
  const initial = structuredClone(cars);
  const previous = structuredClone(cars);
  const wraps = new Set(), passes = new Set();
  for (let step = 1; step <= 24*60; step++) {
    frame(step/60);
    for (const [i,a] of cars.entries()) {
      const last = previous[i];
      assert.ok(a.dx ? [9.6,12.4].includes(a.z) : [30.1,32.9].includes(a.x));
      if (Math.abs(a.x-31.5)<2 && Math.abs(a.z-11)<2 && a.fade === 1) passes.add(i);
      const delta = a.dx*(a.x-last.x)+a.dz*(a.z-last.z);
      if (delta < 0) {
        wraps.add(i);
        assert.equal(last.fade+a.fade,0);
      } else assert.ok(delta > 0 && delta < .09);
      Object.assign(last,a);
      for (let j = 0; j < i; j++) {
        const b = cars[j];
        const alongX = Math.abs(a.dx)+Math.abs(b.dx);
        assert.ok(Math.abs(a.x-b.x) > 1.8+alongX*1.05 || Math.abs(a.z-b.z) > 3.9-alongX*1.05);
      }
    }
  }
  assert.equal(cars.length,12);
  assert.equal(passes.size,cars.length);
  assert.equal(wraps.size,cars.length);
  assert.deepEqual(cars,initial);
});

test('All street geometry is grounded, batched, excluded from picking and inside the mobile budget', () => {
  const { root, cars, lamps, animate } = scene();
  assert.ok(lamps.length >= 12);
  for (const lamp of lamps) {
    assert.ok(lamp.y > 4);
    if (lamp.z >= 7 && lamp.z <= 15) {
      for (const x of [-12,26,31.5]) assert.ok(Math.abs(lamp.x-x)>2);
    }
  }
  assert.ok(root.children.length > 0 && root.children.length < 15);
  for (const mesh of root.children) {
    const { index, attributes:{position,part,pigment} } = mesh.geometry;
    assert.equal(mesh.userData.light,true);
    assert.equal(mesh.material.forceSinglePass,true);
    assert.equal(mesh.material.depthWrite,!mesh.material.transparent);
    const hits = [];
    mesh.raycast({},hits);
    assert.deepEqual(hits,[]);
    assert.ok(position.array.every(Number.isFinite));
    assert.ok(index.array.every(i => i < position.count));
    if (mesh.isInstancedMesh) {
      assert.equal(mesh.count,cars.length);
      assert.equal(mesh.geometry.attributes.enamel.count,cars.length);
      const matrix=new THREE.Matrix4();
      const point=new THREE.Vector3();
      for (let i=0; i<mesh.count; i++) {
        mesh.getMatrixAt(i,matrix);
        assert.equal(mesh.geometry.attributes.drive.getX(i),i+1);
        let floor=Infinity;
        for(let k=0;k<position.count;k++) floor=Math.min(floor,point.fromBufferAttribute(position,k).applyMatrix4(matrix).y);
        assert.ok(floor>=0 && floor<.026);
      }
      assert.ok(mesh.geometry.attributes.finish.array.some((x,i)=>i%3===0 && x===5));
      continue;
    }
    const minimum = Array(mesh.material.transparent ? cars.length+1 : 1).fill(Infinity);
    for (let i = 0; i < position.count; i++) {
      const id = part.getX(i);
      minimum[id] = Math.min(minimum[id],position.getY(i));
    }
    assert.ok(minimum.every(y => y >= 0 && y < .026));
    if (!mesh.material.transparent) assert.ok(pigment.array.some(c => c > 4));
  }
  const main = submitted(root,0), mirror = submitted(root,reflections);
  assert.equal(main.fleet.length,1);
  assert.equal(mirror.fleet.length,1);
  assert.equal(mirror.fleet[0],main.fleet[0]);
  assert.ok(main.triangles <= 40000);
  assert.ok(mirror.triangles <= 19000);
  assert.ok(main.triangles + mirror.triangles <= 40000);
  animate(0);
  assert.ok(root.children.every(mesh => !mesh.visible));
  animate(1);
  assert.ok(root.children.every(mesh => mesh.visible && mesh.scale.y === 1));
});

test('The same stage time reproduces traffic, light and spray positions in every batch', () => {
  const { root, frame, time, cars } = scene();
  const uniforms = root.children[0].material.uniforms;
  for (const mesh of root.children) {
    assert.equal(mesh.material.uniforms.clock,time);
    assert.equal(mesh.material.uniforms.traffic.value,uniforms.traffic.value);
  }
  function positions(t) {
    frame(t);
    const values = uniforms.traffic.value.slice(1).map(v => v.toArray());
    assert.deepEqual(values,cars.map(c => [c.x,c.z,c.fade]));
    return values;
  }
  const frozen = positions(7.5);
  assert.deepEqual(positions(7.5),frozen);
  assert.notDeepEqual(positions(8),frozen);
  assert.deepEqual(positions(7.5),frozen);
});

test('Inspection switches all twelve cars to the full sculpture while the mirror stays on distant geometry', () => {
  const {root,view,animate,frame,cars} = scene();
  const full = root.getObjectByName('Grand touring cars');
  const proxy = root.getObjectByName('Distant traffic');
  const street = root.getObjectByName('Boulevard');
  const distant = root.getObjectByName('Distant boulevard');
  const mist = root.getObjectByName('Boulevard mist');
  const shade = root.getObjectByName('Boulevard shadows');
  const instances = proxy.geometry.index.count/3*proxy.count;
  const complete = full.geometry.index.count/3*full.count;
  assert.ok(instances>0 && instances<105000);
  assert.ok(complete>instances && complete<190000);
  assert.equal(full.geometry.name,'Fastback');
  assert.ok(full.geometry.index.count > full.geometry.userData.farCount);
  assert.equal(full.material,proxy.material);
  assert.deepEqual(full.instanceMatrix.array,proxy.instanceMatrix.array);
  for (const key of ['drive','enamel']) {
    assert.deepEqual(full.geometry.attributes[key].array,proxy.geometry.attributes[key].array);
  }
  for (const [i,car] of cars.entries()) assert.equal(proxy.geometry.attributes.drive.getY(i),car.dx ? 5 : 3.5);
  for (const mesh of root.children) if (!mesh.material.transparent) mesh.layers.enable(reflections);
  frame(7.5);
  const snapshot = structuredClone(cars);
  const mirrorCost = distant.geometry.index.count/3+instances;
  const effects = (mist.geometry.index.count+shade.geometry.index.count)/3;
  for (const [amount,quality,pixels] of [[0,.65,390],[0,1,1600],[.25,1,1600],[.26,1,1600],
    [1,1,1600],[1,.65,390],[.5,.65,390],[.25,.65,390],[0,1,1600]]) {
    view(amount,quality,pixels);
    const near = amount>.25;
    const main = submitted(root,0), mirror = submitted(root,reflections);
    assert.equal(main.draws.length,4);
    assert.equal(main.fleet.length,1);
    assert.equal(main.fleet[0],near ? full : proxy);
    assert.ok(main.draws.includes(near ? street : distant));
    assert.ok(main.draws.includes(mist) && main.draws.includes(shade));
    assert.equal(mirror.draws.length,2);
    assert.equal(mirror.fleet[0],proxy);
    assert.ok(mirror.draws.includes(distant));
    assert.equal(mirror.triangles,mirrorCost);
    assert.ok(mirror.triangles <= 19000);
    assert.equal(main.triangles,effects+(near ? street.geometry.index.count/3+complete : mirrorCost));
    if (near) {
      assert.equal(full.geometry.drawRange.count,full.geometry.index.count);
      assert.ok(main.triangles <= 220000);
    } else assert.ok(main.triangles+mirror.triangles <= 40000);
    assert.deepEqual(cars,snapshot);
    animate(0);
    for (const layer of [0,reflections]) assert.equal(submitted(root,layer).triangles,0);
    animate(1);
  }
});

test('The distance model keeps the silhouette, glazing, lamps, and four spinning wheels of the fastback', () => {
  const {root} = scene();
  const traffic = root.getObjectByName('Distant traffic');
  const proxy = traffic.geometry;
  const full = root.getObjectByName('Grand touring cars').geometry;
  const {position,normal,finish,paint} = proxy.attributes;
  for (const model of [proxy,full]) model.computeBoundingBox();
  for (const bound of ['min','max']) assert.ok(proxy.boundingBox[bound].distanceTo(full.boundingBox[bound])<.02);
  const wheels = new Set(), lamps = new Set(), materials = new Set();
  for (const i of proxy.index.array) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    const kind = finish.getX(i), axle = finish.getY(i);
    materials.add(kind);
    assert.ok(Math.abs(new THREE.Vector3().fromBufferAttribute(normal,i).length()-1)<.0001);
    if (kind === 5) {
      assert.ok(Math.abs(x)>2 && y>.55 && y<.85);
      if (x<0) assert.ok(paint.getX(i)>.95 && paint.getY(i)<.15);
      if (Math.abs(z)>.2 && (x<0 || paint.getZ(i)>.95)) lamps.add([Math.sign(x),Math.sign(z)].join());
    }
    if (axle) {
      const radius = Math.hypot(x-(axle===1 ? 1.435 : -1.415),y-.346);
      assert.ok(radius<.347 && Math.abs(z)>.65);
      if (kind===1 && radius>.25) wheels.add([axle,Math.sign(z)].join());
    }
  }
  for (const kind of [1,2,3,4,5,8,10]) assert.ok(materials.has(kind));
  assert.equal(wheels.size,4);
  assert.equal(lamps.size,4);
  const body = new THREE.Mesh(proxy,traffic.material);
  function visibleFinish(origin,direction) {
    const ray = new THREE.Raycaster(new THREE.Vector3(...origin),new THREE.Vector3(...direction));
    const [hit] = ray.intersectObject(body);
    return finish.getX(hit.face.a);
  }
  for (const s of [-1,1]) {
    assert.equal(visibleFinish([4,.63,s*.56],[-1,0,0]),5);
    assert.equal(visibleFinish([-4,.78,s*.56],[1,0,0]),5);
    assert.equal(visibleFinish([2.12,.668,s*3],[0,0,-s]),5);
    assert.equal(visibleFinish([-2.11,.8,s*3],[0,0,-s]),5);
    for (const x of [1.435,-1.415]) {
      for (let i=0; i<5; i++) {
        const angle = i*Math.PI*.4+.14;
        const spoke = [x+.17*Math.sin(angle),.346+.17*Math.cos(angle),s*3];
        assert.equal(visibleFinish(spoke,[0,0,-s]),1);
      }
    }
  }
});

test('Native boulevard preserves both traffic models, live spray, street lights and instanced foliage',t => {
  t.after(() => scenerySource(undefined));
  function build() {
    const street = scene();
    avenue({root:street.root,phase:{time:street.time},animate() {}});
    return street;
  }
  const {directory,bytes,result} = bakeScenery(build);
  installScenery(directory,(start,size) => new Uint8Array(bytes.subarray(start,start+size)));
  const loaded = build();
  assert.deepEqual(loaded.lamps,result.lamps);
  assert.equal(loaded.root.children.length,result.root.children.length);
  for (const [i,mesh] of loaded.root.children.entries()) {
    const live = result.root.children[i];
    const shape = mesh.geometry;
    assert.equal(mesh.name,live.name);
    assert.deepEqual(shape.index.array,live.geometry.index.array);
    assert.deepEqual(Object.keys(shape.attributes),Object.keys(live.geometry.attributes));
    for (const [key,attr] of Object.entries(shape.attributes)) {
      const source = live.geometry.attributes[key];
      assert.deepEqual(attr.array,source.array);
      assert.equal(attr.isInstancedBufferAttribute,source.isInstancedBufferAttribute);
      assert.equal(attr.normalized,source.normalized);
    }
    if (mesh.isInstancedMesh) {
      assert.deepEqual(mesh.instanceMatrix.array,live.instanceMatrix.array);
      const sphere = mesh.boundingSphere.clone();
      mesh.computeBoundingSphere();
      assert.deepEqual(mesh.boundingSphere,sphere);
    } else if (shape.isInstancedBufferGeometry) {
      assert.equal(shape.instanceCount,live.geometry.instanceCount);
      assert.deepEqual(mesh.material.uniforms.leaves.value.image.data,live.material.uniforms.leaves.value.image.data);
    } else assert.ok(shape.boundingBox && shape.boundingSphere);
  }
  for (const [time,detail] of [[0,0],[7.5,.25],[8,1],[24,0]]) {
    for (const street of [result,loaded]) {
      street.frame(time);
      street.view(detail);
    }
    assert.deepEqual(loaded.cars,result.cars);
    assert.deepEqual(loaded.uniforms.traffic.value,result.uniforms.traffic.value);
    assert.deepEqual(loaded.root.children.map(mesh => mesh.layers.mask),result.root.children.map(mesh => mesh.layers.mask));
  }
});

test('Projector glare starts on the white lens of every near and distant car and stays clear of the body', () => {
  const {root,cars} = scene();
  const {part,position,pigment}=root.getObjectByName('Boulevard mist').geometry.attributes;
  for(const name of ['Grand touring cars','Distant traffic']){
    const fleet=root.getObjectByName(name);
    const body=new THREE.Mesh(fleet.geometry,new THREE.MeshBasicMaterial({side:THREE.DoubleSide}));
    let checked=0;
    for(let i=0;i<part.count;i+=4){
      if(part.getY(i)!==5 || !part.getX(i) || pigment.getZ(i)<1) continue;
      const index=part.getX(i)-1;
      const {dx,dz}=cars[index];
      fleet.getMatrixAt(index,body.matrix);
      body.matrixWorld.copy(body.matrix);
      const source=new THREE.Vector3().fromBufferAttribute(position,i);
      const ray=new THREE.Raycaster(source,new THREE.Vector3(-dx,0,-dz));
      const [hit]=ray.intersectObject(body);
      assert.ok(hit && hit.distance<(name==='Grand touring cars'?.012:.05));
      const {finish,paint}=fleet.geometry.attributes;
      assert.equal(finish.getX(hit.face.a),5);
      assert.ok(paint.getZ(hit.face.a)>.95);
      checked++;
    }
    assert.equal(checked,cars.length*2);
    body.material.dispose();
  }
});
