import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { chaff } from '../hologram/worlds/farm-chaff.js';
import { groundHeight } from '../hologram/worlds/farm-relief.js';
import { funnelFoot, gustPace, inflow, inflowTwist, streamline, streamPoint } from '../hologram/worlds/farm-wind.js';
import { parasolRibs, parasols, ribEnd } from '../hologram/worlds/kyoto-site.js';
import { raindrops, splashGround } from '../hologram/worlds/raindrops.js';
import { layers } from '../hologram/worlds/crossing.js';

const field = {left:-12,right:12,back:-9,front:9}, lean = [.2,-.12], reach = 50, storeys = 3, stride = 3;
const shower = (runoff=[],stride=3) => raindrops({field,stride,lean,storeys,runoff,reach,rules:'',place:p=>p,uniforms:{},finish:''});
function fallsOf({site,spring}) {
  const falls = new Map();
  for (let i=0; i<site.count; i++) {
    const at = [site.getX(i),site.getY(i),...[0,1,2,3].map(k=>spring.getComponent(i,k))], key = at.join();
    if (!falls.has(key)) falls.set(key,{x:at[0],z:at[1],rim:at.slice(2,5),runs:at[5]===1,ranks:new Set(),storeys:[],droplets:[]});
    const fall = falls.get(key), part = site.getZ(i);
    fall.ranks.add(site.getW(i));
    if (part>0) fall.droplets.push(part); else fall.storeys.push(-part);
  }
  return [...falls.values()];
}
const aloftIn = ({site}) => Array.from({length:site.count},(_,i)=>i).filter(i=>site.getZ(i)<=0).length;

test('Every height of the field holds one large drop in each part of it, from the ground to the top',() => {
  const falls = fallsOf(shower().drops.geometry.attributes);
  for (const {ranks,storeys:levels} of falls) {
    assert.equal(ranks.size,1);
    assert.ok([...ranks][0]>0 && [...ranks][0]<1);
    assert.equal(new Set(levels).size,levels.length);
  }
  for (let storey=0; storey<storeys; storey++) for (const rise of [0,.5,.999]) {
    const shift = lean.map(slope=>slope*reach*(storey+rise));
    const drops = falls.filter(fall=>fall.storeys.includes(storey)).map(({x,z})=>[x+shift[0],z+shift[1]]);
    for (let x=field.left; x+2*stride<=field.right; x++) for (let z=field.back; z+2*stride<=field.front; z++) {
      assert.ok(drops.some(([dx,dz])=>dx>=x && dx<=x+2*stride && dz>=z && dz<=z+2*stride),`no drop near ${x} ${z}, ${storey+rise} up`);
    }
    const inside = drops.filter(([dx,dz])=>dx>=field.left && dx<=field.right && dz>=field.back && dz<=field.front).length;
    const even = (field.right-field.left)*(field.front-field.back)/stride**2;
    assert.ok(Math.abs(inside/even-1)<.3,`${inside} drops ${storey+rise} up, ${even} expected`);
  }
});

test('A drop that reaches the ground of the field splashes there, and one that is still higher up does not',() => {
  const falls = fallsOf(shower().drops.geometry.attributes);
  for (const {storeys:levels,droplets} of falls) assert.deepEqual(droplets,levels.includes(0) ? [1,2,3] : []);
  assert.ok(falls.some(({storeys:levels})=>!levels.includes(0)) && falls.some(({storeys:levels})=>levels.includes(0)));
});

