import * as THREE from 'three';
import { captionRaster } from './labels.js';
import { attribute, byteFormat, drawStyle, programFor } from './programs.js';

function vertices(buffer, indices) {
  if (indices) return buffer.array instanceof Uint32Array ? buffer.array : new Uint32Array(buffer.array);
  if (buffer.array instanceof Float32Array || byteFormat(buffer)) return buffer.array;
  const { count, itemSize } = buffer;
  if (!buffer.normalized) return new Float32Array(buffer.array);
  const data = new Float32Array(count * itemSize);
  for (let i=0; i<count; i++) {
    for (let k=0; k<itemSize; k++) data[i*itemSize+k] = buffer.getComponent(i,k);
  }
  return data;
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
  const pending = new Map();
  const empty = new THREE.DataTexture(new Uint8Array(4),1,1);
  let sequence = 0;
  let revision = 0;
  function own(object, kind, metadata, bytes) {
    const entry = { id:++sequence, version:object.version, seen:revision };
    bind(kind,entry.id,metadata,bytes);
    saved.set(object,entry);
    pending.set(entry.id,entry);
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
        bind(1,existing.id,'',vertices(object,kind===4));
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
  function draw(mesh) {
    const {material,geometry} = mesh;
    let item = saved.get(mesh);
    let valid = item?.seen >= 0 && item.material===material && item.geometry===geometry;
    const state = (material.depthTest ? 1 : 0) | (material.depthWrite ? 2 : 0)
      | (material.transparent ? 4 : 0) | (material.premultipliedAlpha ? 8 : 0)
      | material.blending << 4 | material.depthFunc << 12;
    valid = valid && item.state === state;
    const layout = valid ? item.layout : layouts[programFor(mesh).key];
    if (!layout) throw Error('Missing Metal shader for '+mesh.name+' '+programFor(mesh).key);
    const index = resource(geometry.index,4);
    const buffers = valid ? item.buffers : new Array(layout.attributes.length);
    valid = valid && index===item.index;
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
    const description = { style, buffers, index, slots:layout.textures.map(texture=>texture.slot), bytes:layout.bytes };
    item = own(mesh,3,JSON.stringify(description));
    item.buffers=buffers;
    item.layout=layout;
    item.state=state;
    item.material=material;
    item.geometry=geometry;
    item.index=index;
    item.inverse=layout.uniforms.some(field=>field.name==='normalMatrix');
    return item;
  }
  function release(all) {
    for (const [id,entry] of pending) {
      if (all || entry.seen + 1 < revision) {
        bind(0,id,'');
        entry.seen=-1;
        pending.delete(id);
      }
    }
  }
  return {
    next() { revision++; },
    draw,
    texture(texture) { return texture?.isRenderTargetTexture ? 0 : resource(texture || empty,2); },
    trim() { release(false); },
    dispose() { release(true); },
  };
}
