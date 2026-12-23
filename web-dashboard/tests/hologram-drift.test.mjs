import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaults, marginInset, windowOpening } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';
import { movingThings } from './fixtures/hologram-clearance.mjs';
import { laptop, phone, shown } from './fixtures/hologram-flights.mjs';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { functionSource, program } from './glsl-float.mjs';
import { flung } from '../hologram/worlds/breakers-light.js';
import { bedrock } from '../hologram/worlds/canyon-shelves.js';
import { leafLanes, windblownLeaves } from '../hologram/worlds/canyon-leaves.js';
import { firstSwell, followingSwell, impactAge, wavePeriod } from '../hologram/worlds/coast-clock.js';
import { drift } from '../hologram/worlds/drift.js';
import { gulls } from '../hologram/worlds/port-gulls.js';
import { channel, deckhouse, half, tugArc, tugTops } from '../hologram/worlds/tug-clock.js';
import { embers } from '../hologram/worlds/volcano-embers.js';

const read = (shader,names,globals) => program(names.map(name=>functionSource(shader,name)),globals);
const spread = [[.05,.1,.2],[.5,.5,.5],[.95,.9,.98],[.2,.97,.03],[.8,.02,.7]];

test('A closer view adds motes one at a time and never removes one that was showing',() => {
  const mesh = drift({name:'Motes',count:50,density:100,uniforms:{},move:'',paint:''});
  const {rank,seed} = mesh.geometry.attributes;
  assert.equal(mesh.geometry.instanceCount,50);
  assert.deepEqual([rank.count,seed.count,seed.itemSize],[50,50,4]);
  for (let i=1; i<50; i++) assert.ok(rank.getX(i)>rank.getX(i-1));
  assert.ok(rank.getX(0)===0 && rank.getX(49)<1);
  assert.ok(seed.array.every(v=>v>0 && v<1));
  const hits = [];
  mesh.raycast(new THREE.Raycaster(),hits);
  assert.equal(hits.length,0);
  assert.equal(mesh.material.depthWrite,false);
  assert.equal(mesh.material.depthTest,true);
});

test('Embers leave the crater, sail over the lagoon and settle on its water',() => {
  const vent = [-2,43,-20];
  const flight = read(shader,['climb','belowGlass','emberAt'],{vent,brink:open});
  function run(fate,gone,swirl) { return flight.call('emberAt',[fate,gone,swirl,.6]); }
  for (const fate of spread) {
    assert.ok(run(fate,0,3).every((v,i)=>Math.abs(v-vent[i])<1e-5));
    const end = run(fate,1,3);
    assert.ok(Math.abs(end[1])<1e-4 && end[2]>=2 && end[2]<=68 && Math.abs(end[0])<=68);
    for (let k=1; k<20; k++) assert.ok(run(fate,k/20,k)[1]>0,'under water at '+k/20);
  }
  const high = spread.map(fate=>run(fate,2/3,0)[1]);
  assert.ok(Math.max(...high)>45 && Math.min(...high)>18,String(high));
});
const shader = embers({}).material.vertexShader, open = [0,-1,0,1e6];

const glasses = {
  Duo: {seat:{x:-5,y:395,z:406},mode:'duo',widthMm:110.93,heightMm:157.72,angle:123.3,bendRadius:3.1*360/(56.7*Math.PI),headShare:.55,viewResponse:'window'},
  Mac: {seat:{x:0,y:0,z:550},mode:'flat',window:true,widthMm:290.53,heightMm:188.93,angle:180,eyeY:0,eyeZ:550,headShare:.7},
};

