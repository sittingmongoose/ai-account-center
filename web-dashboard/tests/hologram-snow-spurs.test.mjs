import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { snowfield } from '../hologram/worlds/snow-valley.js';

const points = [], faces = [], depth = [];
const ground = snowfield({
  vertex(x,y,z,color,snow,load) {
    depth.push(load);
    return points.push(new Vector3(x,y,z))-1;
  },
  triangle(a,b,c) { faces.push([a,b,c]); },
});

function bends(inside,load) {
  const vertices = points.map((p,i)=>p.clone().setY(p.y+load*depth[i]));
  const edges = new Map(), angles = [];
  for (const [a,b,c] of faces) {
    const u = vertices[b].clone().sub(vertices[a]), v = vertices[c].clone().sub(vertices[a]);
    const normal = u.cross(v);
    for (const [i,j] of [[a,b],[b,c],[c,a]]) {
      const p = vertices[i], q = vertices[j];
      if (!inside((p.x+q.x)/2,(p.z+q.z)/2) || Math.hypot(q.x-p.x,q.z-p.z)<3.5) continue;
      const key = Math.min(i,j)*vertices.length+Math.max(i,j);
      const other = edges.get(key);
      if (other) angles.push(normal.angleTo(other)*180/Math.PI);
      else edges.set(key,normal);
    }
  }
  return angles;
}

for (const [name,inside] of [
  ['front range',(x,z)=>Math.abs(x)<36 && z>65 && z<101],
  ['west wall',(x,z)=>x< -63 && x> -98 && z>10 && z<48],
  ['east wall',(x,z)=>x>63 && x<98 && z>10 && z<48],
]) {
  test('Long snowfield facets avoid sharp folds along the '+name,t=>{
    for (const load of [0,.5,1]) {
      const angles = bends(inside,load);
      const folds = angles.filter(a=>a>35).length;
      t.diagnostic(load+' load, '+folds+' of '+angles.length+' long edges over 35 degrees');
      assert.ok(angles.length>500);
      assert.ok(folds<.12*angles.length,name+' folds over 35 degrees on '+folds+' of '+angles.length+' long edges');
    }
  });
}

test('The east snow shoulder has no thin cliff between its two sunlit slopes',()=>{
  const inside = (x,z)=>x>=67.5 && x<=72 && z>10 && z<15;
  for (const load of [0,1]) {
    const angles = bends(inside,load);
    assert.ok(angles.length>=8);
    const worst = Math.max(...angles);
    assert.ok(worst<35,'East shoulder bends '+worst.toFixed(1)+' degrees');
  }
});

test('The mountain mesh and the ground sampler agree through the full snow cycle',()=>{
  let facesChecked = 0;
  for (const ids of faces) {
    const [a,b,c] = ids.map(i=>points[i]);
    if (Math.max(...ids.map(i=>Math.hypot(points[i].x,points[i].z)))>105) continue;
    const x = (a.x+b.x+c.x)/3, z = (a.z+b.z+c.z)/3;
    if (z<65 && Math.abs(x)<62) continue;
    const level = (a.y+b.y+c.y)/3;
    const snow = ids.reduce((sum,i)=>sum+depth[i],0)/3;
    assert.ok(Math.abs(ground(x,z)-level)<1e-8);
    assert.ok(Math.abs(ground(x,z,true)-snow)<1e-8);
    facesChecked++;
  }
  assert.ok(facesChecked>3000);
});

test('Ridge summits keep their location and elevation as snow builds up',()=>{
  const ring = points.map(()=>new Set());
  for (const [a,b,c] of faces) {
    for (const [i,j] of [[a,b],[b,c],[c,a]]) {
      ring[i].add(j);
      ring[j].add(i);
    }
  }
  const outside = ({x,z})=>Math.hypot(x,z)<105 && z>=-16 && (Math.abs(x)>=67 || z>=70);
  const ids = points.flatMap((p,i)=>outside(p) && [...ring[i]].every(j=>outside(points[j])) ? [i] : []);
  const rock = points.map(p=>outside(p) ? ground.timberline(p.x,p.z) : null);
  for (const load of [0,.25,.5,.75,1]) {
    const peaks = heights=>ids.filter(i=>[...ring[i]].every(j=>heights[j]+load*depth[j]<heights[i]+load*depth[i]));
    const original = peaks(rock);
    assert.ok(original.length>10,original.length);
    assert.deepEqual(peaks(points.map(p=>p.y)),original);
    for (const i of original) assert.ok(Math.abs(points[i].y-rock[i])<1e-8);
  }
});
