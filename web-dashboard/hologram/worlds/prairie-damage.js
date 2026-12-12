import * as THREE from 'three';
import { scenery } from './scenery.js';
import { barn, farmhouse } from './farm-buildings.js';
import { farmGrove } from './farm-grove.js';
import { farmMesh } from './farm-mesh.js';
import { prairieWind } from './farm-wind.js';
import { tractor } from './farm-tractor.js';

const vertexShader = prairieWind+`
  attribute vec4 motion;
  attribute vec4 surface;
  attribute vec3 tint;
  attribute float finish;
  varying vec3 albedo;
  varying vec4 finishDetail;
  varying vec3 point, rest, viewRay;
  varying float materialId;
  mat2 rotateBy(float a) {
    float c = cos(a), s = sin(a);
    return mat2(c,s,-s,c);
  }
  void main() {
    vec3 p = position;
    float t = seconds;
    if (motion.w < 0.) {
      float h = max(0.,p.y);
      bool tree = motion.w>-.04;
      vec2 root = tree ? motion.xz : p.xz;
      vec3 wind = windAt(root,t-(tree ? .24 : .042));
      float flex = -motion.w*h*h;
      float sway = flex*(.133+1.17*wind.z);
      vec2 offset = wind.xy*sway;
      if (tree) {
        float arm = length(p.xz-root);
        float tip = smoothstep(.34,3.1,arm)*smoothstep(2.,5.,h);
        float phase = dot(p.xz-root,vec2(1.4,.91))-.71*h;
        float spring = sin(t*4.73+phase)+.44*sin(t*7.93+phase*1.53);
        vec3 branch = windAt(p.xz,t-.077);
        offset += tip*(branch.xy*(.56*branch.z+.168*spring)
          +vec2(-wind.y,wind.x)*.162*sin(t*3.5+phase));
        p.y += tip*(.123*spring-.242*branch.z);
        if (finish==3. && surface.z>0.) {
          float flutter = 10.6*t+surface.z*36.+phase;
          float flexion = surface.y*(.06+.129*branch.z);
          p.y += flexion*(sin(flutter)+surface.x*.47*cos(1.42*flutter));
          offset += branch.xy*flexion*(1.+.59*sin(.79*flutter));
        }
      } else if (motion.w<-.1) {
        offset += wind.xy*h*.26*wind.z;
      }
      p.xz += offset;
      p.y -= .43*dot(offset,offset)/max(.3,h);
    } else if (motion.w > 0.) {
      vec3 local = p-motion.xyz;
      float age = max(0.,t-motion.w);
      float radius, angle;
      vec3 center;
      if (motion.y < 0.) {
        float life = fract(t*.086+motion.w);
        vec3 squall = windAt(motion.xz+vec2(-1.,-2.)*motion.y,t);
        radius = 5.+squall.z*1.8+(-motion.y)*(1.-life*.52)+life*life*14.;
        angle = motion.w*71.+life*9.;
        center = vec3(24.+4.*sin(life*4.),.5+life*life*48.,-32.);
        center.xz += radius*vec2(cos(angle),sin(angle))+squall.xy*squall.z*2.;
        center.y += .63*life*sin(3.*angle);
        local *= smoothstep(.0,.08,life)*(1.-smoothstep(.69,1.,life));
        age = 12.*life;
      } else {
        vec3 storm = windAt(motion.xz,t);
        float flap = (.034+.233*storm.z)*smoothstep(motion.w-2.,motion.w,t)
          *(.59+.41*sin(13.*t+motion.w))*(1.-smoothstep(0.,.39,age));
        float side = sign(motion.x-31.);
        float slope = abs(motion.x-31.)>2.28 ? 1.32 : .39;
        vec2 hinge = vec2(-side*.285,slope*.285-.0185);
        local.xy = rotateBy(side*flap)*(local.xy-hinge)+hinge;
        float lift = smoothstep(.0,2.6,age);
        radius = 9.+sin(motion.w)*2.;
        angle = 1.35+age*1.18;
        center = mix(motion.xyz,vec3(24.+radius*cos(angle),13.,-32.+radius*sin(angle)),lift);
        center.xz += storm.xy*(1.-lift)*age*(2.+4.*storm.z);
        center.y += age*(2.3+.78*sin(motion.w))+.52*sin(age*5.);
        local *= 1.-smoothstep(6.,10.,age);
      }
      local.xy = rotateBy(age*4.7)*local.xy;
      local.yz = rotateBy(age*(6.+sin(motion.w)*3.))*local.yz;
      p = center+local;
    }
    finishDetail = surface;
    point = p;
    rest = position;
    materialId = finish;
    viewRay = -(modelViewMatrix*vec4(p,1.)).xyz * mat3(modelViewMatrix);
    albedo = tint;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const fragmentShader = `
  varying vec3 albedo;
  varying vec4 finishDetail;
  varying vec3 point, rest, viewRay;
  varying float materialId;
  float hash(vec2 p) {
    vec3 v = fract(p.xyx*.1031);
    v += dot(v,v.yzx+33.33);
    return fract((v.x+v.y)*v.z);
  }
  float weather(vec2 p) {
    vec2 cell = floor(p), f = fract(p);
    f *= f*(3.-2.*f);
    return mix(mix(hash(cell),hash(cell+vec2(1,0)),f.x),
      mix(hash(cell+vec2(0,1)),hash(cell+1.),f.x),f.y);
  }
  void main() {
    vec3 n = normalize(cross(dFdx(point),dFdy(point)));
    vec3 eye = normalize(viewRay);
    vec3 sun = normalize(vec3(-.83,.54,-.36));
    float key = max(0.,dot(n,sun));
    vec3 sky = vec3(.41,.485,.603)*(.98+.47*n.y);
    vec3 light = sky+vec3(2.63,1.63,.74)*key+vec3(.147,.077,.026)*(1.-n.y);
    vec3 color = albedo*light;
    vec2 uv = vec2(rest.x+.739*rest.z,rest.y+.46*rest.z);
    float detail = 1.-smoothstep(.016,.138,length(fwidth(rest)));
    float fresnel = pow(1.-clamp(dot(n,eye),0.,1.),3.);
    if (materialId < .5) {
      vec3 axis = finishDetail.xyz;
      vec2 board = vec2(dot(rest,cross(axis,n)),dot(rest,axis));
      float wear = weather(board*vec2(7.3,1.618));
      float knot = weather(board*vec2(13.8,3.21));
      float grain = board.x*98.+5.4*wear+1.8*knot;
      float fiber = sin(grain)+.59*sin(2.47*grain+knot);
      float flake = smoothstep(.626,.886,wear+detail*(.077*fiber+.17*knot));
      color = mix(color,vec3(.39,.207,.079)*light,.43*flake);
      color *= .71+.37*wear+.21*knot+.146*detail*fiber;
      color += vec3(.113,.077,.035)*fresnel;
    } else if (materialId < 1.5) {
      float stain = weather(uv*6.2)+.177*detail*hash(floor(uv*47.));
      float rust = smoothstep(.613,.946,stain);
      float glint = max(0.,dot(n,normalize(eye+sun)));
      if (finishDetail.w>.5 && finishDetail.w<1.5) {
        float mud = (1.-smoothstep(.09,.74,point.y))*smoothstep(.259,.755,stain);
        color = mix(color,vec3(.256,.124,.047)*light,mud*.79);
        color += vec3(.064,.059,.046)*(fresnel+.45*pow(glint,5.));
      } else {
        color = mix(color,vec3(.317,.084,.021)*light,rust*.58);
        color += vec3(2.15,1.38,.69)*pow(glint,27.)*(1.-rust);
        if (finishDetail.w>1.5) {
          bool barn = rest.x<34.5;
          vec2 tile = barn ? vec2((rest.z+12.895)/.58,abs(rest.x-31.)/.57)
            : vec2((rest.x-34.644)/.541,abs(rest.z+10.71)/.437);
          vec2 seam = fract(tile);
          float rib = min(seam.x,1.-seam.x);
          float nail = length(vec2(rib-.14,seam.y-.814));
          float deposit = weather(tile*vec2(6.,1.4));
          color *= .68+.39*deposit+.21*seam.y-.31*(1.-smoothstep(.012,.12,rib));
          color += vec3(.28,.217,.147)*detail*(1.-smoothstep(.029,.073,nail));
          color += vec3(.077,.107,.16)*fresnel;
        } else {
          vec3 skyTint = mix(vec3(.39,.149,.035),vec3(.36,.546,.74),smoothstep(-.12,.44,reflect(-eye,n).y));
          color += skyTint*(.085+.46*fresnel)*(1.-rust);
        }
      }
    } else if (materialId < 2.5) {
      vec3 ray = reflect(-eye,n);
      float streak = smoothstep(.77,.882,fract(uv.x*.73+uv.y*.416+ray.x*.491));
      float window = smoothstep(-.17,.62,ray.y+weather(uv*2.31)*.42);
      color = albedo*(.42+.59*window)+vec3(.24,.341,.48)*(streak*.66+fresnel);
      if (abs(rest.x-37.35)<.385 && rest.z> -8.4 && rest.z< -8.) {
        color += vec3(1.74,.611,.123)*(.55+.38*weather(rest.xy*4.));
      }
    } else if (materialId < 3.5) {
      if (finishDetail.z>0.) {
        float u = finishDetail.x, v = finishDetail.y;
        float side = step(0.,u);
        float count = 3.+floor(finishDetail.z*2.);
        float arc = v*(count+.62)-abs(u)*.73+.19*side;
        float midrib = abs(fract(arc)-.5);
        float size = .93-.35*v+.115*sin(finishDetail.z*12.+floor(arc)*4.);
        float along = abs(u)/size;
        float edge = .412*sqrt(max(0.,4.*along*(1.-along)));
        float aa = min(.31,fwidth(arc)*.42);
        float bud = max(0.,1.-abs(v-.863)*7.31);
        if (abs(u)>.036+.217*bud && (arc<0. || arc>=count || midrib>edge+aa*.29 || along>1.)) discard;
        color *= .67+.4*v+.27*side+.28*(1.-smoothstep(.012,.117+aa,midrib));
        color += vec3(.063,.049,.005)*smoothstep(.68,1.,along);
      }
      float rim = max(0.,-dot(n,sun));
      color *= .57+.62*smoothstep(3.,11.,point.y);
      color += albedo*vec3(.91,.644,.143)*rim;
    } else if (materialId < 4.5) {
      color = albedo*(.62+.42*weather(rest.xz*5.6));
    } else {
      float panel = weather(rest.xy*vec2(19.,1.7));
      float glow = exp(-.63*length(rest.xy-vec2(31.19,1.69)));
      color = rest.x>34. ? vec3(5.1,2.32,.66) : vec3(2.61,.716,.103)*glow*(.51+.49*panel);
    }
    if (materialId<2.5 && rest.z< -6. && rest.y<3.22) {
      vec3 porch = vec3(37.35,2.321,-7.725)-rest;
      vec3 entry = vec3(31.15,1.52,-7.6)-rest;
      float lamp = max(0.,dot(n,normalize(porch)))/(1.+4.7*dot(porch,porch));
      float door = max(.0,dot(n,normalize(entry)))/(1.+2.8*dot(entry,entry));
      color += vec3(3.3,1.24,.314)*(lamp+.54*door)*(.116+albedo);
    }
    color *= .45+.55*smoothstep(0.,1.16,point.y);
    gl_FragColor = vec4(color+vec3(.009,.011,.014),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function damageGeometry(random) {
  const farm = farmMesh(random);
  barn(farm);
  farmhouse(farm);
  farmGrove(farm);
  tractor(farm);
  for (let i=0; i<113; i++) {
    const size = .1+random()**3*.86;
    farm.box(24,-1-random()*6,-32,size,.046,size*.51,random()<.6 ? 0x785032 : 0x483328,0,.01+random());
  }
  return farm.geometry();
}

export function prairieDamage(add,random,seconds) {
  const geometry = scenery('farm',() => damageGeometry(random));
  return add('Wind damage',geometry,new THREE.ShaderMaterial({
    vertexShader, fragmentShader, side: THREE.DoubleSide, uniforms: { seconds },
  }),0);
}
