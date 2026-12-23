import assert from 'node:assert/strict';
import test, { after } from 'node:test';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { inflateRawSync } from 'node:zlib';
import { Session } from 'node:inspector';
import * as THREE from 'three';
import { defaultEye, defaults, landscapeScale } from '../hologram/projection.js';
import { createWorld } from '../hologram/stage.js';
import { artwork } from '../hologram/worlds/artwork.js';
import { volcanic } from '../hologram/worlds/volcanic.js';
import { crown as lagoonCrown } from '../hologram/worlds/lagoon-crown.js';
import { architecture } from '../hologram/worlds/architecture.js';
import { exhibit } from './browser/optics/samples.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';

const elevation=Math.atan2(400,450);
const realSeat=(distance,side)=>({x:side*Math.min(150,distance*.25),y:distance*Math.sin(elevation),z:distance*Math.cos(elevation)});
const deviceEye={x:0,y:260,z:350};
const deviceConfig=(angle,widthMm)=>({mode:'duo',tabletop:true,eyeX:0,eyeY:260,eyeZ:350,angle,widthMm,heightMm:157.72,hinge:.5});
const shareLayouts=[[100],[62,38],[31,22,14,11,8,6,5,3],[41,22,13,9,7,4,2,1,1]];
const landscape=landscapeScale({ ...defaults, mode:'duo' }, {kind:'ring'}, { bottom: 860, height: 1000 });
const settledDigest='495e54e956523966f39d85037da4e8b2aca4a8cd3ed382653be8fa7171d6ea7f';
const risingSeatDigest='b079db8666c5dfa517ab0e7a6e6f300995a38d4a8603720c388b54c320dd4b46';
const risingEyeDigest='77b7f17eff9f0447f53ef7a34f68c3989ca63e693ca16ae806587d90334bc354';
const realStageDigest='a34d1413dc8ee71789a0eed7811e53829abd451edd192b7b5fa68a47b281325f';
const mirroredStageDigest='a48db0b548a9ff579f80be56f7f7bc26a2df06527199264524f831000a76fa05';
const mirroredSeatDigest='70357b7078485997cb3b675ccbc03d5a831896a07118f306706b9835d8fa05f9';
const rescaleDigest='ee45c5023b0cd839843f1130abe8d5f69b733b16df71976afb0960c086abc94c';
const resizedDigest='37735b9478271a3e54064330b6b49461ee05256c733c3f87fb8e3b0546a65544';
const settleBudget={touches:230,sweeps:799,steps:10672,screens:740,cells:4810};
const runBudget={touches:31830,sweeps:177138,steps:267250,screens:629740,cells:2975018};
const contact=.25;
const rescaleBudget={screens:112,sweeps:505,touches:512,cells:8137};

const session=new Session();
session.connect();
const inspect=(method,params)=>{
  let reply;
  session.post(method,params,(error,result)=>{
    if (error) throw error;
    reply=result;
  });
  return reply;
};
inspect('Profiler.enable');
inspect('Profiler.startPreciseCoverage',{callCount:true,detailed:true});
after(()=>{
  inspect('Profiler.stopPreciseCoverage');
  inspect('Profiler.disable');
  session.disconnect();
});
const volcanicUrl=new URL('../hologram/worlds/volcanic.js',import.meta.url).href;
const cellRead=readFileSync(new URL(volcanicUrl),'utf8').indexOf('if (grid[c*size+b]>high)');

function cellsRead() {
  let cells=0, sites=0;
  for (const script of inspect('Profiler.takePreciseCoverage').result) if (script.url===volcanicUrl) for (const {functionName,ranges} of script.functions) if (functionName==='above') {
    let inner=null;
    for (const range of ranges) if (range.startOffset<=cellRead&&cellRead<range.endOffset&&(!inner||range.endOffset-range.startOffset<inner.endOffset-inner.startOffset)) inner=range;
    if (inner) {
      sites++;
      cells+=inner.count;
    }
  }
  assert.ok(sites<=1,'the height-field cell read is measured more than once');
  return cells;
}

function surveysRun() {
  let calls=0;
  for (const script of inspect('Profiler.takePreciseCoverage').result) if (script.url===volcanicUrl) for (const {functionName,ranges} of script.functions) if (functionName==='survey') calls+=ranges[0].count;
  return calls;
}

