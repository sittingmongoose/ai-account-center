import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createWorld } from '../hologram/stage.js';
import { measureBounds, subjectBody, subjectCentre, subjectScenery } from '../hologram/subject.js';
import { scenery, sceneryCopy, scenerySource } from '../hologram/worlds/scenery.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { exhibit } from './browser/optics/samples.js';

const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:54,bottom:816};
const solid=node=>node.geometry && !node.userData.overlay && !node.isLine && node.userData.text===undefined;
const names={columns:'Galvanized bin',skyline:'West Hall platforms',stack:'Navajo sandstone',beams:'Harbor tug',ribbon:'Chalet',heat:'Lighthouse'};
const scanShare=.25;
const typedArrays=['Float32Array','Float64Array','Int8Array','Int16Array','Int32Array','Uint8Array','Uint8ClampedArray','Uint16Array','Uint32Array','BigInt64Array','BigUint64Array'];

function current(node) {
  if(node.matrixAutoUpdate) node.updateMatrix();
  return node.matrix;
}

function relative(node,ancestor) {
  const matrix=new THREE.Matrix4();
  for(let n=node;n && n!==ancestor;n=n.parent) matrix.premultiply(current(n));
  return matrix;
}

function freshCentre(root,found,focusX,focusZ,reach,target) {
  const footprint=new THREE.Box3(new THREE.Vector3(focusX-reach,-Infinity,focusZ-reach),new THREE.Vector3(focusX+reach,Infinity,focusZ+reach));
  const whole=new THREE.Box3(), point=new THREE.Vector3();
  for(const body of found) {
    const span=new THREE.Box3();
    body.traverse(child=>{
      if(!solid(child)) return;
      child.geometry.boundingBox ?? child.geometry.computeBoundingBox();
      span.union(child.geometry.boundingBox.clone().applyMatrix4(relative(child,body)));
    });
    if(span.isEmpty()) continue;
    span.applyMatrix4(relative(body,root));
    if(footprint.containsBox(span)) {
      whole.union(span);
      continue;
    }
    const kept=new THREE.Box3();
    body.traverse(child=>{
      if(!solid(child)) return;
      const position=child.geometry.attributes.position, matrix=relative(child,root);
      for(let i=0;i<position.count;i++) {
        point.fromBufferAttribute(position,i).applyMatrix4(matrix);
        if(footprint.containsPoint(point)) kept.expandByPoint(point);
      }
    });
    whole.union(kept);
  }
  return whole.isEmpty() ? target.set(focusX,0,focusZ) : whole.getCenter(target);
}

function same(a,b) {
  return Object.is(a.x,b.x) && Object.is(a.y,b.y) && Object.is(a.z,b.z);
}

function random(seed) {
  return ()=>((seed=Math.imul(seed^(seed>>>15),2246822519)+0x9e3779b9>>>0)/4294967296);
}

function lattice(columns,rows,seed) {
  const rand=random(seed), order=Array.from({length:columns*rows},(_,i)=>i);
  for(let i=order.length-1;i>0;i--) {
    const j=Math.floor(rand()*(i+1));
    [order[i],order[j]]=[order[j],order[i]];
  }
  const points=new Float32Array(order.length*3);
  order.forEach((cell,i)=>{
    const x=cell%columns/(columns-1)*20-10, z=Math.floor(cell/columns)/(rows-1)*20-10;
    points[i*3]=x;
    points[i*3+1]=2+Math.sin(x*.7)*Math.cos(z*.45)+rand()*.25;
    points[i*3+2]=z;
  });
  return points;
}

function mesh(points,parent) {
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.BufferAttribute(new Float32Array(points),3));
  const node=new THREE.Mesh(geometry,new THREE.MeshBasicMaterial());
  parent?.add(node);
  return node;
}

function metered(attributes) {
  const counters=new Map();
  let on=false;
  for(const attribute of attributes) {
    if(!counters.has(attribute)) {
      const counter={reads:0,vertices:attribute.count,users:0}, original=attribute.array;
      counters.set(attribute,counter);
      attribute.array=sceneryCopy(new Proxy(original,{
        get(target,key) {
          const value=target[key];
          if(typeof value==='function') return key==='constructor' ? value : value.bind(target);
          if(on && typeof key==='string') {
            const first=key.charCodeAt(0);
            if(first>=48 && first<=57) counter.reads++;
          }
          return value;
        },
        set(target,key,value) {
          target[key]=value;
          return true;
        },
      }),original);
    }
    counters.get(attribute).users++;
  }
  const counted=[...counters.values()];
  return {
    counters:counted,
    during(run) {
      for(const counter of counted) counter.reads=0;
      on=true;
      try {
        run();
      } finally {
        on=false;
      }
      return counted.map(counter=>counter.reads);
    },
  };
}

function allocated(run) {
  const originals=typedArrays.map(name=>[name,globalThis[name]]);
  let bytes=0;
  for(const [name,type] of originals) globalThis[name]=new Proxy(type,{
    construct(target,args,newTarget) {
      const made=Reflect.construct(target,args,newTarget);
      if(!(args[0] instanceof ArrayBuffer)) bytes+=made.byteLength;
      return made;
    },
  });
  try {
    run();
  } finally {
    for(const [name,type] of originals) globalThis[name]=type;
  }
  return bytes;
}

function parts(bodies) {
  const found=[];
  for(const body of bodies) body.traverse(node=>{ if(solid(node)) found.push(node.geometry.attributes.position); });
  return found;
}

function staged(kind) {
  let root;
  const stage=createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(node){root=node;},measure:()=>size,begin(){},
    reflect(){},draw(){},present(){},dispose(){},
  });
  stage.resize();
  const chart=exhibit(kind);
  stage.set(chart,chart.items[Math.min(3,chart.items.length-1)].id,'cinematic',true,'entry');
  const bodies=[];
  root.traverse(node=>{ if(node.name===names[kind]) bodies.push(node); });
  assert.ok(bodies.length,`The ${kind} scene must expose its subject`);
  return {stage,root,bodies};
}

function scene(t,kind) {
  const {stage,root,bodies}=staged(kind);
  t.after(()=>stage.dispose());
  let rig=bodies[0];
  while(rig.parent.parent!==root) rig=rig.parent;
  return {rig,stage};
}

function duo(widthMm) {
  const opening=124.9;
  return {
    mode:'duo',widthMm,heightMm:157.72,auto:true,bendRadius:3.1*360/(Math.PI*(180-opening)),instrument:false,
    manualSide:false,gauge:false,raise:0,mirror:false,tabletop:true,grid:'lines',hinge:.5,stripMm:0,angle:opening,
    eyeX:0,eyeY:260,eyeZ:350,gentle:true,
  };
}

