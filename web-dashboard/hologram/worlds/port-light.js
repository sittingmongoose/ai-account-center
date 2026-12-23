import { scenicDepth, scenicProfile } from './scenic-depth.js';
import * as THREE from 'three';
import { artwork } from './artwork.js';
import { imprint } from './scenery.js';
import { quay, quayFinish, quayShadows } from './port-quay.js';
import { fleet, outbound, passage, sailing, seaRim } from './port-current.js';

export const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

export const surface = {
  steel: 0, asphalt: 1, cargo: 2, glass: 3, shed: 4, hull: 5, pier: 6, horizon: 15, hotel: 16, bank: 17,
  guard:57, house:60, bridge:61, funnel:62, roof:63, tender:64, stack:65, radar:66,
};

export const sightline={minimum:seaRim,compression:.365};
export const transferReach=9.9;
export const apronHeight=.56;

export function portDepth(kit) {
  return Math.max(sightline.minimum/Math.max(.2,kit.root.scale.x),sightline.minimum+27*(kit.phase.closeup||0));
}
export const faces={both:0,oblique:-2,upright:-3};
const shapedSides=new Set([surface.glass,18,19,20,22,23,26,31,41,50,53]);

export function terminalFaces(kind,left,part,anchored) {
  if(shapedSides.has(kind)||kind===surface.horizon&&left>=0)return faces.both;
  if(!part.rotation.x&&!part.rotation.z&&kind!==quay.pendant)return faces.upright;
  const reach=Math.hypot(part.position.x,part.position.z)+part.scale.length()*.5;
  return anchored&&reach<sightline.minimum*sightline.compression?faces.oblique:faces.both;
}

const castX = .76, castZ = .68;
const castLength = Math.hypot(castX, castZ);
const axisX = castX / castLength, axisZ = castZ / castLength;
const crossX = -castZ / castLength, crossZ = castX / castLength;
const shadowSize = 512, texels = 4;
const craneTexels = 5, craneSlices = 9, craneSlots = 2;

export const sunlight = `
  const vec2 shadowDirection = vec2(${castX},${castZ});
  const vec2 shadowAxis = vec2(${axisX},${axisZ});
  const vec2 shadowCross = vec2(${crossX},${crossZ});
  uniform sampler2D yard;
  uniform highp sampler3D cranes;
  uniform vec4 craneRect[${craneSlots}], craneMap[${craneSlots}];
  uniform vec2 craneStretch[${craneSlots}];
  uniform vec2 setback;
  vec2 terminal(vec2 p) {
    p.y += setback.y;
    if(p.y>-27.) p.x -= sign(p.x)*setback.x;
    return p;
  }
  float yardShade(vec2 site) {
    vec2 uv = (site*${texels}.+${shadowSize/2}.5)/${shadowSize}.;
    return texture2D(yard,uv).r*(1.-smoothstep(59.,64.,max(abs(site.x),abs(site.y))));
  }
  float craneShade(vec2 site) {
    float w = dot(site,shadowAxis), q = dot(site,shadowCross), occ = 0.;
    for(int i=0;i<${craneSlots};i++) {
      vec4 rect = craneRect[i], map = craneMap[i];
      vec2 lift = craneStretch[i];
      vec2 local = vec2(w-lift.x*map.w-rect.x,q-rect.y);
      if(local.x>0. && local.y>0. && local.x<rect.z && local.y<rect.w)
        occ = max(occ,textureLod(cranes,vec3((local.x+${.5/craneTexels})*map.x,local.y*map.y+map.z,lift.y),0.).r);
    }
    return occ;
  }
  float shadeAt(vec2 site) {
    return max(yardShade(site),craneShade(site));
  }
  const vec3 amber = vec3(1.,.53,.205);
  vec3 haze(vec3 rgb,vec3 p) {
    float radius = length(p.xz);
    if(radius<=47.) return rgb;
    float distanceFog = smoothstep(42.,107.,radius);
    float dawn = clamp(.44-p.x*.007,0.,1.);
    vec3 fog = mix(rgb,mix(vec3(.122,.192,.26),vec3(.69,.415,.235),dawn),distanceFog);
    float mist = smoothstep(47.,170.,radius)*(.32+.16*exp(-max(0.,p.y)*.17));
    return mix(rgb,fog,mist);
  }
`;

