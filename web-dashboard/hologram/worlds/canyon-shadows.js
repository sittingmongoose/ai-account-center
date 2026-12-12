import { imprint } from './scenery.js';
import * as THREE from 'three';

export function sunDepth(cliffs,brush,rocks) {
  const width = 1536, height = 1024;
  const {pixels:data,ready}=imprint('desert-shade',width,height);
  function stamp(x,y,h,bx,by,bh,cx,cy,ch) {
    const x0 = Math.max(0,Math.ceil(Math.min(x,bx,cx)));
    const x1 = Math.min(width-1,Math.floor(Math.max(x,bx,cx)));
    const y0 = Math.max(0,Math.ceil(Math.min(y,by,cy)));
    const y1 = Math.min(height-1,Math.floor(Math.max(y,by,cy)));
    if (x0>x1 || y0>y1) return;
    const dx = bx-x, dy = by-y, ex = cx-x, ey = cy-y;
    const area = dx*ey-dy*ex;
    if (Math.abs(area)<1e-7) return;
    const du = ey/area, dv = -dy/area;
    for (let j=y0;j<=y1;j++) {
      let u = (x0-x)*du-(j-y)*ex/area;
      let v = (x0-x)*dv+(j-y)*dx/area;
      for (let i=x0;i<=x1;i++,u+=du,v+=dv) {
        if (u<0 || v<0 || u+v>1) continue;
        const index = j*width+i;
        data[index] = Math.min(255,Math.max(data[index],h+u*(bh-h)+v*(ch-h)));
      }
    }
  }
  function project(geometry,sites=[new THREE.Matrix4()]) {
    const {position} = geometry.attributes;
    const projected = new Float32Array(position.count*3);
    const p = new THREE.Vector3();
    const indices = geometry.index.array;
    for (const matrix of sites) {
      for (let i=0;i<position.count;i++) {
        p.fromBufferAttribute(position,i).applyMatrix4(matrix);
        projected[3*i] = (p.x+p.y*.86/.46)*8+width*.5-.5;
        projected[3*i+1] = (p.z+p.y*.55/.46)*8+height*.5-.5;
        projected[3*i+2] = (p.y+2)*10;
      }
      for (let i=0;i<indices.length;i+=3) {
        const a = indices[i]*3, b = indices[i+1]*3, c = indices[i+2]*3;
        stamp(projected[a],projected[a+1],projected[a+2],
          projected[b],projected[b+1],projected[b+2],
          projected[c],projected[c+1],projected[c+2]);
      }
    }
  }
  if (!ready) {
    project(cliffs);
    project(brush);
    for (const {shape,sites} of rocks) project(shape,sites);
  }
  const map = new THREE.DataTexture(data,width,height,THREE.RedFormat);
  map.minFilter = map.magFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  return map;
}

export const mesaShadows = `
  uniform vec4 mesas[9];
  uniform float radius;
  float mesaShade(vec3 p,float drift) {
    float projected = reveal>0. ? 1.-sunlightAt(p,vec3(0.,1.,0.)) : 0.;
    if (reveal>=1.) return projected;
    vec2 q = p.xz;
    float coverage = 0.;
    const vec2 dir = normalize(vec2(.86,.55));
    if (abs(q.x)<108. && abs(q.y-14.)<39.) {
      for (int i=0; i<9; i++) {
        vec4 mesa = mesas[i];
        if (mesa.w==0. || mesa.z<p.y) continue;
        vec2 local = q-mesa.xy;
        float along = clamp(dot(local,dir),0.,(mesa.z-p.y)*2.22);
        vec2 radii = vec2(radius,5.8);
        vec2 delta = (local-along*dir)/radii;
        float edge = dot(delta,delta)+.21*along/max(mesa.z,1.)+.24*(drift-.5);
        float shade = 1.-smoothstep(.52,1.12,edge);
        float contact = 1.-smoothstep(.44,1.93,dot(local/radii,local/radii));
        coverage = max(coverage,mesa.w*(.76*shade+.24*contact));
      }
    }
    return projected+(1.-reveal)*coverage;
  }
`;