function build(t,values,{rootScale=1,unit,plant,resize}={}) {
  const root=new THREE.Group(), phase={enabled:true}, frames=[], views=[], cleanup=[], solid={ground:null};
  const items=values.map((value,id)=>({value,id,text:String(value),label:'Model '+id,share:value+'%'}));
  const crown=artwork.crown;
  artwork.crown=(T,kit,reading,light)=>{
    plant?.(kit.root.getObjectByName('Crater Cove'));
    const made=crown(T,kit,reading,light), move=made.move;
    made.move=(eye,local,ground)=>{
      solid.ground??=ground;
      if (resize) reading.scale.multiplyScalar(resize());
      return move.call(made,eye,local,ground);
    };
    return made;
  };
  try {
    volcanic({
      root, phase, exhibit:{items,max:100}, selected:0, style:'cinematic',
      animate:fn=>frames.push(fn), tick:()=>{}, prepareView:fn=>views.push(fn),
      pick:()=>{}, release:fn=>cleanup.push(fn), color:()=>0x2dc0d3,
      label:(text,width,height)=>new THREE.Mesh(new THREE.PlaneGeometry(width,height),new THREE.MeshBasicMaterial()),
    });
  } finally {
    artwork.crown=crown;
  }
  t.after(()=>cleanup.forEach(fn=>fn()));
  root.scale.setScalar(rootScale);
  if (unit) phase.scale={value:unit};
  function frame(time,angle,viewer) {
    phase.folded=true;
    root.rotation.y=angle;
    for (const fn of frames) fn(time);
    const {x,y,z}=viewer??defaultEye();
    const local=root.worldToLocal(new THREE.Vector3(x,y,z).divideScalar(landscape).sub(new THREE.Vector3(0,0,26)));
    for (const fn of views) fn(local);
    root.updateMatrixWorld(true);
  }
  const solids=()=>{
    const meshes=[];
    root.getObjectByName('Crater Cove').traverse(node=>{if (node.isMesh && node.layers.isEnabled(2)) meshes.push(node);});
    return meshes;
  };
  return {root,phase,frame,solid,solids,dial:root.getObjectByName('Share dial')};
}

function plantedCrown(t,vertices,{half=1,height=1,widthMm=110.93}={}) {
  const away=1000, geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices.map((value,k)=>k%3?value:value+away),3));
  const terrain=new THREE.Mesh(geometry,new THREE.MeshBasicMaterial());
  terrain.layers.enable(2);
  const {phase:world,frame,solid,solids}=build(t,shareLayouts[1],{plant:bay=>bay.add(terrain)});
  world.config={tabletop:true,seat:realSeat(550,0),angle:125};
  frame(1,0,realSeat(550,0));
  assert.ok(solids().includes(terrain));
  for (const mesh of solids()) if (mesh!==terrain) assert.ok(new THREE.Box3().setFromObject(mesh).max.x<away/2,`${mesh.name}: Crater Cove ground reaches the planted terrain`);
  const root=new THREE.Group(), reading=new THREE.Group();
  root.position.x=away;
  const caldera=new THREE.Mesh(new THREE.BoxGeometry(2*half,2*height,2*half),new THREE.MeshBasicMaterial());
  caldera.name='Caldera';
  reading.add(caldera);
  root.add(reading);
  const phase={enabled:true,folded:true,config:{tabletop:true,seat:{x:away,y:400,z:450},widthMm},scale:{value:1},signLayout:{
    angles:[],face:new THREE.Vector3(0,2,0),frame:(n,r,u,o)=>{r.set(1,0,0);u.set(0,1,0);o.set(10,10);},separate:()=>{},margin:1,measure:()=>[2,2],
  }};
  const kit={root,phase,animate:()=>{},tick:()=>{},prepareView:()=>{},pick:()=>{},release:()=>{}};
  const made=lagoonCrown(architecture,kit,reading,{seconds:{value:0},flare:{value:1},flash:{value:0}});
  return {reading,ground:solid.ground,move:scale=>{
    reading.position.set(0,0,0);
    reading.scale.setScalar(scale);
    made.move(new THREE.Vector3(away,400,450),new THREE.Vector3(),solid.ground);
    return [...reading.position.toArray(),...reading.scale.toArray(),...reading.quaternion.toArray()];
  }};
}

const pillar=(x,y,z,half)=>[x-half,y,z-half, x+half,y,z-half, x+half,y,z+half, x-half,y,z-half, x+half,y,z+half, x-half,y,z+half];
const slab=(x0,x1,y,z0,z1)=>[x0,y,z0, x1,y,z0, x1,y,z1, x0,y,z0, x1,y,z1, x0,y,z1];
const rimPeak=new THREE.Vector3(Math.cos(7*Math.PI/12)*10,-1,Math.sin(7*Math.PI/12)*10).applyAxisAngle(new THREE.Vector3(1,0,0),.135).add(new THREE.Vector3(0,25.8,0)).sub(new THREE.Vector3(0,400,450)).multiplyScalar(1.03).add(new THREE.Vector3(0,400,450));
const plantedGrounds=[
  ['a pillar under a rim sector of a wide crown',pillar(rimPeak.x,rimPeak.y+.1,rimPeak.z,.4),{half:10},'6f2b8b9ee5669637a43ad9dccd6f6249a48db6fa1d033127a2823d87d3419392'],
  ['a flat plane within the contact gap of the lifted crown',slab(-40,40,6.25,-40,40),{},'d56ad351609a1a168fd16f03d9b0154bf9cecd99bb53820bfa20a6c39f1dc3b7'],
  ['a ceiling slab over the pull path and a pillar under the drop',[...slab(-50,50,50,-32,-27),...pillar(2.016,6.74,-3.65,.4)],{half:2,widthMm:79.2},'c6933da27d0b568f2706dc358567614572cdba2b16f4d02f68678762eec96076'],
];

