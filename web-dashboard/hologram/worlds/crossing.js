import * as THREE from 'three';

export const layers={foreland:-99,held:-.75,opening:-.5,ground:-.45,growth:-.43,dust:-.42,cleared:-.41,shoreline:-.4,lip:-.395,sheen:-.39,wall:-.38,dusk:-.36,standing:-.32,body:-.3,crossing:-.25,passing:-.245,released:-.24,roaming:-.23,heldAgain:-.22,volume:-.2,airspace:-.125,air:890,glass:900};

export function ownMaterial(material) {
  const {uniforms,onBeforeCompile,customProgramCacheKey}=material;
  material.uniforms={};
  const own=Object.assign(material.clone(),{uniforms,onBeforeCompile,customProgramCacheKey});
  material.uniforms=uniforms;
  return own;
}

export function sharedRange(geometry,start,count) {
  const range=new THREE.BufferGeometry();
  range.setIndex(geometry.index);
  for (const [name,attribute] of Object.entries(geometry.attributes)) range.setAttribute(name,attribute);
  range.setDrawRange(start,count);
  return range;
}

export function instanceRange({array,itemSize},from,to) {
  return new THREE.InstancedBufferAttribute(array.subarray(from*itemSize,to*itemSize),itemSize);
}

export function separate(geometry,reaches) {
  const {index:{array},attributes:{position}}=geometry;
  const joined=Uint32Array.from({length:position.count},(_,i)=>i);
  function piece(i) {
    while (joined[i]!==i) i=joined[i]=joined[joined[i]];
    return i;
  }
  for (let i=0;i<array.length;i++) joined[piece(array[i])]=piece(array[i-i%3]);
  const total=new Float64Array(3*position.count);
  for (let i=0;i<position.count;i++) {
    const at=3*piece(i);
    total[at]+=position.getX(i);
    total[at+1]+=position.getZ(i);
    total[at+2]++;
  }
  const near=[],rest=[];
  for (let i=0;i<array.length;i+=3) {
    const at=3*piece(array[i]);
    const chosen=reaches(total[at]/total[at+2],total[at+1]/total[at+2]) ? near : rest;
    chosen.push(array[i],array[i+1],array[i+2]);
  }
  const remainder=sharedRange(geometry,0,rest.length);
  remainder.setIndex(new THREE.BufferAttribute(array.constructor.from([...rest,...near]),1));
  return [sharedRange(remainder,rest.length,near.length),remainder];
}