function flow(kind,widthMm) {
  const {stage,root,bodies}=staged(kind);
  const meter=metered(parts(bodies));
  const config=duo(widthMm), eye={x:0,y:260,z:350};
  let clock=1;
  return {
    meter,root,bodies,
    frames(count,inspect,turn=false) {
      const reads=[];
      for(let i=0;i<count;i++) {
        const angle=turn ? Math.sin(i/count*2*Math.PI)*.65 : 0;
        reads.push(meter.during(()=>stage.frame(config,eye,1,clock+=.034,true,34,{angle,inspect,lift:0,spread:0})));
      }
      return reads;
    },
    dispose() {
      stage.dispose();
    },
  };
}

function tour(run) {
  const quiet=frames=>frames.every(frame=>frame.every(reads=>reads===0));
  const overview=quiet(run.frames(20,false));
  const first=[...run.frames(45,true),...run.frames(10,true),...run.frames(40,true,true),...run.frames(30,false)];
  const after=quiet(run.frames(5,false));
  const second=[...run.frames(45,true),...run.frames(20,true,true)];
  return {overview,first,after,second};
}

function prepared(reads,pass,scan,where) {
  const heavy=reads.filter(count=>count>scan);
  assert.ok(heavy.length<=2,`${where}: an array is prepared in at most two steps, its bounds and its cells (${heavy.map(count=>count/pass)})`);
  assert.ok(heavy.reduce((a,b)=>a+b,0)<=2*pass+heavy.length*scan,`${where}: preparation reads each vertex at most twice (${heavy.map(count=>count/pass)})`);
}

function total(frames) {
  return frames.reduce((sum,frame)=>sum+frame.reduce((a,b)=>a+b,0),0);
}

for(const kind of Object.keys(names)) {
  test(`${kind}: overview frames read no subject vertex, one close-up prepares each subject array once, and hold, turn, exit and a second close-up read only cut cells`,()=>{
    for(const widthMm of [110.93,68,52]) {
      const run=flow(kind,widthMm), where=`${kind} at ${widthMm}mm`;
      try {
        const {overview,first,after,second}=tour(run);
        assert.ok(overview,`${where}: overview frames read no subject vertex`);
        assert.ok(after,`${where}: frames after the close-up read no subject vertex`);
        run.meter.counters.forEach((counter,k)=>{
          const pass=3*counter.vertices, scan=scanShare*pass*counter.users;
          prepared(first.map(frame=>frame[k]),pass,scan,where);
          const worst=Math.max(0,...second.map(frame=>frame[k]))/pass;
          assert.ok(worst<=scan/pass,`${where}: a second close-up reuses the prepared array (${worst})`);
        });
        if(widthMm>100 && ['beams','ribbon','heat'].includes(kind)) {
          const pass=run.meter.counters.reduce((sum,counter)=>sum+3*counter.vertices,0);
          assert.equal(total([...first,...second]),pass,`${where}: a subject the footprint never cuts is read once, for its bounds, and never arranged`);
        }
      } finally {
        run.dispose();
      }
    }
  });
}

function straddles(body,root,[x,z,reach]) {
  let inside=0, outside=0;
  const point=new THREE.Vector3();
  body.traverse(child=>{
    if(!solid(child)) return;
    const position=child.geometry.attributes.position, matrix=relative(child,root);
    for(let i=0;i<position.count;i++) {
      point.fromBufferAttribute(position,i).applyMatrix4(matrix);
      if(Math.abs(point.x-x)<=reach && Math.abs(point.z-z)<=reach) inside++;
      else outside++;
    }
  });
  return inside>0 && outside>0;
}

function sweep(rig,kind,count,place) {
  const found=subjectBody({kind,root:rig});
  assert.ok(found.length,'The scene must expose its subject');
  const meter=metered(parts(found));
  const expected=new THREE.Vector3(), actual=new THREE.Vector3(), centres=new Set(), calls=[];
  let cut=0;
  for(let i=0;i<count;i++) {
    const footprint=place(i/(count-1));
    freshCentre(rig,found,...footprint,expected);
    calls.push(meter.during(()=>subjectCentre(rig,found,...footprint,actual)));
    assert.ok(same(expected,actual),`Centre ${actual.toArray()} must equal a fresh scan ${expected.toArray()} at ${footprint}`);
    centres.add(actual.toArray().join());
    for(const body of found) if(straddles(body,rig,footprint)) cut++;
  }
  meter.counters.forEach((counter,k)=>{
    const pass=3*counter.vertices;
    prepared(calls.map(reads=>reads[k]),pass,scanShare*pass*counter.users,kind);
  });
  return {cut,centres:centres.size};
}

test('a Prairie turn and tower growth move the close-up centre exactly while reading only the cut cells of the bins',t=>{
  const {rig}=scene(t,'columns');
  const bins=[];
  rig.traverse(node=>{ if(node.name==='Galvanized bin') bins.push(node); });
  const {cut,centres}=sweep(rig,'columns',90,u=>{
    for(const bin of bins) bin.scale.y=.35+.65*Math.min(1,u*2);
    return [-1.1,.6,24.6+3.6*Math.abs(Math.sin(u*2*Math.PI))];
  });
  assert.ok(cut>=40,`A bin must straddle the footprint edge through the sweep (${cut})`);
  assert.ok(centres>=60,`The centre must follow the reach and tower height (${centres})`);
});

test('Skyline platform growth and stance changes keep an exact centre while reading only the cut cells',t=>{
  const {rig}=scene(t,'skyline');
  let line;
  rig.traverse(node=>{ if(node.name==='West Hall platforms') line=node.parent; });
  const {cut,centres}=sweep(rig,'skyline',80,u=>{
    line.scale.y=Math.max(.05,u);
    return [28,11,9.9+3.6*u];
  });
  assert.ok(cut>=70,`The platforms must straddle the footprint (${cut})`);
  assert.ok(centres>=70,`The centre must follow the platforms (${centres})`);
});

test('Canyon buttes rising under a widening footprint stay exact while reading only the cut cells',t=>{
  const {rig}=scene(t,'stack');
  const buttes=[];
  rig.traverse(node=>{ if(node.name==='Navajo sandstone') buttes.push(node); });
  const {cut,centres}=sweep(rig,'stack',60,u=>{
    for(const butte of buttes) butte.scale.y=.1+.9*u;
    return [-8,6,30+20*u];
  });
  assert.ok(cut>=20,`Some buttes must straddle the footprint (${cut})`);
  assert.ok(centres>=50,`The centre must follow the buttes (${centres})`);
});

