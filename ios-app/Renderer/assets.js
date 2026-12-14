import * as THREE from 'three';
import { captionRaster } from './labels.js';
import { attribute, byteFormat, drawStyle, programFor } from './programs.js';

function vertices(buffer, indices) {
  if (indices) return buffer.array instanceof Uint32Array || buffer.array instanceof Uint16Array
    ? buffer.array : new Uint32Array(buffer.array);
  if (buffer.array instanceof Float32Array || byteFormat(buffer)) return buffer.array;
  const { count, itemSize } = buffer;
  if (!buffer.normalized) return new Float32Array(buffer.array);
  const data = new Float32Array(count * itemSize);
  for (let i=0; i<count; i++) {
    for (let k=0; k<itemSize; k++) data[i*itemSize+k] = buffer.getComponent(i,k);
  }
  return data;
}

function uploadBytes(buffer, bytes, entry) {
  const ranges=buffer.updateRanges;
  const same=entry.array===bytes && entry.version+1===buffer.version;
  entry.array=bytes===buffer.array ? bytes : null;
  if (!same || ranges?.length!==1) return '';
  const {start,count}=ranges[0];
  if (!(count>0 && count<bytes.length)) return '';
  const size=count*bytes.BYTES_PER_ELEMENT;
  if (start===0) return String(size);
  if (start+count===bytes.length) return String(-size);
  return '';
}

function imageInfo(texture) {
  const raw = texture.isDataTexture || texture.isData3DTexture;
  const image = raw ? texture.image : {};
  const channels = texture.format === THREE.RedFormat ? 1 : texture.format === THREE.RGFormat ? 2 : 4;
  if (raw && !(image.data instanceof Uint8Array)) throw Error('Unsupported procedural map');
  return {
    name:raw ? undefined : texture.name, width:image.width, height:image.height, depth:image.depth, channels,
    srgb:texture.colorSpace===THREE.SRGBColorSpace, flip:texture.flipY,
    repeatX:texture.wrapS===THREE.RepeatWrapping, repeatY:texture.wrapT===THREE.RepeatWrapping,
    repeatZ:texture.wrapR===THREE.RepeatWrapping, mips:texture.generateMipmaps,
    linear:texture.magFilter===THREE.LinearFilter, anisotropy:texture.anisotropy,
  };
}

export function assets(layouts, bind) {
  const saved = new WeakMap();
  const captions = new WeakMap();
  const captionDraws = new WeakMap();
  const pending = [];
  const empty = new THREE.DataTexture(new Uint8Array(4),1,1);
  let sequence = 0;
  let revision = 0;
  let stagedThrough = 0;
  function own(object, kind, metadata, bytes) {
    const entry = { id:++sequence, version:object.version, seen:revision, array:kind===1 && bytes===object.array ? bytes : null };
    bind(kind,entry.id,metadata,bytes);
    saved.set(object,entry);
    pending.push(entry);
    return entry;
  }
  function resource(object, kind) {
    if (!object) return 0;
    const existing = saved.get(object);
    if (existing && existing.seen >= 0) {
      if (existing.version===object.version) {
        existing.seen = revision;
        return existing.id;
      }
      if (existing.seen < revision && kind !== 2) {
        const bytes=vertices(object,kind===4);
        bind(1,existing.id,uploadBytes(object,bytes,existing),bytes);
        existing.version = object.version;
        existing.seen = revision;
        return existing.id;
      }
    }
    if (kind===2) {
      const metadata=JSON.stringify(imageInfo(object));
      const pixels=captionRaster(object);
      if (!pixels) return own(object,2,metadata,object.image?.data).id;
      const match=captions.get(pixels);
      if (match?.entry.seen>=0 && match.metadata===metadata) {
        match.entry.seen=revision;
        saved.set(object,match.entry);
        return match.entry.id;
      }
      const entry=own(object,2,metadata,pixels);
      captions.set(pixels,{entry,metadata});
      return entry.id;
    }
    return own(object,1,'',vertices(object,kind===4)).id;
  }
  function draw(mesh,repeated=false) {
    const {material,geometry} = mesh;
    const state = (material.depthTest ? 1 : 0) | (material.depthWrite ? 2 : 0)
      | (material.transparent ? 4 : 0) | (material.premultipliedAlpha ? 8 : 0)
      | material.blending << 4 | material.depthFunc << 12;
    let key = mesh;
    if (mesh.isMesh && !mesh.isInstancedMesh && !mesh.instanceColor && material.isMeshBasicMaterial
        && captionRaster(material.map)) {
      let variants = captionDraws.get(geometry);
      if (!variants) captionDraws.set(geometry, variants = new Map());
      key = variants.get(state);
      if (!key) variants.set(state, key = {});
    }
    let item = saved.get(key);
    let valid = item?.seen >= 0 && item.geometry===geometry && item.state===state
      && (key!==mesh || item.material===material);
    if (repeated && valid && item.seen===revision) return item;
    const layout = valid ? item.layout : layouts[programFor(mesh).key];
    if (!layout) throw Error('Missing Metal shader for '+mesh.name+' '+programFor(mesh).key);
    const index = resource(geometry.index,4);
    const indexBytes = index ? geometry.index.array instanceof Uint16Array ? 2 : 4 : 0;
    const buffers = valid ? item.buffers : new Array(layout.attributes.length);
    valid = valid && index===item.index && indexBytes===item.indexBytes;
    for (let i=0; i<buffers.length; ++i) {
      const id = resource(attribute(mesh,layout.attributes[i].name),1);
      valid = valid && buffers[i]===id;
      buffers[i]=id;
    }
    if (valid) {
      item.seen=revision;
      return item;
    }
    const style = drawStyle(mesh,layout);
    const description = { style, buffers, index, indexBytes, slots:layout.textures.map(texture=>texture.slot), bytes:layout.bytes };
    item = own(key,3,JSON.stringify(description));
    item.buffers=buffers;
    item.layout=layout;
    item.state=state;
    item.material=key===mesh ? material : null;
    item.geometry=geometry;
    item.index=index;
    item.indexBytes=indexBytes;
    item.inverse=layout.uniforms.some(field=>field.name==='normalMatrix');
    item.view=item.inverse || layout.uniforms.some(field=>field.name==='modelViewMatrix');
    return item;
  }
  function release(all) {
    let live=0;
    for(let i=0;i<pending.length;i++){
      const entry=pending[i];
      if(all || entry.id>stagedThrough && entry.seen+1<revision){
        bind(0,entry.id,'');
        entry.seen=-1;
      } else {
        if(live!==i) pending[live]=entry;
        live++;
      }
    }
    pending.length=live;
  }
  return {
    stage(on) { stagedThrough=on ? sequence : 0; },
    next() { revision++; },
    draw,
    texture(texture) { return texture?.isRenderTargetTexture ? 0 : resource(texture || empty,2); },
    trim() { release(false); },
    dispose() { release(true); },
  };
}
