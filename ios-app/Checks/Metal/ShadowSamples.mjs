import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { alpine } from '../../../web-dashboard/hologram/worlds/alpine.js';
import { glacierLight } from '../../../web-dashboard/hologram/worlds/alpine-shadow.js';
import { canyon } from '../../../web-dashboard/hologram/worlds/canyon.js';
import { shadowUniforms } from '../../../web-dashboard/hologram/worlds/canyon-rock-shadow.js';
import { exhibit } from '../../../web-dashboard/tests/browser/optics/samples.js';

function fingerprint(bytes) {
  let hash = 2166136261;
  for (const byte of bytes) hash = Math.imul(hash ^ byte,16777619);
  return hash;
}

function sample(name,chart,ice) {
  const kit = {
    root:new THREE.Group(), style:'cinematic', exhibit:chart, vertexMotion:true,
    phase:{time:{value:0},enabled:true}, color:()=>'#39b8ee',
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    animate() {}, release() {}, prepareView() {}, pick() {}, tick() {},
  };
  if (ice) alpine(kit);
  else canyon(kit);
  const meshes = [];
  kit.root.traverse(({name,geometry,position:{x,z}})=>{
    if (name!==(ice?'Alpine ridge':'Navajo sandstone')) return;
    const {position,geology} = geometry.attributes;
    const index = geometry.index.array;
    meshes.push({
      x,z,position:Array.from(position.array),geology:ice?Array.from(geology.array):null,
      index:Array.from(index),wide:index instanceof Uint32Array,
    });
  });
  if (!meshes.length) throw Error(name);
  const texture = ice ? glacierLight(kit).iceShadow : shadowUniforms(kit).depths;
  return {name,ice,meshes,hash:fingerprint(texture.value.image.data)};
}

const sparse = exhibit('stack');
sparse.max = 1e6;
for (const item of sparse.items) {
  item.value = item.col===1 || item.row===2 ? 0 : item.col===2 ? null : item.value*1e4;
  if (item.value===null) item.state = 'unavailable';
}
const fixtures = [
  sample('stack',exhibit('stack'),false),
  sample('ribbon',exhibit('ribbon'),true),
  sample('sparse-stack',sparse,false),
  sample('sparse-ice',{unit:'%',max:100,items:[
    [0,0],[1,100],[3,null],[4,.01],[5,null],[7,80],[9,10],[11,67],
  ].map(([at,value],i)=>({id:i,at,value,state:i>=6?'projected':'measured'}))},true),
  sample('wide-ice',{unit:'tokens',max:1e8,items:Array.from({length:4096},(_,i)=>({
    id:i,at:i*2,end:i*2+1,value:i%2===0 ? null : (i%101)*1e6,
  }))},true),
  sample('beams',exhibit('beams'),false),
];

function hydrate({name,ice,meshes,hash}) {
  const nodes = meshes.map(({position,geology,index,wide,x,z})=>{
    const array = new Float32Array(position);
    const points = {
      array,count:array.length/3,itemSize:3,
      getX:i=>array[i*3],getY:i=>array[i*3+1],getZ:i=>array[i*3+2],
    };
    const attributes = {position:points,geology:ice ? {array:new Float32Array(geology)} : null};
    const faces = {count:index.length,array:wide ? new Uint32Array(index) : new Uint16Array(index)};
    return {name:'Alpine ridge',geometry:{attributes,index:faces},x,z};
  });
  if (name==='wide-ice' && !meshes.some(m=>m.wide)) throw Error('Missing 32-bit indices');
  return {name,ice,nodes,hash};
}

function render({ice,nodes}) {
  const kit = {root:{traverse:visit=>nodes.forEach(visit)},animate() {},release() {}};
  if (ice) return glacierLight(kit).iceShadow.value.image.data;
  let uniforms;
  for (const node of nodes) uniforms = shadows(kit,node.geometry,node);
  return uniforms.depths.value.image.data;
}

function configure(native) {
  installIceShadows();
  installRockShadows();
  if (native) install();
}

