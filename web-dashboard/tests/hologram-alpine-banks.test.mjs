import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { BufferGeometry, Float32BufferAttribute } from 'three';
import { snowfield } from '../hologram/worlds/snow-valley.js';
import { alpineNormals } from '../hologram/worlds/alpine-ice.js';
import { glaze, reliefFrame, valleyFinish } from '../hologram/worlds/alpenglow.js';

const smooth = (a,b,x)=>{ const t = Math.min(1,Math.max(0,(x-a)/(b-a))); return t*t*(3-2*t); };

function valleyMesh() {
  const position = [], depth = [], triangles = [];
  const ground = snowfield({
    vertex(x,y,z,color,shade,load=0) { position.push(x,y,z); depth.push(load); return position.length/3-1; },
    triangle(a,b,c) { triangles.push(a,b,c); },
  });
  const geometry = new BufferGeometry();
  geometry.setAttribute('position',new Float32BufferAttribute(position,3));
  geometry.setIndex(triangles);
  alpineNormals(geometry);
  return {position,depth,triangles,ground,normal:geometry.attributes.normal.array};
}

const mesh = valleyMesh();
const width = Math.max(...mesh.triangles.slice(0,3))-Math.min(...mesh.triangles.slice(0,3));
const onGrid = t=>{ const ids = mesh.triangles.slice(t,t+3); return Math.max(...ids)-Math.min(...ids)===width; };
const reported = (x,z)=>x>10 && x<32 && z>30 && z<52, foreground = (x,z)=>x>10 && x<32 && z>=44 && z<52;
const sun = [-.85,.385,.36].map((v,_,a)=>v/Math.hypot(...a));

function corners(t) {
  return [0,1,2].map(k=>{
    const i = mesh.triangles[t+k];
    return {id:i, x:mesh.position[3*i], y:mesh.position[3*i+1], z:mesh.position[3*i+2]};
  });
}

function slopeOf([a,b,c]) {
  const ux = b.x-a.x, uy = b.y-a.y, uz = b.z-a.z, vx = c.x-a.x, vy = c.y-a.y, vz = c.z-a.z;
  const nx = uy*vz-uz*vy, ny = uz*vx-ux*vz, nz = ux*vy-uy*vx;
  return {run:Math.hypot(nx,nz), rise:Math.abs(ny), length:Math.hypot(nx,ny,nz)};
}

function rightAngleShare(region,grid=false) {
  const step = .25, joints = new Map();
  for (let t=0;t<mesh.triangles.length;t+=3) {
    if (grid && !onGrid(t)) continue;
    const p = corners(t);
    if (!region((p[0].x+p[1].x+p[2].x)/3,(p[0].z+p[1].z+p[2].z)/3)) continue;
    const {run,rise} = slopeOf(p);
    if (run<.6*rise) continue;
    const low = Math.min(p[0].y,p[1].y,p[2].y), high = Math.max(p[0].y,p[1].y,p[2].y);
    for (let level=Math.ceil(low/step)*step;level<high;level+=step) {
      const hits = [];
      for (const [a,b] of [[p[0],p[1]],[p[1],p[2]],[p[2],p[0]]]) {
        if ((a.y<level)===(b.y<level)) continue;
        const f = (level-a.y)/(b.y-a.y);
        hits.push({edge:Math.min(a.id,b.id)+':'+Math.max(a.id,b.id), x:a.x+f*(b.x-a.x), z:a.z+f*(b.z-a.z)});
      }
      if (hits.length!==2) continue;
      for (const [at,other] of [[hits[0],hits[1]],[hits[1],hits[0]]]) {
        const key = at.edge+'@'+level.toFixed(3);
        if (!joints.has(key)) joints.set(key,[]);
        joints.get(key).push({x:at.x, z:at.z, dx:at.x-other.x, dz:at.z-other.z});
      }
    }
  }
  let count = 0, sharp = 0;
  for (const pair of joints.values()) {
    if (pair.length!==2) continue;
    const [a,b] = pair;
    const la = Math.hypot(a.dx,a.dz), lb = Math.hypot(b.dx,b.dz);
    if (la<1e-4 || lb<1e-4) continue;
    const turn = Math.acos(Math.max(-1,Math.min(1,-(a.dx*b.dx+a.dz*b.dz)/(la*lb))))*180/Math.PI;
    count++;
    if (turn>60) sharp++;
  }
  return {count, share:sharp/count};
}