function digestOf(t,runs) {
  const hash=createHash('sha256');
  for (const {values,rootScale,unit,resize,visit} of runs) {
    const {phase,frame,dial}=build(t,values,{rootScale,unit,resize});
    const states=[];
    visit(phase,(time,turn,viewer)=>{
      frame(time,turn*Math.PI/180,viewer);
      states.push(...dial.position.toArray(),...dial.scale.toArray(),...dial.quaternion.toArray());
    });
    assert.ok(states.every(Number.isFinite),`${values.length} shares at scale ${rootScale}: non-finite dial state`);
    hash.update(new Uint8Array(Float64Array.from(states).buffer));
  }
  return hash.digest('hex');
}

function meter(ground) {
  const work={settles:0,touches:0,sweeps:0,steps:0,screens:0,cells:0};
  const proxies=new WeakMap();
  const counted=weights=>{
    if (!proxies.has(weights)) proxies.set(weights,new Proxy(weights,{get(target,key) {
      if (typeof key==='string'&&key===String(Number(key))) work.steps++;
      return target[key];
    }}));
    return proxies.get(weights);
  };
  const place=ground.place;
  ground.place=()=>{
    work.settles++;
    return place.call(ground);
  };
  for (const field of ground.fields) {
    const {touches,sweep,clearOf,outside}=field;
    field.touches=(point,gap)=>(work.touches++,touches(point,gap));
    field.sweep=(from,to,weights,...rest)=>(work.sweeps++,sweep(from,to,counted(weights),...rest));
    field.clearOf=(...box)=>(work.screens++,clearOf(...box));
    field.outside=(...box)=>(work.screens++,outside(...box));
  }
  cellsRead();
  return work;
}

const seatedRuns=()=>shareLayouts.map(values=>({values,rootScale:1,visit:(phase,step)=>{
  for (const widthMm of [52,68,110.93]) for (const distance of [550,700]) for (const side of [0,-1]) for (const angle of [124.9,125,132.292,136]) {
    const seat=realSeat(distance,side);
    phase.config={tabletop:true,seat,angle,widthMm};
    for (const time of [.2,.45,.7,1]) for (const turn of [-28,0,28]) step(time,turn,seat);
  }
}}));

test('the seated dial settles to exactly the 4032 positions for every share count, seat, width, hinge, turn and rise', t=>{
  assert.equal(digestOf(t,seatedRuns()),settledDigest);
});

