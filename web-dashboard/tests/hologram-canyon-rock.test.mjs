import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { butte } from '../hologram/worlds/canyon-rock.js';
import { shadowUniforms } from '../hologram/worlds/canyon-rock-shadow.js';

function range(t, cuts, textures, start=0) {
  const root = new THREE.Group(), grain = new THREE.Texture();
  const frames = [], cleanup = [], targets = new Map();
  const kit = {
    root, style:'cinematic', textures,
    pick:(mesh,resolve)=>targets.set(mesh,resolve),
    release:fn=>cleanup.push(fn), animate:fn=>frames.push(fn),
  };
  const columns = Array.from({length:9},(_,i)=>{
    const seed = 1.78+(i+start)*3.71;
    const layers = cuts.map((top,j)=>({
      base:cuts[j-1] ?? 0, top, color:new THREE.Color(['#259de8','#efe872','#9a2845'][j]),
      mineral:j, selected:j===1, item:{i,j},
    }));
    const mesh = butte(kit,{height:cuts.at(-1),radius:3.68,seed,x:(i-4)*8,z:-1.84+1.49*Math.sin(seed),layers},grain);
    return {mesh,layers,resolve:targets.get(mesh)};
  });
  root.updateMatrixWorld(true);
  t.after(()=>{
    for (const mesh of root.children) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
    grain.dispose();
    for (const release of cleanup.splice(0)) release();
  });
  return {columns,frame:t=>frames.forEach(fn=>fn(t)),cleanup,kit,grain};
}

function section(geometry, y) {
  const {position} = geometry.attributes, indices = geometry.index.array;
  const xs=[], zs=[];
  for (let i=0;i<indices.length;i+=3) {
    for (let j=0;j<3;j++) {
      const a=indices[i+j], b=indices[i+(j+1)%3];
      const f=(y-position.getY(a))/(position.getY(b)-position.getY(a));
      if (!(f>=0 && f<=1)) continue;
      xs.push(position.getX(a)*(1-f)+position.getX(b)*f);
      zs.push(position.getZ(a)*(1-f)+position.getZ(b)*f);
    }
  }
  const left=Math.min(...xs),right=Math.max(...xs);
  return {width:right-left,depth:Math.max(...zs)-Math.min(...zs),center:(left+right)/2};
}

test('nine equally tall monuments have different silhouettes, offset crests and supported cap rocks',t=>{
  const {columns}=range(t,[.0035,.007,35]);
  const silhouettes = new Set(), crests = [];
  let triangles=0, overhangs=0;
  for (const {mesh} of columns) {
    const geometry=mesh.geometry;
    triangles+=geometry.index.count/3;
    geometry.computeBoundingBox();
    const {min,max}=geometry.boundingBox;
    assert.ok(min.x>=-3.68 && max.x<=3.68 && min.z>=-6.2 && max.z<=6.2);
    assert.equal(min.y,0);
    assert.equal(max.y,35);
    const profile=[5.1,16.1,23.1,29.1,33.1].map(y=>section(geometry,y));
    const crest=profile.at(-1);
    silhouettes.add(profile.map(p=>Math.round(p.width*2)).join('/'));
    crests.push(crest);
    assert.ok(profile[0].width>crest.width);
    if (crest.width>1.45*profile[3].width) overhangs++;
  }
  assert.equal(silhouettes.size,9);
  assert.ok(overhangs>=3);
  for (const [field,spread] of [['width',2],['depth',3],['center',1.2]]) {
    const values=crests.map(c=>c[field]);
    assert.ok(Math.max(...values)-Math.min(...values)>spread,field);
  }
  assert.ok(triangles<=29000,String(triangles));
});

test('fractured faces, outlying fins and scree carry the same cut, selection, color and pick as their bed',t=>{
  const ray = new THREE.Raycaster(new THREE.Vector3(),new THREE.Vector3(0,0,-1));
  for (const start of [0,9]) {
    const {columns}=range(t,[.14,23.25,35],undefined,start);
    let outerHits=0;
    for (const {mesh,layers,resolve} of columns) {
      const {position,stone,tint}=mesh.geometry.attributes;
      const indices=mesh.geometry.index.array;
      for (let i=0;i<indices.length;i+=3) {
        const j=stone.getX(indices[i]), layer=layers[j];
        for (let k=i;k<i+3;k++) {
          const v=indices[k];
          assert.equal(stone.getX(v),j);
          assert.equal(stone.getY(v),layer.mineral);
          assert.equal(stone.getZ(v),+layer.selected);
          assert.ok(position.getY(v)>=Math.fround(layer.base) && position.getY(v)<=Math.fround(layer.top));
          assert.equal(tint.getX(v),Math.fround(layer.color.r));
          assert.equal(tint.getY(v),Math.fround(layer.color.g));
          assert.equal(tint.getZ(v),Math.fround(layer.color.b));
        }
      }
      for (const layer of layers) {
        for (const x of [-3,-2.4,0,2.4,3]) {
          ray.ray.origin.set(mesh.position.x+x,(layer.base+layer.top)/2,40);
          const hit=ray.intersectObject(mesh)[0];
          if (x===0) assert.ok(hit);
          if (!hit) continue;
          assert.equal(resolve(hit),layer.item);
          if (x && layer.selected) outerHits++;
        }
      }
    }
    assert.ok(outerHits>6);
  }
});