const inspected={
  heat:{height:1.72,focus:()=>[-5,-9]},
  ribbon:{height:5.6,focus:()=>[11.87,19.4]},
  beams:{height:6.22,focus:boat=>[boat.position.x+.82*Math.cos(boat.rotation.y),boat.position.z-.82*Math.sin(boat.rotation.y)]},
};

for(const [kind,{height,focus}] of Object.entries(inspected)) {
  test(`${kind} close-ups at 52 and 68mm stay exact while the subject turns under its inspection footprint and only its cut cells are read`,t=>{
    const {rig}=scene(t,kind);
    const [body]=subjectBody({kind,root:rig});
    const bounds=new THREE.Box3();
    body.traverse(child=>{
      if(solid(child)) bounds.union(new THREE.Box3().setFromBufferAttribute(child.geometry.attributes.position).applyMatrix4(relative(child,body.parent)));
    });
    const pivot=bounds.getCenter(new THREE.Vector3()).setY(0), start=body.rotation.y, home=body.position.clone(), up=new THREE.Vector3(0,1,0);
    const cut={}, centres={};
    for(const widthMm of [52,68]) {
      const reach=widthMm/2/height;
      const result=sweep(rig,kind,48,u=>{
        const turn=u*2*Math.PI, drift=new THREE.Vector3(Math.sin(turn)*.9,0,Math.cos(turn*1.5)*.7);
        body.rotation.y=start+turn;
        body.position.copy(home).sub(pivot).applyAxisAngle(up,turn).add(pivot).add(drift);
        return [...focus(body),reach];
      });
      cut[widthMm]=result.cut;
      centres[widthMm]=result.centres;
    }
    assert.ok(cut[52]>=30,`The ${kind} subject must straddle the 52mm footprint as it turns (${cut[52]})`);
    assert.ok(centres[52]>=40 && centres[68]>=40,`The centre must follow the turning subject (${centres[52]}, ${centres[68]})`);
  });
}

test('parts inside the footprint of a cut subject are read only to prepare them while their transform keeps cell bounds exact, and turned or cut parts read only cells that can hold an extreme',()=>{
  const root=new THREE.Group(), body=new THREE.Group();
  root.add(body);
  const mirrored=mesh(lattice(64,64,12),body);
  mirrored.scale.set(.9,1.3,-.8);
  const quarter=mesh(lattice(64,64,13),body);
  quarter.matrixAutoUpdate=false;
  quarter.matrix.set(0,0,.6,-1, 0,1,0,0, -.6,0,0,1, 0,0,0,1);
  const turned=mesh(lattice(64,64,14),body);
  turned.rotation.y=.5;
  turned.scale.setScalar(.7);
  turned.position.set(-1,0,1);
  const edge=mesh(lattice(64,64,11),body);
  edge.position.set(21,0,0);
  const meter=metered([mirrored,quarter,turned,edge].map(node=>node.geometry.attributes.position));
  const expected=new THREE.Vector3(), actual=new THREE.Vector3(), calls=[];
  for(let i=0;i<8;i++) {
    const fx=i*.25, fz=-i*.2, reach=14.5-i*.1;
    calls.push(meter.during(()=>subjectCentre(root,[body],fx,fz,reach,actual)));
    freshCentre(root,[body],fx,fz,reach,expected);
    assert.ok(same(expected,actual),`call ${i}: ${actual.toArray()} must equal ${expected.toArray()}`);
  }
  const passes=meter.counters.map(counter=>3*counter.vertices), later=calls.slice(1);
  passes.forEach((pass,k)=>assert.ok(calls[0][k]>=pass && calls[0][k]<=(2+scanShare)*pass,`part ${k} is prepared on the first call (${calls[0][k]/pass})`));
  for(const k of [0,1]) assert.ok(later.every(reads=>reads[k]===0),`an inside part under an axis-aligned transform reads nothing once prepared (${later.map(reads=>reads[k])})`);
  assert.ok(later.every(reads=>reads[2]>0 && reads[2]<=scanShare*passes[2]),`a turned inside part reads only the cells that can hold an in-view extreme (${later.map(reads=>reads[2]/passes[2])})`);
  assert.ok(later.every(reads=>reads[3]<=scanShare*passes[3]),`a cut part reads only the cells the footprint edge crosses (${later.map(reads=>reads[3]/passes[3])})`);
});

test('a prepared part is reused until its attribute changes, and each change is prepared once and stays exact',()=>{
  const root=new THREE.Group(), body=mesh(lattice(96,96,21),root);
  const position=body.geometry.attributes.position;
  let meter=metered([position]);
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  function calls(label) {
    const reads=[], pass=3*position.count;
    for(let i=0;i<4;i++) {
      const fx=-6+i*.4, fz=3-i*.3, reach=7+i*.2;
      reads.push(meter.during(()=>subjectCentre(root,[body],fx,fz,reach,actual))[0]);
      freshCentre(root,[body],fx,fz,reach,expected);
      assert.ok(same(expected,actual),`${label}, call ${i}: ${actual.toArray()} must equal ${expected.toArray()}`);
    }
    assert.ok(reads[0]>scanShare*pass && reads[0]<=(2+scanShare)*pass,`${label}: the first call prepares the part (${reads[0]/pass})`);
    assert.ok(reads.slice(1).every(count=>count<=scanShare*pass),`${label}: later calls reuse the preparation (${reads.map(count=>count/pass)})`);
  }
  calls('the first close-up');
  position.needsUpdate=true;
  calls('a new version of the same vertices');
  for(let i=0;i<position.count;i++) if(Math.abs(position.array[i*3]+6)<3) position.array[i*3+1]+=4;
  position.needsUpdate=true;
  calls('vertices edited in place');
  position.array=new Float32Array(lattice(96,96,22));
  meter=metered([position]);
  calls('a new array under the same version');
  position.count=4400;
  calls('fewer vertices in use');
});