test('Crater Cove takes all six ground surveys from the native cache and the dial settles on them to exactly the 4032 positions', t=>{
  t.after(()=>scenerySource(undefined));
  surveysRun();
  const archive=bakeScenery(()=>digestOf(t,seatedRuns()),{packed:true});
  const surveyedLive=surveysRun();
  assert.equal(archive.result,settledDigest);
  const surveys=Object.entries(archive.directory).filter(([key])=>/#ground-(extent|pyramid)$/.test(key));
  const extents=surveys.filter(([key])=>key.endsWith('#ground-extent'));
  const pyramids=surveys.filter(([key])=>key.endsWith('#ground-pyramid'));
  assert.equal(extents.length,6,'Crater Cove ground extents are surveyed when the scene opens instead of read from the native cache');
  assert.equal(pyramids.length,6,'Crater Cove height pyramids are surveyed when the scene opens instead of read from the native cache');
  for (const [key,{data}] of extents) assert.deepEqual(data,{type:'Float64Array',start:0,count:6},key);
  for (const [key,{data}] of pyramids) assert.deepEqual(data,{type:'Float32Array',start:0,count:256*256+128*128+64*64+32*32+16*16},key);
  const keyAt=new Map(Object.entries(archive.directory).map(([key,entry])=>[entry.start,key]));
  const served=new Set();
  installScenery(archive.directory,(start,size,packed)=>{
    served.add(keyAt.get(start));
    const contents=archive.bytes.subarray(start,start+(packed || size));
    return new Uint8Array(packed ? inflateRawSync(contents) : contents);
  });
  assert.equal(digestOf(t,seatedRuns()),settledDigest,'the dial settles differently on the cached ground');
  assert.deepEqual(surveys.map(([key])=>key).filter(key=>!served.has(key)),[],'a Crater Cove ground survey was not served from the native cache');
  assert.equal(surveyedLive,shareLayouts.length*6,'Crater Cove must survey each of its six ground meshes once without the native cache');
  assert.equal(surveysRun(),0,'Crater Cove surveyed its ground while opening with the native cache');
});

test('Crater Cove refuses a cached ground survey of the wrong type or size', t=>{
  const open=(suffix,served)=>{
    scenerySource({read:name=>name.endsWith(suffix) ? served : undefined});
    try {
      build(t,shareLayouts[0]);
      return 'opened';
    } catch (error) {
      return error.message;
    } finally {
      scenerySource(undefined);
    }
  };
  const pyramidLength=256*256+128*128+64*64+32*32+16*16;
  assert.equal(open('#ground-extent',new Float32Array(6)),'Unexpected Crater Cove ground survey');
  assert.equal(open('#ground-pyramid',new Float64Array(pyramidLength)),'Unexpected Crater Cove ground survey');
  assert.equal(open('#ground-extent',new Float64Array(5)),'Unexpected Crater Cove ground survey');
  assert.equal(open('#ground-pyramid',new Float32Array(pyramidLength-1)),'Unexpected Crater Cove ground survey');
  assert.equal(open('#ground-extent',undefined),'opened');
});

test('rising dials at the landscape and close scales settle to exactly the 4032 positions from real seats', t=>{
  const runs=[landscape,1.13].flatMap(rootScale=>shareLayouts.map(values=>({values,rootScale,visit:(phase,step)=>{
    for (const widthMm of [52,68,110.93]) for (const distance of [550,602,700]) for (const side of [0,-1]) for (const angle of [124.9,125,132.292,136]) {
      const seat=realSeat(distance,side);
      phase.config={tabletop:true,seat,angle,widthMm};
      for (const time of [.2,.3,.4,.5]) for (const turn of [-28,0,17.19,28]) step(time,turn,seat);
    }
  }})));
  assert.equal(digestOf(t,runs),risingSeatDigest,'rising real-seat dial states differ from 4032');
});

test('rising dials seen from the device eye at the device unit scale settle to exactly the 4032 positions', t=>{
  const runs=[landscape,1.13].flatMap(rootScale=>shareLayouts.map(values=>({values,rootScale,unit:rootScale,visit:(phase,step)=>{
    for (const widthMm of [52,68,110.93]) for (const angle of [124.9,125,132.292,136]) {
      phase.config=deviceConfig(angle,widthMm);
      for (const time of [.2,.233,.267,.3,.333,.367,.4,.433,.467,.5]) for (const turn of [-37.24,0,17.19,37.24]) step(time,turn,deviceEye);
    }
  }})));
  assert.equal(digestOf(t,runs),risingEyeDigest,'rising device-eye dial states differ from 4032');
});

function stageDigest(cases) {
  const states=[];
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:54,bottom:816};
  for (const [widthMm,angle,seat,turn] of cases) {
    let scene=null;
    const stage=createWorld({
      init:root=>{scene=root;}, textures:{acquire:()=>null,dispose:()=>{}}, measure:()=>size,
      label:(text,width,height)=>new THREE.Mesh(new THREE.PlaneGeometry(width,height),new THREE.MeshBasicMaterial({map:new THREE.Texture()})),
      begin:()=>{}, draw:()=>{}, reflect:()=>{}, present:()=>{}, dispose:()=>{},
    });
    try {
      stage.resize();
      const chart=exhibit('ring');
      stage.set(chart,chart.items[0].id,'cinematic',true,'entry');
      const config={...defaults,mode:'duo',widthMm,heightMm:157.72,auto:true,bendRadius:3.1*360/(Math.PI*(180-angle)),tabletop:true,hinge:.5,stripMm:0,angle,eyeX:0,eyeY:260,eyeZ:350,seat};
      for (const inspect of [false,true]) {
        stage.inspected=false;
        for (let i=1;i<=80;i++) {
          stage.frame(config,config.seat,i/80,i*.015,true,15,{angle:turn*Math.PI/180,inspect});
          const dial=scene.getObjectByName('Share dial');
          states.push(...dial.position.toArray(),...dial.scale.toArray(),...dial.quaternion.toArray());
        }
      }
    } finally {
      stage.dispose();
    }
  }
  assert.ok(states.every(Number.isFinite),'non-finite dial state on the real stage');
  return createHash('sha256').update(new Uint8Array(Float64Array.from(states).buffer)).digest('hex');
}

test('the real stage settles the dial to exactly the 4032 positions through overview and close-up', ()=>{
  const cases=[[110.93,124.9,{x:0,y:400,z:450}],[68,132.292,{x:0,y:400,z:450}],[52,125,{x:-150,y:465.7,z:524}],[110.93,136,undefined]];
  assert.equal(stageDigest(cases.map(entry=>[...entry,0])),realStageDigest,'real-stage dial states differ from 4032');
});

test('the real stage settles the dial to exactly the 4032 positions from mirrored seats on a turned stage', ()=>{
  const cases=[[110.93,124.9,{x:150,y:400,z:450},28],[110.93,124.9,{x:150,y:400,z:450},-28],[68,132.292,{x:115,y:360,z:410},17.19],[52,125,{x:150,y:465.7,z:524},-37.24],[110.93,136,undefined,37.24]];
  assert.equal(stageDigest(cases),mirroredStageDigest,'mirrored-seat turned-stage dial states differ from 4032');
});

test('mirrored seats settle the dial to exactly the 4032 positions at the landscape scale', t=>{
  const runs=shareLayouts.map(values=>({values,rootScale:landscape,unit:landscape,visit:(phase,step)=>{
    for (const widthMm of [52,110.93]) for (const distance of [550,700]) for (const angle of [124.9,132.292]) {
      const seat=realSeat(distance,1);
      phase.config={tabletop:true,seat,angle,widthMm};
      for (const time of [.2,.45,1]) for (const turn of [-28,0,28]) step(time,turn,seat);
    }
  }}));
  assert.equal(digestOf(t,runs),mirroredSeatDigest,'mirrored-seat dial states differ from 4032');
});

