import * as THREE from 'three';

const sunlight = new WeakMap();
const density = 12;
const width = 56*density;
const height = 74*density;
const rise = .46/(.86**2+.55**2);

let nativeCast;
export function installRockShadows(cast) {
  nativeCast = cast;
}

function boundsVec4(x, y, z, w) {
  return THREE.Vector4 ? new THREE.Vector4(x, y, z, w) : { x, y, z, w };
}

function expandBounds(uniforms, minX, maxX, minY, maxY, maxZ) {
  const minCol = Math.max(0, Math.floor(minX));
  const maxCol = Math.min(width - 1, Math.ceil(maxX));
  const minRow = Math.max(0, Math.floor(minY));
  const maxRow = Math.min(height - 1, Math.ceil(maxY));
  if (minCol <= maxCol && minRow <= maxRow) {
    const b = uniforms.shadowBounds.value;
    const x0 = Math.max(0, minCol - 1), y0 = Math.max(0, minRow - 1);
    const x1 = Math.min(width, maxCol + 1), y1 = Math.min(height, maxRow + 1);
    if (x0 < b.x) b.x = x0;
    if (y0 < b.y) b.y = y0;
    if (x1 > b.z) b.z = x1;
    if (y1 > b.w) b.w = y1;
    const dMax = (Math.ceil(maxZ) + 2) / 512 - 64;
    if (dMax > uniforms.shadowMax.value) uniforms.shadowMax.value = dMax;
  }
}

function cast(geometry, column, pixels, uniforms) {
  const points = geometry.attributes.position;
  const index = geometry.index.array;
  const count = points.count, cx0 = column.x, cz0 = column.z;
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity, maxZ = -Infinity;
  if (nativeCast?.(points,index,column,pixels)) {
    const arr = points.array;
    for (let i = 0; i < count; i++) {
      const k = i * 3, x = arr[k] + cx0, y = arr[k + 1], z = arr[k + 2] + cz0;
      const depth = -.86 * x - .55 * z;
      const px = (-.55 * x + .86 * z + 28) * density - .5;
      const py = (y - rise * depth + 20) * density - .5;
      const pz = (depth + 64) * 512;
      if (px < minX) minX = px;
      if (px > maxX) maxX = px;
      if (py < minY) minY = py;
      if (py > maxY) maxY = py;
      if (pz > maxZ) maxZ = pz;
    }
    expandBounds(uniforms, minX, maxX, minY, maxY, maxZ);
    return;
  }
  const projected = new Float32Array(count*3);
  const arr = points.array;
  for (let i=0;i<count;i++) {
    const k=i*3, x=arr[k]+cx0, y=arr[k+1], z=arr[k+2]+cz0;
    const depth=-.86*x-.55*z;
    const px=(-.55*x+.86*z+28)*density-.5;
    const py=(y-rise*depth+20)*density-.5;
    const pz=(depth+64)*512;
    projected[k]=px;
    projected[k+1]=py;
    projected[k+2]=pz;
    if (px<minX) minX=px;
    if (px>maxX) maxX=px;
    if (py<minY) minY=py;
    if (py>maxY) maxY=py;
    if (pz>maxZ) maxZ=pz;
  }
  expandBounds(uniforms, minX, maxX, minY, maxY, maxZ);
  for (let i=0,len=index.length;i<len;i+=3) {
    const a=index[i]*3, b=index[i+1]*3, c=index[i+2]*3;
    const x=projected[a], y=projected[a+1], z=projected[a+2];
    const bx=projected[b]-x, by=projected[b+1]-y, bz=projected[b+2]-z;
    const cx=projected[c]-x, cy=projected[c+1]-y, cz=projected[c+2]-z;
    const area=bx*cy-by*cx;
    if (area<.0001) continue;
    const x0=Math.max(0,Math.ceil(x+(bx<0 ? (bx<cx ? bx : cx) : (cx<0 ? cx : 0))));
    const x1=Math.min(width-1,Math.floor(x+(bx>0 ? (bx>cx ? bx : cx) : (cx>0 ? cx : 0))));
    if (x0>x1) continue;
    const y0=Math.max(0,Math.ceil(y+(by<0 ? (by<cy ? by : cy) : (cy<0 ? cy : 0))));
    const y1=Math.min(height-1,Math.floor(y+(by>0 ? (by>cy ? by : cy) : (cy>0 ? cy : 0))));
    if (y0>y1) continue;
    for (let row=y0;row<=y1;row++) {
      const dy=row-y, dyCx=dy*cx, dyBx=dy*bx, rowOff=row*width;
      for (let col=x0;col<=x1;col++) {
        const dx=col-x;
        const u=(dx*cy-dyCx)/area;
        if (u<0) continue;
        const v=(dyBx-dx*by)/area;
        if (v<0 || u+v>1) continue;
        const depth=Math.round(z+u*bz+v*cz);
        const k=(rowOff+col)<<1;
        if (depth<=(pixels[k]<<8)+pixels[k+1]) continue;
        pixels[k]=depth>>8;
        pixels[k+1]=depth&255;
      }
    }
  }
}

