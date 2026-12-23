import { deflateRawSync } from 'node:zlib';
import { scenerySource } from '../../../web-dashboard/hologram/worlds/scenery.js';

const sealedTypes={Float64Array,Float32Array,Uint32Array,Uint16Array,Uint8Array,Int16Array,Int8Array};

function encode(value) {
  let size=0;
  const buffers=[];
  function typed(array) {
    if (!array?.byteLength || !Object.hasOwn(sealedTypes,array.constructor.name)) {
      throw Error('Unexpected native scenery attribute');
    }
    const lead=(-size)&(Math.max(4,array.BYTES_PER_ELEMENT)-1);
    if (lead) buffers.push(Buffer.alloc(lead));
    const start=size+lead;
    const bytes=Buffer.from(array.buffer,array.byteOffset,array.byteLength);
    const padding=(-bytes.length)&3;
    buffers.push(bytes,Buffer.alloc(padding));
    size=start+bytes.length+padding;
    return {type:array.constructor.name,start,count:array.length};
  }
  const meta={};
  if (value.isBufferGeometry) {
    if (value.isInstancedBufferGeometry || Object.keys(value.morphAttributes).length || Object.keys(value.userData).length) {
      throw Error('Only static native scenery can be packed');
    }
    meta.attributes=Object.entries(value.attributes).map(([name,attr])=>{
      if (!attr.isBufferAttribute || attr.isInstancedBufferAttribute) throw Error('Unexpected scenery layout');
      return {name,data:typed(attr.array),size:attr.itemSize,normalized:attr.normalized};
    });
    const position=value.attributes.position;
    if (position?.itemSize===3 && position.count) {
      if (!value.boundingBox) value.computeBoundingBox();
      if (!value.boundingSphere) value.computeBoundingSphere();
    }
    if (value.boundingBox) meta.box=[...value.boundingBox.min,...value.boundingBox.max];
    if (value.boundingSphere) meta.sphere=[...value.boundingSphere.center,value.boundingSphere.radius];
    if (meta.box?.some(n=>!Number.isFinite(n)) || meta.sphere?.some(n=>!Number.isFinite(n))) {
      throw Error('Invalid native scenery bounds');
    }
    if (value.index) meta.indices=typed(value.index.array);
    if (Number.isFinite(value.drawRange.count)) meta.range=[value.drawRange.start,value.drawRange.count];
    if (value.groups.length) meta.groups=value.groups.map(g=>[g.start,g.count,g.materialIndex]);
  } else meta.data=typed(value);
  return {meta,bytes:Buffer.concat(buffers,size)};
}

function decode({meta,bytes},attribute) {
  const data=attribute ? meta.attributes?.find(entry=>entry.name===attribute)?.data : meta.data;
  if (!data) throw Error('Unexpected scenery derivation source');
  const ArrayType=sealedTypes[data.type];
  const copy=Uint8Array.from(bytes.subarray(data.start,data.start+data.count*ArrayType.BYTES_PER_ELEMENT));
  return new ArrayType(copy.buffer);
}

export function bakeScenery(generate, {packed = false} = {}) {
  const pending=new Map(), captures=new Map(), derivations=new Map();
  const seal=key=>{
    if (!pending.has(key)) return;
    const asset=encode(pending.get(key));
    const first=captures.get(key);
    if (first && (JSON.stringify(first.meta)!==JSON.stringify(asset.meta) || !first.bytes.equals(asset.bytes))) {
      throw Error('Scenery changes with chart or style: '+key);
    }
    if (!first) captures.set(key,asset);
    pending.delete(key);
  };
  scenerySource({
    collect(key,value) {
      seal(key);
      pending.set(key,value);
    },
    derive(name,attribute,key,derive) {
      derivations.set(key,{name,attribute,derive});
    },
  });
  try {
    const result=generate();
    for (const key of pending.keys()) seal(key);
    for (const [key,{name,attribute,derive}] of derivations) {
      const base=captures.get(name);
      if (!base || captures.has(key)) throw Error('Unexpected scenery derivation '+key);
      const value=derive(decode(base,attribute));
      if (value) captures.set(key,encode(value));
    }
    let start=0;
    const directory={},blocks=[];
    for (const [key,{meta,bytes}] of captures) {
      if (packed && bytes.length>16*1024*1024) throw Error('Oversized scenery asset '+key);
      const encoded=packed && bytes.length>=4096 ? deflateRawSync(bytes,{level:3}) : bytes;
      const stored=encoded.length*10 < bytes.length*9 ? encoded : bytes;
      directory[key]={...meta,start,size:bytes.length};
      if (stored!==bytes) directory[key].packed=stored.length;
      blocks.push(stored);
      start+=stored.length;
    }
    return {directory,bytes:Buffer.concat(blocks,start),result};
  } finally {
    scenerySource(undefined);
  }
}