test('the crown settles on planted ground to exactly the 4032 placements', t=>{
  const placements=Object.fromEntries(plantedGrounds.map(([name,vertices,options])=>{
    const states=plantedCrown(t,vertices,options).move(1);
    assert.ok(states.every(Number.isFinite),`${name}: non-finite placement`);
    return [name,createHash('sha256').update(new Uint8Array(Float64Array.from(states).buffer)).digest('hex')];
  }));
  t.diagnostic(JSON.stringify(placements));
  for (const [name,,,digest] of plantedGrounds) assert.equal(placements[name],digest,`${name}: the crown placement differs from 4032`);
});

test('repeated dial rescales settle exactly as 4032 and never grow the work of a settle', t=>{
  const {move,ground}=plantedCrown(t,slab(-40,40,0,-40,40),{});
  const work=meter(ground), worst={screens:0,sweeps:0,touches:0,cells:0}, states=[];
  for (let i=0;i<24;i++) {
    const before={...work};
    states.push(...move(i%2?1.5:.5));
    work.cells+=cellsRead();
    for (const key of Object.keys(worst)) worst[key]=Math.max(worst[key],work[key]-before[key]);
    assert.equal(work.settles-before.settles,1,`rescale ${i}: the crown did not settle once`);
  }
  const digest=createHash('sha256').update(new Uint8Array(Float64Array.from(states).buffer)).digest('hex');
  t.diagnostic(JSON.stringify({worst,rescaleBudget,digest}));
  assert.equal(digest,rescaleDigest,'rescaled crown placements differ from 4032');
  assert.ok(worst.cells>0,'no height-field cell read was measured in a rescaled settle');
  for (const key of Object.keys(rescaleBudget)) assert.ok(worst[key]<=rescaleBudget[key],`${key}: ${worst[key]} in one rescaled settle exceeds the budget of ${rescaleBudget[key]}`);
});

test('the dial settles to exactly the 4032 positions when its scale changes between settles', t=>{
  const factors=[.5,1.5,1,.75,1.25];
  let factor=1;
  const runs=[shareLayouts[1],shareLayouts[3]].map(values=>({values,rootScale:landscape,unit:landscape,resize:()=>factor,visit:(phase,step)=>{
    for (const seat of [realSeat(550,0),realSeat(602,0),realSeat(700,-1)]) for (const angle of [124.9,132.292]) {
      phase.config={tabletop:true,seat,angle};
      for (const time of [.3,.5,1]) for (const value of factors) {
        factor=value;
        step(time,0,seat);
      }
    }
  }}));
  assert.equal(digestOf(t,runs),resizedDigest,'dial states after a dial scale change differ from 4032');
});

test('each dial settle stays within the measured lookup, sweep and screen budgets, and still frames never settle', t=>{
  const worst={touches:0,sweeps:0,steps:0,screens:0,cells:0}, total={touches:0,sweeps:0,steps:0,screens:0,cells:0};
  let settles=0, unaligned=0;
  const seats=[...[550,602,700].flatMap(distance=>[0,-1].map(side=>realSeat(distance,side))),null];
  for (const [rootScale,unit] of [[landscape,landscape],[1.13,undefined]]) for (const values of [shareLayouts[1],shareLayouts[3]]) {
    const {phase,frame,solid,solids}=build(t,values,{rootScale,unit});
    phase.config=deviceConfig(125,110.93);
    frame(1,0,deviceEye);
    const work=meter(solid.ground), meshes=solids();
    assert.equal(solid.ground.fields.length,meshes.length);
    const measured=(label,run)=>{
      const before={...work};
      run();
      work.cells+=cellsRead();
      const spent=Object.fromEntries(Object.keys(work).map(key=>[key,work[key]-before[key]]));
      assert.ok(spent.settles<=1,`${label}: ${spent.settles} settles in one frame`);
      if (!spent.settles) {
        assert.deepEqual(spent,{settles:0,touches:0,sweeps:0,steps:0,screens:0,cells:0},`${label}: ground work without a settle`);
        return 0;
      }
      settles++;
      if (meshes.some(mesh=>new THREE.Matrix4().copy(mesh.matrixWorld).invert().elements[15]!==1)) unaligned++;
      for (const key of Object.keys(worst)) {
        worst[key]=Math.max(worst[key],spent[key]);
        total[key]+=spent[key];
      }
      return 1;
    };
    for (const seat of seats) for (const angle of [124.9,132.292]) {
      const viewer=seat??deviceEye;
      const config=seat?{tabletop:true,seat,angle}:deviceConfig(angle,110.93);
      for (const time of [.2,.3,.4,.5,1]) for (const turn of [0,17.19]) {
        const label=`${values.length} shares, scale ${rootScale}, ${seat?seat.z.toFixed(1):'device eye'}, ${angle}, ${time}, ${turn}`;
        phase.config=config;
        measured(label,()=>frame(time,turn*Math.PI/180,viewer));
        assert.equal(measured(label+' still',()=>frame(time,turn*Math.PI/180,viewer)),0,`${label}: a still frame settled again`);
        phase.config=seat?{...config,seat:{...seat,z:seat.z+.5}}:{...config,eyeZ:350.5};
        assert.equal(measured(label+' moved',()=>frame(time,turn*Math.PI/180,viewer)),1,`${label}: the moved seat did not settle again`);
      }
    }
  }
  t.diagnostic(JSON.stringify({worst,total,settleBudget,runBudget,settles,unaligned}));
  assert.equal(settles,1120);
  assert.ok(total.cells>0,'no height-field cell read was measured');
  assert.ok(unaligned>0,'no settle met a height-field inversion whose w is not exactly 1');
  for (const key of Object.keys(settleBudget)) {
    assert.ok(worst[key]<=settleBudget[key],`${key}: ${worst[key]} in one settle exceeds the budget of ${settleBudget[key]}`);
    assert.ok(total[key]<=runBudget[key],`${key}: ${total[key]} over ${settles} settles exceeds the budget of ${runBudget[key]}`);
  }
});