for (const [device,shape] of Object.entries(glasses)) test(`An ember turns or goes out before its glow reaches the top of the glass on the ${device}`,t => {
  const {stage,passes,rig} = foldedWorld(t,exhibit('ring'));
  const config = {...defaults,...shape,auto:true,tabletop:true,gentle:true,reference:'margin'};
  const border = config.window ? windowOpening(config).halfHeight : config.heightMm/2-marginInset*config.widthMm;
  for (const inspect of [false,true]) {
    for (let i=0; i<2; i++) stage.frame(config,config.seat,1,14,true,500,{inspect});
    rig().root.updateMatrixWorld(true);
    const node = rig().root.getObjectByName('Drifting embers'), {camera,nearMm,farMm} = passes()[0];
    const {vent,brink} = node.material.uniforms;
    const [flight,free] = [brink.value.toArray(),open].map(edge=>read(shader,['climb','belowGlass','emberAt','inGlass'],{vent:vent.value.toArray(),brink:edge}));
    const view = new THREE.Matrix4().multiplyMatrices(camera.matrixWorldInverse,node.matrixWorld);
    const unit = Math.hypot(...view.elements.slice(0,3)), head = new THREE.Vector3();
    const cut = [], dimmed = [], bent = [], over = {flight:0,free:0};
    const height = at => { const point = head.fromArray(at).applyMatrix4(view); return point.z>-1 ? -Infinity : nearMm+(farMm-nearMm)*(point.applyMatrix4(camera.projectionMatrix).y+1)/2; };
    let shining = 0;
    for (let i=0; i<2400; i++) {
      const [a,b,c,u,size] = [.7549,.5698,.3247,.8191,.6711].map(step=>(i*step)%1), gone = u*(1.52-.52*u);
      const glow = 2.7*(.15+.26*size*size), fate = [a,b,c];
      const [at,loose] = [flight,free].map(path=>path.call('emberAt',[fate,gone,40*size,glow]));
      const light = flight.call('inGlass',[at,glow]), [x,y0,z] = free.call('emberAt',[fate,2/3-c*c/3,0,glow]);
      if (height(at)>border && light>.99) over.flight++;
      if (height(loose)>border && flight.call('inGlass',[loose,glow])>.99) over.free++;
      const room = flight.call('belowGlass',[[x,y0-.8*Math.sin(1),z-1.2]])-5*glow;
      if (room>5.9 && at.some((v,k)=>Math.abs(v-loose[k])>1e-3)) bent.push(`${loose.map(v=>v.toFixed(1)).join()} moved`);
      const middle = head.fromArray(at).applyMatrix4(view).clone(), top = middle.clone().setY(middle.y+glow*unit);
      if (middle.z>-1) continue;
      const line = `${at.map(v=>v.toFixed(1)).join()} shines ${light.toFixed(2)}`;
      const {y} = middle.applyMatrix4(camera.projectionMatrix), radius = top.applyMatrix4(camera.projectionMatrix).y-y;
      if (1-y<2*radius && light>.004) cut.push(line);
      if (1-y>7.5*radius && light<.99) dimmed.push(line);
      shining += Number(light>.99);
    }
    assert.deepEqual(cut,[],(inspect ? 'close' : 'wide')+': a glow is cut at the top of the glass');
    assert.deepEqual(dimmed,[],(inspect ? 'close' : 'wide')+': an ember away from the edge lost light');
    assert.deepEqual(bent,[],(inspect ? 'close' : 'wide')+': an ember with room above it left its path');
    assert.ok(shining>200,`only ${shining} embers keep their full light`);
    assert.ok(over.flight>over.free,`${inspect ? 'close' : 'wide'}: ${over.flight} embers shine over the border, ${over.free} on free paths`);
    t.diagnostic(`${inspect ? 'close' : 'wide'}: ${over.flight} over the border, ${over.free} on free paths`);
  }
});

