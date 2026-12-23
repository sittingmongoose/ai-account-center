import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { plaza } from '../hologram/worlds/rain.js';

function kit() {
  const root = new THREE.Group(), phase = {time:{value:0},enabled:true,closeup:0};
  return {root, phase, tick(){}, detail(){}, animate(){}, prepareView(){}};
}


const city=kit();
const traffic=boulevard(city);
plaza(city,[],traffic.uniforms);
const ground=city.root.getObjectByName('Rain garden').material.fragmentShader;
const mist=city.root.getObjectByName('Boulevard mist').material.fragmentShader;

function smoothstep(a,b,x) {
  const v=Math.min(1,Math.max(0,(x-a)/(b-a)));
  return v*v*(3-2*v);
}

function field(source,name,...args) {
  const expression=source.match(new RegExp('float '+name+'\\s*=\\s*([^;]+)'))?.[1];
  assert.ok(expression,'Missing '+name);
  return Function('smoothstep',...args,'const {abs,max,min,exp,floor}=Math; const fract=x=>x-Math.floor(x); return '+expression).bind(null,smoothstep);
}

function districtAt(p){
  const extent=Math.hypot(p.x,p.y);
  const nearCourt=smoothstep(17,28,p.y)*(1-smoothstep(51,73,p.y));
  return field(ground,'district','extent','nearCourt','p')(extent,nearCourt,p);
}

test('Outlying streets stay outside the modeled avenue and its sidewalks',()=>{
  assert.ok(districtAt({x:68,y:-2})>.8);
  assert.ok(districtAt({x:-66,y:-52})>.9);
  for(const x of [35.54,36.46,-48.46,48.46,40]) {
    for(const y of [5.84,6.76,11,17.84,18.76]) {
      assert.equal(districtAt({x,y}),0,'Second street at '+[x,y]);
    }
  }
  for(const x of [27.97,30.1,32.9,35.54,36.46]) for(let y=-28;y<=38;y++) {
    assert.equal(districtAt({x,y}),0,'Second street at '+[x,y]);
  }
});

test('Distant car light and body enter together beyond the modeled traffic',()=>{
  const avenue=field(ground,'avenue','p','cross');
  const approach=(z,d)=>avenue({y:z},d);
  assert.ok(approach(-55,1.4)>.95);
  assert.equal(approach(-24,1.4),0);
  assert.equal(approach(-48,3.65),0);
  assert.ok(approach(-37,1.4)>0);
  assert.match(ground,/float chassis=avenue\*/);
});

test('The curb separates wheel water from the wet sidewalk',()=>{
  const source=ground.match(/float gutter\(float slope\) \{\s*return ([^;]+);/)[1];
  const test=Function('smoothstep','slope','const {abs}=Math;return '+source).bind(null,smoothstep);
  assert.equal(test(2.87),1);
  assert.ok(test(2.1)>.35);
  assert.equal(test(3.7),0);
  assert.equal(test(3.12),0);
  assert.ok(test(3.08)<test(3.04));
});

test('The actual car spill shader falls to zero at the curb, independently of material wetness',()=>{
  const multiplier=mist.match(/lit\s*=\s*headlamps\([^;]+?wet\)\s*(\*\s*\w+)?\s*;/);
  assert.ok(multiplier);
  const spill=multiplier[1]?field(mist,multiplier[1].slice(1).trim(),'slope'):()=>1;
  assert.equal(spill(1.7),1);
  assert.equal(spill(2.87),1);
  assert.ok(spill(3.05)>0&&spill(3.05)<1);
  assert.equal(spill(3.13),0);
  for(const sample of [3.53,3.59,4.32])assert.equal(spill(sample),0);
  assert.match(mist,/lit\s*=\s*headlamps\(coord,v,step\(9\.5,kind\),wet\)\*roadLight/);
  assert.match(mist,/depthAt\(paving,clock\)/);
});

test('Glazed paving changes stone at mortar joints and never through an individual slab',()=>{
  const code=ground.match(/hash\(floor\((tile[^)]*)\)\)\.z/)[1];
  const tileId=Function('tile','return Math.floor('+code+')');
  for(let k=-12;k<12;k++){
    assert.equal(tileId(k-.49),tileId(k+.49));
    assert.notEqual(tileId(k+.49),tileId(k+.51));
  }
});