test('height-field culls and sweeps never pass a point the exact lookup touches, and still cull clear ground', t=>{
  let planted=null;
  const plant=bay=>{
    const geometry=new THREE.BufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute([
      -50,10,-50, -50,10,50, 50,10,50, -50,10,-50, 50,10,50, 50,10,-50,
      3.1,20,3.1, 0,0,0, 10,0,10,
      -30,0,-20, -27.125,20,-17.125, -20,0,-10,
      20,0,-40, 30,0,-30, 22.875,20,-37.125,
    ],3));
    planted=new THREE.Mesh(geometry,new THREE.MeshBasicMaterial());
    planted.matrixAutoUpdate=false;
    bay.add(planted);
  };
  const {phase,frame,solid,solids}=build(t,shareLayouts[1],{plant});
  phase.config={tabletop:true,seat:realSeat(550,0),angle:125};
  frame(1,0,realSeat(550,0));
  const meshes=solids();
  assert.equal(solid.ground.fields.length,meshes.length);
  const field=solid.ground.fields[meshes.indexOf(planted)];
  const at=(x,y,z)=>new THREE.Vector3(x,y,z);
  const clear=(p,tolerance=0)=>field.clearOf(p.x,p.x,p.y,p.y,p.z,p.z,contact,tolerance);
  const swept=(from,to,weights,tolerance=0)=>field.sweep(from,to,Float64Array.from(weights),0,weights.length,contact,tolerance);
  const place=elements=>{
    planted.matrix.fromArray(elements);
    planted.matrixWorldNeedsUpdate=true;
    field.place();
  };
  const unit=[1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];

  place(unit);
  assert.equal(field.touches(at(3.1,19.9,3.1),0),true,'the peak vertex a of a sliver triangle is missing from the raster');
  assert.equal(field.touches(at(-27.125,19.9,-17.125),0),true,'the peak vertex b of a sliver triangle is missing from the raster');
  assert.equal(field.touches(at(22.875,19.9,-37.125),0),true,'the peak vertex c of a sliver triangle is missing from the raster');
  assert.equal(field.touches(at(3.1,20.1,3.1),0),false);
  assert.equal(field.outside(-50-contact-5e-4,-50-contact-5e-4,10,10,0,0,contact,1e-3),false,'a box within its tolerance of the gap around the ground was reported outside');
  assert.equal(field.outside(-50-contact-2e-3,-50-contact-2e-3,10,10,0,0,contact,1e-3),true);
  for (const [face,within,beyond] of [
    ['right',[50+contact+5e-4,50+contact+5e-4,10,10,0,0],[50+contact+2e-3,50+contact+2e-3,10,10,0,0]],
    ['back',[0,0,10,10,-50-contact-5e-4,-50-contact-5e-4],[0,0,10,10,-50-contact-2e-3,-50-contact-2e-3]],
    ['front',[0,0,10,10,50+contact+5e-4,50+contact+5e-4],[0,0,10,10,50+contact+2e-3,50+contact+2e-3]],
    ['top',[0,0,20+contact+5e-4,20+contact+5e-4,0,0],[0,0,20+contact+2e-3,20+contact+2e-3,0,0]],
  ]) {
    assert.equal(field.outside(...within,contact,1e-3),false,`a box within its tolerance of the gap past the ${face} face was reported outside`);
    assert.equal(field.outside(...beyond,contact,1e-3),true,`a box past the ${face} face beyond its tolerance was not reported outside`);
  }
  for (let k=0;k<6;k++) for (const value of [Infinity,-Infinity]) {
    const box=[-21,-21,10+contact/2,10+contact/2,31,31];
    box[k]=value;
    assert.equal(field.clearOf(...box,contact,0),false,`a box with ${value} in slot ${k} was cleared`);
    assert.equal(field.outside(...box,contact,0),false,`a box with ${value} in slot ${k} was reported outside`);
  }
  for (const [face,point] of [['right',(off,along)=>at(off,10.2,along)],['front',(off,along)=>at(along,10.2,off)]]) {
    let inside=50, beyond=51;
    while (beyond-inside>1e-9) {
      const mid=(inside+beyond)/2;
      if (field.touches(point(mid,0),contact)) inside=mid;
      else beyond=mid;
    }
    const near=beyond+1e-5, far=beyond+1e-3;
    assert.equal(field.touches(point(near-1e-4,0),contact),true);
    assert.equal(field.touches(point(near,0),contact),false);
    assert.equal(swept(point(near,-1),point(near,1),[0,.5,1],1e-4),0,`a sweep along the ${face} cliff edge passed a step within its tolerance of the ground`);
    assert.equal(field.touches(point(far-1e-4,0),contact),false);
    assert.equal(swept(point(far,-1),point(far,1),[0,.5,1],1e-4),3,`a sweep beside the ${face} cliff edge stopped short over clear ground`);
  }
  assert.equal(field.touches(at(-21,10+contact,31),contact),true);
  for (let k=1;k<=48;k++) {
    const top=22.25+k*.1371;
    assert.equal(field.clearOf(-21.01,-20.99,10+contact,top,30.99,31.01,contact,0),false,`a box resting on the contact boundary up to ${top} was cleared`);
  }
  for (const [x,z] of [[-21,31],[26,-36],[-41,-9],[34,14]]) {
    const near=at(x,10+contact/2,z);
    assert.equal(field.touches(near,contact),true);
    assert.equal(field.touches(near,0),false);
    assert.equal(clear(near),false,`${x},${z}: a box within the contact gap of the ground was cleared`);
    assert.equal(field.outside(x,x,near.y,near.y,z,z,contact,0),false);
    assert.equal(clear(at(x,11,z)),true,`${x},${z}: a box a unit above the ground was not cleared`);
    const edge=at(x,10+contact+5e-8,z);
    assert.equal(field.touches(edge,contact),false);
    assert.equal(field.touches(at(x,10+contact,z),contact),true);
    assert.equal(swept(edge,edge,[0,1],1e-7),0,`${x},${z}: a sweep passed a step within its tolerance of contact`);
    assert.equal(swept(at(x,10+contact+1e-3,z),at(x,10+contact+1e-3,z),[0,1],1e-7),2);
    const weights=Array.from({length:17},(_,k)=>k/16);
    const fall=swept(at(x,12.1,z),at(x,8.1,z),weights);
    assert.equal(field.touches(at(x,12.1-4*7/16,z),contact),false);
    assert.equal(field.touches(at(x,12.1-4*8/16,z),contact),true);
    assert.equal(fall,8,`${x},${z}: a falling sweep returned step ${fall} instead of the first touching step 8`);
    assert.equal(swept(at(x,12.1,z),at(x,10.6,z),weights),17);
  }

  for (const [name,elements,spread] of [['halved',unit.map(value=>value*.5),1],['stretched',[7,0,0,0, 0,1,0,0, 0,0,7,0, 0,0,0,1],7],['negated',unit.map(value=>-value),1]]) {
    place(elements);
    const inverse=new THREE.Matrix4().copy(planted.matrixWorld).invert().elements;
    assert.notEqual(inverse[15],1,`${name}: the placement inverts with w exactly 1`);
    for (const [x,z] of [[-11,16],[13,-19],[-21,-6],[18,9]]) {
      const near=at(x*spread,10+contact*inverse[5]/2,z*spread);
      assert.equal(field.touches(near,contact),true);
      assert.equal(clear(near),false,`${name} ${x},${z}: a placement with w ${inverse[15]} cleared a box the lookup touches`);
      assert.equal(field.clearOf(near.x-.5,near.x+.5,near.y,near.y,near.z-.5,near.z+.5,contact,0),false,`${name} ${x},${z}: a placement with w ${inverse[15]} cleared a wide box around a point the lookup touches`);
      assert.equal(swept(near,near,[0,1]),0,`${name} ${x},${z}: a placement with w ${inverse[15]} swept past a touching step`);
      const high=at(x*spread,12,z*spread);
      assert.equal(field.touches(high,contact),false);
      assert.equal(clear(high),true,`${name} ${x},${z}: a placement with w ${inverse[15]} stopped culling clear ground`);
      assert.equal(swept(high,high,[0,1]),2,`${name} ${x},${z}: a placement with w ${inverse[15]} stopped sweeping clear ground`);
    }
  }

  place([1,0,0,0, 5,1,0,0, 0,0,1,0, 0,0,0,1]);
  assert.equal(field.touches(at(86.1,16.6,3.1),contact),true);
  assert.equal(field.clearOf(86,86.2,13,17,3,3.2,contact,0),false,'a sheared placement cleared a box holding a point the lookup touches');
  assert.equal(field.clearOf(86,86.2,13,17,30,30.2,contact,0),true);

  place([1,0,0,0, 0,1,0,-.01, 0,0,1,0, 0,0,0,1]);
  for (const [x,z] of [[-21,31],[26,-36],[-41,-9],[34,14]]) {
    const near=at(x,11.3,z);
    assert.equal(field.touches(near,contact),true);
    assert.equal(clear(near),false,`${x},${z}: a projective placement cleared a box the lookup touches`);
    assert.equal(swept(near,near,[0,1]),0,`${x},${z}: a projective placement swept past a touching step`);
    const beyond=at(x,40,z);
    assert.equal(field.outside(x,x,40,40,z,z,contact,0),true);
    assert.equal(clear(beyond),true);
  }
});

