import * as THREE from 'three';
import { imprint } from './scenery.js';

export const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

export const surface = {
  steel: 0, asphalt: 1, cargo: 2, glass: 3, shed: 4, hull: 5, pier: 6, horizon: 15,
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

export function portLight(kit, shadow, noise, ends, setback) {
  const inverse = new THREE.Matrix4();
  const eye = new THREE.Vector3();
  kit.prepareView(viewer=>{
    eye.copy(viewer);
    inverse.copy(kit.root.matrixWorld).invert();
  });
  return new THREE.ShaderMaterial({
    uniforms: {
      eye:{value:eye}, fromWorld:{value:inverse}, clock:kit.phase.time, ends:{value:ends},
      setback:{value:setback}, yard:{value:shadow}, grit:{value:noise}, asphalt:{value:kit.textures?.acquire('asphalt') ?? null},
      mode:{value:['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style)},
    },
    vertexShader: `
      attribute vec3 section;
      uniform mat4 fromWorld;
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      void main(){
        kind = section.x;
        local = position;
        n = normal;
        vec3 pos = position;
        if(kind==5. || kind==15.) {
          pos.z *= mix(section.y,section.z,position.x+.5);
          n.x -= n.z*position.z*(section.z-section.y)*length(instanceMatrix[2].xyz)/length(instanceMatrix[0].xyz);
        }
        mat4 part = fromWorld*modelMatrix*instanceMatrix;
        dims = vec3(length(part[0].xyz),length(part[1].xyz),length(part[2].xyz));
        face = normalize(mat3(part)*(n/max(dims,vec3(.00001))));
        paint = instanceColor;
        p = (part*vec4(pos,1.)).xyz;
        gl_Position = projectionMatrix*(modelViewMatrix*(instanceMatrix*vec4(pos,1.)));
      }`,
    fragmentShader: `
      uniform sampler2D grit, asphalt;
      uniform vec3 eye;
      uniform float clock, mode, ends[9];
      varying vec3 paint, p, face, local, dims, n;
      flat varying float kind;
      ${sunlight}
      float band(float v,float halfWidth,float aa){
        float width = max(.0001,aa);
        return 1.-smoothstep(halfWidth-width,halfWidth+width,abs(v));
      }
      void main(){
        if(kind==15.) {
          float rim = smoothstep(.39,.5,local.y);
          vec3 steel = paint*(.14+.28*max(0.,face.y))+.021+rim*vec3(.057,.031,.012);
          vec2 st=abs(n.y)>.6?local.xz:vec2(local.x+local.z,local.y);
          float sky=step(.6,n.y);
          if(dims.z>3. && dims.y>.55 && dims.x>1.2) {
            if(dims.x>5. || abs(1.-abs(face.x))<.05 && dims.y<1.8) {
              float detail=fract(11.*st.x+.5);
              steel+=.018*smoothstep(.08,.23,detail)+step(.91,detail)*.044;
              steel+=sky*(.018+.048*step(.19,fract(st.y*7.)));
            } else if (dims.y>1.33) {
              vec2 cell=fract((st+.5)*mix(vec2(4.,3.),vec2(4.,7.),sky));
              float seams=smoothstep(.33,.485,max(abs(cell.x-.5),abs(cell.y-.5)));
              steel*=.88+.48*fract(floor(4.*st.x)*.57+floor(st.y*4.)*.69);
              steel+=vec3(.031,.021,.013)*sin(142.*st.x)+vec3(.082,.058,.03)*seams;
              if(paint.r>.3 && abs(face.y)<.4) {
                float windows=step(.68,fract(4.*st.y))*step(.24,fract(st.x*8.+.61));
                steel=mix(steel,vec3(.017,.034,.043),windows);
              }
            } else if(n.y<.1 && paint.r<.04 && dims.x<4.) {
              steel+=vec3(1.4,.61,.19)*step(.24,fract(st.x*11.+.16))*(1.-smoothstep(.18,.46,abs(st.y)));
            }
          }
          vec3 distanceColor = haze(steel,p.xz);
          float mist = .11+.31*smoothstep(58.,192.,length(p.xz));
          vec3 distant = mix(steel,distanceColor,mist);
          if(paint.r>1.1) distant = paint;
          if(mode==3.) distant = distant*.59+vec3(.01,.12,.17);
          gl_FragColor = vec4(distant,1.);
          ${finish}
          return;
        }
        vec3 delta = (.5-abs(local))*dims+abs(n)*100.;
        float edge = min(delta.x,min(delta.y,delta.z));
        float aa = max(.002,length(fwidth(p))*.37);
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
        } else if(kind==1. || (kind>=6. && kind<15.)) {
          vec3 pavement = texture2D(asphalt,uv*.094).rgb;
          float patches = stain.b*.6+chips.g*.4;
          pigment = (pavement*.69+vec3(.006,.011,.018))*(.37+patches);
          polish = .21*smoothstep(.46,.81,patches);
          if(kind==1.) {
            vec2 site = terminal(p.xz);
            vec2 mark = vec2(abs(site.x)-39.68,site.y+29.9);
            float road = min(abs(mark.x),abs(mark.y));
            float along = abs(mark.x)<abs(mark.y)?site.y:site.x;
            float stripe = band(road,.074,aa)*step(.5,fract(along*.28));
            stripe += band(road-2.,.08,aa);
            float apron = band(road-1.63,.27,aa)*step(.5,fract(along*.95+road));
            pigment *= 1.-.32*band(road-1.,.24,aa);
            pigment += (stripe*vec3(.42,.38,.27)+apron*vec3(.62,.32,.048))*(1.-wear);
            shade = 1.-.86*shadeAt(site);
          } else {
            float across = abs(v.z);
            float joint = abs(mod(p.x+1.,4.)-2.);
            float rail = band(across-.91,.06,aa);
            float drain = band(across-1.155,.112,aa);
            float grooves = step(.53,fract(p.x*3.));
            float measure = abs(mod(p.x+16.,2.)-1.);
            float rule = band(measure,.022,aa)*band(p.x-5.,20.05,aa)*band(across,1.225,aa);
            pigment = mix(pigment,vec3(.018,.027,.044),rule);
            pigment += vec3(.14,.11,.08)*band(measure-.045,.015,aa)*rule;
            pigment *= 1.-.64*max(band(joint,.058,aa),drain*(.52+.48*grooves));
            pigment = mix(pigment,vec3(.174,.14,.108),rail*.54);
            float lane = band(across-1.386,.084,aa);
            float hatch = step(.48,fract(v.z*.66+p.x*.82))*band(abs(p.x)-34.96,.98,aa);
            float socket = band(joint,.16,aa)*band(across-.71,.105,aa);
            pigment += mix(vec3(.78,.37,.052),vec3(.84,.71,.49),step(14.,-p.x))
              *max(max(lane,hatch),socket)*(.49+.5*chips.z)*(1.-wear);
            float end = ends[int(kind-6.+.5)];
            vec2 toward = vec2(p.x,v.z)-clamp((v.z+.95)/shadowDirection.y,0.,1.46)*shadowDirection;
            float shadow = max(max(-15.-toward.x,toward.x-end),abs(toward.y)-.95);
            float activeRow = step(-14.99999,end);
            shade = mix(1.,.12+.88*smoothstep(-.05,.29,shadow),activeRow);
            float lamp = length(vec2(mod(p.x+2.5,5.)-2.5,across-1.34));
            glow = amber*.34*max(0.,1.-lamp*1.12)*(1.-wear);
          }
        } else if(kind==2.) {
          float rib = fract(local.x*11.+.5);
          float resolve = 1.-smoothstep(.34,1.16,fwidth(local.x)*11.);
          float corrugation = smoothstep(.08,.22,rib)-smoothstep(.48,.64,rib);
          float flank = step(.07,edge)*step(abs(n.x),.5);
          pigment *= .83+flank*resolve*(.41-.85*corrugation);
          pigment *= .67+.33*smoothstep(.025,.16,edge);
          float doors = step(.45,abs(n.x));
          float endGrain = abs(local.z);
          float lock = doors*max(band(endGrain-.34,.019,localAA.z),band(endGrain-.104,.018,localAA.z));
          float hinge = band(endGrain-.467,.043,localAA.z)*band(abs(local.y)-.31,.036,localAA.y);
          float split = band(v.z,.029,aa)*doors;
          vec2 plate = abs(local.xy-vec2(.27,.19));
          float stencil = band(plate.x,.123,fwidth(local.x))*band(plate.y,.082,fwidth(local.y))*abs(n.z);
          float serial = band(plate.y,.013,fwidth(local.y))+.6*band(plate.y-.047,.008,fwidth(local.y));
          float tab = band(local.x+.34,.066,fwidth(local.x))*band(local.z+.27,.086,fwidth(local.z))*abs(n.y);
          float corner = band(abs(local.x)-.478,.025,fwidth(local.x))*band(endGrain-.448,.064,fwidth(local.z))*abs(n.y);
          float rustDrip = smoothstep(.67,.87,texture2D(grit,vec2(v.x+v.z,.092*v.y)*.089+floor(p.y-v.y)*.07).r);
          pigment *= 1.-.79*split;
          pigment = mix(pigment,vec3(.64,.58,.46),.82*max(lock,hinge*doors));
          pigment = mix(pigment,vec3(.84,.76,.58),.86*max(tab,stencil*(1.-.55*serial)));
          pigment = mix(pigment,vec3(.16,.124,.081),corner);
          float faded = max(0.,face.y)*smoothstep(.34,.83,stain.r);
          pigment = mix(pigment,vec3(.58,.51,.39),.093*faded);
          wear += (.27*rustDrip+.17*chips.r)*(1.-abs(face.y))*(1.-smoothstep(.04,.41,edge));
          shade = .44+.56*smoothstep(-.53,-.22,local.y);
          polish = .102+.24*lock;
        } else if(kind==3. || kind==4.) {
          vec2 square = vec2(v.x+v.z,v.y)*vec2(1.36,1.08);
          vec2 pane = abs(fract(square)-.5);
          float window = (1.-smoothstep(.31,.47,max(pane.x,pane.y)))*(1.-abs(n.y));
          float lit = texture2D(grit,(floor(square)+floor(p.xz-v.xz)+.5)/256.).r;
          if(kind==3.) {
            pigment = mix(pigment,vec3(.041,.102,.15)*(.52+stain.r),window);
            glow = amber*window*smoothstep(.82,.97,lit)*1.32;
            polish = .57;
          } else {
            float roof = abs(n.y);
            float seam = band(fract(v.x*.65)-.5,.045,aa*.65);
            float skylight = band(abs(local.z)-.24,.052,.012)*roof;
            pigment *= 1.-.41*seam;
            pigment = mix(pigment,vec3(.053,.093,.113),skylight*.81);
            glow = amber*window*step(.12,local.y)*(.44+.63*lit);
          }
        } else if(kind==5.) {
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
        if(max(paint.r,max(paint.g,paint.b))>1.1) c=paint;
        gl_FragColor = vec4(haze(c,p.xz),1.);
        ${finish}
      }`,
  });
}
