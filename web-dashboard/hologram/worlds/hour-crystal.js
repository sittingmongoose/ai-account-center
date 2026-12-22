import * as THREE from 'three';
import { artwork } from './artwork.js';

export function prism() {
  const vertices = [];
  function section(y, side, corner) {
    return [
      [-corner,y,side], [corner,y,side], [side,y,corner], [side,y,-corner],
      [corner,y,-side], [-corner,y,-side], [-side,y,-corner], [-side,y,corner],
    ];
  }
  const bottom = section(0,.478,.344);
  const top = section(1,.478,.323);
  const rings = [bottom,section(.021,.5,.35),section(.971,.5,.35),top];
  for (let level=1; level<rings.length; level++) {
    const lower = rings[level-1], upper = rings[level];
    for (let i=0; i<lower.length; i++) {
      const j = (i+1)%lower.length;
      vertices.push(...lower[i],...lower[j],...upper[j], ...lower[i],...upper[j],...upper[i]);
    }
  }
  for (let i=2; i<top.length; i++) {
    vertices.push(...top[0],...top[i-1],...top[i], ...bottom[0],...bottom[i],...bottom[i-1]);
  }
  const shape = new THREE.BufferGeometry();
  shape.setAttribute('position', new THREE.Float32BufferAttribute(vertices,3));
  shape.userData.touchPoints=[...bottom,...top,[0,0,0],[0,1,0]].map(([x,y,z])=>
    new THREE.Vector3(.95*x,.5+.95*(y-.5),.95*z));
  shape.computeVertexNormals();
  return shape;
}

export function glass(kit,mode,light) {
  const finish = ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style);
  return new THREE.ShaderMaterial({
    transparent:true, depthWrite:false,
    uniforms:light,
    defines:{FINISH:Math.max(0,finish),WEEK_MAP:Number(mode==='map')},
    vertexShader:artwork.hour.vertex, fragmentShader:artwork.hour.fragment,
  });
}