test('the first dial placement after a close-up reuses unchanged bounds and follows a moving edge',t=>{
  for(const state of ['unchanged','changed','replaced','partial']) {
    const {root,phase,frame}=build(t,shareLayouts[2]);
    phase.config=deviceConfig(125,110.93);
    phase.closeup=1;
    frame(1,0,deviceEye);
    const geo=root.getObjectByName('Caldera').geometry;
    const position=geo.attributes.position;
    const before=geo.boundingBox.clone();
    assert.ok(position.count>1000);
    if(state==='changed') {
      position.setXYZ(0,-43,8,5);
      position.needsUpdate=true;
    }
    if(state==='replaced') {
      position.array=position.array.slice();
      position.array[0]=52;
    }
    let reads=0;
    const get=geo.boundingBox.setFromBufferAttribute;
    geo.boundingBox.setFromBufferAttribute=function(attr) {
      if(attr===position) reads+=attr.count;
      return get.call(this,attr);
    };
    phase.closeup=.999;
    frame(state==='partial'?.37:1,0,deviceEye);
    const expected=new THREE.Box3().setFromBufferAttribute(position);
    assert.ok(geo.boundingBox.equals(expected),state);
    if(state==='changed'||state==='replaced') assert.ok(!expected.equals(before),state);
    if(state==='unchanged') assert.equal(reads,0,'Cold departure rescanned '+reads+' unchanged Caldera vertices');
    const tip=root.getObjectByName('Leading edge');
    assert.equal(tip.visible,state==='partial');
    assert.ok(tip.geometry.boundingBox.equals(new THREE.Box3().setFromBufferAttribute(tip.geometry.attributes.position)));
  }
});