test('Leaves follow the wind over the canyon rocks without passing through them',t => {
  const {scene} = foldedWorld(t,exhibit('stack'));
  const {geometry,material} = scene.getObjectByName('Windblown leaves');
  const sand = bedrock(scene.getObjectByName('Painted dunes').geometry);
  const stone = bedrock(scene.getObjectByName('Painted cliffs').geometry);
  const {lane,near,far,seed} = geometry.attributes;
  const four = (a,i)=>[a.getX(i),a.getY(i),a.getZ(i),a.getW(i)];
  let lowest = Infinity;
  for (let i=0; i<lane.count; i+=6) {
    const sky = read(material.vertexShader,['ridge','leafAt'],{lane:four(lane,i),near:four(near,i),far:four(far,i),seed:four(seed,i)});
    for (let k=0; k<=60; k++) {
      const [x,y,z] = sky.call('leafAt',[k/60,k*1.7+i]);
      const clearance = y-Math.max(sand(x,z),stone(x,z));
      lowest = Math.min(lowest,clearance);
      assert.ok(clearance>.25,`leaf ${i} is ${clearance} above the rock at ${x},${z}`);
    }
  }
  assert.ok(lowest<4,'every leaf flies too high: '+lowest);
});

test('Leaves stay low over open sand and climb a cliff before they reach it',() => {
  const cliff = x=>x>20 && x<30 ? 14 : 0;
  const heights = ground=>{
    const mesh = windblownLeaves({},leafLanes(ground)), {near,far} = mesh.geometry.attributes;
    return Array.from({length:near.count},(_,i)=>[near,far].flatMap(a=>[a.getX(i),a.getY(i),a.getZ(i),a.getW(i)]));
  };
  assert.ok(heights(()=>0).flat().every(h=>h===0));
  for (const ridge of heights(cliff)) {
    assert.deepEqual(ridge.map(h=>h===14),[false,false,false,false,true,true,false,false]);
  }
});

test('Flung drops leave the breaking wave, land on the water and never cut out in the air',() => {
  const parts = read(flung.move,['flungFrom','flungSpeed']);
  for (const fate of spread) for (const hang of [1.25,2.2,3.2]) {
    const from = parts.call('flungFrom',[fate,0]);
    const [x,y,z] = parts.call('flungSpeed',[fate,from,hang]);
    const at = t=>[from[0]+x*t,from[1]+t*(y-4.905*t),from[2]+z*t];
    assert.ok(Math.abs(at(hang)[1]-from[1])<1e-4);
    assert.ok(at(hang)[2]>=4 && at(hang)[2]<=58.01);
    assert.ok(at(hang/2)[1]>1.8);
  }
  const longest = 1.25+1.95+.47;
  for (const swell of [firstSwell,followingSwell]) for (let t=0; t<30; t+=.01) {
    if (impactAge(t,swell)<longest) assert.equal(Math.floor((t+swell)/wavePeriod),Math.floor((t-impactAge(t,swell)+swell+1e-6)/wavePeriod));
  }
  assert.ok(longest<wavePeriod);
});

test('Gulls trail the tug on its real course above the water',() => {
  const root = new THREE.Group();
  gulls({root,phase:{time:{value:0}},prepareView(){}});
  const sky = read(root.children[0].material.vertexShader,['golden','wakeAt','flight']);
  const point = new THREE.Vector2();
  for (let t=0; t<40; t+=1.7) {
    channel(point,tugArc(t));
    const [x,y] = sky.call('wakeAt',[tugArc(t),0]);
    assert.ok(Math.hypot(x-point.x,y-point.y)<1e-3);
  }
  const count = root.children[0].geometry.instanceCount;
  for (let i=0; i<count; i++) for (let t=0; t<120; t+=3.1) {
    const [x,y,z] = sky.call('flight',[i,t]), next = sky.call('flight',[i,t+.05]);
    assert.ok(y>2.2,`gull ${i} is ${y} above the water`);
    const pace = Math.hypot(next[0]-x,next[1]-y,next[2]-z)/.05;
    assert.ok(pace<12,`gull ${i} flies at ${pace}`);
    channel(point,tugArc(t));
    if (y<13) assert.ok(Math.hypot(x-point.x,z-point.y)<20);
  }
});