test('Distant headlights lead each car and red lamps trail it through both lane wraps',()=>{
  const avenue=ground.slice(ground.indexOf('float upstream='));
  const old=avenue.includes('vec3 beam=mix(');
  const previous=old ? field(avenue,'nose','phase','plate') : null;
  const front=old ? null : field(avenue,'whiteRange','axial');
  const rear=old ? null : field(avenue,'redRange','axial');
  const coord=old ? null : field(avenue,'axial','fraction','plate','upstream');
  const emit=old ? null : field(ground.slice(ground.indexOf('float lampLobe(')),'lobe','distance','wheel');
  const center=old ? null : field(avenue,'centerLine','cross');
  for(const upstream of [0,1]) for(const jitter of [0,.2,.8,1]){
    const sign=2*upstream-1;
    const at=(fraction)=>{
      if(old){
        const d=Math.abs(previous(fraction,{x:jitter}));
        const v=Math.exp(-2.79*d);
        return [upstream*v,(1-upstream)*v];
      }
      const x=coord(fraction,{x:jitter},upstream);
      return [emit(front(x),0),emit(rear(x),0)];
    };
    const trace=Array.from({length:512},(_,i)=>at(i/511));
    const peak=channel=>Math.max(...trace.map(p=>p[channel]));
    const location=channel=>trace.findIndex(p=>p[channel]===peak(channel))/511;
    assert.ok(peak(1-upstream)>.9,'Visible end keeps its lamps');
    assert.ok(peak(upstream)>.9,'Opposite end must also light for lane '+upstream);
    assert.ok(Math.abs((location(0)-location(1))*sign/.077-2.46)<.06);
    for (const channel of [0,1]) {
      assert.equal(trace[0][channel],0);
      assert.equal(trace.at(-1)[channel],0);
    }
    assert.equal(center(0),0);
    assert.equal(center(1.43),1);
    assert.ok(Math.abs(coord((location(0)+location(1))*.5,{x:jitter},upstream))<.02);
  }
  assert.match(avenue,/stripe\(axial,1\.11,/);
  assert.match(avenue,/vec3\(\.78,\.85,1\.\)\*lampLobe\(whiteRange,wheel\)/);
  assert.match(avenue,/vec3\(1\.,\.073,\.012\)\*lampLobe\(redRange,wheel\)/);
});

test('Distant lights enclose painted roofs and glazing on both sides of each street',()=>{
  const street=ground.slice(ground.indexOf('vec4 blockCars('),ground.indexOf('vec3 sideStreets('));
  const main=ground.slice(ground.indexOf('float upstream=step(31.5'));
  const car=ground.slice(ground.indexOf('vec3 saloon('),ground.indexOf('vec4 blockCars('));
  const roof=car.includes('float crown=')?field(car,'crown','rx','ry','f'):()=>0;
  const glazing=car.includes('float glazing=')?field(car,'glazing','rx','ry','f'):()=>0;
  const ry=car.includes('float rx=')?Function('car','const abs=Math.abs;return '+car.match(/ry=([^;]+)/)[1]):()=>0;
  const coord=field(main,'axial','fraction','plate','upstream');
  const close=field(main,'whiteRange','axial');
  const far=field(main,'redRange','axial');
  for(const upstream of [0,1]) for(const dx of [0,.25,.5,.75,1]){
    const plate={x:dx};
    const mid=coord(.35+.29*dx,plate,upstream);
    assert.ok(Math.abs(mid)<1e-5);
    for(const scale of [.035,.12,.24]){
      assert.ok(roof(.1,ry({y:mid/1.11}),scale)>.96,'no roof between the lamps');
      assert.equal(roof(.1,ry({y:1.1}),scale),0);
      assert.ok(glazing(.1,ry({y:.42}),scale)>.84);
    }
    const face=mid+1.23;
    assert.ok(close(face)<1e-5&&far(-face)<1e-5);
    assert.ok(far(face)>2.4&&close(-face)>2.4);
  }
  const beam=field(street,'beam','axle');
  const tail=field(street,'tail','axle');
  const hull=field(street,'hull','axle','gap','roundoff','f');
  const coat=field(street,'coat','along','side','row');
  for(const side of [0,1]) for(let row=-8;row<=8;row++){
    const center=(row+.5-.27*side)/.058;
    for(const t of [-.62,-.22,0,.22,.62]){
      assert.equal(coat(center+t,side,row),coat(center,side,row));
      assert.ok(hull(t,.98,.07,.34)===0);
      if(!t) assert.ok(hull(t,0,0,.03)===1);
    }
    assert.ok(beam(.62)>.98&&tail(-.62)>.98);
    assert.ok(beam(-.62)<.06&&tail(.62)<.06);
  }
  assert.match(street,/saloon\(local,coat,footprint\/\.226\)\*hull/);
  assert.match(main,/saloon\(local,plate.b,softness\/\.53\),chassis\*corners/);
});
