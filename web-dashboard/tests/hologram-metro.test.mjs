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
  const [bridge, ...cars] = line.children;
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
  assert.ok(triangles < 35000);
  const bounds = new THREE.Box3().setFromObject(bridge,true);
  assert.ok(bounds.min.x >= -43 && bounds.max.x <= -29);
  assert.ok(bounds.min.y >= 0 && bounds.max.y < 10);
  assert.ok(bounds.min.z >= -22 && bounds.max.z <= 22);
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
