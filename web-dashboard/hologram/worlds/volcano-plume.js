import * as THREE from 'three';
import { imprint } from './scenery.js';
import { turbulenceField, volumeJitter } from './squall-field.js';

export const fadeBand = '.159';
export const ventPosition = new THREE.Vector3(-20,42,-88);
export const charge = new THREE.Vector3(38,23,-8);

const ash = [
  [0,4,-6,4,7,4], [2,11,-8,5,8,6], [6,15,-10,8,7,7],
  [10,20,-12,9,8,9], [5,24,-9,7,8,7], [2,29,-12,9,8,9],
  [12,33,-15,9,10,10], [17,26,-10,8,8,8], [26,29,-17,9,8,10],
  [32,26,-12,8,7,9], [39,31,-19,9,9,10], [50,29,-19,8,5,8],
  [47,22,-12,8,5,7], [38,22,-19,10,8,11], [35,16,-23,10,7,8],
  [28,15,-24,8,7,7], [20,15,-21,7,7,8], [13,12,-19,7,7,6],
  [12,21,-5,5,5,4], [24,23,-6,6,5,5], [30,19,-8,5,4,4],
  [38,26,-6,6,7,5], [45,21,-7,5,5,4], [55,25,-13,6,5,6],
  [8,17,-5,4,4,3], [2,19,-7,4,5,4], [18,31,-4,6,6,4],
];

const steam = [
  [1,3,0,6,7,6], [5,8,-1,7,8,6], [4,15,1,6,6,5],
  [10,13,0,7,9,7], [14,19,-2,7,8,7], [18,13,4,8,9,7],
  [22,25,-5,9,9,8], [27,30,-4,7,8,7], [29,22,1,9,10,7],
  [32,15,-6,8,10,8], [36,23,-3,6,7,6], [40,14,1,7,7,7],
  [46,11,-4,8,9,7], [50,16,-5,6,6,5], [55,7,-3,6,5,6],
  [13,4,-3,11,6,7], [23,5,-4,10,7,8], [32,4,1,8,5,6],
  [7,11,6,5,4,4], [17,23,1,5,5,5], [25,17,6,6,6,5],
];

const span = new THREE.Vector3(80,48,40);

function envelope(lobes,low) {
  const {x:w,y:h,z:d} = span;
  const {pixels:data,ready} = imprint(lobes===ash?'ash':'steam',w,h*d);
  if (!ready) for (const [cx,cy,cz,rx,ry,rz] of lobes) {
    const x0 = cx-low.x-.5, y0 = cy-low.y-.5, z0 = cz-low.z-.5;
    for (let z=Math.max(0,Math.floor(z0-rz*1.4));z<Math.min(d,z0+rz*1.4);z++) {
      const dz = (z-z0)/rz;
      for (let y=Math.max(0,Math.floor(y0-ry*1.4));y<Math.min(h,y0+ry*1.4);y++) {
        const dy = (y-y0)/ry;
        for (let x=Math.max(0,Math.floor(x0-rx*1.4));x<Math.min(w,x0+rx*1.4);x++) {
          const dx = (x-x0)/rx;
          const i = (z*h+y)*w+x;
          data[i] = Math.max(data[i],255-140*(dx*dx+dy*dy+dz*dz));
        }
      }
    }
  }
  const map = new THREE.Data3DTexture(data,w,h,d);
  map.format = THREE.RedFormat;
  map.minFilter = map.magFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  return map;
}