export const hoistShadow = `
  uniform vec4 hoists[2];
  float hoistShade(vec2 site,float base) {
    float shade = 1.;
    for(int i=0;i<2;i++) {
      vec4 load = hoists[i];
      float drop = load.z-base;
      vec2 src = site-shadowDirection*drop-load.xy;
      if(drop>.7 && dot(src,src)<64.) {
        float c = cos(load.w), s = sin(load.w);
        vec2 local = vec2(c*src.x-s*src.y,s*src.x+c*src.y);
        vec2 box = abs(local)-vec2(2.04,.95);
        float soft = .22+.11*drop;
        shade *= 1.-.58*smoothstep(.7,1.5,drop)*(1.-smoothstep(-soft,soft,max(box.x,box.y)));
      }
    }
    return shade;
  }
`;

export function shadows(kit) {
  const size = shadowSize;
  const {pixels,ready} = imprint('port/shadow',size,size);
  const texture = new THREE.DataTexture(pixels,size,size,THREE.RedFormat);
  texture.magFilter = texture.minFilter = THREE.LinearFilter;
  texture.needsUpdate = true;
  const craneRect = Array.from({length:craneSlots},()=>new THREE.Vector4());
  const craneMap = Array.from({length:craneSlots},()=>new THREE.Vector4());
  const craneStretch = Array.from({length:craneSlots},()=>new THREE.Vector2(0,.5/craneSlices));
  const uniforms = {
    yard:{value:texture},
    cranes:{value:null},
    craneRect:{value:craneRect},
    craneMap:{value:craneMap},
    craneStretch:{value:craneStretch},
  };
  let craneTexture = null, sealed = false;
  kit.release(()=>{
    texture.dispose();
    craneTexture?.dispose();
  });
  const transform = new THREE.Matrix4();
  const corners = Array.from({length:8},()=>new THREE.Vector3());
  const left = new Float64Array(size), right = new Float64Array(size);
  const upright = Array(craneSlots).fill(null);
  const lift = Array(craneSlots).fill(1);
  function project(mesh, transforms, end=transforms.length) {
    mesh.updateMatrix();
    if(ready) return;
    for(let j=0;j<end;j+=16) {
      transform.fromArray(transforms,j).premultiply(mesh.matrix);
      if(transform.elements[13]<.62) continue;
      let top = size, bottom = 0;
      for(let i=0;i<8;i++) {
        const p = corners[i].set((i&1)-.5,((i>>1)&1)-.5,(i>>2)-.5).applyMatrix4(transform);
        p.x = (p.x+castX*(p.y-apronHeight))*texels+size/2;
        p.z = (p.z+castZ*(p.y-apronHeight))*texels+size/2;
        if(p.z<top) top = p.z;
        if(p.z>bottom) bottom = p.z;
      }
      const first = Math.max(0,Math.ceil(top)), last = Math.min(size-1,Math.floor(bottom));
      if(first>last) continue;
      left.fill(size,first,last+1);
      right.fill(0,first,last+1);
      for(let i=0;i<8;i++) {
        const a = corners[i];
        for(let bit=1;bit<=4;bit*=2) {
          if(i&bit) continue;
          const b = corners[i|bit];
          const edge = Math.max(a.z,b.z);
          for(let y=Math.max(first,Math.ceil(Math.min(a.z,b.z)));y<=last && y<edge;y++) {
            const x = a.x+(b.x-a.x)*(y-a.z)/(b.z-a.z);
            if(x<left[y]) left[y] = x;
            if(x>right[y]) right[y] = x;
          }
        }
      }
      for(let y=first;y<=last;y++) {
        if(right[y]<=left[y]) continue;
        pixels.fill(255,y*size+Math.max(0,Math.ceil(left[y])),y*size+Math.min(size,Math.floor(right[y])+1));
      }
    }
  }
  function cast(mesh, transforms, end=transforms.length, maxStretch=.24, slot=upright.findIndex(v=>!v)) {
    mesh.updateMatrix();
    if(slot<0 || slot>=craneSlots) throw Error('Unsupported crane shadow slot '+slot);
    upright[slot] = {matrix:mesh.matrix.clone(),transforms,end,maxStretch};
  }
  function seal() {
    if(sealed) return;
    sealed = true;
    const specs = Array(craneSlots).fill(null);
    let width = 1, height = 0;
    for(let slot=0;slot<craneSlots;slot++) {
      const caster = upright[slot];
      if(!caster) continue;
      const {matrix,transforms,end,maxStretch} = caster;
      const count = end/16;
      const w0 = new Float64Array(count*8);
      const hh = new Float64Array(count*8);
      const qq = new Float64Array(count*8);
      let kept = 0, hMax = 0;
      for(let j=0;j<end;j+=16) {
        transform.fromArray(transforms,j).premultiply(matrix);
        if(transform.elements[13]<.62) continue;
        const base = kept*8;
        for(let i=0;i<8;i++) {
          const p = corners[i].set((i&1)-.5,((i>>1)&1)-.5,(i>>2)-.5).applyMatrix4(transform);
          const h = p.y-apronHeight;
          if(h>hMax) hMax = h;
          w0[base+i] = p.x*axisX+p.z*axisZ;
          hh[base+i] = h;
          qq[base+i] = p.x*crossX+p.z*crossZ;
        }
        kept++;
      }
      if(!kept) continue;
      const hMid = .5*hMax;
      let wMin = Infinity, wMax = -Infinity, qMin = Infinity, qMax = -Infinity;
      const total = kept*8;
      for(let i=0;i<total;i++) {
        const wb = w0[i], h = hh[i], q = qq[i];
        const wa = wb+castLength*h;
        const wc = wb+castLength*(h+maxStretch*(h-hMid));
        if(wa<wMin) wMin = wa;
        if(wc<wMin) wMin = wc;
        if(wa>wMax) wMax = wa;
        if(wc>wMax) wMax = wc;
        if(q<qMin) qMin = q;
        if(q>qMax) qMax = q;
      }
      wMin -= 1/craneTexels;
      qMin -= 1/craneTexels;
      const cW = Math.ceil((wMax-wMin)*craneTexels)+2;
      const cH = Math.ceil((qMax-qMin)*craneTexels)+2;
      specs[slot] = {w0,hh,qq,kept,hMid,wMin,qMin,cW,cH,rowOffset:height,maxStretch};
      if(cW>width) width = cW;
      height += cH;
    }
    if(!height) {
      craneTexture = new THREE.Data3DTexture(new Uint8Array(1),1,1,1);
      craneTexture.format = THREE.RedFormat;
      craneTexture.magFilter = craneTexture.minFilter = THREE.LinearFilter;
      craneTexture.needsUpdate = true;
      uniforms.cranes.value = craneTexture;
      return;
    }
    const volume = imprint('port/shadow/cranes',width,height*craneSlices);
    if(!volume.ready) {
      const data = volume.pixels;
      const sliceStride = width*height;
      const spanL = new Float64Array(craneSlices), spanR = new Float64Array(craneSlices);
      const edgeA = new Float64Array(12), edgeB = new Float64Array(12);
      const eW0 = new Float64Array(12), eDW = new Float64Array(12);
      const eH0 = new Float64Array(12), eDH = new Float64Array(12);
      const qTex = new Float64Array(8);
      for(let slot=0;slot<craneSlots;slot++) {
        const sp = specs[slot];
        if(!sp) continue;
        const {w0,hh,qq,kept,hMid,wMin,qMin,cW,cH,rowOffset,maxStretch} = sp;
        const stepS = craneSlices>1 ? maxStretch/(craneSlices-1) : 0;
        for(let b=0;b<kept;b++) {
          const base = b*8;
          let top = cH, bottom = 0;
          for(let i=0;i<8;i++) {
            const qt = (qq[base+i]-qMin)*craneTexels;
            qTex[i] = qt;
            if(qt<top) top = qt;
            if(qt>bottom) bottom = qt;
          }
          const first = Math.max(1,Math.ceil(top)), last = Math.min(cH-2,Math.floor(bottom));
          if(first>last) continue;
          let ne = 0;
          for(let i=0;i<8;i++) {
            for(let bit=1;bit<=4;bit*=2) {
              if(i&bit) continue;
              const j = i|bit;
              const qa = qTex[i], qb = qTex[j], dq = qb-qa;
              if(dq===0) continue;
              const lo = qa<qb ? qa : qb, hi = qa<qb ? qb : qa;
              if(hi<=first || lo>last) continue;
              const inv = 1/dq;
              const wi = w0[base+i], dw = (w0[base+j]-wi)*inv;
              const hi0 = hh[base+i], dh = (hh[base+j]-hi0)*inv;
              edgeA[ne] = lo;
              edgeB[ne] = hi;
              eW0[ne] = wi-qa*dw;
              eDW[ne] = dw;
              eH0[ne] = hi0-qa*dh;
              eDH[ne] = dh;
              ne++;
            }
          }
          for(let y=first;y<=last;y++) {
            spanL.fill(cW);
            spanR.fill(0);
            for(let e=0;e<ne;e++) {
              if(y<edgeA[e] || y>=edgeB[e]) continue;
              const wb = eW0[e]+eDW[e]*y;
              const hy = eH0[e]+eDH[e]*y;
              const at1 = (wb-wMin+hy*castLength)*craneTexels;
              const slope = (hy-hMid)*castLength*craneTexels*stepS;
              for(let d=0;d<craneSlices;d++) {
                const x = at1+d*slope;
                if(x<spanL[d]) spanL[d] = x;
                if(x>spanR[d]) spanR[d] = x;
              }
            }
            const rowBase = (rowOffset+y)*width;
            for(let d=0;d<craneSlices;d++) {
              if(spanR[d]<=spanL[d]) continue;
              const x0 = Math.max(1,Math.ceil(spanL[d])), x1 = Math.min(cW-1,Math.floor(spanR[d])+1);
              if(x1>x0) data.fill(255,d*sliceStride+rowBase+x0,d*sliceStride+rowBase+x1);
            }
          }
        }
      }
    }
    for(let slot=0;slot<craneSlots;slot++) {
      const sp = specs[slot];
      if(!sp) {
        craneRect[slot].set(0,0,0,0);
        craneMap[slot].set(0,0,0,0);
        continue;
      }
      craneRect[slot].set(sp.wMin,sp.qMin,(sp.cW-1)/craneTexels,(sp.cH-1)/craneTexels);
      craneMap[slot].set(craneTexels/width,craneTexels/height,(sp.rowOffset+.5)/height,sp.hMid*castLength);
    }
    craneTexture = new THREE.Data3DTexture(volume.pixels,width,height,craneSlices);
    craneTexture.format = THREE.RedFormat;
    craneTexture.magFilter = craneTexture.minFilter = THREE.LinearFilter;
    craneTexture.needsUpdate = true;
    uniforms.cranes.value = craneTexture;
  }
  function setLift(slot, scale) {
    if(scale===lift[slot]) return;
    lift[slot] = scale;
    const delta = scale-1;
    const span = upright[slot]?.maxStretch || .24;
    const t = Math.max(0,Math.min(1,delta/span));
    craneStretch[slot].set(delta,(t*(craneSlices-1)+.5)/craneSlices);
  }
  function raise(scale, slot) {
    if(!sealed) seal();
    if(slot===undefined) for(let i=0;i<craneSlots;i++) setLift(i,scale);
    else setLift(slot,scale);
  }
  return {texture,uniforms,project,cast,seal,raise};
}