test('Steep snow-bank contours follow the sculpture instead of turning at mesh cells',t=>{
  const banks = rightAngleShare((x,z)=>x>-10 && x<40 && z>10 && z<46);
  const corner = rightAngleShare((x,z)=>x>0 && x<12 && z>30 && z<42);
  t.diagnostic(`close-up banks ${(100*banks.share).toFixed(2)}% of ${banks.count}, lower left ${(100*corner.share).toFixed(2)}% of ${corner.count}`);
  assert.ok(banks.count>4000 && corner.count>300);
  assert.ok(banks.share<.05,String(banks.share));
  assert.ok(corner.share<.065,String(corner.share));
});

test('The snow banks in the lower left of the close-up view and its foreground keep their contours smooth',t=>{
  const view = rightAngleShare(reported,true), front = rightAngleShare(foreground,true);
  t.diagnostic(`lower left view ${(100*view.share).toFixed(2)}% of ${view.count}, foreground ${(100*front.share).toFixed(2)}% of ${front.count}`);
  assert.equal(width,95);
  assert.ok(view.count>1500 && front.count>200);
  assert.ok(view.share<.025,String(view.share));
  assert.ok(front.share<.01,String(front.share));
});


const holdTerms = valleyFinish(0,0).match(/mediump float hold = ([.\d]+)\*pack\+([.\d]+)\*\(basin-\.5\)\+([.\d]+)\*\(wind-\.5\);/).slice(1).map(Number);
const glazeSamples = [];
for (let t=0;t<mesh.triangles.length;t+=3) {
  if (!onGrid(t)) continue;
  const p = corners(t);
  const x = (p[0].x+p[1].x+p[2].x)/3, z = (p[0].z+p[1].z+p[2].z)/3;
  const terrace = smooth(10,17,z)*(1-smooth(48,62,Math.max(Math.abs(x),z)));
  if (!terrace) continue;
  const {rise,length} = slopeOf(p);
  const points = [[2/3,1/6,1/6],[1/6,2/3,1/6],[1/6,1/6,2/3],[1/3,1/3,1/3]].map(w=>{
    const n = [0,1,2].map(c=>w.reduce((sum,k,q)=>sum+k*mesh.normal[3*p[q].id+c],0));
    return {up:Math.abs(n[1])/Math.hypot(...n)};
  });
  const depth = p.reduce((sum,{id})=>sum+mesh.depth[id],0)/3;
  const [a,b,c] = p, u = [b.x-a.x,b.y-a.y,b.z-a.z], v = [c.x-a.x,c.y-a.y,c.z-a.z];
  const upward = n=>{ const l = Math.sign(n[1])*Math.hypot(...n); return n.map(k=>k/l); };
  const face = upward([u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]]);
  const mean = upward([0,1,2].map(k=>p.reduce((sum,{id})=>sum+mesh.normal[3*id+k],0)));
  glazeSamples.push({x,z,terrace,rise,length,points,face,mean,acc:Math.min(1,Math.max(0,depth/.64))});
}

function shippingShare(region,load) {
  let area = 0, glazed = 0;
  for (const {x,z,terrace,length,face,mean,acc} of glazeSamples) {
    if (!region(x,z)) continue;
    const pack = acc*load, w = .27*pack+.18*terrace, weight = length*terrace;
    const up = mean.map((k,c)=>k*(1-w)+face[c]*w);
    area += weight;
    glazed += weight*(1-smooth(.47,.79,up[1]/Math.hypot(...up)*(1-.62)+face[1]*.62+.29*pack));
  }
  return 100*glazed/area;
}

function glazeShare(region,load,surface=false) {
  let area = 0, glazed = 0;
  for (const {x,z,terrace,rise,length,points,acc} of glazeSamples) {
    if (!region(x,z)) continue;
    const hold = holdTerms[0]*acc*load, weight = (surface ? length : rise)*terrace;
    area += weight;
    for (const {up} of points) glazed += weight*(1-smooth(...glaze.tilt,up+hold))/points.length;
  }
  return 100*glazed/area;
}