test('finding a subject allocates nothing, a contained close-up allocates only its bounds, a cut part allocates less than a copy of its vertices once, and prepared close-ups allocate nothing',()=>{
  const root=new THREE.Group();
  const narrow=mesh(lattice(240,250,31),root), wide=mesh(lattice(280,250,32),root);
  narrow.name=wide.name='Galvanized bin';
  wide.position.set(40,0,0);
  const meter=metered([narrow,wide].map(node=>node.geometry.attributes.position));
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  let found;
  assert.deepEqual(meter.during(()=>assert.equal(allocated(()=>{ found=subjectBody({kind:'columns',root}); }),0,'Finding the subject allocates nothing')),[0,0],'Finding the subject reads no vertex');
  function close(fx,reach,label) {
    let bytes;
    const reads=meter.during(()=>{ bytes=allocated(()=>subjectCentre(root,found,fx,0,reach,actual)); });
    freshCentre(root,found,fx,0,reach,expected);
    assert.ok(same(expected,actual),`${label}: ${actual.toArray()} must equal ${expected.toArray()}`);
    return {bytes,reads};
  }
  const contained=close(0,11,'contained');
  assert.deepEqual(contained.reads,meter.counters.map(counter=>3*counter.vertices),'A contained close-up measures each part once');
  assert.ok(contained.bytes<1024,`A contained close-up allocates only its bounds (${contained.bytes})`);
  for(const [k,fx,label] of [[0,6,'a part under 65535 vertices'],[1,46,'a part over 65535 vertices']]) {
    const vertices=meter.counters[k].vertices, first=close(fx,5,label);
    assert.ok(first.bytes>0 && first.bytes<12*vertices+65536,`${label}: preparation allocates less than a copy of the vertices (${first.bytes/vertices} bytes per vertex)`);
    for(let i=0;i<3;i++) {
      const again=close(fx+i*.1,5-i*.1,label);
      assert.equal(again.bytes,0,`${label}: a prepared close-up allocates nothing`);
      assert.ok(again.reads[k]<=scanShare*3*vertices,`${label}: a prepared close-up reads only cut cells (${again.reads[k]/(3*vertices)})`);
    }
  }
});

test('a repeated close-up view is reused without reading a vertex, and a new footprint, transform or vertex edit is seen exactly',()=>{
  const root=new THREE.Group(), body=new THREE.Group();
  root.add(body);
  const turned=mesh(lattice(64,64,61),body);
  turned.rotation.y=.4;
  const edge=mesh(lattice(64,64,62),body);
  edge.position.set(18,0,0);
  const meter=metered([turned,edge].map(node=>node.geometry.attributes.position));
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  function call(fx,reach,label) {
    const reads=meter.during(()=>subjectCentre(root,[body],fx,0,reach,actual));
    freshCentre(root,[body],fx,0,reach,expected);
    assert.ok(same(expected,actual),`${label}: ${actual.toArray()} must equal ${expected.toArray()}`);
    return reads;
  }
  call(1,12,'the first close-up');
  assert.ok(call(1.5,12,'a moved footprint')[0]>0,'A moved footprint is read again');
  assert.deepEqual(call(1.5,12,'the same view'),[0,0],'An unchanged view reads nothing');
  assert.ok(call(1.5,11.9,'a narrower footprint')[0]>0,'A narrower footprint is read again');
  turned.rotation.y=.41;
  assert.ok(call(1.5,11.9,'a turned part')[0]>0,'A turned part is read again');
  assert.deepEqual(call(1.5,11.9,'the same view again'),[0,0],'An unchanged view reads nothing');
  edge.position.x=18.25;
  call(1.5,11.9,'a moved part');
  const position=edge.geometry.attributes.position;
  for(let i=0;i<position.count;i++) if(position.array[i*3]<-6) position.array[i*3+1]+=3;
  position.needsUpdate=true;
  assert.ok(call(1.5,11.9,'edited vertices')[1]>=3*position.count,'Edited vertices are prepared again under the same view');
  assert.deepEqual(call(1.5,11.9,'the edited view'),[0,0],'An unchanged view of edited vertices reads nothing');
});

function counted(run) {
  const compute=THREE.BufferGeometry.prototype.computeBoundingBox;
  let computed=0;
  THREE.BufferGeometry.prototype.computeBoundingBox=function() {
    computed++;
    return compute.call(this);
  };
  try {
    run();
  } finally {
    THREE.BufferGeometry.prototype.computeBoundingBox=compute;
  }
  return computed;
}

function measured(geometry) {
  const copy=geometry.clone();
  copy.computeBoundingBox();
  return copy.boundingBox;
}

function sameBox(a,b) {
  return same(a.min,b.min) && same(a.max,b.max);
}

test('the first close-up measures an unmeasured subject in one pass over its vertices and keeps signed zeros as three keeps them',()=>{
  const root=new THREE.Group();
  const bin=mesh([-0,1,-1, 0,-0,-0, -0,2,-2, -0,-0,-0, 0,3,-3],root);
  bin.name='Galvanized bin';
  const position=bin.geometry.attributes.position;
  const expected=measured(bin.geometry);
  assert.ok(Object.is(expected.min.x,-0) && Object.is(expected.max.x,0) && Object.is(expected.min.y,-0) && Object.is(expected.max.z,-0));
  const meter=metered([position]);
  let found, computed;
  assert.deepEqual(meter.during(()=>{ found=subjectBody({kind:'columns',root}); }),[0],'Finding the subject reads no vertex');
  assert.equal(bin.geometry.boundingBox,null,'Finding the subject leaves its geometry as it was');
  assert.deepEqual(meter.during(()=>{ computed=counted(()=>subjectCentre(root,found,0,0,50,new THREE.Vector3())); }),[3*position.count],'The first close-up reads each coordinate once');
  assert.equal(computed,0,'The first close-up does not hand the geometry to three for a second pass');
  assert.ok(sameBox(bin.geometry.boundingBox,expected),`${bin.geometry.boundingBox.min.toArray()} ${bin.geometry.boundingBox.max.toArray()} must equal a fresh measure`);
});

