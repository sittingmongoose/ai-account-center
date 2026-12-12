import * as THREE from 'three';
import { nightSky } from './firmament.js';
import { interiors } from './tower-interiors.js';
import { part } from './tower-structure.js';

const vertexShader = `
  attribute float part;
  varying vec3 local, surface, eye;
  varying vec2 panel;
  flat varying float piece;
  void main() {
    local = position;
    surface = normal;
    panel = uv;
    piece = part;
    vec4 world = modelMatrix * vec4(position,1.);
    eye = (cameraPosition-world.xyz) * mat3(modelMatrix);
    gl_Position = projectionMatrix * viewMatrix * world;
  }
`;

const fragmentShader = `
  uniform float baseY, roofY, levelY, limitY, storey, reveal, time, seed, chosen, finish, over;
  varying vec3 local, surface, eye;
  varying vec2 panel;
  flat varying float piece;

  uniform float design;
  ${nightSky}
  ${Object.entries(part).map(([name,value]) => `const float ${name.toUpperCase()} = ${value}.;`).join('\n')}

  vec3 hash(vec2 p) {
    vec3 h = fract(vec3(p.xyx)*vec3(.1031,.11369,.13787)+seed);
    h += dot(h,h.yzx+19.19);
    return fract((h.xxy+h.yzz)*h.zyx);
  }

  float strip(float x,float halfWidth,float pixel) {
    float width = max(halfWidth,pixel);
    return (halfWidth/width)*(1.-smoothstep(width-pixel,width+pixel,abs(x)));
  }

  ${interiors}

  void main() {
    vec3 v = normalize(eye);
    vec3 n = normalize(surface);
    float y = local.y;
    float pitch = (y-baseY)/storey;
    float cutoff = mix(baseY,levelY,reveal);
    float known = step(0.,levelY);
    float excess = step(limitY,y)*over;
    float lit = known*step(baseY,y)*(1.-step(cutoff,y));
    float dy = max(.001,fwidth(y)*.53);
    float facing = clamp(dot(n,v),0.,1.);
    float fresnel = pow(1.-facing,3.);
    float sky = max(0.,dot(n,vec3(-.61,.68,.4)));
    vec3 r = reflect(-v,n);
    float turning = sin(12.*r.x+7.*r.z+2.*r.y);
    float glint = pow(abs(turning),14.);
    vec3 steel = vec3(.41,.63,.91);
    vec3 gold = vec3(1.,.55,.229);
    vec3 tint = design==1. ? vec3(.66,.77,.95) : design==2. ? vec3(.26,.65,.79) : steel;
    vec3 metal = steel*(.035+.113*sky+.162*fresnel+.072*glint);
    vec3 color = metal;
    bool lobby = piece==LOBBY;
    vec2 grid = vec2(panel.x/3.,pitch*(lobby ? .5 : 1.));
    vec2 aa = max(.53*fwidth(grid),vec2(.0001));
    if (piece==DOOR) {
      float mullion = strip(abs(fract(panel.x*4.+.5)-.5),.044,aa.x*12.);
      float bars = max(mullion,strip(panel.y-.805,.018,aa.y));
      color = tint*(.05+.22*fresnel)+gold*lit*(.13+.48*panel.y);
      color = mix(color,metal*.34+gold*lit*.019,bars*.96);
    } else if (piece==GLASS || lobby) {
      vec3 along = normalize(vec3(n.z,0.,-n.x));
      vec2 ray = -vec2(dot(v,along)*.92,dot(v,cross(n,along))*(lobby ? .67 : 1.17))/max(.09,facing);
      vec3 pane = hash(vec2(floor(panel.x),floor(grid.y)));
      float joint = abs(fract(panel.x+.5)-.5);
      float seam = abs(fract(grid.x+.5)-.5);
      float frame = strip(joint,.031,aa.x*3.);
      float post = strip(seam,design==1. ? .028 : .012,aa.x);
      float sill = strip(abs(fract(grid.y+.5)-.5),lobby ? .022 : design==2. ? .039 : .066,aa.y);
      float bars = max(sill,max(frame,post));
      vec3 view = normalize(r+along*(pane.x-.5)*.026+vec3(0.,(pane.y-.5)*.018,0.));
      vec3 reflected = farCity(view,time);
      color = tint*(.013+.014*pane.z+.059*sky+.029*glint+.13*fresnel);
      color += reflected*(.62+.83*fresnel)*(.74+.53*pane.x);
      color *= .76+.24*hash(vec2(floor(panel.x),6.)).x;
      if (lit>.5) {
        vec3 inside = roomLight(grid,ray,aa,lobby);
        inside *= mix(vec3(1.),vec3(1.36,.22,.21),excess);
        color += inside*(1.-.83*fresnel)*(.72+.29*facing)*1.48;
        color += gold*.033;
      }
      color = mix(color,metal*.34+gold*lit*.019,bars*.96);
      color += steel*.12*strip(joint-.054,.009,aa.x*3.)*(1.-bars);
      if (finish>1.5 && finish<2.5) color += (.1+.11*lit)*steel*post;
      if (finish>2.5) color += vec3(.048,.39,.65)*bars*.64;
    } else if (piece==BASALT || piece==RAIL) {
      color = metal*(piece==RAIL ? .62 : .29)+lit*gold*.044;
      if (piece==RAIL) color += steel*.12*strip(panel.y-.95,.049,max(.001,fwidth(panel.y)*.5));
    } else if (piece==COPING) {
      color += steel*(.066+.087*sky)+gold*lit*.168;
    } else if (piece==PIER || piece==BRONZE) {
      vec3 alloy = piece==PIER ? vec3(.66,.77,.91) : vec3(.68,.439,.247);
      float groove = strip(abs(panel.x-.5)-.36,.043,max(.001,aa.x*3.));
      color = alloy*(.083+.27*sky+.203*fresnel+.19*glint+.092*chosen);
      color += lit*gold*(.07+.18*glint);
      color *= 1.-.62*groove;
    } else if (piece==LOUVER) {
      color *= .48+.56*step(.61,fract(y/storey*19.));
    } else if (piece==FAN) {
      vec2 p = panel-.5;
      float fan = length(p);
      color *= fan>.44 ? 1.3 : .16+.54*step(.54,fract(fan*15.));
    } else if (piece==BEACON) {
      color = vec3(3.4,.024,.007)*(.72+.28*sin(time*2.4+seed));
    } else if (piece==LEAVES) {
      float leaf = hash(floor(local.xz*19.)+floor(y*12.)).x;
      color = vec3(.078,.185,.087)*(.12+.86*sky+.34*leaf);
      color += vec3(.118,.147,.027)*lit*(.2+.8*leaf);
    } else if (piece==SOFFIT) {
      color = metal*.23+gold*lit*.136;
    } else if (piece==LANTERN) {
      color = gold*(.04+2.4*lit);
    }

    if (y>roofY && (piece==PIER || piece==BRONZE || piece==COPING)) {
      color += tint*(.17+.36*glint+.22*sky);
    }
    if (finish>.5 && finish<1.5) color = mix(color,vec3(1.,.86,.68)*dot(color,vec3(.3,.6,.1)),.62)+.036;
    if (finish>2.5) color = mix(color,steel*color.r,.46)+vec3(.0,.041,.068)*fresnel;
    if (y<roofY+storey*.08) {
      float line = strip(y-cutoff,.046*storey,dy);
      float halo = exp(-abs(y-cutoff)*11./storey);
      color += over*vec3(2.4,.28,.04)*strip(y-limitY,.029*storey,dy)*reveal;
      color += mix(vec3(.96,.98,1.),vec3(1.,.108,.032),over)*known*reveal
        *((4.1+chosen*1.85)*line+.46*halo);
    }
    gl_FragColor = vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function towerGlass(kit,item,index,reading,storey) {
  const {baseY,roofY,levelY,limitY,value} = reading;
  const chosen = {value:Number(kit.selected===item.id)};
  kit.onSelection?.(id=>{ chosen.value = Number(id === item.id); });
  return new THREE.ShaderMaterial({
    vertexShader, fragmentShader,
    uniforms: {
      panorama: {value:kit.textures?.acquire('metropolitan') ?? null}, outlook: {value:.344}, design: {value:index%4},
      baseY: {value:baseY}, roofY: {value:roofY}, limitY: {value:limitY}, levelY: {value:levelY ?? -1},
      over: {value:Number(value>100)}, storey: {value:storey}, seed: {value:index*.731+.28},
      time: kit.phase.time, reveal: {value:1}, chosen,
      finish: {value:['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style)},
    },
  });
}