export function sceneDepth(kit) {
  const texture = new THREE.ExternalTexture();
  const formats = new WeakMap();
  let context, copy, width = 0, height = 0, format = 0, frame = -1;
  kit.release(()=>{
    context?.deleteTexture(texture.sourceTexture);
    context?.deleteFramebuffer(copy);
    texture.dispose();
  });
  function depthFormat(gl, source) {
    const key = source ?? gl;
    if (!formats.has(key)) {
      const [depth, stencil] = source ? [gl.DEPTH_ATTACHMENT, gl.STENCIL_ATTACHMENT] : [gl.DEPTH, gl.STENCIL];
      const query = (point, name) => gl.getFramebufferAttachmentParameter(gl.READ_FRAMEBUFFER, point, name);
      const packed = query(stencil, gl.FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE) !== gl.NONE && query(stencil, gl.FRAMEBUFFER_ATTACHMENT_STENCIL_SIZE) > 0;
      formats.set(key, query(depth, gl.FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE) === gl.FLOAT
        ? packed ? gl.DEPTH32F_STENCIL8 : gl.DEPTH_COMPONENT32F
        : query(depth, gl.FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE) > 16
          ? packed ? gl.DEPTH24_STENCIL8 : gl.DEPTH_COMPONENT24
          : gl.DEPTH_COMPONENT16);
    }
    return formats.get(key);
  }
  function read(renderer) {
    if (renderer.info.render.frame === frame) return;
    frame = renderer.info.render.frame;
    const gl = renderer.getContext(), state = renderer.state, target = renderer.getRenderTarget();
    const source = gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING), reading = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING);
    const w = target ? target.width : gl.drawingBufferWidth, h = target ? target.height : gl.drawingBufferHeight;
    state.bindFramebuffer(gl.READ_FRAMEBUFFER, source);
    const needed = depthFormat(gl, source);
    if (w !== width || h !== height || needed !== format) {
      context = gl;
      gl.deleteTexture(texture.sourceTexture);
      const image = gl.createTexture();
      state.bindTexture(gl.TEXTURE_2D, image);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      gl.texStorage2D(gl.TEXTURE_2D, 1, needed, w, h);
      state.unbindTexture();
      copy ??= gl.createFramebuffer();
      state.bindFramebuffer(gl.DRAW_FRAMEBUFFER, copy);
      const point = needed === gl.DEPTH24_STENCIL8 || needed === gl.DEPTH32F_STENCIL8 ? gl.DEPTH_STENCIL_ATTACHMENT : gl.DEPTH_ATTACHMENT;
      gl.framebufferTexture2D(gl.DRAW_FRAMEBUFFER, gl.DEPTH_STENCIL_ATTACHMENT, gl.TEXTURE_2D, null, 0);
      gl.framebufferTexture2D(gl.DRAW_FRAMEBUFFER, point, gl.TEXTURE_2D, image, 0);
      texture.sourceTexture = image;
      width = w;
      height = h;
      format = needed;
    }
    state.bindFramebuffer(gl.DRAW_FRAMEBUFFER, copy);
    gl.blitFramebuffer(0, 0, w, h, 0, 0, w, h, gl.DEPTH_BUFFER_BIT, gl.NEAREST);
    state.bindFramebuffer(gl.DRAW_FRAMEBUFFER, source);
    state.bindFramebuffer(gl.READ_FRAMEBUFFER, reading);
  }
  return { uniform: { value: texture }, read };
}

const vertexShader = `
varying vec3 entry;
varying vec2 cap;
void main() {
  entry = position;
  gl_Position = projectionMatrix*modelViewMatrix*vec4(position,1.);
  cap = vec2(abs(viewMatrix[1].y)>.43?gl_Position.y:-gl_Position.w,gl_Position.w);
}
`;