test('bounds the own pass cannot give are measured by three, and edited or replaced vertices get their exact own bounds',()=>{
  const root=new THREE.Group();
  class Shifted extends THREE.BufferAttribute {
    getX(index) {
      return super.getX(index)+1;
    }
  }
  const shapes={
    morph:mesh([0,0,0, 1,1,1],root),
    edited:mesh([0,0,0, 1,1,1],root),
    infinite:mesh([0,0,0, Infinity,1,1],root),
    declared:mesh([0,0,0, 1,1,1],root),
    swapped:mesh([0,0,0, 1,1,1],root),
    retyped:mesh([0,0,0, 1,1,1],root),
    shifted:mesh([0,0,0, 1,1,1],root),
    custom:mesh([0,0,0, 1,1,1],root),
  };
  shapes.custom.geometry.computeBoundingBox=function() {
    THREE.BufferGeometry.prototype.computeBoundingBox.call(this);
    this.boundingBox.expandByScalar(2);
  };
  shapes.retyped.geometry.setAttribute('position',new THREE.BufferAttribute(new Int16Array([0,0,0, 16384,-32767,8]),3));
  shapes.shifted.geometry.setAttribute('position',new Shifted(new Float32Array([0,0,0, 2,1,1]),3));
  for(const node of Object.values(shapes)) node.name='Galvanized bin';
  shapes.morph.geometry.morphAttributes.position=[new THREE.BufferAttribute(new Float32Array([-5,0,0, 0,9,0]),3)];
  const declared=new THREE.Box3(new THREE.Vector3(-1,-1,-1),new THREE.Vector3(2,2,2));
  shapes.declared.geometry.boundingBox=declared;
  const found=subjectBody({kind:'columns',root});
  const edited=shapes.edited.geometry.attributes.position;
  edited.array[3]=7;
  edited.needsUpdate=true;
  shapes.swapped.geometry.setAttribute('position',new THREE.BufferAttribute(new Float32Array([0,0,0, -6,2,2]),3));
  shapes.retyped.geometry.attributes.position.normalized=true;
  const expected=Object.fromEntries(Object.entries(shapes).map(([name,node])=>[name,name==='declared' ? declared.clone() : measured(node.geometry)]));
  expected.custom.expandByScalar(2);
  const computed=counted(()=>subjectCentre(root,found,0,0,50,new THREE.Vector3()));
  assert.equal(computed,5,'Morph targets, unbounded coordinates, normalized attributes, attributes with their own reads and geometries with their own measure are measured by three');
  assert.equal(shapes.declared.geometry.boundingBox,declared,'A declared box is kept');
  for(const [name,node] of Object.entries(shapes)) assert.ok(sameBox(node.geometry.boundingBox,expected[name]),`${name} must equal its expected bounds`);
  assert.deepEqual(shapes.edited.geometry.boundingBox.max.toArray(),[7,1,1]);
  assert.deepEqual(shapes.morph.geometry.boundingBox.min.toArray(),[-5,0,0]);
  assert.deepEqual(shapes.retyped.geometry.boundingBox.min.toArray(),[0,-1,0]);
  assert.deepEqual(shapes.shifted.geometry.boundingBox.max.toArray(),[3,1,1]);
  assert.deepEqual(shapes.custom.geometry.boundingBox.max.toArray(),[3,3,3]);
});

test('changes below a subject are seen at once: moving parts, edited vertices, swapped attributes and new parts',()=>{
  const root=new THREE.Group(), body=new THREE.Group();
  root.add(body);
  const part=mesh([-10,0,0, 10,0,0, 0,6,30, 0,9,1],body);
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  function check(message) {
    freshCentre(root,[body],0,0,12,expected);
    subjectCentre(root,[body],0,0,12,actual);
    assert.ok(same(expected,actual),`${message}: ${actual.toArray()} must equal ${expected.toArray()}`);
  }
  check('initial');
  part.position.x=3;
  check('a part moves inside a still body');
  const position=part.geometry.attributes.position;
  position.array[0]=-4;
  position.array[3]=8;
  position.needsUpdate=true;
  check('vertices are edited in place');
  position.array=new Float32Array([-2,1,0, 6,0,0, 0,6,30, 0,2,1]);
  position.needsUpdate=true;
  check('the vertex array is replaced');
  part.geometry.setAttribute('position',new THREE.BufferAttribute(new Float32Array([-7,3,-2, 11,0,0, 0,6,30]),3));
  check('the attribute is replaced');
  const copied=part.geometry.attributes.position, version=copied.version;
  copied.copy(new THREE.BufferAttribute(new Float32Array([-3,2,0, 9,1,0, 0,6,30]),3));
  assert.equal(copied.version,version);
  check('the attribute copies another array without a new version');
  mesh([-11,4,-11, -9,5,-9, 30,1,1],body);
  check('a part is added');
  body.remove(body.children[0]);
  check('a part is removed');
});

test('vertices exactly on the footprint edge count and the next representable position does not',()=>{
  const root=new THREE.Group();
  const edge=6.25, beyond=6.25+2**-21;
  assert.equal(Math.fround(beyond),beyond);
  const body=mesh([edge,1,0, -2,3,0, beyond,9,0, 0,0,-40],root);
  const centre=subjectCentre(root,[body],0,0,6.25,new THREE.Vector3());
  assert.ok(same(centre,freshCentre(root,[body],0,0,6.25,new THREE.Vector3())));
  assert.deepEqual(centre.toArray(),[(edge-2)/2,2,0]);
});

test('contained subjects keep their declared bounds, outside subjects add nothing and an empty view keeps the focus',()=>{
  const root=new THREE.Group();
  const inside=mesh([0,0,0, 1,1,1],root);
  inside.geometry.boundingBox=new THREE.Box3(new THREE.Vector3(-2,0,-2),new THREE.Vector3(4,8,2));
  const outside=mesh([90,0,90, 95,5,95],root);
  const centre=subjectCentre(root,[inside,outside],0,0,20,new THREE.Vector3());
  assert.deepEqual(centre.toArray(),[1,4,0]);
  assert.deepEqual(subjectCentre(root,[outside],0,0,20,new THREE.Vector3()).toArray(),[0,0,0]);
  assert.deepEqual(subjectCentre(root,[],3,4,20,new THREE.Vector3()).toArray(),[3,0,4]);
});

test('a negative zero translation keeps the sign of a zero coordinate exactly',()=>{
  const root=new THREE.Group();
  const body=mesh([0,0,0, -0,0,0, -100,0,0],root);
  body.matrixAutoUpdate=false;
  body.matrix.fromArray([-1,0,0,0, -0,1,0,0, -0,0,1,0, -0,0,0,1]);
  const centre=subjectCentre(root,[body],0,0,10,new THREE.Vector3());
  const expected=freshCentre(root,[body],0,0,10,new THREE.Vector3());
  assert.ok(Object.is(expected.x,0),`The per-vertex path spans -0 to +0 (${expected.x})`);
  assert.ok(same(centre,expected),`${centre.toArray()} must equal ${expected.toArray()}`);
});

test('coordinates that overflow on one axis are left out exactly as the per-vertex path leaves them out',()=>{
  const root=new THREE.Group();
  const body=new THREE.Mesh(new THREE.BufferGeometry(),new THREE.MeshBasicMaterial());
  body.geometry.setAttribute('position',new THREE.BufferAttribute(new Float64Array([1e300,5,1e300, 0,0,0, 1,1,1]),3));
  body.rotation.y=Math.PI/4;
  body.scale.setScalar(1e10);
  body.name='Galvanized bin';
  root.add(body);
  const found=subjectBody({kind:'columns',root});
  const centre=subjectCentre(root,found,0,0,Infinity,new THREE.Vector3());
  const expected=freshCentre(root,found,0,0,Infinity,new THREE.Vector3());
  assert.equal(expected.y,5e9,'The overflowing vertex is not part of the view');
  assert.ok(same(centre,expected),`${centre.toArray()} must equal ${expected.toArray()}`);
});

function integerLattice(columns,rows,seed) {
  return Uint32Array.from(lattice(columns,rows,seed),(value,i)=>2**24+1+2*Math.round(i%3===1 ? value*3 : (value+10)/2));
}