test('A splash on bare ground is drawn once with the ground, and everything else once with the air',() => {
  const {drops,splashes} = shower([[1,8,2]]);
  assert.equal(drops.material,splashes.material);
  assert.ok(splashes.renderOrder===layers.held && drops.renderOrder>layers.airspace && drops.renderOrder<layers.glass);
  const whole = drops.geometry.attributes, landing = splashes.geometry.attributes, aloft = aloftIn(whole);
  assert.equal(drops.geometry.instanceCount,whole.site.count);
  assert.equal(splashes.geometry.instanceCount,whole.site.count-aloft);
  assert.ok(Array.from({length:landing.site.count},(_,i)=>landing.site.getZ(i)).every(part=>part>0));
  for (const name of ['site','spring']) {
    assert.equal(landing[name].array.buffer,whole[name].array.buffer);
    assert.deepEqual(landing[name].array,whole[name].array.slice(4*aloft));
  }
  const rule = splashGround.replace(/bool (\w+)\(/g,'function $1(').replace('float level,bool landed','level,landed');
  const shown = new Function('position','level','landed',rule+'return splashes(level,landed);');
  const height = mesh => {
    const {position} = mesh.geometry.attributes;
    const levels = new Set(Array.from({length:position.count},(_,i)=>position.getZ(i)));
    assert.equal(levels.size,1);
    return {z:[...levels][0]};
  };
  for (const [level,landed,owner] of [[0,true,splashes],[.01,true,splashes],[.4,true,drops],[9,true,drops],[0,false,drops],[9,false,drops]]) {
    for (const mesh of [drops,splashes]) assert.equal(shown(height(mesh),level,landed),mesh===owner,level+' '+landed);
  }
});

test('The triangle of a ground splash holds its whole round drop',() => {
  const {position} = shower().splashes.geometry.attributes;
  const corners = [0,1,2].map(i=>new THREE.Vector2(position.getX(i),position.getY(i)));
  for (const [i,a] of corners.entries()) {
    const b = corners[(i+1)%3], along = b.clone().sub(a).normalize();
    assert.ok(along.cross(a.clone().negate())>=1-1e-4);
  }
});

test('A closer view reveals more drops without moving the ones already falling',() => {
  const {site} = shower([],1).drops.geometry.attributes;
  const shown = share => new Set(Array.from({length:site.count},(_,i)=>i).filter(i=>site.getZ(i)<=0 && site.getW(i)<=share));
  const wide = shown(.2), near = shown(.8);
  assert.ok(near.size>3*wide.size && wide.size>0);
  for (const i of wide) assert.ok(near.has(i));
});

test('Water leaves every rib of every umbrella from the rim it runs down to',() => {
  const rims = parasols.flatMap(shape=>Array.from({length:parasolRibs},(_,i)=>ribEnd(shape,i)));
  const running = fallsOf(shower(rims).drops.geometry.attributes).filter(({runs})=>runs);
  assert.equal(running.length,rims.length);
  for (const rim of rims) {
    const fall = running.filter(({rim:at})=>rim.every((value,i)=>Math.abs(at[i]-value)<1e-5));
    assert.equal(fall.length,1);
    assert.deepEqual([fall[0].storeys,fall[0].droplets,[...fall[0].ranks]],[[0],[1,2,3],[0]]);
  }
  assert.equal(new Set(running.map(({x,z})=>x+':'+z)).size,rims.length);
});

test('Following a wind lane leads into the funnel at the slant of the storm',() => {
  for (const [x,z] of [[-70,40],[-30,8],[24,60],[60,30],[75,-5]]) {
    const [reach,lane] = streamline(x,z);
    const back = streamPoint(reach,lane);
    assert.ok(Math.hypot(back[0]-x,back[1]-z)<1e-9);
    for (let r=reach; r>9; r-=2) {
      const here = streamPoint(r,lane), next = streamPoint(r-1e-4,lane);
      const inward = [funnelFoot[0]-here[0],funnelFoot[1]-here[1]].map(v=>v/r);
      const wind = [inward[0]+inward[1]*inflowTwist,inward[1]-inward[0]*inflowTwist];
      const step = [next[0]-here[0],next[1]-here[1]];
      const angle = Math.acos(Math.min(1,(step[0]*wind[0]+step[1]*wind[1])/Math.hypot(...step)/Math.hypot(...wind)));
      assert.ok(angle<1e-3,'lane turned '+angle);
    }
  }
});

test('A gust on the wheat keeps its shape while it closes on the funnel',() => {
  const weave = inflow.match(/gustWeave=vec2\(([\d.]+),([\d.]+)\)/).slice(1).map(Number);
  const pattern = (x,z,t) => {
    const [r,lane] = streamline(x,z);
    return [weave[0]*(r+gustPace*t),weave[1]*lane];
  };
  for (const [x,z] of [[-60,30],[10,50],[70,20]]) {
    const [r,lane] = streamline(x,z);
    const later = streamPoint(r-gustPace*.5,lane);
    const a = pattern(x,z,3), b = pattern(...later,3.5);
    assert.ok(Math.hypot(a[0]-b[0],a[1]-b[1])<1e-9);
    assert.ok(Math.hypot(later[0]-funnelFoot[0],later[1]-funnelFoot[1])<r);
  }
});

test('Straw and dust start across the field and ride above the ground to the funnel',() => {
  const {straw,dust} = chaff({},'');
  assert.deepEqual([straw,dust].map(({geometry})=>geometry.instanceCount),[360,40]);
  assert.equal(straw.material,dust.material);
  const starts = [];
  for (const mesh of [straw,dust]) for (let i=0, {path,ground,trait}=mesh.geometry.attributes; i<path.count; i++) {
    assert.equal(trait.getX(i),Number(mesh===dust));
    const [reach,lane,time] = [path.getX(i),path.getY(i),path.getZ(i)];
    starts.push(streamPoint(reach,lane));
    assert.ok(time>0 && (reach-12)/time<18);
    assert.ok(trait.getY(i)>=.5 && trait.getY(i)<=9.6);
    for (let j=0; j<4; j++) {
      const at = streamPoint(reach+(12-reach)*j/3,lane);
      assert.ok(Math.abs(ground.getComponent(i,j)-groundHeight(...at))<.02);
    }
  }
  const box = new THREE.Box2().setFromPoints(starts.map(p=>new THREE.Vector2(...p)));
  assert.ok(box.min.x<-60 && box.max.x>60 && box.max.y>60);
  for (const {geometry} of [straw,dust]) geometry.dispose();
  straw.material.dispose();
});
