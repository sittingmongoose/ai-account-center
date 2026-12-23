import * as THREE from 'three';
import { scenerySource } from '../../web-dashboard/hologram/worlds/scenery.js';

const supported={Float64Array,Float32Array,Uint32Array,Uint16Array,Uint8Array,Int16Array,Int8Array};

export function installScenery(directory,reader) {
  if (!directory) return;
  scenerySource({
    has(key) {
      return Object.prototype.hasOwnProperty.call(directory,key);
    },
    read(key) {
      const entry=directory[key];
      if (!entry) throw Error('Missing scenery asset '+key);
      const bytes=reader(entry.start,entry.size,entry.packed ?? 0);
      if (!(bytes instanceof Uint8Array) || bytes.byteLength!==entry.size) throw Error('Incomplete scenery asset '+key);
      function typed({type,start,count}) {
        const ArrayType=supported[type];
        if (!ArrayType || !Number.isSafeInteger(count) || count<=0 || start<0 || start+count*ArrayType.BYTES_PER_ELEMENT>entry.size) {
          throw Error('Invalid scenery buffer '+key);
        }
        return new ArrayType(bytes.buffer,bytes.byteOffset+start,count);
      }
      if (entry.data) return typed(entry.data);
      const geometry=new THREE.BufferGeometry();
      for (const {name,data,size,normalized} of entry.attributes) {
        geometry.setAttribute(name,new THREE.BufferAttribute(typed(data),size,normalized));
      }
      if (entry.box) geometry.boundingBox=new THREE.Box3(
        new THREE.Vector3().fromArray(entry.box),new THREE.Vector3().fromArray(entry.box,3));
      if (entry.sphere) geometry.boundingSphere=new THREE.Sphere(
        new THREE.Vector3().fromArray(entry.sphere),entry.sphere[3]);
      if (entry.indices) geometry.setIndex(new THREE.BufferAttribute(typed(entry.indices),1));
      if (entry.range) geometry.setDrawRange(...entry.range);
      if (entry.groups) for (const group of entry.groups) geometry.addGroup(...group);
      return geometry;
    },
  });
}