test('the grain fallback repeats the same fractures and shadows without a texture library',t=>{
  const first=range(t,[16,28,35]), second=range(t,[16,28,35]);
  for (const [i,{mesh}] of first.columns.entries()) {
    const {uniforms}=mesh.material;
    assert.equal(uniforms.grain.value,first.grain);
    assert.equal(uniforms.sandstone.value,null);
    assert.equal(uniforms.sandstoneRelief.value,null);
    const other=second.columns[i].mesh.geometry;
    assert.deepEqual(mesh.geometry.index.array,other.index.array);
    assert.deepEqual(mesh.geometry.attributes.position.array,other.attributes.position.array);
  }
  const a=shadowUniforms(first.kit).depths.value, b=shadowUniforms(second.kit).depths.value;
  assert.notEqual(a,b);
  assert.deepEqual(a.image.data,b.image.data);
});

test('one sun depth map captures the first rock along each light ray and releases independently of borrowed maps',t=>{
  const maps=new Map([['sandstone',new THREE.Texture()],['sandstone-relief',new THREE.Texture()]]);
  t.after(()=>{ for (const map of maps.values()) map.dispose(); });
  const {columns,frame,cleanup,kit}=range(t,[29,31,35],{acquire:name=>maps.get(name)});
  const uniforms=columns[0].mesh.material.uniforms;
  const depths=uniforms.depths.value;
  assert.equal(shadowUniforms(kit).depths.value,depths);
  const {data,width,height}=depths.image;
  const meshes=columns.map(column=>column.mesh);
  for (const {material} of meshes) {
    assert.equal(material.uniforms.depths.value,depths);
    assert.equal(material.uniforms.sandstone.value,maps.get('sandstone'));
    assert.equal(material.uniforms.sandstoneRelief.value,maps.get('sandstone-relief'));
  }
  frame(0);
  assert.equal(uniforms.reveal.value,0);
  frame(1);
  assert.equal(uniforms.reveal.value,1);
  const sun = new THREE.Vector3(-.86,.46,-.55);
  const ray = new THREE.Raycaster(new THREE.Vector3(),sun.clone().normalize().negate());
  const lit = new Set();
  for (let row=12;row<height;row+=57) {
    for (let col=17;col<width;col+=43) {
      const k=(row*width+col)*2;
      const depth=(256*data[k]+data[k+1])/512-64;
      const lateral=((col+.5)/width-.5)*56/(.86**2+.55**2);
      ray.ray.origin.set(-.55*lateral,(row+.5)/height*74-20,.86*lateral).addScaledVector(sun,64);
      const hit=ray.intersectObjects(meshes)[0];
      if (!hit) {
        assert.equal(depth,-64);
        continue;
      }
      lit.add(hit.object);
      assert.ok(Math.abs(depth+.86*hit.point.x+.55*hit.point.z)<.005);
    }
  }
  assert.equal(lit.size,9);
  let released=0, borrowed=0;
  depths.addEventListener('dispose',()=>released++);
  for (const map of maps.values()) map.addEventListener('dispose',()=>borrowed++);
  for (const release of cleanup.splice(0)) release();
  assert.equal(released,1);
  assert.equal(borrowed,0);
  assert.equal(shadowUniforms(kit),undefined);
});

test('every shared edge closes through a thin bed and an overage above the nominal scale',t=>{
  const {columns}=range(t,[17.5,17.5035,43.75]);
  for (const {mesh,resolve,layers} of columns) {
    assert.equal(new THREE.Box3().setFromObject(mesh).max.y,43.75);
    const ray = new THREE.Raycaster(new THREE.Vector3(mesh.position.x,40,40),new THREE.Vector3(0,0,-1));
    assert.equal(resolve(ray.intersectObject(mesh)[0]),layers[2].item);
    const {position}=mesh.geometry.attributes;
    const ids = new Map();
    const vertex = Array.from({length:position.count},(_,i)=>{
      const key = [position.getX(i),position.getY(i),position.getZ(i)].join(',');
      if (!ids.has(key)) ids.set(key,ids.size);
      return ids.get(key);
    });
    const edges = new Set();
    const indices = mesh.geometry.index.array;
    for (let i=0;i<indices.length;i+=3) {
      for (let j=0;j<3;j++) {
        const a=vertex[indices[i+j]],b=vertex[indices[i+(j+1)%3]];
        assert.notEqual(a,b);
        const key = a*ids.size+b;
        assert.ok(!edges.has(key));
        edges.add(key);
      }
    }
    for (const key of edges) assert.ok(edges.has((key%ids.size)*ids.size+Math.floor(key/ids.size)));
  }
});
