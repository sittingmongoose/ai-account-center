import * as THREE from 'three';
import { artwork } from './artwork.js';
import { imprint } from './scenery.js';
import { outbound, passage } from './port-current.js';

export const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

export const surface = {
  steel: 0, asphalt: 1, cargo: 2, glass: 3, shed: 4, hull: 5, pier: 6, horizon: 15, hotel: 16, bank: 17,
  guard:57, house:60, bridge:61, funnel:62, roof:63, tender:64, stack:65, radar:66,
};

const castX = .76, castZ = .68;
const shadowSize = 512, texels = 4;

export const sunlight = `
  const vec2 shadowDirection = vec2(${castX},${castZ});
  uniform sampler2D yard;
  uniform vec2 setback;
  vec2 terminal(vec2 p) {
    p.y += setback.y;
    if(p.y>-27.) p.x -= sign(p.x)*setback.x;
    return p;
  }
  float shadeAt(vec2 site) {
    vec2 uv = (site*${texels}.+${shadowSize/2}.5)/${shadowSize}.;
    return texture2D(yard,uv).r*(1.-smoothstep(59.,64.,max(abs(site.x),abs(site.y))));
  }
  const vec3 amber = vec3(1.,.53,.205);
  vec3 haze(vec3 rgb,vec2 p) {
    float distanceFog = smoothstep(42.,107.,length(p));
    float dawn = clamp(.44-p.x*.007,0.,1.);
    return mix(rgb,mix(vec3(.122,.192,.26),vec3(.69,.415,.235),dawn),distanceFog);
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
  kit.release(()=>texture.dispose());
  const transform = new THREE.Matrix4();
  const corners = Array.from({length:8},()=>new THREE.Vector3());
  function project(mesh, transforms, end=transforms.length) {
    mesh.updateMatrix();
    if(ready) return;
    for(let j=0;j<end;j+=16) {
      transform.fromArray(transforms,j).premultiply(mesh.matrix);
      if(transform.elements[13]<.62) continue;
      let top = size, bottom = 0;
      for(let i=0;i<8;i++) {
        const p = corners[i].set((i&1)-.5,((i>>1)&1)-.5,(i>>2)-.5).applyMatrix4(transform);
        p.x = (p.x+castX*(p.y-.56))*texels+size/2;
        p.z = (p.z+castZ*(p.y-.56))*texels+size/2;
        top = Math.min(top,p.z);
        bottom = Math.max(bottom,p.z);
      }
      for(let y=Math.max(0,Math.ceil(top));y<=Math.min(size-1,bottom);y++) {
        let left = size, right = 0;
        for(let i=0;i<8;i++) {
          const a = corners[i];
          for(let bit=1;bit<=4;bit*=2) {
            if(i&bit) continue;
            const b = corners[i|bit];
            if((a.z>y)===(b.z>y)) continue;
            const x = a.x+(b.x-a.x)*(y-a.z)/(b.z-a.z);
            left = Math.min(left,x);
            right = Math.max(right,x);
          }
        }
        if(right>left) pixels.fill(255,y*size+Math.max(0,Math.ceil(left)),y*size+Math.min(size,Math.floor(right)+1));
      }
    }
  }
  return {texture,project};
}

export function portLight(kit, shadow, noise, ends, setback, hoists) {
  const inverse = new THREE.Matrix4();
  const eye = new THREE.Vector3();
  const transfer = new THREE.Vector2();
  kit.prepareView(viewer=>{
    eye.copy(viewer);
    const t=kit.phase.time.value;
    transfer.set(19.8*THREE.MathUtils.smoothstep(Math.sin(t*.51),-.88,.88)-9.9,19.8*THREE.MathUtils.smoothstep(Math.cos(t*.418+.69),-.86,.86)-9.9);
    inverse.copy(kit.root.matrixWorld).invert();
  });
  return new THREE.ShaderMaterial({
    uniforms: {
      transfer:{value:transfer}, portAxis:{value:new THREE.Vector4(0,-1,129,0)}, eye:{value:eye}, fromWorld:{value:inverse}, clock:kit.phase.time, ends:{value:ends},
      setback:{value:setback}, yard:{value:shadow}, grit:{value:noise}, hoists:{value:hoists}, asphalt:{value:kit.textures?.acquire('asphalt') ?? null},
      mode:{value:['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style)},
    },
    vertexShader: `
      attribute vec3 section;
      uniform mat4 fromWorld;
      uniform vec4 portAxis;
      uniform vec2 transfer;
      uniform float clock;
      ${passage}
      uniform vec3 eye;
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      flat varying vec3 origin;
      void main(){
        kind = section.x==15. && section.y<0.?-1.-section.y:section.x;
        mat4 placement = instanceMatrix;
        if(section.x==15.) {
          vec4 ship=placement[3].z<0. ? (placement[3].x<-10.?tanker:carrier) : vec4(${outbound});
          placement[3].xyz+=current(ship);
        }
        ${artwork.waterfront.channelMotion}
        mat4 part = fromWorld*modelMatrix*placement;
        origin = part[3].xyz;
        vec3 view = eye-origin;
        local = position;
        n = normal;
        if((normal.x!=0. && dot(cross(part[1].xyz,part[2].xyz),view)<0.) ||
           (normal.y!=0. && dot(cross(part[2].xyz,part[0].xyz),view)<0.)) {
          local.xy *= -1.;
          n.xy *= -1.;
        }
        if(section.z< -1.5 && normal.z!=0. && dot(cross(part[0].xyz,part[1].xyz),view)<0.) {
          local.xz *= -1.;
          n.xz *= -1.;
        }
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
        float rear=max(0.,dot(p.xz,portAxis.xy)-.365*portAxis.z);
        vec4 point=modelViewMatrix*(placement*vec4(pos,1.));
        point+=viewMatrix[2]*(rear*portAxis.w/fromWorld[1].y);
        gl_Position=projectionMatrix*point;
      }`,
    fragmentShader: `
      uniform sampler2D grit, asphalt;
      uniform vec2 transfer;
      uniform vec3 eye;
      uniform float clock, mode, ends[9];
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      flat varying vec3 origin;
      ${sunlight}
      ${hoistShadow}
      float band(float v,float halfWidth,float aa){
        float width = max(.0001,aa);
        return 1.-smoothstep(halfWidth-width,halfWidth+width,abs(v));
      }
      ${artwork.waterfront.gardens}
      void main(){
        vec3 delta = (.5-abs(local))*dims+abs(n)*100.;
        float edge = min(delta.x,min(delta.y,delta.z));
        float aa = max(.002,length(fwidth(p))*.37);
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
          float seam = band(mod(v.x+1.95,3.9)-1.95,.027,aa);
          float flange = band(abs(local.y)-.37,.054,aa/max(.04,dims.y));
          float girder = step(2.8,dims.x)*step(.18,dims.y)*abs(n.z);
          float wash = smoothstep(.46,.78,stain.g*.64+chips.r*.36);
          pigment *= 1.-girder*(.29*flange+.42*seam);
          pigment = mix(pigment,vec3(.41,.342,.244),.28*abrasion*step(.18,narrow));
          pigment *= .86+.19*wash+.14*max(0.,face.y);
          polish = .043+.18*abrasion;
          wear *= .28+1.12*bevel+.32*wash;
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
        ${artwork.hotel.marinaFragment}
        ${artwork.waterfront.gardenFinish}
        ${artwork.waterfront.cityFragment}
        ${artwork.waterfront.channelFinish}
        } else if(kind==5. || kind==15.) {
          float wet = 1.-smoothstep(.031,.43,p.y+.096*stain.r);
          float butt = band(.5-abs(local.x),.012,localAA.x);
          float deckLine = band(p.y-1.56,.031,aa);
          float draft = band(fract(p.y*4.)-.5,.11,aa*4.)*band(v.x,.117,aa)*step(1.01,dims.x)*step(dims.x,1.86);
          float oxide = texture2D(grit,vec2(p.x+p.z*.35,p.y*.091)*.076).r;
          float drip = smoothstep(.59,.88,oxide)*smoothstep(.13,1.46,p.y);
          pigment *= 1.-.23*butt-.36*wet;
          pigment = mix(pigment,vec3(.77,.69,.53),max(deckLine,.86*draft)*abs(face.z));
          pigment = mix(pigment,vec3(.023,.094,.075),.48*wet);
          wear += (.77*drip+.19*butt)*(1.-abs(face.y));
          shade = .52+.48*smoothstep(.0,.49,p.y);
          polish = .09+.39*wet;
        }
        if(kind==1.) shade*=hoistShade(p.xz,p.y);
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
        float distanceFog=smoothstep(47.,170.,length(p.xz));
        float mist=distanceFog*(.32+.16*exp(-max(0.,p.y)*.17));
        gl_FragColor=vec4(mix(c,haze(c,p.xz),mist),1.);
        ${finish}
      }`,
  });
}
