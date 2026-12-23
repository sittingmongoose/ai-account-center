import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { routes, laneSpeed, track, density, stride, roadFill } from '../hologram/worlds/traffic-routes.js';
import { artwork } from '../hologram/worlds/artwork.js';
import { roadWater, wake, roadSound, axlePressure } from '../hologram/worlds/tyre-water.js';
import { ramp } from '../hologram/worlds/motion-phase.js';
import { projectWake } from './fixtures/hologram-wake.mjs';

const constant=name=>Number(wake.match(new RegExp(`const float ${name} = ([^;]+);`))[1]);
const [wakeLife,outerSpeed,rippleSpan]=['wakeLife','outerSpeed','rippleSpan'].map(constant);
const flankAt=aa=>track+.104+wakeLife*outerSpeed+Math.max(.061+wakeLife*.095+aa,rippleSpan);
const [,axisList,laneList]=wake.match(/vec4 lanes = abs\(vec4\(([^)]*)\)-vec4\(([^)]*)\)\);/);
const axes=axisList.split(','),lanes=laneList.split(',').map(Number);
const vector=name=>wake.match(new RegExp(`ivec4 ${name} = ivec4\\(([^)]*)\\);`))[1].split(',').map(Number);
const [first,count]=[vector('first'),vector('count')];
const margin=Number(wake.match(/if \(lanes\[r\]>flank([+-][^)]+)\) continue;/)[1]);

function street() {
  const ticks=[],phase={time:{value:0},enabled:true,closeup:0};
  const kit={root:new THREE.Group(),phase,tick:f=>ticks.push(f),detail(){},animate(){}};
  const {cars,uniforms}=boulevard(kit);
  return {cars,uniforms,at(t){ phase.time.value=t; for (const f of ticks) f(t); }};
}

test('Each wake lane covers exactly the cars the boulevard drives on it, at every time',()=>{
  const {cars,uniforms,at}=street();
  assert.equal(routes.length,4);
  assert.deepEqual(count,routes.map(([,,,times])=>times.length));
  assert.equal(first[0],1);
  for (let r=1;r<4;r++) assert.equal(first[r],first[r-1]+count[r-1]);
  assert.equal(first[3]+count[3]-1,cars.length);
  assert.equal(uniforms.traffic.value.length,cars.length+1);
  for (const t of [0,3.7,12.05,24.7,41.3,58]) {
    at(t);
    for (let r=0;r<4;r++) for (let i=first[r];i<first[r]+count[r];i++) {
      const car=cars[i-1],point=uniforms.traffic.value[i];
      assert.equal(car.path,r);
      assert.equal(axes[r],car.dx ? 'p.y' : 'p.x');
      assert.equal(Math.fround(car.dx ? point.y : point.x),Math.fround(lanes[r]));
    }
  }
});

function normalized(vx,vy,ulps) {
  const f=Math.fround,speed=f(Math.sqrt(f(f(vx*vx)+f(vy*vy))));
  const scale=1+ulps*2**-23;
  return [f(f(vx/speed)*scale),f(f(vy/speed)*scale)];
}

test('A skipped lane never holds a car that the per-car flank test would keep',()=>{
  const {uniforms}=street();
  for (let r=0;r<4;r++) {
    const [vx,vy]=uniforms.velocity.value[first[r]].toArray();
    for (const ulps of [-4,0,4]) {
      const [fx,fy]=normalized(vx,vy,ulps);
      for (const aa of [.004,.02,.06,.15,1.2,4.6]) {
        const flank=Math.fround(flankAt(aa));
        for (const step of [1e-6,1e-4,1e-3,.5]) for (const sign of [-1,1]) {
          const lateral=Math.fround(sign*(flank+margin+step));
          const offset=axes[r]==='p.y' ? [3.1,lateral] : [lateral,-2.7];
          const z=Math.fround(Math.fround(offset[0]*-fy)+Math.fround(offset[1]*fx));
          assert.ok(Math.abs(z)>flank,`lane ${r} skips |z|=${Math.abs(z)} within flank ${flank}`);
        }
      }
    }
  }
});

test('The lane scan keeps every contributing car while visiting far fewer cars on the street',()=>{
  const {cars,uniforms,at}=street();
  const rearAxle=-1.415*.803,frontAxle=1.435*.803;
  const scan=(slack,laneValues=lanes)=>{
    let kept=0,missed=0,visited=0,points=0;
    for (const t of [1.3,7.9,13.4,20.2,33.6,47.1]) {
      at(t);
      for (const aa of [.004,.02,.15]) {
        const flank=flankAt(aa),bow=frontAxle+.104+Math.max(.061+aa,rippleSpan);
        const span=Math.max(bow,wakeLife*Math.max(...routes.map(([dx])=>laneSpeed(dx)))-rearAxle);
        for (let x=-60;x<=60;x+=.73) for (let y=-36;y<=48;y+=.41) {
          if (Math.min(Math.abs(y-11),Math.abs(x-31.5))>1.4+flank) continue;
          points++;
          const near=laneValues.map((lane,r)=>Math.abs((axes[r]==='p.y' ? y : x)-lane)<=flank+slack);
          for (let r=0;r<4;r++) if (near[r]) visited+=count[r];
          for (const [k,car] of cars.entries()) {
            const [cx,cy,fade]=uniforms.traffic.value[k+1].toArray();
            const [vx,vy]=uniforms.velocity.value[k+1].toArray();
            const speed=Math.hypot(vx,vy),ox=x-cx,oy=y-cy;
            if (fade<=0 || ox*ox+oy*oy>span*span+flank*flank) continue;
            const along=(ox*vx+oy*vy)/speed,across=(-ox*vy+oy*vx)/speed;
            if (along>bow || along<rearAxle-speed*wakeLife || Math.abs(across)>flank) continue;
            kept++;
            if (!near[car.path]) missed++;
          }
        }
      }
    }
    return {kept,missed,visited,points};
  };
  const shipped=scan(margin);
  assert.ok(shipped.kept>1000);
  assert.equal(shipped.missed,0);
  assert.ok(shipped.visited<.55*12*shipped.points,`visited ${shipped.visited/shipped.points} cars per pixel`);
  assert.ok(scan(-.25).missed>0);
  assert.ok(scan(margin,[lanes[1],lanes[0],lanes[2],lanes[3]]).missed>0);
});

