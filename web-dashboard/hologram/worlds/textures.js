import * as THREE from 'three';
import { artwork } from './artwork.js';

export function surfaceMap(name) {
  const texture = new THREE.Texture();
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = ['asphalt', 'grain', 'northsea', 'caustic', 'lime', 'lime-relief', 'strata', 'strata-relief', 'sandstone', 'sandstone-relief', 'arid', 'arid-relief', 'basalt', 'basalt-relief', 'lichen', 'lichen-relief'].includes(name) ? THREE.RepeatWrapping : THREE.ClampToEdgeWrapping;
  texture.colorSpace = ['asphalt','metropolitan','polar','supercell','sealine','violet'].includes(name) ? THREE.SRGBColorSpace : THREE.NoColorSpace;
  texture.anisotropy = texture.wrapT === THREE.RepeatWrapping ? 8 : 2;
  texture.name = name;
  return texture;
}

export function textureLibrary(invalidate, failed) {
  const textures = new Map();
  let disposed = false;
  function acquire(name) {
    if (textures.has(name)) return textures.get(name);
    const texture = surfaceMap(name);
    const source = artwork.map?.(name) ?? (typeof aacWorldMap === 'function' && aacWorldMap(name));
    if (!source) throw new Error('Missing map ' + name);
    const image = new Image();
    image.decoding = 'async';
    texture.image = image;
    textures.set(name, texture);
    image.onload = () => {
      if (disposed) return;
      texture.needsUpdate = true;
      invalidate();
    };
    image.onerror = () => { if (!disposed) failed(); };
    image.src = source;
    return texture;
  }
  return {
    acquire,
    dispose() {
      disposed = true;
      for (const texture of textures.values()) {
        texture.image.onload = texture.image.onerror = null;
        texture.dispose();
      }
      textures.clear();
    },
  };
}
