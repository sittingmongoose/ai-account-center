import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { plaza } from '../hologram/worlds/rain.js';
import { roadWater } from '../hologram/worlds/tyre-water.js';
import { runways, endWall } from '../hologram/worlds/passage.js';
import { laneSpan, junctionX, junctionZ } from '../hologram/worlds/traffic-routes.js';
import { program, functionSource } from './glsl-float.mjs';

const f=Math.fround;
const road=program([functionSource(roadWater,'roadSlope'),functionSource(roadWater,'gutter')]);
const slopeAt=(x,z)=>road.call('roadSlope',[[f(x),f(z)]]);
const gutterAt=slope=>road.call('gutter',[slope]);
const opensIntoPaintedAvenue=({dz})=>dz<0;
const ends=runways.map(([dx,dz,x,z])=>({
  dx,dz,center:dx ? junctionZ : junctionX,
  wall:dx*x+dz*z+laneSpan(dx)/2-endWall,
  name:dx ? (dx<0 ? 'west' : 'east') : (dz<0 ? 'south' : 'north'),
}));
const closedEnds=ends.filter(end=>!opensIntoPaintedAvenue(end));
const pointOn=({dx,dz,center},along,across)=>dx ? [dx*along,center+across] : [center+across,dz*along];
const farBlur=.3;

function street() {
  const root=new THREE.Group(), phase={time:{value:0},enabled:true,closeup:0};
  const kit={root,phase,tick(){},detail(){},animate(){}};
  const {uniforms}=boulevard(kit);
  plaza(kit,[],uniforms);
  const shaders=[];
  root.traverse(node=>{ if(node.material?.fragmentShader) shaders.push(node.material.fragmentShader); });
  return {floor:root.getObjectByName('Rain garden').material.fragmentShader,shaders};
}

function thresholds() {
  const {floor,shaders}=street();
  assert.ok(floor.includes(roadWater));
  assert.match(floor,/float slope = roadSlope\(p\);/);
  const lane=+floor.match(/float lane = 1\.-smoothstep\([\d.]+,([\d.]+),slope\);/)[1];
  const paint=+floor.match(/if\(slope<([\d.]+)\+softness\)/)[1];
  const lamps=shaders.filter(source=>source.includes('roadLight'));
  assert.ok(lamps.length>0);
  const light=lamps.map(source=>{
    assert.ok(source.includes(roadWater));
    assert.match(source,/float slope=roadSlope\(paving\);/);
    return +source.match(/float roadLight=1\.-smoothstep\([\d.]+,([\d.]+),slope\);/)[1];
  });
  return {lane,paint,light:Math.max(...light)};
}

test('Painted road, gutters, standing water and headlamp light end at every closed pass-under wall',()=>{
  const {lane,paint,light}=thresholds();
  assert.deepEqual(closedEnds.map(e=>e.name).sort(),['east','north','west']);
  const leaks={asphalt:[],paint:[],light:[],gutter:[]};
  let checked=0;
  for(const end of closedEnds){
    for(const past of [.01,.1,.5,1,2,4,8,16,32,64]){
      for(let across=-3.4;across<=3.4;across+=.17){
        const [x,z]=pointOn(end,end.wall+past,across);
        const slope=slopeAt(x,z);
        const where=`${past} past the ${end.name} end wall at ${x.toFixed(2)},${z.toFixed(2)}`;
        if(slope<lane) leaks.asphalt.push(where);
        if(slope<paint+farBlur) leaks.paint.push(where);
        if(slope<light) leaks.light.push(where);
        if(gutterAt(slope)!==0) leaks.gutter.push(where);
        checked++;
      }
    }
  }
  assert.deepEqual(Object.entries(leaks).map(([kind,at])=>at.length ? `${kind} at ${at.length} of ${checked}, first ${at[0]}` : kind+' ends'),
    Object.keys(leaks).map(kind=>kind+' ends'));
  assert.ok(checked>1200);
});

test('Inside every wall and along the open south avenue the road band is unchanged',()=>{
  const [west,east]=[ends.find(e=>e.name==='west'),ends.find(e=>e.name==='east')];
  const north=ends.find(e=>e.name==='north');
  const band=(x,z)=>Math.min(Math.abs(f(f(z)-junctionZ)),Math.abs(f(f(x)-junctionX)));
  let checked=0,south=0;
  const sample=(x,z)=>{
    assert.equal(slopeAt(x,z),band(x,z),`road band moved at ${x},${z}`);
    checked++;
    if(z< -ends.find(e=>e.name==='south').wall) south++;
  };
  for(let x=.01-west.wall;x<east.wall;x+=1.13)for(let z=-120;z<north.wall;z+=1.13)sample(x,z);
  for(const end of closedEnds)for(const inside of [.01,.1,.5,2,8])for(let across=-3.4;across<=3.4;across+=.34){
    const [x,z]=pointOn(end,end.wall-inside,across);
    sample(x,z);
  }
  for(let along=30;along<=111;along+=.5)for(const across of [-3.2,-1.4,0,1.4,3.2])sample(junctionX+across,-along);
  assert.ok(checked>8000);
  assert.ok(south>700);
});

test('The tyre height bake and every road shader take the road end from one boundary',async()=>{
  const {roadSlope}=await import('../hologram/worlds/passage.js');
  assert.equal(typeof roadSlope,'function','passage.js gives the tyre bake no road boundary');
  let checked=0;
  for(let x=-120;x<=120;x+=.89)for(let z=-120;z<=120;z+=.89){
    assert.ok(Math.abs(roadSlope(x,z)-slopeAt(x,z))<1e-4,`bake and shader disagree at ${x},${z}`);
    checked++;
  }
  assert.ok(checked>70000);
});

test('Cross streets have a solid surface under their cars before the plaza blends away',()=>{
  const {floor}=street();
  const coverage=program([functionSource(floor,'streetCoverage')]);
  const weights=(district,framing,lane)=>coverage.call('streetCoverage',[f(district),f(framing),f(lane)]);
  const close=(a,b)=>assert.ok(Math.abs(a-b)<1e-5, `${a} differs from ${b}`);
  for(const framing of [.36,.5,.75,1]){
    let previous=[0,0];
    for(let i=0;i<=100;i++){
      const district=i/100;
      const [road,traffic]=weights(district,framing,1);
      assert.ok(road>=0 && road<=1 && traffic>=0 && traffic<=1);
      assert.ok(road>=previous[0] && traffic>=previous[1]);
      if(traffic>0) close(road,1);
      close(weights(district,framing,0)[0],district*framing);
      close(weights(district,framing,.5)[0],.5*(district*framing+road));
      previous=[road,traffic];
    }
    assert.deepEqual(weights(0,framing,1),[0,0]);
    assert.deepEqual(weights(1,framing,1),[1,1]);
  }
});
