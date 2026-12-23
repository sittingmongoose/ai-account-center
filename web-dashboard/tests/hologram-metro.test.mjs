import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { metro } from '../hologram/worlds/metro.js';

function district() {
  const root = new THREE.Group(), phase = { enabled: true };
  let tick, animate;
  metro({ root, phase, tick: fn => tick = fn, animate: fn => animate = fn });
  tick(0);
  animate(1);
  const [line] = root.children;
  const [bridge, ...stock] = line.children;
  const cars=stock.slice(0,-2);
  assert.equal(stock.at(-2).name,'West Hall platforms');
  assert.equal(stock.at(-1).name,'West Hall glazing');
  for (const mesh of line.children) {
    const finish = mesh.geometry.attributes.finish;
    let hasGlazingFinish = false;
    for (let i = 0; i < finish.count; i++) {
      if (finish.getW(i) === -2) { hasGlazingFinish = true; break; }
    }
    assert.equal(mesh.material.transparent, mesh.name === 'West Hall glazing');
    assert.equal(hasGlazingFinish, mesh.name === 'West Hall glazing');
  }
  return { line, bridge, cars, phase, tick, animate };
}

test('metro geometry stays in its district and mobile budget with HDR fittings', () => {
  const { line, bridge, cars } = district();
  assert.ok(line.children.length <= 10);
  let triangles = 0;
  for (const mesh of line.children) {
    assert.ok(mesh.userData.light);
    assert.ok(mesh.material.isShaderMaterial);
    assert.equal(mesh.material.uniforms.pose.value, mesh.matrix);
    const { index, attributes } = mesh.geometry;
    triangles += index.count / 3;
    assert.ok(index.array.every(i => i < attributes.position.count));
    const normal = new THREE.Vector3();
    for (let i = 0; i < attributes.normal.count; i++) {
      assert.ok(Math.abs(normal.fromBufferAttribute(attributes.normal,i).length()-1) < .001);
    }
  }
  assert.ok(triangles < 35000, String(triangles));
  const bounds = new THREE.Box3().setFromObject(bridge,true);
  assert.ok(bounds.min.x >= -43 && bounds.max.x <= -29);
  assert.ok(bounds.min.y >= 0 && bounds.max.y < 10);
  assert.ok(bounds.min.z >= -22 && bounds.max.z <= 22);
  const {position,finish}=bridge.geometry.attributes;
  const canopy=new THREE.Box3();
  for(let i=0;i<position.count;i++) {
    if(finish.getW(i)===-5) canopy.expandByPoint(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  assert.ok(canopy.min.x<-35.8 && canopy.max.x>-30.2);
  assert.ok(canopy.min.z<-19.7 && canopy.max.z>-14.3);
  assert.ok(canopy.max.y>9.92 && canopy.min.y<9.1);
  assert.equal(cars.length,5);
  assert.ok(cars.every(car => car.geometry.attributes.finish.array.some(v => v > 2)));
  assert.ok(cars[0].geometry.attributes.finish.array.some(v => v > 10));
  const ray = new THREE.Raycaster(new THREE.Vector3(-33,6,25),new THREE.Vector3(0,0,-1));
  assert.deepEqual(ray.intersectObject(line),[]);
});

test('the bogies follow the rails, clear the tunnel crown and leave the road unobstructed', () => {
  const { bridge, cars, tick } = district();
  const { position } = bridge.geometry.attributes;
  const rail = [];
  for (let i = 0; i < position.count; i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    if (i%4 === 0 && Math.abs(y-4.615) < .001 && position.getY(i+3) === y) {
      const a = new THREE.Vector3().fromBufferAttribute(position,i);
      const b = new THREE.Vector3().fromBufferAttribute(position,i+3);
      if (a.distanceTo(b) > .001) rail.push(new THREE.Line3(a,b));
    }
    if (y < 3) assert.ok(z < 8 || z > 14);
  }
  const axle = new THREE.Vector3(), point = new THREE.Vector3();
  let crossed = false, exited = false;
  for (let i = 0; i <= 270; i++) {
    tick(i/10);
    for (const car of cars) {
      if (!car.visible) continue;
      for (const z of [-1.51,1.51]) {
        axle.set(0,0,z).applyMatrix4(car.matrix);
        if (axle.x < -43 || axle.z < -20) continue;
        const nearest = Math.min(...rail.map(edge => edge.closestPointToPoint(axle,true,point).distanceTo(axle)));
        assert.ok(nearest > .46 && nearest < .5, String(nearest));
        if (axle.z > 8 && axle.z < 14) crossed = true;
        if (axle.x < -42 && Math.abs(axle.z-15) < .1) exited = true;
      }
      if (car.position.z > -11) continue;
      const vertices = car.geometry.attributes.position;
      for (let j = 0; j < vertices.count; j++) {
        point.fromBufferAttribute(vertices,j).applyMatrix4(car.matrix);
        if (point.z < -13.73) assert.ok(Math.hypot(point.x+33,Math.max(0,point.y-5.95)) < 2.15);
      }
    }
  }
  assert.ok(crossed && exited);
});

test('reveal and reduced motion restore the same fully lit train after live travel', () => {
  const { cars, phase, tick, animate, line } = district();
  const pose = () => cars.map(car => car.matrix.toArray());
  const start = pose();
  animate(0);
  assert.equal(line.visible,false);
  animate(1);
  assert.equal(line.visible,true);
  assert.equal(line.scale.y,1);
  tick(4);
  assert.notDeepEqual(pose(),start);
  assert.ok(cars[0].rotation.y < -.7);
  tick(41/2.6);
  assert.ok(cars.every(car => !car.visible));
  phase.enabled = false;
  tick(10);
  assert.deepEqual(pose(),start);
  assert.ok(cars.every(car => car.visible));
});

test('both rails continue through West Hall and cars only recycle inside the two dark tunnels', () => {
  const {line,cars,tick} = district();
  const deck = line.getObjectByName('West Hall platforms');
  line.updateMatrixWorld();
  const ray = new THREE.Raycaster(new THREE.Vector3(),new THREE.Vector3(0,-1,0));
  for (let j = 0; j < 256; j++) {
    for (const z of [14.46,15.54]) {
      ray.ray.origin.set(-43-(j+.5)/8,4.805,z);
      const hits = [];
      THREE.Mesh.prototype.raycast.call(deck,ray,hits);
      assert.ok(hits.some(hit=>Math.abs(hit.point.y-4.615)<.001),String(ray.ray.origin.x));
    }
  }
  const previous = cars.map(car=>car.position.clone());
  const visible = cars.map(car=>car.visible);
  const ends = [0,0], axle = new THREE.Vector3();
  for (let frame = 1; frame <= 120*54; frame++) {
    tick(frame/120);
    for (const [i,car] of cars.entries()) {
      if (visible[i] !== car.visible) {
        const point = car.visible ? car.position : previous[i];
        if (car.visible) assert.ok(point.z+2.51 < -20.31);
        else assert.ok(point.x+2.51 < -75.291);
        ends[+car.visible]++;
      }
      if (visible[i] && car.visible) assert.ok(previous[i].distanceTo(car.position)<=8.251/120);
      previous[i].copy(car.position);
      visible[i] = car.visible;
      if (car.visible && car.position.x < -44.51) {
        for (const z of [-1.51,1.51]) {
          axle.set(0,0,z).applyMatrix4(car.matrix);
          assert.ok(Math.abs(axle.z-15)<1e-5 && Math.abs(axle.y-4.615)<1e-5);
        }
      }
    }
  }
  assert.deepEqual(ends,[10,10]);
});

test('the train brakes into the station, opens all doors on the platform and closes them before departure', () => {
  const {cars,tick,phase} = district();
  const signal = cars[0].material.uniforms.dispatch.value;
  const positions = t => {
    tick(t);
    return cars.map(car=>car.position.x);
  };
  const stopped = positions(7.8);
  assert.equal(signal.x,0);
  assert.equal(signal.y,0);
  assert.ok(stopped.every(x=>x < -45.4 && x > -66.4));
  for (const car of cars) {
    const finish = car.geometry.attributes.finish;
    assert.ok(finish.array.some((f,i)=>i%4===3 && f === -10));
    assert.ok(finish.array.some((f,i)=>i%4===3 && f === -20));
    assert.equal(car.material.uniforms.dispatch.value,signal);
  }
  assert.deepEqual(positions(8.9),stopped);
  assert.equal(signal.x,1);
  assert.deepEqual(positions(10.4),stopped);
  assert.equal(signal.x,0);
  assert.equal(signal.y,1);
  assert.ok(positions(11).every((x,i)=>x<stopped[i]));
  phase.enabled=false;
  tick(8.9);
  assert.equal(signal.x,0);
  assert.equal(signal.y,0);
});
test('West Hall doors uncover a recessed vestibule in every carriage on both platforms', () => {
  const {cars,tick}=district();
  for(const t of [7.8,8.9,10.4]){
    tick(t);
    for(const car of [cars[0],cars[1]]){
      const geometry=car.geometry.clone();
      const slide=car.material.uniforms.dispatch.value.x;
      const {position,finish}=geometry.attributes;
      for(let i=0;i<position.count;i++){
        const tag=finish.getW(i);
        if(tag<=-10){
          position.setZ(i,position.getZ(i)+(tag<=-20?.301:-.301)*slide);
          position.setX(i,position.getX(i)+Math.sign(position.getX(i))*.049*slide);
        }
      }
      const coach=new THREE.Mesh(geometry,car.material);
      for(const side of [-1,1]) for(const z of [-1.01,1]) for(const offset of [-.12,.02,.12]){
        for(const y of [.68,.98,1.52,1.96]){
          const ray=new THREE.Raycaster(new THREE.Vector3(2*side,y,z+offset),new THREE.Vector3(-side,0,0));
          const [hit]=ray.intersectObject(coach);
          assert.ok(hit);
          const depth=side*hit.point.x;
          assert.ok(t===8.9 ? depth>.23 && depth<.5 : depth>.99, [t,side,z,offset,y,depth].join('/'));
        }
      }
      geometry.dispose();
    }
  }
});
test('West Hall tags survive perspective-correct interpolation and stay one class apart', () => {
  const { line } = district();
  const tags = new Set();
  for (const mesh of line.children) {
    assert.doesNotMatch(mesh.material.fragmentShader, /\b(coat|paint)\.a\s*==/);
    const { finish } = mesh.geometry.attributes;
    for (let i = 0; i < finish.count; i++) {
      const tag = finish.getW(i);
      if (tag < 0 && tag > -5.5) tags.add(tag);
    }
  }
  const sorted = [...tags].sort((a, b) => a - b);
  for (let i = 1; i < sorted.length; i++) assert.ok(sorted[i] - sorted[i - 1] >= .5, sorted.join());
  const f = Math.fround;
  let drifted = 0, worst = 0;
  for (let k = 1; k < 400; k++) {
    const w = [f(1 + k * .731 % 9), f(1.3 + k * .377 % 11), f(.9 + k * .913 % 7)];
    const l = [f(k * .618 % 1), f(k * .414 % 1)];
    const b = [l[0], f(1 - l[0]) * l[1], f(f(1 - l[0]) * f(1 - l[1]))].map(f);
    let num = 0, den = 0;
    for (let i = 0; i < 3; i++) {
      const weight = f(b[i] / w[i]);
      num = f(num + f(-2 * weight));
      den = f(den + weight);
    }
    const value = f(num * f(1 / den));
    if (value !== -2) drifted++;
    worst = Math.max(worst, Math.abs(value + 2));
  }
  assert.ok(drifted > 0);
  assert.ok(worst < 1e-5);
});

test('West Hall terminal facade covers only the terminal walls and adds no geometry', () => {
  const { line } = district();
  const platforms = line.children.find(mesh => mesh.name === 'West Hall platforms');
  const { position, finish } = platforms.geometry.attributes;
  const facade = new THREE.Box3(), point = new THREE.Vector3();
  let count = 0;
  for (let i = 0; i < finish.count; i++) {
    if (finish.getW(i) !== -4.5) continue;
    facade.expandByPoint(point.fromBufferAttribute(position, i));
    count++;
  }
  assert.ok(count > 0);
  assert.ok(facade.min.x > -75.3 && facade.max.x < -68.6, `${facade.min.x} ${facade.max.x}`);
  assert.ok(facade.min.z > 11.7 && facade.max.z < 18.3, `${facade.min.z} ${facade.max.z}`);
  assert.ok(facade.min.y > 3.7 && facade.max.y < 9.4, `${facade.min.y} ${facade.max.y}`);
});