test('A gull keeps its place in the wake while the tug begins another lap',() => {
  const root = new THREE.Group(), point = new THREE.Vector2(), longest = 2**14, lap = 2*half;
  gulls({root,phase:{time:{value:0}},prepareView(){}});
  const sky = read(root.children[0].material.vertexShader,['wakeAt']);
  let furthest = 0;
  for (let laps=1; laps*lap<tugArc(longest); laps++) for (let step=-4; step<=4; step++) {
    const begun = Math.fround(laps*lap), arc = Math.fround(begun+step*2**(Math.floor(Math.log2(begun))-23));
    const [x,y] = sky.call('wakeAt',[arc,0]);
    channel(point,arc);
    furthest = Math.max(furthest,Math.hypot(x-point.x,y-point.y));
  }
  assert.ok(furthest<.01,`a gull is ${furthest.toFixed(2)} away from its place`);
});

test('The outline that the gulls keep clear of holds the whole tug',t => {
  const {rig,show} = shown(t,{kind:'beams',config:phone});
  show(0,0,0);
  const tug = rig().root.getObjectByName('Harbor tug'), {position} = tug.geometry.attributes, spot = new THREE.Vector3();
  let most = {out:0};
  for (let i=0; i<position.count; i++) {
    const {x,y,z} = spot.fromBufferAttribute(position,i).multiply(tug.scale).setY(spot.y+tug.position.y);
    const out = Math.min(...[...tugTops,deckhouse].map(([along,beam,top])=>Math.hypot(Math.max(0,Math.hypot(x-along,z)-beam),Math.max(0,y-top))));
    if (out>most.out) most = {out,at:[x,y,z].map(v=>v.toFixed(2)).join(' ')};
  }
  t.diagnostic(`${most.out.toFixed(2)} at ${most.at}`);
  assert.ok(most.out<=.3,`the tug stands ${most.out.toFixed(2)} outside its outline at ${most.at}`);
});

test('No gull in the wake touches the tug or the landing',t => {
  const followers = 10, wings = .76, seconds = 450, picture = .1;
  const [raised,low] = [phone,laptop].map(config=>shown(t,{kind:'beams',config}));
  for (const {show} of [raised,low]) show(0,0,0);
  const {root} = raised.rig(), tug = root.getObjectByName('Harbor tug');
  const sky = read(root.getObjectByName('Harbor gulls').material.vertexShader,['golden','wakeAt','flight']);
  const flown = Array.from({length:followers},()=>[]), aboard = Array.from({length:followers},()=>[]);
  const toTug = new THREE.Matrix4(), place = new THREE.Vector3();
  for (let clock=0; clock<seconds; clock+=picture) {
    raised.follow(clock,0,0);
    toTug.copy(tug.matrixWorld).invert().multiply(root.matrixWorld);
    for (let i=0; i<followers; i++) {
      place.fromArray(sky.call('flight',[i,clock]));
      flown[i].push(...place);
      aboard[i].push(...place.applyMatrix4(toTug));
    }
  }
  toTug.invert();
  const alongside = aboard.map(own=>new THREE.BufferAttribute(Float32Array.from(own),3).applyMatrix4(toTug).array);
  const near = [
    ['tug',alongside,movingThings(root,['Harbor tug'])],
    ['raised landing',flown,movingThings(root,['Harbor landing'])],
    ['low landing',flown,movingThings(low.rig().root,['Harbor landing'])],
  ].flatMap(([name,places,thing])=>places.map((points,i)=>[`gull ${i} and the ${name}`,thing.distance(Float32Array.from(points)).distance]));
  const touching = near.filter(([,apart])=>apart<wings).map(([pair,apart])=>`${pair}: ${apart.toFixed(2)}`);
  t.diagnostic(near.map(([pair,apart])=>`${pair}: ${apart.toFixed(2)}`).join(', '));
  assert.deepEqual(touching,[],`closer than the ${wings} a wing reaches`);
});