function compare(fixture) {
  const {name,ice,nodes,hash} = fixture;
  let heights;
  installRockShadows();
  installIceShadows(undefined,values=>{ heights=values.slice(); });
  const reference = render(fixture);
  if (fingerprint(reference)!==hash) throw Error(name+' differs from web');
  let calls = 0;
  function checked(fn) {
    return (...args)=>{
      if (!fn(...args)) throw Error(name+' native rejected valid data');
      calls++;
      return true;
    };
  }
  function checkLight(values,pixels) {
    for (let i=0;i<values.length;i++) {
      if (!Object.is(values[i],heights[i])) throw Error(name+' height '+i+': '+heights[i]+' vs '+values[i]);
    }
    return __aacIceLight(values,pixels);
  }
  install({__aacImprint:checked(__aacImprint),__aacIceLight:checked(checkLight),__aacCast:checked(__aacCast)});
  const result = render(fixture);
  if (calls!==nodes.length+Number(ice) || result.length!==reference.length) throw Error(name+' skipped');
  for (let i=0;i<result.length;i++) {
    if (result[i]!==reference[i]) throw Error(name+' at '+i+': '+reference[i]+' vs '+result[i]);
  }
  installIceShadows(()=>false,()=>false);
  installRockShadows(()=>false);
  if (fingerprint(render(fixture))!==hash) throw Error(name+' fallback failed');
  const triangles = nodes.reduce((total,node)=>total+node.geometry.index.count/3,0);
  return JSON.stringify({name,meshes:nodes.length,triangles,matched:result.length});
}

function bridgeChecks() {
  const vertices = new Float32Array([0,0,0,3,0,0,3,1,1,3,0,0]).subarray(2,-1);
  const index = new Uint16Array([9,0,1,2,9]).subarray(1,-1);
  const geology = new Float32Array(9);
  const heights = new Float32Array(416*232+2).fill(123).subarray(1,-1);
  const ice = new Uint8Array(416*232*4+2).fill(123).subarray(1,-1);
  const rock = new Uint8Array(672*888*2+2).fill(123).subarray(1,-1);
  heights.fill(0);
  rock.fill(0);
  if (!__aacImprint(vertices,index,geology,heights) || !heights.some(Boolean) ||
      !__aacIceLight(heights,ice) || !__aacCast(vertices,new Uint32Array([0,1,2]),0,0,rock) ||
      !rock.some(Boolean)) throw Error('Offset input or output failed');
  for (const view of [heights,ice,rock]) {
    const all = new view.constructor(view.buffer);
    if (all[0]!==123 || all[all.length-1]!==123) throw Error('Outside output view');
  }
  for (const invalid of [null,{},new Int32Array(index),index.slice(1),new Uint32Array([0,1,2,0,1,4294967295])]) {
    if (__aacCast(vertices,invalid,0,0,rock) || __aacImprint(vertices,invalid,geology,heights)) throw Error('Bad index');
  }
  for (const invalid of [null,vertices.slice(1),new Float64Array(vertices),vertices.map(()=>NaN)]) {
    if (__aacCast(invalid,index,0,0,rock) || __aacImprint(invalid,index,geology,heights)) throw Error('Bad vertex');
  }
  if (__aacImprint(vertices,index,geology.slice(1),heights) || __aacImprint(vertices,index,geology,heights.slice(1)) ||
      __aacCast(vertices,index,Infinity,0,rock) || __aacCast(vertices,index,0,0,rock.slice(1)) ||
      __aacIceLight(heights,rock) || __aacIceLight(heights.fill(NaN),ice)) throw Error('Bad argument');
}

const source = file=>readFileSync(new URL(file,import.meta.url),'utf8')
  .replace(/^import .*;$/gm,'').replace(/^export /gm,'');
process.stdout.write([
  'const THREE = {DataTexture:class { constructor(data) { this.image={data}; } }};',
  'const {glacierLight,installIceShadows} = (()=>{',
  source('../../../web-dashboard/hologram/worlds/alpine-shadow.js'),
  'return {glacierLight,installIceShadows};})();',
  'const {shadows,installRockShadows} = (()=>{',
  source('../../../web-dashboard/hologram/worlds/canyon-rock-shadow.js'),
  'return {shadows,installRockShadows};})();',
  'const installFlightNormals = () => {};',
  'function install(globalThis=this) {',source('../../Renderer/shadows.js'),'}',
  fingerprint,hydrate,render,configure,compare,bridgeChecks,
  'const fixtures=JSON.parse(\''+JSON.stringify(fixtures)+'\').map(hydrate);',
].join('\n'));