test('packed subject bounds stand in for preparation only on unedited whole arrays the bake derived, and every other array is prepared from its vertices and stays exact',t=>{
  t.after(()=>scenerySource(undefined));
  const tug='Harbor tug', flat=lattice(48,48,44);
  const sources={
    carved:lattice(64,64,41),
    shaped:lattice(64,64,42),
    later:lattice(48,48,43),
    wide:Float32Array.from({length:48*48*4},(_,i)=>i%4===3 ? 1 : flat[Math.floor(i/4)*3+i%4]),
    integer:integerLattice(40,40,45),
    edited:lattice(48,48,46),
    shrunk:Float32Array.from([...lattice(48,48,47),30,9,30,-30,-9,-30]),
    large:lattice(280,250,48),
  };
  const layout=Object.keys(sources);
  function build(runtime) {
    const root=new THREE.Group(), found={};
    function part(key,name,value,itemSize=3) {
      const geometry=value.isBufferGeometry ? value : new THREE.BufferGeometry().setAttribute('position',new THREE.BufferAttribute(value,itemSize));
      const node=new THREE.Mesh(geometry,new THREE.MeshBasicMaterial());
      node.name=name;
      node.position.x=40*Object.keys(found).length;
      if(key==='integer') node.position.set(node.position.x-(2**24+11),-(2**24),-(2**24+11));
      root.add(node);
      found[key]=node;
    }
    const carved=scenery('subject-test/carved',()=>new Float32Array(sources.carved));
    part('carved',tug,carved);
    part('shaped',tug,scenery('subject-test/shaped',()=>new THREE.BufferGeometry().setAttribute('position',new THREE.BufferAttribute(new Float32Array(sources.shaped),3))));
    part('later',runtime ? tug : 'Bystander',scenery('subject-test/later',()=>new Float32Array(sources.later)));
    part('wide',tug,scenery('subject-test/wide',()=>new Float32Array(sources.wide)),4);
    part('integer',tug,scenery('subject-test/integer',()=>new Uint32Array(sources.integer)));
    part('edited',tug,scenery('subject-test/edited',()=>new Float32Array(sources.edited)));
    part('shrunk',tug,scenery('subject-test/shrunk',()=>new Float32Array(sources.shrunk)));
    part('large',tug,scenery('subject-test/large',()=>new Float32Array(sources.large)));
    part('copied',tug,sceneryCopy(new Float32Array(carved),carved));
    part('unaliased',tug,new Float32Array(carved));
    return {root,found};
  }
  const {directory,bytes}=bakeScenery(()=>subjectScenery({kind:'beams',root:build(false).root}));
  assert.deepEqual(Object.keys(directory).filter(key=>key.includes('#')).sort(),
    ['carved','edited','large','shaped','shrunk'].flatMap(name=>['bounds','extent','links'].map(part=>`subject-test/${name}#subject-${part}`)));
  installScenery(directory,(start,length)=>new Uint8Array(bytes.subarray(start,start+length)));
  const {root,found}=build(true);
  const edited=found.edited.geometry.attributes.position;
  for(let i=0;i<edited.count;i++) if(edited.array[i*3]<-4) edited.array[i*3+1]+=5;
  edited.needsUpdate=true;
  found.shrunk.geometry.attributes.position.count=48*48;
  const keys=[...layout,'copied','unaliased'], bodies=keys.map(key=>found[key]);
  const meter=metered(bodies.map(node=>node.geometry.attributes.position));
  const packed=new Set(['carved','shaped','large','copied']);
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  function close(fx,reach,label) {
    const reads=meter.during(()=>subjectCentre(root,bodies,fx,0,reach,actual));
    freshCentre(root,bodies,fx,0,reach,expected);
    assert.ok(same(expected,actual),`${label}: ${actual.toArray()} must equal ${expected.toArray()}`);
    return reads;
  }
  const measuring=close(-200,1,'a footprint that holds no part');
  keys.forEach((key,k)=>{
    const pass=3*meter.counters[k].vertices;
    assert.equal(measuring[k],packed.has(key) ? 0 : pass,`${key}: ${packed.has(key) ? 'packed bounds stand in for a measure' : 'the part is measured from its vertices'}`);
  });
  keys.forEach((key,k)=>{
    const pass=3*meter.counters[k].vertices, x=40*k;
    assert.deepEqual(close(x,12,`${key} contained`),keys.map(()=>0),`${key}: a contained close-up reads nothing once measured`);
    const cut=close(x+9,5,`${key} cut`);
    if(packed.has(key)) assert.ok(cut[k]>0 && cut[k]<=scanShare*pass,`${key}: packed cells replace preparation (${cut[k]/pass})`);
    else assert.ok(cut[k]>=pass,`${key}: the part is arranged from its vertices (${cut[k]/pass})`);
    for(let i=1;i<4;i++) assert.ok(close(x+9-i*.3,5+i*.2,`${key} cut ${i}`)[k]<=scanShare*pass,`${key}: later close-ups read only cut cells`);
  });
  assert.throws(()=>bakeScenery(()=>subjectScenery({kind:'beams',root})),/Unexpected scenery derivation/,'A bake refuses bounds for arrays it did not capture');
  assert.throws(()=>bakeScenery(()=>{
    const clash=new THREE.Group(), array=scenery('subject-test/clash',()=>new Float32Array(sources.carved));
    scenery('subject-test/clash#subject-extent',()=>new Float32Array(6));
    const node=new THREE.Mesh(new THREE.BufferGeometry().setAttribute('position',new THREE.BufferAttribute(array,3)),new THREE.MeshBasicMaterial());
    node.name=tug;
    clash.add(node);
    subjectScenery({kind:'beams',root:clash});
  }),/Unexpected scenery derivation/,'A bake refuses bounds whose name another asset holds');
});

