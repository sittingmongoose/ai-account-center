import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { alpine } from '../../../web-dashboard/hologram/worlds/alpine.js';
import { installGlacierSurface } from '../../../web-dashboard/hologram/worlds/alpine-ice.js';
import { exhibit } from '../../../web-dashboard/tests/browser/optics/samples.js';

function fingerprint(array) {
  let sum = 2166136261;
  for (const byte of new Uint8Array(array.buffer,array.byteOffset,array.byteLength)) {
    sum = Math.imul(sum ^ byte,16777619);
  }
  return sum;
}

function signature(geometry) {
  const { position,geology,normal } = geometry.attributes;
  return [position,geology,normal,geometry.index].map(attribute=>fingerprint(attribute.array)).join('/');
}

function sample(name,chart) {
  const lanes = [], signatures = [];
  installGlacierSurface(({spans,z,back,width})=>{ lanes.push({spans,z,back,width}); });
  alpine({
    root:new THREE.Group(), style:'cinematic', exhibit:chart,
    phase:{ time:{value:0}, enabled:true }, color:()=>'#39b8ee',
    pick(mesh) {
      if (mesh.name==='Alpine ridge') signatures.push(signature(mesh.geometry));
    },
    animate() {}, prepareView() {},
  });
  installGlacierSurface(undefined);
  if (!lanes.length || lanes.length!==signatures.length) throw Error(name);
  return { name,lanes,signatures,budget:Math.floor(42000/lanes.length) };
}

const readings = (name,items)=>sample(name,{items,max:100,unit:'%'});
const changed = exhibit('ribbon');
for (const item of changed.items) if (item.col===79) item.value += 2;
const fixtures = [
  sample('ribbon',exhibit('ribbon')),
  sample('refresh',changed),
  readings('sparse',[
    [0,0],[1,100],[3,null],[4,0.01],[5,null],[7,80],[9,10],[11,67],
  ].map(([at,value],i)=>({id:i,at,value,state:i>=6?'projected':'measured'}))),
  readings('dense',Array.from({length:4096},(_,i)=>({
    id:i,at:i,value:i===2200 ? null : i%101,state:i>3500?'projected':'measured',
  }))),
  readings('wide',Array.from({length:4096},(_,i)=>({
    id:i,at:i*2,end:i*2+1,value:i%2===0 ? null : i%101,
  }))),
  readings('single',[{id:0,at:0,value:0}]),
];

function geometryTypes() {
  class BufferAttribute {
    constructor(array) { this.array = array; }
    setUsage() { return this; }
    setY(i,y) { this.array[i*3+1] = y; }
    setZ(i,z) { this.array[i*3+2] = z; }
  }
  class BufferGeometry {
    attributes = {};
    setAttribute(name,value) { this.attributes[name] = value; }
    setIndex(index) {
      if (!Array.isArray(index)) this.index = index;
      else {
        const ArrayType = index.some(i=>i>=65535) ? Uint32Array : Uint16Array;
        this.index = new BufferAttribute(new ArrayType(index));
      }
    }
  }
  class Box3 {
    min = {x:Infinity,y:Infinity,z:Infinity};
    max = {x:-Infinity,y:-Infinity,z:-Infinity};
    getBoundingSphere() {}
  }
  return {
    BufferAttribute, BufferGeometry, Box3, Sphere:class {},
    MathUtils:{
      lerp:(a,b,t)=>(1-t)*a+t*b,
      smoothstep(x,a,b) {
        const t = Math.max(0,Math.min(1,(x-a)/(b-a)));
        return t*t*(3-2*t);
      },
    },
  };
}

function compare({name,lanes,signatures,budget}) {
  const maxima = {};
  let vertices = 0, faces = 0, wide = false;
  function match(key,a,b) {
    if (a.constructor!==b.constructor || a.length!==b.length) throw Error(name+' '+key+' size or type');
    let max = 0;
    for (let i=0;i<a.length;i++) {
      max = Math.max(max,Math.abs(a[i]-b[i]));
      if (!Number.isFinite(a[i]) || !Object.is(a[i],b[i])) throw Error(name+' '+key+' '+i+' '+a[i]+' vs '+b[i]);
    }
    maxima[key] = Math.max(maxima[key] || 0,max);
  }
  for (const [i,lane] of lanes.entries()) {
    installGlacierSurface(undefined);
    const js = glacier(lane,budget);
    if (signature(js.geometry)!==signatures[i]) throw Error(name+' web reference changed');
    let called = false;
    installGlacierSurface((...args)=>{
      const result = installed(...args);
      if (!result) throw Error(name+' native surface failed');
      called = true;
      return result;
    });
    const swift = glacier(lane,budget);
    if (!called) throw Error(name+' native surface missing');
    match('rest',js.rest,swift.rest);
    for (const key of ['position','geology','normal']) {
      match(key,js.geometry.attributes[key].array,swift.geometry.attributes[key].array);
    }
    const index = js.geometry.index.array;
    wide ||= index instanceof Uint32Array;
    match('index',index,swift.geometry.index.array);
    vertices += js.rest.length/3;
    faces += index.length/3;
    for (let faceIndex=0;faceIndex<index.length/3;faceIndex++) {
      const item = js.pick({faceIndex});
      if (!item || item!==swift.pick({faceIndex})) throw Error(name+' owner '+faceIndex);
    }
    for (const t of [0,0.41,1]) {
      const rise = x=>Math.min(1,Math.max(0,t*2-(x+35)/70));
      js.reveal(rise);
      swift.reveal(rise);
      match('reveal',js.geometry.attributes.position.array,swift.geometry.attributes.position.array);
    }
    match('rest',js.rest,swift.rest);
  }
  if (!faces || (name==='wide' && !wide)) throw Error(name+' incomplete fixture');
  return JSON.stringify({name,lanes:lanes.length,vertices,faces,wide,maxima});
}

function bridgeChecks() {
  if (typeof installed!=='function') throw Error('Missing glacier registration');
  const build = globalThis.__aacGlacier;
  const packet = new Float64Array([2,1,0,-1,3,2,-1,1,0,1,2,0,0,1]);
  const padded = new Float64Array(packet.length+4);
  padded.set(packet,2);
  const mesh = build(padded.subarray(2,-2));
  if (!mesh || mesh[0][4]!==1 || mesh[0][13]!==2) throw Error('Offset view');
  const malformed = [null,{},new Float32Array(packet),packet.slice(1),packet.slice(0,-1)];
  for (const [i,x] of [[0,0],[1,2],[2,Infinity],[5,NaN],[6,NaN],[8,3],[12,-1],[13,2]]) {
    const copy = packet.slice();
    copy[i] = x;
    malformed.push(copy);
  }
  for (const input of malformed) if (build(input)) throw Error('Malformed input accepted');
}

function bench({lanes,budget},native) {
  installGlacierSurface(native ? installed : undefined);
  let count = 0;
  for (const lane of lanes) count += glacier(lane,budget).geometry.index.array.length;
  return count;
}

const source = file=>readFileSync(new URL(file,import.meta.url),'utf8')
  .replace(/^import .*;$/gm,'').replace(/^export \{.*;$/gm,'').replace(/^export /gm,'');
process.stdout.write([
  'const THREE = ('+geometryTypes.toString()+')();',
  source('../../../web-dashboard/hologram/worlds/alpine-ice.js'),
  source('../../Renderer/glacier.js'),
  'const installed = nativeSurface;',
  fingerprint,signature,compare,bridgeChecks,bench,
  'const fixtures = '+JSON.stringify(fixtures)+';',
].join('\n'));