export const selectVisibleFaces = `        if(section.z== ${faces.upright}. && normal.y==0.) {
          vec2 x=part[0].xz*.5, z=part[2].xz*.5;
          vec2 mid=origin.xz+x*n.x+z*n.z;
          if(facingAway(vec3(mid.x,origin.y,mid.y),z*n.x-x*n.z,abs(part[1].y)*.5)) {
            local.xz*=-1.;
            n.xz*=-1.;
          }
        } else {
          if((normal.x!=0. && dot(cross(part[1].xyz,part[2].xyz),view)<0.) ||
             (normal.y!=0. && dot(cross(part[2].xyz,part[0].xyz),view)<0.)) {
            local.xy *= -1.;
            n.xy *= -1.;
          }
          if(section.z== ${faces.oblique}. && normal.z!=0. && dot(cross(part[0].xyz,part[1].xyz),view)<0.) {
            local.xz *= -1.;
            n.xz *= -1.;
          }
        }`;

export function portLight(kit, shadow, noise, ends, reaches, setback, hoists) {
  const inverse = new THREE.Matrix4();
  const eye = new THREE.Vector3();
  const transfer = new THREE.Vector2();
  kit.prepareView(viewer=>{
    eye.copy(viewer);
    const t=kit.phase.time.value;
    transfer.set(2*transferReach*THREE.MathUtils.smoothstep(Math.sin(t*.51),-.88,.88)-transferReach,2*transferReach*THREE.MathUtils.smoothstep(Math.cos(t*.418+.69),-.86,.86)-transferReach);
    inverse.copy(kit.root.matrixWorld).invert();
  });
  return new THREE.ShaderMaterial({
    uniforms: {
      ...scenicDepth(kit), portFrame:{value:kit.root.matrixWorld},
      quayPose:{value:new THREE.Vector3()},davits:{value:new THREE.Vector3()},
      transfer:{value:transfer}, fleet:{value:fleet.map(()=>new THREE.Vector4())}, trails:{value:fleet.map(()=>new THREE.Vector4())}, portAxis:{value:new THREE.Vector4(0,-1,sightline.minimum,0)}, eye:{value:eye}, fromWorld:{value:inverse}, clock:kit.phase.time, berthScale:{value:1}, ends:{value:ends}, reaches:{value:reaches},
      setback:{value:setback}, ...(shadow.uniforms ?? {yard:{value:shadow}}), grit:{value:noise}, hoists:{value:hoists}, asphalt:{value:kit.textures?.acquire('asphalt') ?? null},
      mode:{value:['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style)},
    },
    vertexShader: `
      attribute vec3 section;
      ${scenicProfile}
      uniform mat4 fromWorld, portFrame;
      uniform vec4 portAxis;
      uniform vec2 transfer;
      uniform float clock;
      ${passage}
      ${sailing}
      uniform vec3 eye;
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      flat varying vec3 origin;
      float depthShift(vec2 point){
        return portAxis.w*max(0.,dot(point,portAxis.xy)-${sightline.compression}*portAxis.z);
      }
      vec2 harborPoint(vec2 point){
        return point-portAxis.xy*depthShift(point);
      }
      vec3 wallRay(vec2 site,float y){
        vec4 p=scenicPoint(vec4(site.x,y,site.y,1.));
        vec3 view=eye*p.w-p.xyz;
        return view/max(.001,-dot(view,scenicPlane.xyz));
      }
      bool facingAway(vec3 mid,vec2 halfSpan,float halfHeight) {
        vec2 a=harborPoint(mid.xz-halfSpan), b=harborPoint(mid.xz+halfSpan);
        float low=mid.y-halfHeight, high=mid.y+halfHeight;
        float back=max(dot(a,scenicPlane.xz),dot(b,scenicPlane.xz));
        if(scenicLift.w<=0. || back+low*scenicPlane.y+scenicPlane.w<=0.)
          return dot(eye.xz-a,vec2(b.y-a.y,a.x-b.x))<0.;
        vec3 lowA=wallRay(a,low), highA=wallRay(a,high);
        vec3 lowB=wallRay(b,low), highB=wallRay(b,high);
        return dot(cross(lowA-highB,lowB-highA),scenicPlane.xyz)<0.;
      }
      void main(){
        float profile=abs(section.x+.5)-.5;
        kind = profile==15. && section.y<0.?-1.-section.y:profile;
        mat4 placement = instanceMatrix;
        if(profile==15.) {
          if(placement[3].z<0.) placement=sail(placement);
          else placement[3].xyz+=current(vec4(${outbound}));
        }
        ${artwork.waterfront.channelMotion}
        mat4 part = fromWorld*modelMatrix*placement;
        origin = part[3].xyz;
        vec3 view = eye-origin;
        local = position;
        n = normal;
        if(section.x<0.) {
          local.xz*=-1.;
          n.xz*=-1.;
          if(normal.y!=0.) {
            local.xy*=-1.;
            n.y=-1.;
          }
        }
${selectVisibleFaces}
        vec3 pos = local;
        ${artwork.hotel.marinaVertex}
        ${artwork.waterfront.cityVertex}
        if(kind==31.) pos.x*=.5-local.y;
        if(kind==5. || kind==15.) {
          pos.z *= mix(section.y,section.z,local.x+.5);
          n.x -= n.z*local.z*(section.z-section.y)*length(instanceMatrix[2].xyz)/length(instanceMatrix[0].xyz);
        }
        dims = vec3(length(part[0].xyz),length(part[1].xyz),length(part[2].xyz));
        face = normalize(mat3(part)*(n/max(dims,vec3(.00001))));
        if(kind==24.) {
          n=(-view+mat3(part)*pos)*mat3(part)/(dims*dims);
          face=vec3(-.66,.72,-.23)*mat3(part)/dims;
        }
        paint = instanceColor;
        p = (part*vec4(pos,1.)).xyz;
        float shift=depthShift(p.xz);
        vec2 shore=p.xz-portAxis.xy*shift;
        vec4 point=modelViewMatrix*(placement*vec4(pos,1.));
        point+=viewMatrix[2]*(shift/fromWorld[1].y);
        point+=viewMatrix*(portFrame*scenicOffset(vec4(shore.x,p.y,shore.y,1.)));
        gl_Position=projectionMatrix*point;
      }`,
    fragmentShader: `
      uniform sampler2D grit, asphalt;
      uniform vec2 transfer;
      uniform vec3 eye;
      uniform float clock, mode, berthScale, ends[9], reaches[9];
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      flat varying vec3 origin;
      ${sunlight}
      ${hoistShadow}
      ${quayShadows}
      float paintLines(float phase,float blank,float span) {
        float radius=max(.0005,.5*span);
        vec2 edge=phase+vec2(-radius,radius);
        vec2 area=floor(edge)*(1.-blank)+max(fract(edge)-blank,vec2(0.));
        return clamp((area.y-area.x)/max(.001,2.*radius),0.,1.);
      }
      float band(float v,float halfWidth,float aa){
        float width = max(.0001,aa);
        return 1.-smoothstep(halfWidth-width,halfWidth+width,abs(v));
      }
      ${artwork.waterfront.gardens}
      void main(){
        vec3 delta = (.5-abs(local))*dims+abs(n)*100.;
        float edge = min(delta.x,min(delta.y,delta.z));
        vec3 footprint=fwidth(p);
        float aa = max(.002,length(footprint)*.37);
        vec3 filterSize = fwidth(local);
        vec3 localAA = aa/max(vec3(.0001),dims);
        float bevel = band(edge,.039,aa)*min(1.,.096/aa);
        vec2 uv = p.xz+p.y*vec2(.31,1.);
        vec3 chips = texture2D(grit,uv*.023).rgb;
        vec3 stain = texture2D(grit,uv*.0038).rgb;
        vec3 sun = normalize(vec3(-shadowDirection.x,1.,-shadowDirection.y));
        vec3 ray = normalize(eye-p);
        vec3 halfRay = normalize(ray+sun);
        float radiance = max(0.,dot(face,sun));
        vec3 pigment = paint;
        vec3 glow = vec3(0.);
        float shade = 1.;
        float polish = .082;
        float wear = smoothstep(.63,.81,stain.x*.59+chips.x*.41+bevel*.12);
        vec3 v = local*dims;
        if(kind==0.) {
          float narrow = min(dims.x,min(dims.y,dims.z));
          float abrasion = bevel*smoothstep(.31,.79,chips.b);
          float girder = step(2.8,dims.x)*step(.18,dims.y)*abs(n.z);
          float wash = smoothstep(.46,.78,stain.g*.64+chips.r*.36);
          if(girder>0.) {
            float seam = band(mod(v.x+1.95,3.9)-1.95,.027,aa);
            float flange = band(abs(local.y)-.37,.054,aa/max(.04,dims.y));
            pigment *= 1.-girder*(.29*flange+.42*seam);
          }
          pigment = mix(pigment,vec3(.41,.342,.244),.28*abrasion*step(.18,narrow));
          pigment *= .86+.19*wash+.14*max(0.,face.y);
          polish = .043+.18*abrasion;
          wear *= .28+1.12*bevel+.32*wash;
        } else if(kind>=${quay.oak}. && kind<=${quay.pendant}.) {
          ${quayFinish}
        ${artwork.waterfront.channelFinish}
        } else if(kind==5. || kind==15.) {
          float wet = 1.-smoothstep(.031,.43,p.y+.096*stain.r);
          float butt = band(.5-abs(local.x),.012,localAA.x);
          float deckLine = band(p.y-1.56,.031,aa);
          float draft = 0.;
          if(dims.x>=1.01 && dims.x<=1.86)
            draft = band(fract(p.y*4.)-.5,.11,aa*4.)*band(v.x,.117,aa);
          float oxide = texture2D(grit,vec2(p.x+p.z*.35,p.y*.091)*.076).r;
          float drip = smoothstep(.59,.88,oxide)*smoothstep(.13,1.46,p.y);
          pigment *= 1.-.23*butt-.36*wet;
          pigment = mix(pigment,vec3(.77,.69,.53),max(deckLine,.86*draft)*abs(face.z));
          pigment = mix(pigment,vec3(.023,.094,.075),.48*wet);
          wear += (.77*drip+.19*butt)*(1.-abs(face.y));
          shade = .52+.48*smoothstep(.0,.49,p.y);
          polish = .09+.39*wet;
        } else if(kind==4.) {
          vec2 square = vec2(v.x+v.z,v.y)*vec2(1.36,1.08);
          vec2 pane = abs(fract(square)-.5);
          float window = (1.-smoothstep(.31,.47,max(pane.x,pane.y)))*(1.-abs(n.y));
          float lit = texture2D(grit,(floor(square)+floor(p.xz-v.xz)+.5)/256.).r;
          float roof = abs(n.y);
          float seam = band(fract(v.x*.65)-.5,.045,aa*.65);
          float skylight = band(abs(local.z)-.24,.052,.012)*roof;
          pigment *= 1.-.41*seam;
          pigment = mix(pigment,vec3(.053,.093,.113),skylight*.81);
          glow = amber*window*step(.12,local.y)*(.44+.63*lit);
        } else if(kind==17.) {
          float curb = min(delta.x,delta.z);
          float lamp = band(fract(.27*(v.x+v.z))-.5,.057,.04);
          pigment = mix(vec3(.035,.079,.064),paint,.34+chips.g*.63);
          glow = amber*band(curb,.33,aa)*(.12+1.36*lamp);
          shade = .37+.49*smoothstep(.31,1.74,curb);
        ${artwork.waterfront.gardenFinish}
        ${artwork.hotel.marinaFragment}
        ${artwork.waterfront.cityFragment}
        }
        vec3 rust = vec3(.172,.052,.019);
        pigment = mix(pigment,rust,min(.84,wear*.53));
        vec3 ambient = vec3(.172,.233,.328)*(.73+.27*face.y);
        vec3 key = vec3(1.67,1.13,.675)*radiance;
        vec3 c = pigment*(ambient+key*shade)*(.67+.35*stain.y+.25*chips.r);
        float spec = pow(max(0.,dot(face,halfRay)),24.);
        c += shade*vec3(1.,.74,.43)*(spec*polish+bevel*(.019+.198*radiance))*(.46+chips.g);
        c += glow;
        if(mode==1.) c = mix(c,vec3(.94,.80,.63)*(.25+radiance)*shade,.52);
        if(mode==2.) c = mix(c,vec3(.21,.29,.36)*(.43+radiance)*shade,.38)+bevel*vec3(.48,.24,.05);
        if(mode==3.) c = c*.24+vec3(.04,.83,1.25)*(.12+bevel+.058*sin(19.*p.z+clock*2.));
        if(max(paint.r,max(paint.g,paint.b))>1.1) {
          c=paint;
          if(paint.g<.2 && p.y>7.) {
            float pulse=smoothstep(.38,.995,sin(clock*2.73+step(0.,origin.x)*3.7));
            c*=.36+1.05*pulse;
          }
        }
        gl_FragColor=vec4(haze(c,p),1.);
        ${finish}
      }`,
  });
}