test('Terrace glaze follows the smooth surface tilt alone, as v2.2 did, the look chosen in option (c)',t=>{
  const finish = valleyFinish(0,0);
  assert.ok(finish.includes(`mediump float exposed = terrace*(1.-smoothstep(${glaze.tilt.join(',')},normalUp.y+hold));`),'Glaze must start from the smooth surface tilt');
  assert.ok(finish.includes('if (exposed>0.) {\n      float lift = strataLift(p.xz);'),'Glaze must not read a relief steepness');
  const surface = {
    terrace:[(x,z)=>z>10 && z<62 && Math.abs(x)<62,20.96,12.96],
    'lower left view':[reported,32.19,22.65],
    'lower left cyan':[(x,z)=>x>14 && x<32 && z>=40 && z<52,29.31,20.81],
    foreground:[foreground,15.49,7.03],
  };
  for (const [name,[region,...pins]] of Object.entries(surface)) {
    for (const load of [0,1]) {
      const share = glazeShare(region,load,true), rule = shippingShare(region,load);
      t.diagnostic(`${name} ${load ? 'packed' : 'fresh'} surface glaze ${share.toFixed(2)}%, shipping's face rule on these banks ${rule.toFixed(2)}%`);
      assert.ok(Math.abs(share-pins[load])<1,`${name} ${load ? 'packed' : 'fresh'} glaze ${share.toFixed(2)}% moved from option (c)'s ${pins[load]}%`);
    }
  }
  const pinned = {
    terrace:[(x,z)=>z>10 && z<62 && Math.abs(x)<62,15.64,8.97],
    'lower left view':[reported,25.49,17.05],
    foreground:[foreground,13.24,5.77],
  };
  for (const [name,[region,fresh,settled]] of Object.entries(pinned)) {
    const share = [glazeShare(region,0),glazeShare(region,1)];
    t.diagnostic(`${name} plan glaze ${share.map(v=>v.toFixed(2)).join('% fresh, ')}% packed`);
    assert.ok(Math.abs(share[0]-fresh)<1,name+' plan fresh '+share[0]);
    assert.ok(Math.abs(share[1]-settled)<1,name+' plan packed '+share[1]);
  }
});

const mix = (a,b,w)=>a.map((v,c)=>v+(b[c]-v)*w);
const unit = v=>{ const l = Math.hypot(...v); return v.map(c=>c/l); };
const skyward = v=>v[1]<0 ? v.map(c=>-c) : v;

function sharedEdges() {
  const edges = new Map();
  for (let t=0;t<mesh.triangles.length;t+=3) {
    if (!onGrid(t)) continue;
    const [a,b,c] = corners(t), u = [b.x-a.x,b.y-a.y,b.z-a.z], v = [c.x-a.x,c.y-a.y,c.z-a.z];
    const face = skyward(unit([u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]]));
    for (const [p,q] of [[a,b],[b,c],[c,a]]) {
      const key = Math.min(p.id,q.id)+':'+Math.max(p.id,q.id);
      if (!edges.has(key)) {
        const [x,y,z] = [(p.x+q.x)/2,(p.y+q.y)/2,(p.z+q.z)/2];
        edges.set(key,{x,y,z,faces:[],depth:(mesh.depth[p.id]+mesh.depth[q.id])/2,
          normal:skyward(unit([0,1,2].map(k=>mesh.normal[3*p.id+k]+mesh.normal[3*q.id+k])))});
      }
      edges.get(key).faces.push(face);
    }
  }
  return [...edges.values()].filter(({faces})=>faces.length===2);
}

