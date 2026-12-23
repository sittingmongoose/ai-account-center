import { imprint, optionalScenery } from './scenery.js';
import * as THREE from 'three';

function clearShadowBox(data, width, height) {
  const tile = 32, tw = width >> 5, th = height >> 5;
  const heights = new Int32Array(tw + 1);
  const stack = new Int32Array(tw + 1);
  const words = (data.byteOffset & 3) === 0 && (width & 3) === 0
    ? new Uint32Array(data.buffer, data.byteOffset, data.byteLength >> 2) : null;
  const strideW = width >> 2, tileW = tile >> 2;
  let best = 0, bx0 = 0, bx1 = -1, by0 = 0, by1 = -1;
  for (let tr = 0; tr < th; tr++) {
    const rStart = tr * tile;
    for (let tc = 0; tc < tw; tc++) {
      let empty = true;
      if (words) {
        const cStart = tc * tileW;
        for (let r = 0; r < tile && empty; r++) {
          const row = (rStart + r) * strideW + cStart;
          for (let c = 0; c < tileW; c++) {
            if (words[row + c] !== 0) { empty = false; break; }
          }
        }
      } else {
        const cStart = tc * tile;
        for (let r = 0; r < tile && empty; r++) {
          const row = (rStart + r) * width + cStart;
          for (let c = 0; c < tile; c++) {
            if (data[row + c] !== 0) { empty = false; break; }
          }
        }
      }
      heights[tc] = empty ? heights[tc] + 1 : 0;
    }
    let top = 0;
    for (let tc = 0; tc <= tw; tc++) {
      const h = heights[tc];
      while (top > 0 && heights[stack[top - 1]] > h) {
        const rh = heights[stack[--top]];
        const left = top > 0 ? stack[top - 1] + 1 : 0;
        const area = rh * (tc - left);
        if (area > best) {
          best = area;
          bx0 = left;
          bx1 = tc - 1;
          by0 = tr - rh + 1;
          by1 = tr;
        }
      }
      stack[top++] = tc;
    }
  }
  if (!best) return new THREE.Vector4(2, 2, -1, -1);
  let c0 = bx0 * tile, c1 = (bx1 + 1) * tile - 1, r0 = by0 * tile, r1 = (by1 + 1) * tile - 1;
  const rowZero = (r, a, b) => {
    const off = r * width;
    for (let c = a; c <= b; c++) if (data[off + c] !== 0) return false;
    return true;
  };
  const colZero = (c, a, b) => {
    for (let r = a; r <= b; r++) if (data[r * width + c] !== 0) return false;
    return true;
  };
  while (r0 > 0 && rowZero(r0 - 1, c0, c1)) r0--;
  while (r1 < height - 1 && rowZero(r1 + 1, c0, c1)) r1++;
  while (c0 > 0 && colZero(c0 - 1, r0, r1)) c0--;
  while (c1 < width - 1 && colZero(c1 + 1, r0, r1)) c1++;
  if (c0 + 2 >= c1 - 2 || r0 + 2 >= r1 - 2) return new THREE.Vector4(2, 2, -1, -1);
  return new THREE.Vector4((c0 + 2) / width, (r0 + 2) / height, (c1 - 2) / width, (r1 - 2) / height);
}

export function sunDepth(cliffs,brush,rocks,banks) {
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
    project(banks);
    project(cliffs);
    project(brush);
    for (const {shape,sites} of rocks) project(shape,sites);
  }
  const map = new THREE.DataTexture(data,width,height,THREE.RedFormat);
  map.minFilter = map.magFilter = THREE.LinearFilter;
  const box=optionalScenery('desert-shade/clear',()=>new Float64Array(clearShadowBox(data,width,height)));
  map.userData.clearShade = new THREE.Vector4().fromArray(box);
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

export const surveyShadows = `
  uniform vec4 survey[4];
  vec2 surveyShade(vec3 p) {
    vec2 q=p.xz;
    float coverage=0., contact=0.;
    vec4 a=survey[0],b=survey[1],d=survey[2];
    vec2 fan=survey[3].xy;
    if (a.w>.5 && abs(q.y-a.z)<d.z+8.+fan.y) {
      float h0=d.x-p.y, ax=q.x-a.x, afx=abs(fan.x);
      float j0=min(floor((ax+d.z+2.+afx)/a.y),a.w-1.);
      float xLim=max(0.,h0)*1.9+d.z+4.+afx;
      if (j0>=0. && ax-j0*a.y<=xLim) {
        float tw=b.w/b.z;
        mat2 M=mat2(b.x,b.y,-b.y,b.x);
        vec2 dir=M*-sun.xz/sun.y;
        float dn=dir.y+tw, thick=.14*d.y/b.z;
        float bit=exp2(-j0-1.), parity=1.-2.*mod(j0,2.);
        for (int k=0;k<9;k++) {
          float j=j0-float(k);
          if (j<0. || ax-j*a.y>xLim) break;
          vec2 deltaXZ=q-vec2(a.x+j*a.y,a.z)-fan*parity;
          parity=-parity;
          float bCur=bit;
          bit*=2.;
          if (abs(deltaXZ.y)>d.z+8.) continue;
          float hh=(1.09+step(.5,fract((d.w+.5)*bCur)))*d.y, yf=h0-hh*b.z, f=smoothstep(-.9,0.,yf);
          vec2 local=M*deltaXZ, radii=vec2(d.z*.88,-.64*hh*b.w+.68*d.y), dc=local-vec2(0.,-.3*hh*b.w);
          float along=dot(dc,dir)/4.93, ly=local.y+h0*tw;
          float ah=clamp(abs(dn)>.14 ? ly/dn : along,yf,h0+hh*b.z);
          vec2 delta=abs(vec2(local.x-ah*dir.x,ly-ah*dn))-vec2(d.z,thick);
          float plaque=ah>=0. ? 1.-smoothstep(-.05,.14+.05*ah,max(delta.x,delta.y)) : 0.;
          float cairnS=0., cairnC=0.;
          if (f>0.) {
            vec2 sv=(dc-dir*clamp(along,0.,max(0.,yf)))/radii;
            float s2=dot(sv,sv);
            if (s2<1.5376) cairnS=f*(1.-smoothstep(.76,1.24,sqrt(s2)));
            vec2 cv=dc/radii;
            float c2=dot(cv,cv);
            if (c2<1.5376) cairnC=f*(1.-smoothstep(.76,1.24,sqrt(c2)));
          }
          coverage=max(coverage,max(plaque,cairnS));
          contact=max(contact,cairnC);
        }
      }
    }
    return vec2(coverage,contact);
  }
`;