test('Front and rear axles share one exact track height behind the car and fetch their own ahead of it',()=>{
  const fetches={n:0};
  const height=(x,z)=>.05*Math.sin(3.1*x)+.04*Math.cos(4.3*z+.2*x);
  const depth=(x,t,z)=>t===-1e9 ? (fetches.n++,height(x,z)) : .16+.004*t;
  const project=(source,i)=>projectWake(roadWater,source.replace('roadHeight(contact)','depthAt(contact,-1e9,tire)'),ramp,laneSpeed(1),i);
  const unshared=wake.replace('abreast.y==0.','true');
  const leading=wake.replace('!trailing || abreast.y==0.','abreast.y==0.');
  assert.notEqual(unshared,wake);
  assert.notEqual(leading,wake);
  const run=(source)=>{
    const channels=[0,1,2,3].map(i=>project(source,i));
    fetches.n=0;
    const values=[];
    for (const speed of [laneSpeed(0),laneSpeed(1)]) for (const aa of [.006,.05,.2]) {
      for (let k=0;k<900;k++) {
        const x=-8.4+10.2*((k*389)%901)/901,z=-2.7+5.4*k/899;
        for (const channel of channels) values.push(channel(x,z,aa,speed,depth,1,1,1.2));
      }
    }
    return {values,fetches:fetches.n};
  };
  const shared=run(wake),direct=run(unshared),wrong=run(leading);
  assert.deepEqual(shared.values,direct.values);
  assert.ok(shared.values.some(v=>v!==0));
  assert.ok(shared.fetches<.9*direct.fetches,`${shared.fetches} vs ${direct.fetches} height fetches`);
  assert.ok(wrong.values.some((v,i)=>v!==direct.values[i]));
});

test('Road spray sound matches the pressure of every wheel of each audible car exactly',()=>{
  const {cars,at}=street();
  const views=[x=>({x:x*.011,y:0,z:x*.021}),x=>({x:x*.02-.3,y:.2,z:-x*.017}),()=>undefined];
  let audible=0;
  for (let i=0;i<1500;i++) {
    const t=i*.0371;
    at(t);
    for (const view of views) {
      const kit={phase:{},soundPoint:(_,x)=>view(x)};
      roadSound(kit,cars,t);
      let pan=0,energy=0;
      for (const car of cars) {
        const point=car.fade && view(car.x);
        if (!point) continue;
        const distance=Math.max(Math.abs(point.x),Math.abs(point.y));
        if (distance>=1.08) continue;
        const pass=car.fade*(1-THREE.MathUtils.smoothstep(distance,.72,1.08))/(1+point.x*point.x*2);
        const splash=(axlePressure(car,0,t)*.27+axlePressure(car,1,t)*.23)*pass*(car.dx ? 1 : .85);
        energy+=splash*splash;
        pan+=splash*splash*point.z;
      }
      assert.ok(Object.is(kit.phase.soundLevels[0],energy>1e-6 ? pan/energy : 0));
      assert.ok(Object.is(kit.phase.soundLevels[1],Math.min(1,Math.sqrt(energy)*.78)));
      if (kit.phase.soundLevels[1]>0) audible++;
    }
  }
  assert.ok(audible>1500);
});

test('Each wheel pressure sample pairs where the tyre was with the tide at that same moment',()=>{
  const {cars,at}=street();
  const data=atob(artwork.tyreHeights),{lerp,smoothstep}=THREE.MathUtils;
  const wetness=(start,along,level)=>{
    const pos=along*density+stride/2,i=Math.floor(pos),f=pos-i,a=start+i,b=a+stride;
    return smoothstep(level-lerp(data.charCodeAt(a),data.charCodeAt(a+1),f)/416,-.014,.18)
      +smoothstep(level-lerp(data.charCodeAt(b),data.charCodeAt(b+1),f)/416,-.014,.18);
  };
  const expected=(car,axle,t)=>{
    const sign=car.dx+car.dz,speed=sign*laneSpeed(car.dx);
    const p=(car.dx ? car.x : car.z)+sign*[1.435*.803,-1.415*.803][axle];
    return Math.max(...[[0,1],[.13,.89],[.26,.68]].map(([lag,weight])=>
      weight*wetness(2*car.path*stride,p-speed*lag,.185+.41*roadFill(t-lag))));
  };
  let lagged=0;
  for (let i=0;i<900;i++) {
    const t=.4+i*.0331;
    at(t);
    for (const car of cars) for (const axle of [0,1]) {
      const value=axlePressure(car,axle,t);
      assert.ok(Object.is(value,expected(car,axle,t)),`car ${car.path}/${car.crossing} axle ${axle} at ${t}`);
      if (value!==wetness(2*car.path*stride,(car.dx ? car.x : car.z)+(car.dx+car.dz)*[1.435*.803,-1.415*.803][axle],.185+.41*roadFill(t))) lagged++;
    }
  }
  assert.ok(lagged>100);
});