test('the native bake carries bounds for every scenery-built subject, so packed close-ups prepare no subject vertex and stay exact',t=>{
  t.after(()=>scenerySource(undefined));
  const {directory,bytes}=bakeScenery(()=>{
    for(const kind of Object.keys(names)) {
      const {stage,root}=staged(kind);
      try {
        subjectScenery({kind,root});
      } finally {
        stage.dispose();
      }
    }
  });
  assert.deepEqual(Object.keys(directory).filter(key=>key.includes('#subject-')).sort(),
    ['carved-Chalet/lodge','carved-Harbor tug/positions','carved-Lighthouse/positions','west-hall'].flatMap(name=>['bounds','extent','links'].map(part=>`${name}#subject-${part}`)));
  installScenery(directory,(start,length)=>new Uint8Array(bytes.subarray(start,start+length)));
  for(const kind of Object.keys(names)) {
    const packed=!['columns','stack'].includes(kind);
    for(const widthMm of [110.93,52]) {
      const run=flow(kind,widthMm), where=`packed ${kind} at ${widthMm}mm`;
      try {
        const {overview,first,after,second}=tour(run);
        assert.ok(overview && after,`${where}: frames outside the close-up read no subject vertex`);
        run.meter.counters.forEach((counter,k)=>{
          const pass=3*counter.vertices, scan=scanShare*pass*counter.users;
          const heavy=[...first,...second].filter(frame=>frame[k]>scan).length;
          assert.ok(heavy<=(packed ? 0 : 1),`${where}: ${heavy} frames prepare an array`);
        });
        if(widthMm>100 && ['beams','ribbon','heat'].includes(kind)) assert.equal(total([...first,...second]),0,`${where}: an uncut packed subject reads no vertex`);
        const bounds=new THREE.Box3();
        for(const body of run.bodies) body.traverse(child=>{
          if(solid(child)) bounds.union(new THREE.Box3().setFromBufferAttribute(child.geometry.attributes.position).applyMatrix4(relative(child,run.root)));
        });
        const middle=bounds.getCenter(new THREE.Vector3()), span=bounds.getSize(new THREE.Vector3());
        const expected=new THREE.Vector3(), actual=new THREE.Vector3();
        for(let i=0;i<12;i++) {
          const angle=i/12*2*Math.PI, reach=Math.max(span.x,span.z)*(.15+.05*(i%4));
          const fx=middle.x+Math.cos(angle)*span.x*.3, fz=middle.z+Math.sin(angle)*span.z*.3;
          const reads=run.meter.during(()=>subjectCentre(run.root,run.bodies,fx,fz,reach,actual));
          freshCentre(run.root,run.bodies,fx,fz,reach,expected);
          assert.ok(same(expected,actual),`${where}, footprint ${i}: ${actual.toArray()} must equal ${expected.toArray()}`);
          if(packed) run.meter.counters.forEach((counter,k)=>assert.ok(reads[k]<=scanShare*3*counter.vertices*counter.users,`${where}, footprint ${i}: packed cells replace preparation`));
        }
      } finally {
        run.dispose();
      }
    }
  }
});