test('the fixed terrace profile is baked once and old scenery still settles the same dial',t=>{
  t.after(()=>scenerySource(undefined));
  function first() {
    const {dial,phase,frame}=build(t,shareLayouts[2]);
    phase.config=deviceConfig(125,110.93);
    phase.closeup=1;
    frame(1,0,deviceEye);
    phase.closeup=.999;
    frame(1,0,deviceEye);
    return [...dial.position.toArray(),...dial.scale.toArray(),...dial.quaternion.toArray()];
  }
  const pack=bakeScenery(first,{packed:true});
  const key='lagoon/terrace-profile';
  const entry=pack.directory[key];
  assert.ok(entry,'The scenery pack is missing the terrace contact profile');
  assert.deepEqual(entry.data,{type:'Float64Array',start:0,count:4});
  const read=(start,size,packed)=>{
    const raw=pack.bytes.subarray(start,start+(packed||size));
    return new Uint8Array(packed?inflateRawSync(raw):raw);
  };
  let calls=0;
  installScenery(pack.directory,(...args)=>{
    if(args[0]===entry.start) calls++;
    return read(...args);
  });
  assert.deepEqual(first(),pack.result);
  assert.equal(calls,1);
  const older={...pack.directory};
  delete older[key];
  installScenery(older,read);
  assert.deepEqual(first(),pack.result);
  for(const replacement of [new Float32Array(4),new Float64Array(3),Float64Array.of(21,-1,2,NaN),Float64Array.of(21,2,-1,19),Float64Array.of(-21,-1,2,18)]) {
    scenerySource({has:name=>name===key,read:name=>name===key?replacement:undefined});
    assert.throws(first,/Invalid terrace contact profile/);
  }
});

test('unpacked terrace geometry is measured only at first placement, and the bounding box remains live',t=>{
  t.after(()=>scenerySource(undefined));
  for(const source of [undefined,{has:()=>false,read:()=>undefined}]) {
    scenerySource(source);
    let reads=0;
    const make=architecture.scenery;
    architecture.scenery=(name,create)=>{
      const value=make(name,create);
      const joint=value.attributes?.joint;
      if(joint) {
        const get=joint.getX;
        joint.getX=function(i){reads++;return get.call(this,i);};
      }
      return value;
    };
    let model;
    try {
      model=build(t,shareLayouts[2]);
    } finally {
      architecture.scenery=make;
    }
    const {phase,frame,root}=model;
    const count=root.getObjectByName('Basalt springs').geometry.attributes.joint.count;
    assert.ok(count>0);
    assert.equal(reads,0,'unpacked profile was scanned during scene construction');
    phase.config=deviceConfig(125,110.93);
    phase.closeup=1;
    frame(1,0,deviceEye);
    assert.equal(reads,0);
    const geo=root.getObjectByName('Caldera').geometry;
    const box=geo.boundingBox;
    phase.closeup=.999;
    frame(1,0,deviceEye);
    assert.equal(reads,count);
    assert.equal(geo.boundingBox,box);
    frame(.95,.1,deviceEye);
    assert.equal(reads,count);
  }
});