test('Snow and rock take the sun without a step at any mesh edge, from the terrace to the summits',t=>{
  const finish = valleyFinish(0,0);
  const formula = pattern=>new Function('mix','normalUp','up','face','farSlope','pack','terrace','return '+finish.match(pattern)[1]);
  const snow = formula(/mediump vec3 up = normalize\((.+)\n/), rock = formula(/mediump vec3 cliff = normalize\((.+)\+1\.14\*split\);/);
  const places = {
    'right summit':[(x,z)=>x>30 && x<60 && z<-70,700],
    'slopes at the lower left':[(x,z)=>x>-70 && x<0 && z>50 && z<100,1500],
    mountains:[(x,z,y)=>y>4 && (z<-24 || z>44 || Math.abs(x)>48),15000],
    'lower left of the close-up':[reported,800],
  };
  const edges = sharedEdges(), found = [];
  for (const [place,[inside,least]] of Object.entries(places)) {
    const near = edges.filter(({x,y,z})=>inside(x,z,y));
    assert.ok(near.length>least,`${place} has ${near.length} edges`);
    for (const load of [0,1]) {
      let snowSteps = 0, rockSteps = 0;
      for (const {x,y,z,faces,depth,normal} of near) {
        const terrace = smooth(10,17,z)*(1-smooth(48,62,Math.max(Math.abs(x),z)));
        const farSlope = smooth(3.8,10,y)*(1-terrace), pack = Math.min(1,Math.max(0,depth/.64))*load;
        const lit = faces.map(face=>{
          const up = unit(snow(mix,normal,normal,face,farSlope,pack,terrace)), cliff = unit(rock(mix,normal,up,face,farSlope,pack,terrace));
          return [up,cliff].map(n=>n.reduce((sum,v,c)=>sum+v*sun[c],0));
        });
        const [snowStep,rockStep] = lit[0].map((light,cover)=>Math.abs(light-lit[1][cover]));
        if (snowStep>.05) snowSteps++;
        if (farSlope>0 && rockStep>.05) rockSteps++;
      }
      const line = `${place} at load ${load}: ${snowSteps} snow and ${rockSteps} rock steps on ${near.length} edges`;
      t.diagnostic(line);
      if (snowSteps || rockSteps) found.push(line);
    }
  }
  assert.deepEqual(found,[],'The sunlight steps at mesh edges');
});

test('The tour ridge keeps the twelve shipping rows from z 62 to 108, so the tour foreground is not coarsened',()=>{
  const rows = Array.from({length:12},(_,k)=>62+46*k/12);
  const held = z=>mesh.position.some((value,i)=>i%3===2 && Math.abs(value-z)<1e-9);
  assert.deepEqual(rows.filter(z=>!held(z)).map(z=>z.toFixed(3)),[]);
});

test('Cornices round their lip without folding back, show no joint over 60 degrees above the bank and taper into the bank without end caps',t=>{
  const {ground} = mesh;
  let first = 0;
  while (onGrid(first)) first += 3;
  const start = Math.min(...mesh.triangles.slice(first));
  const perCornice = (mesh.position.length/3-start)/ground.ice.length;
  const profile = mesh.triangles[first+2]-mesh.triangles[first];
  const stations = perCornice/profile;
  assert.equal(ground.ice.length,18);
  assert.ok(Number.isInteger(stations) && stations>=3 && profile>=5);
  const station = id=>Math.floor((id-start)%perCornice/profile);
  const point = id=>({x:mesh.position[3*id], y:mesh.position[3*id+1], z:mesh.position[3*id+2]});
  const lowerLeft = (x,z)=>x>10 && x<32 && z>45 && z<56;
  let caps = 0, folds = 0;
  const faces = [], edges = new Map();
  for (let t=first;t<mesh.triangles.length;t+=3) {
    const ids = mesh.triangles.slice(t,t+3), rows = ids.map(station);
    if (Math.max(...rows)-Math.min(...rows)!==1) caps++;
    const [a,b,c] = ids.map(point);
    const ux = b.x-a.x, uy = b.y-a.y, uz = b.z-a.z, vx = c.x-a.x, vy = c.y-a.y, vz = c.z-a.z;
    const n = [uy*vz-uz*vy, uz*vx-ux*vz, ux*vy-uy*vx], size = Math.hypot(...n);
    if (n[1]<0) folds++;
    faces.push({n:n.map(v=>v/size), x:(a.x+b.x+c.x)/3, z:(a.z+b.z+c.z)/3});
    for (const [i,j] of [[0,1],[1,2],[2,0]]) {
      const key = Math.min(ids[i],ids[j])+':'+Math.max(ids[i],ids[j]);
      if (!edges.has(key)) edges.set(key,[]);
      edges.get(key).push(faces.length-1);
    }
  }
  assert.equal(caps,0,'A cornice still closes with a flat end cap');
  assert.equal(folds,0,'A cornice face turns downward under its lip');
  let shallow = 0;
  for (let id=start;id<mesh.position.length/3;id++) {
    const k = (id-start)%perCornice, row = Math.floor(k/profile), j = k%profile;
    if (row!==0 && row!==stations-1 && j!==0 && j!==profile-1) continue;
    const {x,y,z} = point(id);
    if (ground(x,z)-y<.56-1e-9) shallow++;
  }
  assert.equal(shallow,0,'A cornice anchor or end station is buried less than .56 under the bank');
  let joints = 0, visible = 0, sharpest = 0, anywhere = 0;
  for (const [key,pair] of edges) {
    if (pair.length!==2) continue;
    const [a,b] = pair.map(f=>faces[f]);
    if (!lowerLeft(a.x,a.z) || !lowerLeft(b.x,b.z)) continue;
    const angle = 180/Math.PI*Math.acos(Math.max(-1,Math.min(1,a.n[0]*b.n[0]+a.n[1]*b.n[1]+a.n[2]*b.n[2])));
    joints++;
    anywhere = Math.max(anywhere,angle);
    const [p,q] = key.split(':').map(id=>point(Number(id)));
    if ((p.y+q.y)/2<=ground((p.x+q.x)/2,(p.z+q.z)/2)) continue;
    visible++;
    sharpest = Math.max(sharpest,angle);
  }
  t.diagnostic(`Lower left cornice joints above the bank ${visible} of ${joints}, sharpest ${sharpest.toFixed(1)}; sharpest anywhere ${anywhere.toFixed(1)}`);
  assert.ok(visible>150,'Too few lower left cornice joints above the bank to test: '+visible);
  assert.ok(sharpest<60,`A lower left cornice shows a ${sharpest.toFixed(1)} degree joint above the bank`);
  assert.ok(anywhere<90,'A lower left cornice joint turns a right angle: '+anywhere);
});