test('every scene graph, transform, attribute layout and footprint matches a fresh vertex scan bit for bit',()=>{
  const rand=random(4038), pick=list=>list[Math.floor(rand()*list.length)], span=s=>(rand()*2-1)*s;
  const zero=()=>rand()<.5 ? -0 : 0;
  const coordinate=kind=>rand()<.08 ? zero() : kind==='lattice' ? Math.round(span(8)) : span(kind==='far' ? 4000 : 40)+(kind==='offset' ? 300 : 0);
  function geometry(kind) {
    const count=rand()<.1 ? 400+Math.floor(rand()*1600) : 1+Math.floor(rand()*240);
    const g=new THREE.BufferGeometry();
    if(kind==='normalized') {
      const a=new Int16Array(count*3).map(()=>Math.floor(span(32767)));
      g.setAttribute('position',new THREE.BufferAttribute(a,3,true));
    } else if(kind==='interleaved') {
      const a=new Float32Array(count*5).map(()=>coordinate('plain'));
      g.setAttribute('position',new THREE.InterleavedBufferAttribute(new THREE.InterleavedBuffer(a,5),3,1));
    } else if(kind==='half') {
      const a=new Uint16Array(count*3).map(()=>THREE.DataUtils.toHalfFloat(coordinate('plain')));
      g.setAttribute('position',new THREE.Float16BufferAttribute(a,3));
    } else if(kind==='wide' || kind==='narrow') {
      const width=kind==='wide' ? 4 : 2;
      const a=new Float32Array(count*width+(rand()<.3 ? 1 : 0)).map(()=>coordinate('plain'));
      g.setAttribute('position',new THREE.BufferAttribute(a,width));
    } else if(kind==='double') {
      const a=new Float64Array(count*3).map(()=>coordinate('plain')+span(1e-9));
      g.setAttribute('position',new THREE.BufferAttribute(a,3));
    } else if(kind==='integer') {
      const a=new Int16Array(count*3).map(()=>Math.round(span(60)));
      g.setAttribute('position',new THREE.BufferAttribute(a,3));
    } else {
      const a=new Float32Array(count*3).map(()=>coordinate(kind));
      if(kind==='flat') for(let i=1;i<a.length;i+=3) a[i]=2;
      if(kind==='nan' && count>1) a[3]=NaN;
      if(kind==='infinite' && count>1) a[4]=Infinity;
      if(kind==='huge' && count>1) a[5]=3e38;
      g.setAttribute('position',new THREE.BufferAttribute(a,3));
    }
    if(rand()<.05) g.boundingBox=new THREE.Box3(new THREE.Vector3(-1,-1,-1),new THREE.Vector3(1,1,1));
    return g;
  }
  const kinds=['plain','plain','plain','lattice','flat','offset','far','normalized','interleaved','half','wide','narrow','double','integer','nan','infinite','huge'];
  let style='aligned';
  const signed=()=>rand()<.15 ? zero() : span(30);
  const axis=()=>rand()<.04 ? zero() : (rand()<.25 ? -1 : 1)*(.2+rand()*3);
  function place(n) {
    if(style==='free') {
      n.position.set(span(30),span(30),span(30));
      n.rotation.set(span(3),span(3),span(3));
      n.scale.set(.2+rand()*3,.2+rand()*3,.2+rand()*3);
      return;
    }
    n.position.set(signed(),signed(),signed());
    if(style==='yaw') n.rotation.y=rand()<.2 ? pick([Math.PI/2,Math.PI,-Math.PI/2]) : span(3);
    n.scale.set(axis(),axis(),axis());
  }
  function node(depth,name) {
    let n;
    if(depth>2 || rand()<.5) {
      const g=geometry(pick(kinds)), r=rand();
      if(r<.08) {
        n=new THREE.InstancedMesh(g,new THREE.MeshBasicMaterial(),2);
        for(let i=0;i<2;i++) n.setMatrixAt(i,new THREE.Matrix4().makeTranslation(span(50),span(50),span(50)));
      } else if(r<.14) n=new THREE.Line(g,new THREE.LineBasicMaterial());
      else if(r<.18) n=new THREE.Points(g,new THREE.PointsMaterial());
      else {
        n=new THREE.Mesh(g,new THREE.MeshBasicMaterial());
        if(rand()<.06) n.userData.overlay=true;
        if(rand()<.04) n.userData.text='label';
      }
    } else n=new THREE.Group();
    n.name=name ?? 'part';
    place(n);
    if(rand()<.06) n.matrixAutoUpdate=false;
    if(depth<3 && (!n.isMesh || rand()<.35)) for(let i=1+Math.floor(rand()*3);i>0;i--) n.add(node(depth+1));
    return n;
  }
  function mutate(root,bodies) {
    const all=[];
    root.traverse(n=>all.push(n));
    const parts=all.filter(n=>n!==root);
    const editable=all.filter(n=>n.geometry?.attributes.position.isBufferAttribute && n.geometry.attributes.position.array instanceof Float32Array);
    const r=rand();
    if(r<.25) {
      const n=pick(parts);
      n.position.x+=span(5);
      if(style==='aligned') n.scale.y*=.5+rand();
      else n.rotation.y+=span(.5);
      if(!n.matrixAutoUpdate) n.updateMatrix();
    } else if(r<.4 && editable.length) {
      const p=pick(editable).geometry.attributes.position;
      for(let i=0;i<p.array.length;i+=7) p.array[i]+=span(20);
      p.needsUpdate=true;
    } else if(r<.5 && editable.length) {
      const m=pick(editable), old=m.geometry.attributes.position;
      m.geometry.setAttribute('position',new THREE.BufferAttribute(old.array.map(v=>v+span(10)),old.itemSize));
    } else if(r<.58) pick(bodies).add(node(2));
    else if(r<.66) {
      const b=pick(bodies);
      if(b.children.length) b.remove(b.children[0]);
    } else if(r<.74 && editable.length) {
      const p=pick(editable).geometry.attributes.position, dx=span(300), dz=span(300);
      for(let i=0;i<p.count;i++) {
        p.array[i*p.itemSize]+=dx;
        p.array[i*p.itemSize+2]+=dz;
      }
      p.needsUpdate=true;
    } else if(r<.8 && editable.length) {
      const p=pick(editable).geometry.attributes.position;
      p.array=new Float32Array(p.array);
      p.array[0]+=1;
      p.needsUpdate=true;
    } else if(r<.86) {
      const n=pick(parts);
      n.matrixAutoUpdate=false;
      n.matrix.elements[3]=span(.01);
      n.matrix.elements[15]=1+span(.01);
    } else if(r<.9) {
      const n=pick(parts);
      n.matrixAutoUpdate=false;
      n.matrix.elements[12]=-0;
    }
  }
  function grazing(root) {
    const meshes=[];
    root.traverse(n=>{ if(solid(n) && n.geometry.attributes.position.count>=1) meshes.push(n); });
    if(!meshes.length) return null;
    const m=pick(meshes), p=m.geometry.attributes.position;
    const v=new THREE.Vector3().fromBufferAttribute(p,Math.floor(rand()*p.count)).applyMatrix4(relative(m,root));
    if(!Number.isFinite(v.x) || !Number.isFinite(v.z)) return null;
    const reach=1+rand()*30;
    return rand()<.5 ? [v.x+reach,v.z+span(reach),reach] : [v.x+span(reach),v.z-reach,reach];
  }
  const expected=new THREE.Vector3(), actual=new THREE.Vector3();
  let calls=0, partial=0, grazed=0, measuredBoxes=0;
  for(let it=0;it<260;it++) {
    const root=new THREE.Group();
    style=pick(['aligned','aligned','yaw','free']);
    const bodies=[];
    for(let i=1+Math.floor(rand()*3);i>0;i--) {
      const b=node(0,'Galvanized bin');
      bodies.push(b);
      (rand()<.5 ? root : root.children[0] ?? root).add(b);
    }
    if(rand()<.5) subjectBody({kind:'columns',root});
    let fx=span(30), fz=span(30), reach=rand()<.04 ? pick([Infinity,NaN,0,-3]) : 2+rand()*60;
    for(let step=0;step<6;step++) {
      if(rand()<.5) mutate(root,bodies);
      if(step && rand()<.4) {
        fx+=span(3);
        fz+=span(3);
        reach*=.9+rand()*.2;
      }
      const edge=rand()<.25 && grazing(root);
      if(edge) {
        [fx,fz,reach]=edge;
        grazed++;
      }
      for(let repeat=0;repeat<2;repeat++) {
        const unmeasured=[];
        for(const body of bodies) body.traverse(n=>{ if(solid(n) && n.geometry.boundingBox===null) unmeasured.push([n.geometry,new THREE.Box3().setFromBufferAttribute(n.geometry.attributes.position)]); });
        subjectCentre(root,bodies,fx,fz,reach,actual);
        for(const [geometry,box] of unmeasured) assert.ok(sameBox(geometry.boundingBox,box),`iteration ${it} step ${step}: measured bounds must equal a fresh measure`);
        measuredBoxes+=unmeasured.length;
        freshCentre(root,bodies,fx,fz,reach,expected);
        calls++;
        if(!(expected.x===fx && expected.y===0 && expected.z===fz)) partial++;
        assert.ok(same(expected,actual),`iteration ${it} step ${step} (${style}): ${actual.toArray()} must equal ${expected.toArray()}`);
      }
    }
  }
  assert.ok(partial>calls*.8 && grazed>200 && measuredBoxes>400,`The comparison must exercise real subjects (${partial}/${calls}, ${grazed} grazing, ${measuredBoxes} measured)`);
});

test('repeated contact bounds skip unchanged vertex data and honor array replacement and updates',()=>{
  const position=new THREE.BufferAttribute(Float32Array.of(-4,1,7,0,-2,3,2,9,-1),3);
  const geometry=new THREE.BufferGeometry().setAttribute('position',position);
  const meter=metered([position]);
  const measure=()=>measureBounds(geometry);
  assert.deepEqual(meter.during(measure),[position.count*3]);
  const bounds=geometry.boundingBox;
  assert.deepEqual(meter.during(measure),[0]);
  position.setXYZ(0,6,9,26);
  position.needsUpdate=true;
  assert.deepEqual(meter.during(measure),[position.count*3]);
  assert.equal(geometry.boundingBox,bounds);
  assert.ok(bounds.equals(new THREE.Box3().setFromBufferAttribute(position)));
  assert.deepEqual(meter.during(measure),[0]);
  position.array=Float32Array.of(-9,2,3,1,5,4,8,3,0);
  measure();
  assert.equal(geometry.boundingBox,bounds);
  assert.ok(bounds.equals(new THREE.Box3().setFromBufferAttribute(position)));
  geometry.morphAttributes.position=[new THREE.BufferAttribute(Float32Array.of(-9,2,3,1,5,4,9,3,0),3)];
  measure();
  assert.equal(bounds.max.x,9);
  let custom=0;
  geometry.computeBoundingBox=()=>{custom++;};
  geometry.morphAttributes.position=[];
  measure();
  assert.equal(custom,1);
});
