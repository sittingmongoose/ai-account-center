import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, Group, Raycaster, Vector3 } from 'three';
import { volcanoPlume } from '../hologram/worlds/volcano-plume.js';

function scene() {
  const root = new Group();
  const light = {
    seconds:{value:0}, reveal:{value:1}, flare:{value:0}, flash:{value:0},
    eye:{value:new Vector3(0,22,75)},
  };
  const releases = [];
  volcanoPlume({root,release:fn=>releases.push(fn)},light);
  root.updateMatrixWorld();
  return {root,light,release:()=>releases.forEach(fn=>fn())};
}

function occupied(mesh) {
  const {shape,low} = mesh.material.uniforms;
  const {width,height,data} = shape.value.image;
  const points = [];
  for (let i=0;i<data.length;i++) {
    if (data[i]<128) continue;
    const p = new Vector3(i%width,Math.floor(i/width)%height,Math.floor(i/(width*height)));
    points.push(p.addScalar(.5).add(low.value).applyMatrix4(mesh.matrixWorld));
  }
  return points;
}

test('Ash rises behind the vent, with a high cap and a deep bank behind the lightning',()=>{
  const {root} = scene();
  const ash = occupied(root.children[0]);
  const stem = ash.filter(p=>p.y<46);
  assert.ok(stem.length>80);
  assert.ok(stem.every(p=>p.z<-89 && Math.abs(p.x+20)<4.4));
  const top = new Box3().setFromPoints(ash.filter(p=>p.y>63));
  assert.ok(top.max.y>=83 && top.max.y<=86);
  assert.ok(top.min.x<-22 && top.max.x>36);
  assert.ok(top.max.z-top.min.z>20);
  assert.ok(ash.filter(p=>Math.abs(p.x-18)<2 && Math.abs(p.y-57)<2 && p.z<-100).length>100);
});

test('Both steam banks touch the sea and spread downwind in three dimensions',()=>{
  const {root} = scene();
  for (const [index,x,z] of [[1,8,-27],[2,-40,-37]]) {
    const steam = occupied(root.children[index]);
    const box = new Box3().setFromPoints(steam);
    assert.ok(box.min.y>=0 && box.min.y<.12);
    assert.ok(box.max.y>6 && box.max.y<9);
    assert.ok(box.max.z-box.min.z>3);
    assert.ok(steam.some(p=>p.distanceTo(new Vector3(x,0,z))<.25));
    assert.ok(steam.filter(p=>p.y>5).every(p=>p.x>x+1));
    assert.ok(box.max.x>x+9);
  }
});

test('Three bounded draws share the scene clock, cannot intercept picks and release each texture once',()=>{
  const {root,light,release} = scene();
  assert.equal(root.children.length,3);
  const textures = new Map();
  for (const mesh of root.children) {
    const {uniforms,defines,transparent,depthWrite} = mesh.material;
    for (const [name,value] of Object.entries(light)) assert.equal(uniforms[name],value);
    assert.ok(mesh.userData.light && transparent && !depthWrite);
    assert.ok(defines.STEPS>0 && defines.STEPS<=24);
    assert.equal(mesh.geometry.index.count,36);
    const direction = new Box3().setFromObject(mesh).getCenter(new Vector3()).sub(light.eye.value).normalize();
    assert.deepEqual(new Raycaster(light.eye.value,direction).intersectObject(mesh),[]);
    for (const texture of [uniforms.field.value,uniforms.shape.value]) {
      if (textures.has(texture)) continue;
      assert.ok(texture.isData3DTexture);
      textures.set(texture,0);
      texture.addEventListener('dispose',()=>textures.set(texture,textures.get(texture)+1));
    }
  }
  assert.equal(textures.size,3);
  assert.ok([...textures.keys()].reduce((n,t)=>n+t.image.data.byteLength,0)<1024*1024);
  release();
  assert.deepEqual([...textures.values()],[1,1,1]);
});

test('The density tapers to empty space at every boundary except the source plane',()=>{
  const {root} = scene();
  for (const mesh of root.children.slice(0,2)) {
    const {width,height,depth,data} = mesh.material.uniforms.shape.value.image;
    let edge = 0;
    for (let i=0;i<data.length;i++) {
      const x = i%width, y = Math.floor(i/width)%height, z = Math.floor(i/(width*height));
      if (!x || !z || x===width-1 || y===height-1 || z===depth-1) edge = Math.max(edge,data[i]);
    }
    assert.equal(edge,0);
  }
});
