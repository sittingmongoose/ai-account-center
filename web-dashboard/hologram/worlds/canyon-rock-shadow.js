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

function cast(geometry, column, pixels) {
  const points = geometry.attributes.position;
  const index = geometry.index.array;
  if (nativeCast?.(points,index,column,pixels)) return;
  const projected = new Float32Array(points.count*3);
  for (let i=0;i<points.count;i++) {
    const x=points.getX(i)+column.x, z=points.getZ(i)+column.z;
    const depth=-.86*x-.55*z;
    projected[3*i]=(-.55*x+.86*z+28)*density-.5;
    projected[3*i+1]=(points.getY(i)-rise*depth+20)*density-.5;
    projected[3*i+2]=(depth+64)*512;
  }
  for (let i=0;i<index.length;i+=3) {
    const a=index[i]*3, b=index[i+1]*3, c=index[i+2]*3;
    const x=projected[a], y=projected[a+1], z=projected[a+2];
    const bx=projected[b]-x, by=projected[b+1]-y, bz=projected[b+2]-z;
    const cx=projected[c]-x, cy=projected[c+1]-y, cz=projected[c+2]-z;
    const area=bx*cy-by*cx;
    if (area<.0001) continue;
    const x0=Math.max(0,Math.ceil(x+Math.min(0,bx,cx)));
    const x1=Math.min(width-1,Math.floor(x+Math.max(0,bx,cx)));
    const y0=Math.max(0,Math.ceil(y+Math.min(0,by,cy)));
    const y1=Math.min(height-1,Math.floor(y+Math.max(0,by,cy)));
    for (let row=y0;row<=y1;row++) {
      for (let col=x0;col<=x1;col++) {
        const u=((col-x)*cy-(row-y)*cx)/area, v=((row-y)*bx-(col-x)*by)/area;
        if (u<0 || v<0 || u+v>1) continue;
        const depth=Math.round(z+u*bz+v*cz);
        const k=2*(row*width+col);
        if (depth<=pixels[k]*256+pixels[k+1]) continue;
        pixels[k]=depth>>8;
        pixels[k+1]=depth&255;
      }
    }
  }
}

export function shadowUniforms(kit) {
  return sunlight.get(kit);
}

export function shadows(kit, geometry, column) {
  let uniforms = shadowUniforms(kit);
  if (!uniforms) {
    const map = new THREE.DataTexture(new Uint8Array(2*width*height),width,height,THREE.RGFormat);
    uniforms = { depths:{value:map}, reveal:{value:1} };
    sunlight.set(kit,uniforms);
    kit.animate(t=>{ uniforms.reveal.value=THREE.MathUtils.smoothstep(t,.76,1); });
    kit.release(()=>{ sunlight.delete(kit); map.dispose(); });
  }
  const map=uniforms.depths.value;
  cast(geometry,column,map.image.data);
  map.needsUpdate=true;
  return uniforms;
}

export const shadowShader = `
  uniform sampler2D depths;
  uniform vec2 offsetXZ;
  uniform float reveal;
  float sunSample(vec2 uv, float depth) {
    vec2 packedDepth = textureLod(depths,uv,0.).rg;
    float distanceToLight = dot(packedDepth,vec2(127.5,.498046875))-64.;
    return step(-63.,distanceToLight)*smoothstep(.018,.13,distanceToLight-depth);
  }
  float sunlightAt(vec3 point, vec3 normal) {
    vec2 q = point.xz+offsetXZ;
    float depth = dot(q,vec2(-.86,-.55));
    vec2 at = vec2(dot(q,vec2(-.55,.86))+28.,point.y-${rise}*depth+20.)*${density}.-.5;
    if (any(lessThan(at,vec2(0.))) || any(greaterThanEqual(at,vec2(${width}.,${height}.)))) return 1.;
    vec2 uv = (floor(at)+.5)/vec2(${width}.,${height}.);
    vec2 stepSize = 1./vec2(${width}.,${height}.);
    vec2 f = fract(at);
    float bias = .055/max(.15,dot(normal,sun));
    float a = sunSample(uv,depth+bias);
    float b = sunSample(uv+vec2(stepSize.x,0.),depth+bias);
    float c = sunSample(uv+vec2(0.,stepSize.y),depth+bias);
    float d = sunSample(uv+stepSize,depth+bias);
    return 1.-reveal*mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
  }
`;
