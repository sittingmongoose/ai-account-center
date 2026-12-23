import * as THREE from 'three';

import { plank } from './farm-materials.js';
export { plank, metal, glass, leaves, soil, lantern, tire, shingle, hay } from './farm-materials.js';

export function farmMesh(random) {
  const positions = [], tints = [], finishes = [], motions = [], indices = [];
  const surfaces = [];
  const tint = new THREE.Color();
  const fixed = [0,0,0,0];

  function vertices(points, paint, motion, finish, spray) {
    const start = positions.length/3;
    tint.setHex(paint).multiplyScalar(.8+.36*random());
    let grain = [0,0,0];
    if (finish===plank) {
      const edge = index => new THREE.Vector3().fromArray(points[index]).sub(new THREE.Vector3().fromArray(points[0]));
      const long = edge(1);
      const tall = edge(points.length===8 ? 3 : points.length-1);
      if (tall.lengthSq()>long.lengthSq()) long.copy(tall);
      if (points.length===8) {
        const deep = edge(4);
        if (deep.lengthSq()>long.lengthSq()) long.copy(deep);
      }
      grain = long.normalize().toArray();
    }
    for (const [i,point] of points.entries()) {
      if (spray) surfaces.push(i===0 || i===3 ? -1 : 1,i<2 ? 0 : 1,spray,0);
      else surfaces.push(...grain,finish.relief ?? 0);
      positions.push(...point);
      tints.push(tint.r,tint.g,tint.b);
      finishes.push(finish.kind ?? finish);
      motions.push(...motion);
    }
    return start;
  }

  function face(points, paint, motion = fixed, finish = plank, spray = 0) {
    const start = vertices(points,paint,motion,finish,spray);
    for (let i=2; i<points.length; i++) indices.push(start,start+i-1,start+i);
  }

  function strip(a,b,paint,motion = fixed,finish = plank,caps = false) {
    const n = a.length;
    const start = vertices(a.concat(b),paint,motion,finish);
    for (let i=0; i<n; i++) {
      const j = start+(i+1)%n;
      const k = start+i;
      indices.push(k,j,j+n,k,j+n,k+n);
    }
    if (caps) {
      for (const end of [start,start+n]) {
        for (let i=2; i<n; i++) indices.push(end,end+i-1,end+i);
      }
    }
  }

  function box(x,y,z,w,h,d,paint,tilt = 0,kind = 0,finish = plank) {
    const c = Math.cos(tilt)*.5, s = Math.sin(tilt)*.5;
    const end = depth => [[-w,-h],[w,-h],[w,h],[-w,h]].map(([u,v]) =>
      [x+u*c-v*s,y+u*s+v*c,z+depth]);
    strip(end(-d*.5),end(d*.5),paint,Array.isArray(kind) ? kind : [x,y,z,kind],finish,true);
  }

  function panel(x,y,z,w,h,paint,tilt = 0,finish = plank) {
    const c = Math.cos(tilt)*.5, s = Math.sin(tilt)*.5;
    face([[-w,-h],[w,-h],[w,h],[-w,h]].map(([u,v]) =>
      [x+u*c-v*s,y+u*s+v*c,z]),paint,[x,y,z,0],finish);
  }

  function branch(a,b,r1,r2,paint,motion,n = 5) {
    const axis = new THREE.Vector3().subVectors(b,a).normalize();
    const u = new THREE.Vector3(0,0,1).cross(axis).normalize();
    const v = new THREE.Vector3().crossVectors(axis,u);
    const ring = (p,r) => Array.from({length:n},(_,i) => {
      const angle = i*Math.PI*2/n;
      return p.clone().addScaledVector(u,r*Math.cos(angle)).addScaledVector(v,r*Math.sin(angle)).toArray();
    });
    strip(ring(a,r1),ring(b,r2),paint,motion);
  }

  function place(x,z,yaw,build) {
    const start = positions.length/3;
    const c = Math.cos(yaw), s = Math.sin(yaw);
    function transform(array,i) {
      const u = array[i], v = array[i+2];
      array[i] = x+c*u+s*v;
      array[i+2] = z-s*u+c*v;
    }
    build();
    for (let i=start; i<positions.length/3; i++) {
      transform(positions,i*3);
      transform(motions,i*4);
      if (finishes[i]===plank) {
        const a = surfaces[i*4], b = surfaces[i*4+2];
        surfaces[i*4] = c*a+s*b;
        surfaces[i*4+2] = -s*a+c*b;
      }
    }
  }

  function geometry() {
    const mesh = new THREE.BufferGeometry();
    mesh.setIndex(indices);
    for (const [name,array,size] of [
      ['surface',surfaces,4],['position',positions,3],['tint',tints,3],['motion',motions,4],['finish',finishes,1],
    ]) mesh.setAttribute(name,new THREE.Float32BufferAttribute(array,size));
    return mesh;
  }

  return { random,face,strip,box,panel,branch,place,geometry };
}
