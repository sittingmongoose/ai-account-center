import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { coveCorals } from '../hologram/worlds/cove-corals.js';
import { rayPath as P, raySpot } from '../hologram/worlds/cove-ray.js';
import {lagoonWater} from '../hologram/worlds/cove-water.js';
import { gardens, banks } from '../hologram/worlds/cove-tidepools.js';

const { sin, cos, PI, abs, pow, hypot, min, max } = Math;

function scene() {
  const root = new THREE.Group();
  const light = { eye: { value: new THREE.Vector3(0, 28, 72) } };
  for (const key of ['seconds', 'flash', 'flare', 'reveal', 'horizon']) light[key] = { value: 1 };
  coveCorals({ root }, light);
  return { root, light };
}

function smoothstep(e0, e1, x) {
  const t = min(1, max(0, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
}

test('a ray spot stays inside its moving cell and retains its area as the viewing footprint grows', () => {
  const { margin, compression, radius, variation, support, spread, areaCorrection, average } = raySpot;
  assert.ok(support < margin * (1 - 2 * compression));
  assert.ok(support > radius + variation);
  const bins = 64;
  const steps = 384;
  let mean = 0;
  for (let i = 0; i < bins; i++) {
    const r = radius + variation * (i + .5) / bins;
    mean += PI * r * r / Math.sqrt(1 - 2 * compression);
    for (const footprint of [.024, .09, .16, .29, .5, .92]) {
      const blur = min(support - r, footprint * spread);
      const coverage = r * r / (r * r + areaCorrection * blur * blur);
      let area = 0;
      for (let j = 0; j < steps; j++) {
        const d = (j + .5) * support / steps;
        const fleck = 1 - smoothstep(r - blur, r + blur, d);
        area += fleck * coverage * 2 * PI * d * support / steps;
      }
      assert.ok(abs(area / (PI * r * r) - 1) < .004);
    }
  }
  assert.ok(abs(mean / bins - average) < .001);
});

function floorY(x, z, folded) {
  const u = folded ? x / 2.83 : x, v = folded ? z / 1.86 : z;
  const coast = 39.9 - min(9, .011 * u * u) + 1.17 * sin(.26 * u) + .53 * sin(.83 * u + .37 * v);
  const bank = smoothstep(-8.7, 3.2, v - coast);
  const basin = 1.97 * (1 - smoothstep(6, 16, hypot(x, z - 4)));
  return -2.12 + 2.57 * bank - basin;
}

function norm3(x, y, z) {
  const l = hypot(x, y, z);
  return [x / l, y / l, z / l];
}

function makePose(seconds, folded=false) {
  const rx = folded ? P.coveWidth : P.rx, rz = folded ? P.coveReach : P.rz;
  const a = 2 * PI * ((seconds / P.period) % 1) + P.phase;
  const sa = sin(a), ca = cos(a);
  const s2 = sin(2 * a + 1.1), c2 = cos(2 * a + 1.1);
  const burst = .5 + .5 * sin(2 * a + .8);
  const env = .3 + .7 * burst * burst;
  const wb = P.beats * a;
  const center = [rx * sa, P.y + P.yAmp * s2 + .04 * env * sin(wb - .8), rz * (1 + ca) - 1];
  const fwd = norm3(rx * ca, 2 * P.yAmp * c2, -rz * sa);
  const flank = norm3(-fwd[2], 0, fwd[0]);
  const up = [
    flank[1] * fwd[2] - flank[2] * fwd[1],
    flank[2] * fwd[0] - flank[0] * fwd[2],
    flank[0] * fwd[1] - flank[1] * fwd[0],
  ];
  const acc = [-rx * sa, -4 * P.yAmp * s2, -rz * ca];
  const dot = acc[0] * flank[0] + acc[1] * flank[1] + acc[2] * flank[2];
  const roll = min(P.rollMax, max(-P.rollMax, P.rollScale * dot));
  const cr = cos(roll), sr = sin(roll);
  const c0 = fwd;
  const c1 = [up[0] * cr + flank[0] * sr, up[1] * cr + flank[1] * sr, up[2] * cr + flank[2] * sr];
  const c2v = [flank[0] * cr - up[0] * sr, flank[1] * cr - up[1] * sr, flank[2] * cr - up[2] * sr];
  function apply(x, y, z, part, u, v) {
    let bx = x, by = y, bz = z;
    if (part < 1.5) {
      const av = abs(v);
      const ph = wb - 2.6 * av - 1.1 * u;
      const swing=.083*sin(3*a+1)*smoothstep(1.3,3.6,x);
      by += P.flap * env * pow(av, 1.25) * sin(ph)
        + .076 * env * sin(wb - 1.8 * u - 1.2 * av + .7) * sin(PI*u)
        + P.counterFlex * roll * z;
      bx -= swing*z + .10 * env * av * av * sin(ph-.5);
      bz += swing*(x-1.55);
    } else {
      const s = u;
      bz += .55 * pow(s, 1.5) * sin(.5 * wb - 3.2 * s + .4) * (.35 + .65 * env) + 1.44 * roll * s * s;
      by += .16 * s * sin(.5 * wb - 2.4 * s);
    }
    const pitch = .06 * env * sin(wb - 1.2) * (part > 1.5 ? 1-.58*u*u : 1);
    const px = bx + pitch * by;
    const py = by - pitch * bx;
    bx = px;
    by = py;
    x = center[0] + bx * c0[0] + by * c1[0] + bz * c2v[0];
    y = center[1] + bx * c0[1] + by * c1[1] + bz * c2v[1];
    z = center[2] + bx * c0[2] + by * c1[2] + bz * c2v[2];
    const d = abs(hypot(x, z - 3.15) - 18.8);
    const dive = folded ? 1 - smoothstep(5.4, 8.4, d) : 0;
    return [x, y - dive * (.29 + .52 * (y + 1.13)), z];
  }
  return { center, roll, env, apply };
}

test('the eagle ray and its floor shadow share the reef clock, leave the dial selectable and use two draws', () => {
  const after = scene();
  assert.equal(after.root.children.length, 4);
  const body = after.root.getObjectByName('Spotted eagle ray');
  const shadow = after.root.getObjectByName('Spotted eagle ray shadow');
  assert.ok(body && shadow);
  assert.equal(shadow.geometry, body.geometry);
  assert.equal(body.material.transparent, false);
  assert.equal(body.material.depthWrite, true);
  assert.equal(shadow.material.transparent, true);
  assert.equal(shadow.material.depthWrite, false);
  assert.equal(shadow.renderOrder, -20);
  for (const mesh of [body, shadow]) {
    assert.equal(mesh.userData.light, true);
    const hits = [];
    mesh.raycast(new THREE.Raycaster(), hits);
    assert.deepEqual(hits, []);
  }
  for (const [key, value] of Object.entries(after.light)) assert.equal(body.material.uniforms[key], value);
  assert.equal(shadow.material.uniforms.seconds, after.light.seconds);
  assert.equal(shadow.material.uniforms.horizon, after.light.horizon);
  assert.equal(shadow.material.uniforms.reveal, after.light.reveal);
});

test('ray geometry is a closed tapered disc with head, eyes base and whip tail inside budget', () => {
  const { root } = scene();
  const body = root.getObjectByName('Spotted eagle ray');
  const { position, mark } = body.geometry.attributes;
  const index = body.geometry.index;
  const triangles = index.count / 3;
  assert.ok(triangles * 2 < 2000, 'two draws rasterize ' + triangles * 2);
  for (const attr of [position, mark]) assert.ok(attr.array.every(Number.isFinite));
  assert.ok(index.array.every(i => i < position.count));
  const pts = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()];
  const tri = new THREE.Triangle(...pts);
  let minArea = Infinity;
  for (let i = 0; i < index.count; i += 3) {
    pts.forEach((p, k) => p.fromBufferAttribute(position, index.getX(i + k)));
    minArea = min(minArea, tri.getArea());
  }
  assert.ok(minArea > 1e-6, 'min triangle area ' + minArea);
  let span = 0, discFront = -Infinity, discRear = Infinity, headFront = -Infinity, headWidth = 0, tailEnd = Infinity;
  let bodyThick = 0, tipChordMin = Infinity, tipChordMax = -Infinity, tipThick = 0;
  const contours = new Map();
  const topMid = [], botMid = [], topTip = [], botTip = [];
  for (let i = 0; i < position.count; i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    const part = mark.getX(i), u = mark.getY(i), v = mark.getZ(i), w = mark.getW(i);
    assert.ok(part === 0 || part === 1 || part === 2);
    assert.ok(u >= 0 && u <= 1 && abs(v) <= 1 && w >= -1 && w <= 1);
    if (part === 0) {
      const key=v+':'+w;
      const previous=contours.get(key);
      if(previous) assert.ok((x-previous.x)*(u-previous.u)<0,'folded back at span '+v+' and chord '+u);
      contours.set(key,{x,u});
      span = max(span, abs(z));
      discFront = max(discFront, x);
      discRear = min(discRear, x);
      if (abs(v) < .12 && u > .3 && u < .55) (w > 0 ? topMid : botMid).push(y);
      if (abs(v) > .95) {
        tipChordMin = min(tipChordMin, x);
        tipChordMax = max(tipChordMax, x);
        (w > 0 ? topTip : botTip).push(y);
      }
    } else if (part === 1) {
      headFront = max(headFront, x);
      headWidth = max(headWidth, abs(z));
    } else {
      tailEnd = min(tailEnd, x);
    }
  }
  bodyThick = max(...topMid) - min(...botMid);
  tipThick = max(...topTip) - min(...botTip);
  assert.ok(span * 2 >= 11, 'span ' + span * 2);
  assert.ok(discFront - discRear >= 4.3, 'disc length ' + (discFront - discRear));
  assert.ok(bodyThick >= .7, 'body thickness ' + bodyThick);
  assert.ok(tipChordMax - tipChordMin <= .3, 'tip chord ' + (tipChordMax - tipChordMin));
  assert.ok(tipThick <= bodyThick * .25, 'tip thickness ' + tipThick);
  assert.ok(headFront - 2.3 >= .65, 'head protrusion ' + (headFront - 2.3));
  assert.ok(headWidth >= .5, 'head half width ' + headWidth);
  assert.ok(discRear - tailEnd >= 7.2, 'tail length ' + (discRear - tailEnd));
  const again = scene().root.getObjectByName('Spotted eagle ray').geometry;
  assert.deepEqual(again.attributes.position.array, position.array);
  assert.deepEqual(again.attributes.mark.array, mark.array);
});

for (const folded of [false,true]) test(`the ${folded ? 'Duo' : 'flat'} ray clears reefs and supports while crossing the lagoon`, (t) => {
  const { root } = scene();
  const { position, mark } = root.getObjectByName('Spotted eagle ray').geometry.attributes;
  const banksFlat = banks.map(([x,z])=>[x,z]);
  const banksFold = banks.map(([, ,x,z])=>[x,z]);
  let minGarden = Infinity, minBank = Infinity;
  let maxY = -Infinity, minClear = Infinity, maxCenterZ = -Infinity;
  let minDialFlat = Infinity, minDialFold = Infinity, maxRoll = 0, minEnv = Infinity, maxEnv = 0;
  for (let t = 0; t < P.period; t += .08) {
    const pose = makePose(t,folded);
    maxCenterZ = max(maxCenterZ, pose.center[2]);
    maxRoll = max(maxRoll, abs(pose.roll));
    minEnv = min(minEnv, pose.env);
    maxEnv = max(maxEnv, pose.env);
    minDialFlat = min(minDialFlat, hypot(pose.center[0], pose.center[2] - 5.5));
    minDialFold = min(minDialFold, hypot(pose.center[0], pose.center[2] - 3.15));
    for (let i = 0; i < position.count; i++) {
      const [x, y, z] = pose.apply(position.getX(i), position.getY(i), position.getZ(i),
        mark.getX(i), mark.getY(i), mark.getZ(i));
      assert.ok(Number.isFinite(x + y + z));
      maxY = max(maxY, y);
      minClear = min(minClear, y - floorY(x, z, folded));
      if (folded && abs(hypot(x,z - 3.15) - 18.8) <= 5.4) assert.ok(y < -.89, `rock clearance at ${t}, ${y}`);
      assert.ok(abs(x) < 21 && z > -11 && z < (folded ? 40 : 29), 'out of lagoon at ' + [t, x, z]);
      for (const [gx, gz] of gardens) minGarden = min(minGarden, hypot(x - gx, z - gz));
      for (const [gx, gz] of folded ? banksFold : banksFlat) minBank = min(minBank, hypot(x - gx, z - gz));
    }
  }
  t.diagnostic('maxY=' + maxY.toFixed(3) + ' minClear=' + minClear.toFixed(3)
    + ' minGarden=' + minGarden.toFixed(3) + ' minBank=' + minBank.toFixed(3)
    + ' maxRoll=' + maxRoll.toFixed(3));
  assert.ok(minGarden > 2.45, 'garden clearance ' + minGarden);
  assert.ok(minBank > (folded ? 5.95 : 3.55), 'bank clearance ' + minBank);
  assert.ok(maxY < -.12, 'highest point ' + maxY);
  assert.ok(minClear > .25, 'floor clearance ' + minClear);
  assert.ok(maxCenterZ >= 17.5, 'foreground reach ' + maxCenterZ);
  assert.ok(minDialFlat < 7, 'flat dial pass ' + minDialFlat);
  assert.ok(minDialFold < 7, 'folded dial pass ' + minDialFold);
  assert.ok(maxRoll > .15 && maxRoll <= P.rollMax, 'bank range ' + maxRoll);
  assert.ok(minEnv < .45 && maxEnv > .95, 'glide envelope ' + minEnv + '..' + maxEnv);
  const hero = makePose(10.1,folded);
  assert.ok(hero.center[2] > (folded ? 26 : 15) && hero.center[2] < 27 && abs(hero.center[0]) < 6, 'at 10.1s center ' + hero.center);
});

for (const folded of [false, true]) test(`the ${folded ? 'Duo' : 'flat'} ray crosses its loop seamlessly and holds a stable still`, () => {
  const rx = folded ? P.coveWidth : P.rx, rz = folded ? P.coveReach : P.rz;
  const start = makePose(0, folded);
  const wrapped = makePose(P.period, folded);
  assert.deepEqual(wrapped.center, start.center);
  const probe = [2, .2, 5.6, 0, .5, 1];
  assert.deepEqual(wrapped.apply(...probe), start.apply(...probe));
  const before = makePose(P.period - .01, folded).center;
  const after = makePose(.01, folded).center;
  const jump = hypot(before[0] - after[0], before[1] - after[1], before[2] - after[2]);
  assert.ok(jump < .12, 'seam travel in 20ms ' + jump);
  assert.ok(abs(start.center[0] - rx * sin(P.phase)) < 1e-9);
  assert.ok(abs(start.center[2] - (rz * (1 + cos(P.phase)) - 1)) < 1e-9);
  assert.ok(start.center.every(Number.isFinite));
});


test('each raised eye stays seated in the brow through both swimming routes',()=>{
  const {root}=scene();
  const {index,attributes:{position,mark}}=root.getObjectByName('Spotted eagle ray').geometry;
  const eyes=[[],[]], top=[];
  for(let i=0;i<position.count;i++) if(mark.getW(i)===.5 && mark.getX(i)===1) eyes[Number(position.getZ(i)>0)].push(i);
  for(let j=0;j<index.count;j+=3){
    const face=[index.getX(j),index.getX(j+1),index.getX(j+2)];
    if(face.every(i=>mark.getW(i)===1) && face.some(i=>position.getX(i)>2 && abs(position.getZ(i))<1.04)) top.push(face);
  }
  const ray=new THREE.Ray(), hit=new THREE.Vector3();
  const pts=Array.from({length:position.count},()=>new THREE.Vector3());
  for(const orbit of eyes){
    assert.ok(orbit.length===17);
    const apex=orbit[0];
    assert.ok(abs(position.getZ(apex))>.75 && position.getY(apex)>.31);
  }
  for(const folded of [true,false]) for(let t=0;t<44;t+=.32){
    const pose=makePose(t,folded);
    for(let i=0;i<position.count;i++){
      pts[i].fromArray(pose.apply(position.getX(i),position.getY(i),position.getZ(i),mark.getX(i),mark.getY(i),mark.getZ(i)));
    }
    for(const eye of eyes){
      for(let k=1;k<=8;k++){
        ray.origin.copy(pts[eye[0]]);
        ray.direction.subVectors(pts[eye[k]],ray.origin);
        const d=ray.direction.length();
        ray.direction.normalize();
        let n=Infinity;
        for(const tri of top) if(ray.intersectTriangle(pts[tri[0]],pts[tri[1]],pts[tri[2]],false,hit)) n=min(n,ray.origin.distanceTo(hit));
        assert.ok(n>.023 && n<d-.009,`eye at ${t} and ${k} moves clear of skin ${n}, ${d}`);
      }
    }
  }
});

test('the whip tail starts inside the closed disc as it banks',()=>{
  const {root}=scene();
  const {index,attributes:{position,mark}}=root.getObjectByName('Spotted eagle ray').geometry;
  const rim=[], disc=[];
  for(let i=0;i<mark.count;i++) if(mark.getX(i)===2 && !mark.getY(i))rim.push(i);
  assert.equal(rim.length,5);
  for(let j=0;j<index.count;j+=3){
    const tri=[index.getX(j),index.getX(j+1),index.getX(j+2)];
    if(tri.every(i=>mark.getX(i)===0 && position.getX(i)>-3.1) &&
       tri.some(i=>position.getX(i)<-1.97 && abs(position.getZ(i))<.44))disc.push(tri);
  }
  const ray=new THREE.Ray(),hit=new THREE.Vector3();
  const v=Array.from({length:position.count},()=>new THREE.Vector3());
  for(const folded of [false,true]) for(let k=0;k<440;k++){
    const pose=makePose(k*.1,folded);
    const project=i=>v[i].fromArray(pose.apply(position.getX(i),position.getY(i),position.getZ(i),
      mark.getX(i),mark.getY(i),mark.getZ(i)));
    for(const tri of disc)tri.forEach(project);
    for(const i of rim){
      ray.origin.copy(project(i));
      for(const sign of [-1,1]){
        ray.direction.set(0,sign,0);
        assert.ok(disc.some(tri=>mark.getW(tri[0])===sign &&
          ray.intersectTriangle(v[tri[0]],v[tri[1]],v[tri[2]],false,hit) &&
          hit.distanceTo(ray.origin)>.008),'tail opens at '+i+' on '+k*.1);
      }
    }
  }
});

function sampleSand(x,z,folded){
  const stepX=(folded?2.83:1)*100/62, stepZ=(folded?1.86:1)*100/60;
  const i=Math.floor(x/stepX),j=Math.floor(z/stepZ);
  const dx=x/stepX-i,dz=z/stepZ-j,bx=i*stepX,bz=j*stepZ;
  const near=dx+dz<1;
  const shoal=(u,v)=>-2.12-1.97*(1-smoothstep(6,16,hypot(u,v-4)));
  const y=near?shoal(bx,bz):shoal(bx+stepX,bz+stepZ);
  return y+(shoal(bx+stepX,bz)-y)*(near?dx:1-dz)+(shoal(bx,bz+stepZ)-y)*(near?dz:1-dx);
}

function bedGeometry(folded){
  const {root,light}=scene();
  lagoonWater({root},light);
  const {index,attributes}=root.getObjectByName('Cove shallows').geometry;
  const p=folded?attributes.foldedPlace:attributes.position;
  const width=62, height=60, stride=width+1;
  const dx=p.getX(32)-p.getX(31);
  const dz=p.getZ(31*stride)-p.getZ(30*stride);
  const y=i=>p.getY(index.getX(i));
  return (x,z)=>{
    const gridX=x/dx+width/2, gridZ=z/dz+height/2;
    const i=Math.floor(gridX),j=Math.floor(gridZ);
    const k=(j*width+i)*6;
    const u=gridX-i,v=gridZ-j;
    return u+v<1 ? (1-u-v)*y(k)+v*y(k+1)+u*y(k+2) : (1-u)*y(k+3)+(u+v-1)*y(k+4)+(1-v)*y(k+5);
  };
}

test('the wing shadows follow the flat and stretched sand triangles even at the lip of the basin',()=>{
  const {root}=scene();
  const shadow=root.getObjectByName('Spotted eagle ray shadow');
  const {index,attributes:{position,mark}}=shadow.geometry;
  const program=shadow.material.vertexShader;
  const [,tall,low]=program.match(/clearance = horizon>\.3 \? ([.\d]+) : ([.\d]+)/);
  assert.match(program,/sand\(projected,cell\)/);
  const points=Array.from({length:position.count},()=>new THREE.Vector3());
  const check=(v,bed)=>{if(v.y<=bed(v.x,v.z)+.002) assert.fail('under sand at '+v.toArray());};
  const p=new THREE.Vector3();
  for(const folded of [true,false]){
    const bed=bedGeometry(folded);
    const bias=Number(folded?tall:low);
    assert.ok(bias<.14);
    for(let k=0;k<440;k++){
      const pose=makePose(k*.1+.05,folded);
      for(let i=0;i<position.count;i++){
        const [x,y,z]=pose.apply(position.getX(i),position.getY(i),position.getZ(i),
          mark.getX(i),mark.getY(i),mark.getZ(i));
        assert.ok(y-bed(x,z)>.26);
        let depth=y-floorY(x,z,folded);
        for(let j=0;j<2;j++)depth=y-sampleSand(x+.3784*depth,z+.8378*depth,folded);
        const u=x+.3784*depth,v=z+.8378*depth;
        const surface=sampleSand(u,v,folded);
        assert.ok(abs(surface-bed(u,v))<.0001);
        points[i].set(u,surface+bias,v);
      }
      for(let j=0;j<index.count;j+=3){
        const a=points[index.getX(j)],b=points[index.getX(j+1)],c=points[index.getX(j+2)];
        check(p.copy(a).add(b).add(c).divideScalar(3),bed);
        check(p.lerpVectors(a,b,.5),bed);
        check(p.lerpVectors(b,c,.5),bed);
        check(p.lerpVectors(a,c,.5),bed);
      }
    }
  }
});