function plumeShader({image:{data,width,height,depth}}) {
  const columns=width/4, rows=height/2, slices=depth/2;
  const cells=new Uint32Array(columns*rows);
  const texels=new DataView(data.buffer,data.byteOffset,data.byteLength);
  let i=0;
  for(let z=0;z<depth;z++) {
    const mask=(1<<(Math.max(0,z-1)>>1))|(1<<(Math.min(depth-1,z+1)>>1));
    for(let y=0;y<height;y++) {
      const first=Math.max(0,y-1)>>1, last=Math.min(height-1,y+1)>>1;
      for(let x=0;x<columns;x++,i+=4) {
        if(texels.getUint32(i) || (x>0 && data[i-1]) || (x+1<columns && data[i+4])) {
          cells[first*columns+x]|=mask;
          cells[last*columns+x]|=mask;
        }
      }
    }
  }
  return `
#define M mediump
const uint support[${cells.length}] = uint[](${Array.from(cells,v=>v+'u').join(',')});
uniform highp sampler3D shape, field;
uniform highp sampler2D sceneDepth;
uniform highp mat4 projectionMatrix, modelViewMatrix;
varying vec2 cap;
uniform float ceiling;
uniform vec3 low, span, origin, eye, unit;
uniform float seconds, flare, flash, reveal, phase;
varying vec3 entry;

M vec2 shadow(vec3 p,vec3 a,vec3 b,vec3 uv,vec3 s,M float swell,M float fold,M float depth) {
  M float ridge = textureLod(field,uv+s,0.).r-.5;
  M float local = textureLod(shape,p+a,0.).r;
  M float nearMass = smoothstep(.11,.82,local+.92*ridge+.7*swell);
  M float farMass = smoothstep(.24,.76,textureLod(shape,p+b,0.).r);
  return vec2(exp(-depth*nearMass-1.95*farMass),clamp(.5+2.5*(fold-ridge),0.,1.));
}

float surfaceEnd(vec3 start,vec3 ray,float depth) {
  vec4 near = projectionMatrix*(modelViewMatrix*vec4(start,1.)), along = projectionMatrix*(modelViewMatrix*vec4(ray,0.));
  float surface = depth*2.-1.;
  return (surface*near.w-near.z)/(along.z-surface*along.w);
}

vec2 marchRange(float t0,float t1,float stride,float s0) {
  if (t0>=t1) return vec2(0.);
  return vec2(max(0.,ceil(t0/stride-s0-1e-3)),min(float(STEPS),floor(t1/stride-s0+1e-3)+1.));
}

void main() {
  M float visible=reveal;
  #ifndef STEAM
    visible*=1.-smoothstep(ceiling-${fadeBand},ceiling,cap.x/cap.y);
  #endif
  if (visible<=0.) discard;
  vec3 ray = normalize(entry-(eye-origin)/unit);
  vec3 sgn = step(vec3(0.),ray), inv = (sgn*2.-1.)/max(abs(ray),vec3(1e-6));
  vec3 d = abs(mix(low,low+span,sgn)-entry)*abs(inv);
  float chord = min(d.x,min(d.y,d.z));
  #ifdef STEAM
    vec3 a = (vec3(-7.6,.08,-17.6)-entry)*inv, b = (vec3(63.6,41.6,13.6)-entry)*inv;
    mat3x4 N = mat3x4(vec4(1.),vec4(1.,-1.,0.,0.),vec4(1.,0.,2.,-2.));
    vec4 lo = vec4(-12.7,-24.2,-19.7,-20.7), hi = vec4(76.6,60.1,69.6,81.6);
    mat3x4 N2 = mat3x4(vec4(1.,1.,0.,2.),vec4(1.,-2.,1.,-1.),vec4(-2.,-2.,-2.,2.));
    vec4 lo2 = vec4(-19.1,-59.6,-19.6,-31.6), hi2 = vec4(97.1,73.6,62.6,125.6);
  #else
    vec3 a = (vec3(-10.7,.08,-34.6)-entry)*inv, b = (vec3(63.6,46.6,1.7)-entry)*inv;
    mat3x4 N = mat3x4(vec4(1.),vec4(-2.,2.,0.,0.),vec4(0.,2.,2.,-2.));
    vec4 lo = vec4(-85.6,-31.7,-51.6,-3.6), hi = vec4(28.7,107.6,49.6,114.6);
    mat3x4 N2 = mat3x4(vec4(0.,1.,1.,0.),vec4(1.,2.,-2.,2.),vec4(-1.,0.,1.,1.));
    vec4 lo2 = vec4(.5,-5.4,-105.1,-17.6), hi2 = vec4(70.1,130.6,15.1,83.6);
  #endif
  vec3 u = min(a,b), v = max(a,b);
  float t0 = max(0.,max(u.x,max(u.y,u.z))), t1 = min(chord,min(v.x,min(v.y,v.z)));
  if (t0>=t1) discard;
  vec4 o = N*entry, r = N*ray, k = 1./mix(r,vec4(1e-9),lessThan(abs(r),vec4(1e-9)));
  vec4 c = (lo-o)*k, e = (hi-o)*k, n = min(c,e), f = max(c,e);
  t0 = max(t0,max(max(n.x,n.y),max(n.z,n.w)));
  t1 = min(t1,min(min(f.x,f.y),min(f.z,f.w)));
  if (t0>=t1) discard;

  vec4 o2 = N2*entry, r2v = N2*ray, k2 = 1./mix(r2v,vec4(1e-9),lessThan(abs(r2v),vec4(1e-9)));
  vec4 c2 = (lo2-o2)*k2, e2 = (hi2-o2)*k2, n2 = min(c2,e2), f2 = max(c2,e2);
  t0 = max(t0,max(max(n2.x,n2.y),max(n2.z,n2.w)));
  t1 = min(t1,min(min(f2.x,f2.y),min(f2.z,f2.w)));
  t1 = min(t1,surfaceEnd(entry,ray,texelFetch(sceneDepth,ivec2(gl_FragCoord.xy),0).r));

  ${volumeJitter}
  float stride = chord/float(STEPS), s0 = .257+.486*jitter;
  ivec2 range = ivec2(marchRange(t0,t1,stride,s0));
  int i0 = range.x, i1 = range.y;
  if (i0>=i1) discard;

  vec3 is = 1./span, os = -low*is, dp = ray*stride, p = entry+dp*(s0+float(i0));
  float t = seconds+phase, t0y = -.72*t;
  #ifdef STEAM
    const float outerScale=48., rollScale=27.;
  #else
    const float outerScale=75., rollScale=37.;
  #endif
  vec3 t1v = vec3(1.1,2.25,-.34)*(t/outerScale), t2v = vec3(1.95,1.24,-.32)*(t/rollScale), t3v = vec3(-.02,.032,.014)*t;
  const vec3 sky = normalize(vec3(-.62,.74,-.26)), skyS = sky*(2.35/rollScale);
  vec3 skyA = (sky*2.35)*is, skyB = (sky*7.99)*is;
  M float fl = flare, fh = flash;
  #ifdef STEAM
    vec3 source = vec3(0.,3.,2.);
    M float fS = 1.+.45*fl;
  #else
    vec3 source = vec3(2.,7.+2.4*flare,-9.5);
    M float sd = max(.1,1.28-.96*dot(ray,sky)), hgSky = .55+.45*(.26*inversesqrt(sd)/sd);
    M float fH = 1.+1.15*fl, fT = 1.+1.1*fl, fB = .68+.48*fl;
  #endif

  vec4 volume = vec4(0.);
  const M float skin = .25;
  M float outer = 0., inner = 0.;
  float at = 1.;
  int landings = 2;
  for (int i=i0;i<i1;i++) {
    M float mass = 0.;
    vec3 pu = p*is+os;
    ivec3 cell = clamp(ivec3(pu*vec3(${columns},${rows},${slices})),ivec3(0),ivec3(${columns-1},${rows-1},${slices-1}));
    M float m = (support[cell.y*${columns}+cell.x] & (1u<<cell.z))!=0u ? textureLod(shape,pu,0.).r : 0.;
    if (m>=.034) {
      float qx = p.x-.21*p.y*smoothstep(3.,24.,p.y);
      M float swell = textureLod(field,vec3(qx,p.y,p.z)*(1./outerScale)-t1v,0.).r-.5;
      float turn = .28*p.y+t0y+.13*qx+swell*4.4;
      vec3 uv = p*(1./rollScale)-t2v+vec3(swell*1.25+.24*cos(turn),.24*sin(turn)-swell*.75,.16*cos(turn*.65-.12*p.z))*(5.8/rollScale);
      M float fold = textureLod(field,uv,0.).r-.5, billow = 1.05*swell+1.25*fold;
      if (m+billow>.135) {
        M float detail = textureLod(field,uv.zxy*2.67+t3v,0.).r-.5;
        #ifdef STEAM
          M float edge = p.y;
        #else
          M float edge = min(p.y,48.-p.y);
        #endif
        mass = m+billow+.24*detail;
        M float density = smoothstep(.24,.61,mass)*smoothstep(.025,.28,m)*smoothstep(0.,2.,edge);
        if (landings==0 && density>=.005) {
          vec3 fire = source-p;
          float r2 = dot(fire,fire), ir = inversesqrt(max(.01,r2));
          M float range = max(.1,r2*ir);
          vec3 fireDir = fire*ir, fA = (fireDir*2.35)*is;
          M vec2 fireSh = shadow(pu,fA,fA*3.4,uv,fireDir*(2.35/rollScale),swell,fold,3.4);
          M vec2 skySh = shadow(pu,skyA,skyB,uv,skyS,swell,fold,2.55);
          M float dome = smoothstep(-.16,.15,fold+.5*swell), crevice = 1.-dome;
          M float rim = (1.-density)*(.55+.45*smoothstep(-.15,.15,detail));
          M float fireWrap = .65*fireSh.x+.35*fireSh.x*fireSh.x, skyWrap = .74*skySh.x+.26*sqrt(skySh.x);
          M vec3 color;
          M float alpha;
          #ifdef STEAM
            color = vec3(.048,.044,.082)+vec3(.44,.305,.31)*skyWrap*(.42+.58*skySh.y)+vec3(.28,.135,.105)*rim*(.35+.65*skySh.x);
            color += vec3(4.6,1.02,.095)*exp(-range*.058)*(.25+fireWrap)*fS;
            if (fh>0.) color += fh*vec3(.32,.25,.58)*(.18+skySh.x);
            alpha = density*.25;
          #else
            M float fd = max(.1,1.38-1.14*dot(ray,fireDir)), hgFire = .22*inversesqrt(fd)/fd, topMask = smoothstep(9.,32.,p.y);
            M float veil = clamp(.7+1.2*detail+.75*(swell-fold),.12,1.);
            M float upward = (.2+.8*skySh.y)*skyWrap;
            M float scatter = (.22+.78*skySh.y)*skyWrap;
            color = vec3(.009,.010,.027)*(.93+.36*dome+.7*detail)+vec3(.126,.143,.325)*scatter*veil;
            color += vec3(1.57,.61,.36)*topMask*upward*(.076+.78*rim+.45*dome)*veil+vec3(.44,.29,.57)*rim*hgSky*(.15+.85*skyWrap);
            M float heat = exp(-range*.092)*fH, throat = exp(-range*.165)*fT;
            M float darkFront = 1.-.58*dome*smoothstep(-10.,-2.,p.z), fireLit = fireWrap*(.32+.68*fireSh.y)*darkFront;
            color += vec3(2.25,.23,.007)*heat*(.35*crevice*darkFront+1.9*fireLit+.54*rim*hgFire);
            color += vec3(2.1,.86,.048)*throat*(.22*crevice+1.45*fireSh.x*darkFront+.38*rim*hgFire);
            if (p.y<29. && p.x<46.) {
              float sx = clamp(p.x,0.,32.);
              M float sl = length((p-vec3(sx,10.5+.34*sx,-11.-.12*sx))*vec3(.78,1.1,.92));
              M float belly = exp(-sl*.135)*(1.-smoothstep(14.,29.,p.y))*(1.-smoothstep(8.,46.,p.x))*fB;
              M float inner = (.28+2.15*crevice*crevice)*(1.-.62*skySh.x)*darkFront;
              color += vec3(1.7,.217,.008)*belly*(.35*fireLit+1.05*inner+.34*rim*hgFire);
            }
            vec3 bolt = vec3(${charge.toArray().map(x=>x.toFixed(1))})-p;
            float b2 = dot(bolt,bolt);
            if (fh>0. || b2<1225.) {
              M float bLen = sqrt(b2), violet = exp(-.145*bLen);
              if (fh>0.) {
                M float arc = violet*violet, boltMask = (.12+1.75*crevice*crevice+.75*rim)*darkFront;
                color += vec3(.66,.26,1.65)*violet*(.018+fh*(boltMask+.95*skySh.x*crevice))+vec3(1.55,1.25,2.75)*arc*fh*(.35+1.1*crevice+.65*rim);
              } else {
                color += vec3(.01188,.00468,.0297)*violet;
              }
            }
            alpha = density*(.49-.34*smoothstep(26.,59.,p.x));
          #endif
          float weight = (1.-volume.a)*(1.-exp(-alpha*stride));
          volume += vec4(color,1.)*weight;
          if (volume.a>.988) break;
        }
      }
    }
    if (landings==0 || landings==2 && mass<skin) {
      outer = mass;
      p += dp;
    } else {
      float surface = mass<skin ? mix(at,1.,(skin-mass)/(inner-mass)) : at*(skin-outer)/(mass-outer);
      landings--;
      float shift = surface-at+(landings==0 ? .5 : 0.);
      inner = mass;
      at = surface;
      s0 += shift;
      p += dp*shift;
      i1 = int(marchRange(t0,t1,stride,s0).y);
      i--;
    }
  }
  if (volume.a<.002) discard;
  gl_FragColor = vec4(volume.rgb/volume.a,volume.a*visible);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;
}

export function volcanoPlume(kit,light) {
  const field = turbulenceField(true);
  const vent = new THREE.Vector3(-14,0,-36);
  const shore = new THREE.Vector3(-12,0,-20);
  const column = envelope(ash,vent);
  const vapor = envelope(steam,shore);
  kit.release(()=>{
    field.dispose();
    column.dispose();
    vapor.dispose();
  });
  const ashShader=plumeShader(column), steamShader=plumeShader(vapor), depth=sceneDepth(kit);
  function add(name,origin,unit,phase,low,map) {
    const eruption=map===column;
    const geometry = new THREE.BoxGeometry(span.x,span.y,span.z);
    geometry.translate(low.x+span.x/2,low.y+span.y/2,low.z+span.z/2);
    const material = new THREE.ShaderMaterial({
      vertexShader, fragmentShader:eruption ? ashShader : steamShader, transparent:true, depthWrite:false,
      defines:eruption ? {STEPS:24} : {STEAM:1,STEPS:20},
      uniforms:{
        ...light, ceiling:{value:2}, shape:{value:map}, field:{value:field}, span:{value:span},
        origin:{value:origin}, unit:{value:null}, low:{value:low}, phase:{value:phase}, sceneDepth:depth.uniform,
      },
    });
    const mesh = new THREE.Mesh(geometry,material);
    mesh.name = name;
    mesh.position.copy(origin);
    mesh.scale.setScalar(unit);
    material.uniforms.unit.value=mesh.scale;
    mesh.userData.light = true;
    mesh.renderOrder = eruption ? -12 : -10;
    mesh.raycast = ()=>{};
    material.onBeforeRender = depth.read;
    kit.root.add(mesh);
    return mesh;
  }
  const cloud=add('Eruption column',ventPosition,1,0,vent,column);
  add('Eastern steam',new THREE.Vector3(8,0,-27),.22,17,shore,vapor);
  add('Western steam',new THREE.Vector3(-40,0,-37),.194,43,shore,vapor);
  return cloud;
}