export function emptyShadowUniforms() {
  return {
    depths:{value:null}, reveal:{value:0},
    shadowBounds:{value:boundsVec4(width,height,0,0)}, shadowMax:{value:-64},
  };
}

export function shadowUniforms(kit) {
  return sunlight.get(kit);
}

export function shadows(kit, geometry, column) {
  let uniforms = shadowUniforms(kit);
  if (!uniforms) {
    const map = new THREE.DataTexture(new Uint8Array(2*width*height),width,height,THREE.RGFormat);
    uniforms = {
      depths:{value:map}, reveal:{value:1},
      shadowBounds:{value:boundsVec4(width,height,0,0)}, shadowMax:{value:-64},
    };
    sunlight.set(kit,uniforms);
    kit.animate(t=>{ uniforms.reveal.value=THREE.MathUtils.smoothstep(t,.76,1); });
    kit.release(()=>{ sunlight.delete(kit); map.dispose(); });
  }
  const map=uniforms.depths.value;
  cast(geometry,column,map.image.data,uniforms);
  map.needsUpdate=true;
  return uniforms;
}

export const shadowShader = `
  uniform sampler2D depths;
  uniform vec2 offsetXZ;
  uniform float reveal, shadowMax;
  uniform vec4 shadowBounds;
  float sunSample(vec2 uv, float depth) {
    vec2 packedDepth = textureLod(depths,uv,0.).rg;
    float distanceToLight = dot(packedDepth,vec2(127.5,.498046875))-64.;
    return step(-63.,distanceToLight)*smoothstep(.018,.13,distanceToLight-depth);
  }
  float sunlightAt(vec3 point, vec3 normal) {
    if (reveal<=0.) return 1.;
    vec2 q = point.xz+offsetXZ;
    float depth = dot(q,vec2(-.86,-.55));
    if (depth+.072>=shadowMax) return 1.;
    vec2 at = vec2(dot(q,vec2(-.55,.86))+28.,point.y-${rise}*depth+20.)*${density}.-.5;
    if (any(lessThan(at,shadowBounds.xy)) || any(greaterThanEqual(at,shadowBounds.zw))) return 1.;
    float bias = .055/max(.15,dot(normal,sun));
    float target = depth+bias;
    if (target+.018>=shadowMax) return 1.;
    vec2 uv = (floor(at)+.5)/vec2(${width}.,${height}.);
    vec2 stepSize = 1./vec2(${width}.,${height}.);
    vec2 f = fract(at);
    float a = sunSample(uv,target);
    float b = sunSample(uv+vec2(stepSize.x,0.),target);
    float c = sunSample(uv+vec2(0.,stepSize.y),target);
    float d = sunSample(uv+stepSize,target);
    return 1.-reveal*mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
  }
`;
