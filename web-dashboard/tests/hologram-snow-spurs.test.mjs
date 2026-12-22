import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { snowfield } from '../hologram/worlds/snow-valley.js';

const points = [], faces = [], depth = [], light = [];
const ground = snowfield({
  vertex(x,y,z,color,snow,load,open) {
    depth.push(load);
    light.push(open);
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

for (const [name,inside,least] of [
  ['front range',(x,z)=>Math.abs(x)<36 && z>65 && z<101,500],
  ['west wall',(x,z)=>x< -63 && x> -98 && z>10 && z<48,500],
  ['east wall',(x,z)=>x>63 && x<98 && z>10 && z<48,500],
  ['foot of the west wall',(x,z)=>x<=-63 && x>=-72 && z>10 && z<48,140],
  ['foot of the east wall',(x,z)=>x>=63 && x<=72 && z>10 && z<48,140],
]) {
  test('Long snowfield facets avoid sharp folds along the '+name,t=>{
    for (const load of [0,.5,1]) {
      const angles = bends(inside,load);
      const folds = angles.filter(a=>a>35).length;
      t.diagnostic(load+' load, '+folds+' of '+angles.length+' long edges over 35 degrees');
      assert.ok(angles.length>least);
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

const columns = points.slice(1).findIndex((p,i)=>p.x<points[i].x)+1;
const sun = new Vector3(-.85,.385,.36).normalize();
const cellWidth = 4.5, spruceHollow = 5;

function brightness(heights,a) {
  const b = a+1, c = a+columns, d = c+1;
  const across = (heights[b]+heights[d]-heights[a]-heights[c])/(2*(points[b].x-points[a].x));
  const along = (heights[c]+heights[d]-heights[a]-heights[b])/(2*(points[c].z-points[a].z));
  const facing = Math.max(0,new Vector3(-across,1,-along).normalize().dot(sun));
  return facing*(light[a]+light[b]+light[c]+light[d])/4;
}

function straightEdge(heights,line) {
  let longest = 0, side = 0, start = 0;
  for (let k=line;points[k].z<44;k+=columns) {
    const {x,z} = points[k], step = brightness(heights,k)-brightness(heights,k-1);
    const hollow = ground.trees.some(spruce=>Math.hypot(spruce.x-x,spruce.z-z)<spruceHollow);
    const turned = Math.abs(step)>.2 && !hollow ? Math.sign(step) : 0;
    if (turned!==side) start = z;
    side = turned;
    if (side) longest = Math.max(longest,points[k+columns].z-start);
  }
  return longest;
}

for (const [name,side] of [['west',-1],['east',1]]) {
  test('The snow bench runs on into the '+name+' wall without an edge of light along a line of the mesh',t=>{
    const lines = new Map(points.flatMap((p,i)=>p.z===-16 ? [[side*p.x,i]] : []));
    const ditch = lines.get(58.5), held = points.map(p=>side*p.x===58.5 ? ground.timberline(p.x,p.z) : Infinity);
    for (const load of [0,.5,1]) {
      const heights = points.map((p,i)=>p.y+load*depth[i]);
      const edges = [54,58.5,63,67.5].map(x=>straightEdge(heights,lines.get(x)));
      const sunk = straightEdge(heights.map((y,i)=>Math.min(y,held[i]+load*depth[i])),ditch);
      t.diagnostic(`${load} load, straight edges of ${edges.map(n=>n.toFixed(1)).join(', ')} units, with the bench ending on the line ${sunk.toFixed(1)}`);
      assert.ok(edges.every(n=>n<=cellWidth),'An edge of light follows a line of the mesh for '+Math.max(...edges).toFixed(1)+' units');
      assert.ok(sunk>2*cellWidth,'A bench that ends on a line of the mesh goes unseen');
    }
    for (let k=lines.get(54);points[k].z<44;k+=columns) {
      const {x,y,z} = points[k];
      if (z>=14) assert.ok(y-ground.timberline(x,z)>1.5,'The bench stands only '+(y-ground.timberline(x,z)).toFixed(2)+' over the soil at its rim, z '+z);
    }
  });
}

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
