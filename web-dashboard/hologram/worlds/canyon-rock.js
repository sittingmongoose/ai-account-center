import * as THREE from 'three';
import { shadows, shadowShader } from './canyon-rock-shadow.js';
import { strata } from './canyon-rock-forms.js';

const vertexShader = `
  attribute vec4 stone;
  attribute vec3 tint;
  attribute float occlusion;
  varying vec3 p, n, eye, pigment;
  varying vec4 bed;
  varying float ao;
  void main() {
    p = position;
    n = normal;
    eye = -(vec4((modelViewMatrix * vec4(p,1.)).xyz,0.) * modelViewMatrix).xyz;
    pigment = tint;
    bed = stone;
    ao = occlusion;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.);
  }
`;

export const grainSampling = `
  float noiseAt(vec2 q) {
    return texture2D(grain,q/256.).r;
  }
  float grainGrad(vec2 uv,vec2 dx,vec2 dy,bool needed) {
    return needed ? textureGrad(grain,uv,dx,dy).r : 0.;
  }
  float grainWhen(vec2 q,bool needed) {
    vec2 uv = q/256.;
    return grainGrad(uv,dFdx(uv),dFdy(uv),needed);
  }
`;

export const weathering = `
  uniform sampler2D grain;
  const vec3 sun = normalize(vec3(-.86,.46,-.55));
  ${grainSampling}
  float faceNoise(vec3 p, float blend) {
    vec3 uv = p/256.;
    vec3 dx = dFdx(uv), dy = dFdy(uv);
    float front = grainGrad(uv.xy,dx.xy,dy.xy,blend<1.);
    float side = grainGrad(uv.zy,dx.zy,dy.zy,blend>0.);
    return mix(front,side,blend);
  }
  float splitRock(float field) {
    float aa = max(.005,fwidth(field)*.52);
    return (1.-smoothstep(.008,.026+aa,abs(field)))*(.033/(.033+aa));
  }
  float patina(vec3 p, vec3 N, out float wash, out float seam) {
    float blend = smoothstep(.24,.76,abs(N.x));
    float capWeight = smoothstep(.48,.91,abs(N.y));
    wash = faceNoise(p*vec3(.58,.43,.58),blend);
    float vein = faceNoise(p*vec3(2.41,.29,2.41)+.22*wash,blend);
    float plane = grainWhen(p.xz*1.54+.36*vein,capWeight>0.);
    float bedding = p.y + .19*wash + .067*vein + .19*sin(.53*p.x+.26*p.z);
    vec2 band = vec2(.17*(p.x+p.z),bedding);
    seam = noiseAt(band*vec2(1.,5.9));
    float lamina = grainWhen(band*vec2(2.1,15.),capWeight<1.);
    float grit = noiseAt((p.xz+vec2(.43,1.16)*p.y)*11.);
    float face = .89+.54*(plane-.5);
    if (capWeight<1.) {
      float varnish = smoothstep(.56,.86,vein)*smoothstep(.36,.77,wash);
      float wall = .93+.27*(wash-.5)+.24*(vein-.5)+.31*(seam-.5)+.22*(lamina-.5)-.31*varnish;
      face = mix(wall,face,capWeight);
    }
    return max(.19,face+.35*(grit-.5));
  }
  vec3 beddingPlanes(vec3 p,float wash,float seam,inout vec3 N) {
    float along = .72*p.x-.45*p.z;
    float crossBed = sin(.77*p.y+.62*along);
    float y = p.y+.21*sin(.39*along+.27*p.y)+.12*crossBed+.129*wash;
    float course = y*.364+.158*sin(1.26*y+.14*along)+.053*seam;
    float aa = clamp(fwidth(course)*.53,.006,.2);
    float fracture = splitRock(noiseAt(vec2(1.14*along+.39*wash,.14*y))-.53);
    float face = (1.-smoothstep(.48,.89,abs(N.y)))*(1.-smoothstep(.08,.2,aa));
    if (face<=0.) { N = normalize(N); return vec3(1.); }
    float t = fract(course)-.5;
    float joint = 1.-smoothstep(.019,.044+aa,abs(t));
    float lip = 1.-smoothstep(.031,.084+aa,abs(t+.094));
    float iron = smoothstep(-.36,-.28,t)-smoothstep(-.18,-.1,t);
    float chalk = smoothstep(.01,.07,t)-smoothstep(.19,.31,t);
    N = normalize(N+vec3(0.,face*(.45*lip-.58*joint),0.));
    vec3 band = vec3(.987,.978,.954)+chalk*vec3(.17,.39,.54)-iron*vec3(.15,.23,.22);
    band *= 1.+.37*lip-.52*joint-.46*fracture;
    return mix(vec3(1.),band,face);
  }
`;

const fragmentShader = `
  uniform float seed, finish;
  uniform sampler2D sandstone, sandstoneRelief;
  varying vec3 p, n, eye, pigment;
  varying vec4 bed;
  varying float ao;
  ${weathering}
  ${shadowShader}
  vec3 stoneLinear(vec2 uv) {
    vec3 rgb = texture2D(sandstone,uv,-.42).rgb;
    return mix(rgb/12.92,pow((rgb+.055)/1.055,vec3(2.4)),step(vec3(.04045),rgb));
  }
  vec2 slopeAt(vec2 uv) {
    vec3 axis = texture2D(sandstoneRelief,uv,-.38).rgb*2.-1.;
    return (axis.rg+vec2(0.,.08))/max(axis.b,.49);
  }
  vec3 outcrop(vec3 q, inout vec3 N) {
    vec3 weights = N*N;
    weights *= weights;
    weights /= dot(weights,vec3(1.));
    vec3 uv = q*(.055+.011*sin(seed));
    vec2 side = uv.zy+vec2(.38,.13), crown = uv.xz+vec2(.52,.08);
    vec3 texel = weights.x*stoneLinear(side)+weights.y*stoneLinear(crown)+weights.z*stoneLinear(uv.xy);
    vec2 x = slopeAt(side), y = slopeAt(crown), z = slopeAt(uv.xy);
    vec3 delta = weights.x*vec3(0.,x.y,x.x)+weights.y*vec3(y.x,0.,y.y)+weights.z*vec3(z,0.);
    N = normalize(N+.78*(delta-N*dot(N,delta)));
    vec3 reflectance = texel/vec3(.211,.088,.034);
    float value = dot(reflectance,vec3(.49,.39,.12));
    return clamp(.16+.64*value+.20*reflectance,vec3(.16),vec3(2.16));
  }
  void main() {
    vec3 facet = normalize(cross(dFdx(p),dFdy(p)));
    vec3 N = normalize(mix(n,facet,.57));
    vec3 V = normalize(eye);
    float sky = max(0.,N.y);
    float wash, seam;
    vec3 q = p+vec3(mod(seed*7.2,71.),mod(seed*3.3,43.),mod(seed*3.16,51.));
    float relief = patina(q,N,wash,seam);
    vec3 rock = bed.y<.5 ? vec3(.789,.177,.067) : bed.y<1.5
      ? vec3(1.031,.546,.195) : vec3(.433,.085,.103);
    rock = mix(rock,vec3(1.108,.539,.225),.17*sky+.095*smoothstep(.59,.88,seam));
    rock *= beddingPlanes(q,wash,seam,N);
    if (textureSize(sandstone,0).x>1 && textureSize(sandstoneRelief,0).x>1) {
      rock *= mix(vec3(1.),outcrop(q,N),.76);
      relief = mix(.95,relief,.64);
    }
    float nds = dot(N,sun);
    float g = bed.z>.5 ? max(0.,dot(N,normalize(sun+V))) : 0.;
    float exposure = (nds>-.39 || g>0.) ? sunlightAt(p,facet) : 0.;
    float direct = max(0.,nds)*exposure;
    float rim = pow(1.-clamp(dot(N,V),0.,1.),3.);
    float wrap = smoothstep(-.39,.42,nds)*(.15+.85*exposure);
    float bounce = max(0.,dot(N,vec3(.58,.05,.81)));
    vec3 ambient = vec3(.31,.346,.587)+sky*vec3(.26,.36,.44)+bounce*vec3(.081,.058,.036);
    vec3 light = ambient + vec3(2.16,1.56,.81)*(direct+.187*wrap);
    vec3 color = rock*light + vec3(.032,.014,.027)*bounce;
    color += vec3(.019,.021,.055)*(1.-wrap)*(.46+.54*wash);
    color *= relief*ao*(.37+.63*smoothstep(0.,2.35,p.y))*(1.+.43*min(N.y,0.));
    color += vec3(1.36,.53,.15)*rim*wrap*(.28+wash)*ao;
    float aa = max(.018,fwidth(bed.w));
    float ledge = 1.-smoothstep(.046,.046+aa,bed.w);
    if (finish==1.) {
      color = mix(color,rock*(.42+floor(direct*5.)*.32+sky*.32),.53);
    } else if (finish==2.) {
      float groove = abs(fract(p.y*1.35)-.5);
      color = mix(color,vec3(.32,.17,.09)*light,.56)+.62*rim;
      color *= .49+.51*smoothstep(.01,.055+aa,groove);
    } else if (finish==3.) {
      color = color*.32 + pigment*(.24+rim+sky*.26+.08*sin(p.y*28.));
    }
    color /= 1.+.19*max(color-vec3(.6,.32,.29),0.);
    color += ledge*(.27*pigment+vec3(.33,.15,.04));
    if (bed.z>.5) {
      float glitter = pow(g,26.)*exposure;
      float edge = (.56+.44*wash)*(.27+.44*sky+.45*wrap+.23*rim);
      color *= vec3(1.22,.93,.59);
      color += (.15+.74*rim+.32*wrap)*ao*vec3(.53,.24,.051);
      color += (ledge*edge+glitter*(.26+.62*seam))*vec3(2.75,1.54,.34);
    }
    gl_FragColor = vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function butte(kit, column, grain) {
  const geometry = strata(column);
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader,
    uniforms: {
      grain: { value: grain }, seed: { value: column.seed },
      sandstone: { value: kit.textures?.acquire?.('sandstone') ?? null },
      sandstoneRelief: { value: kit.textures?.acquire?.('sandstone-relief') ?? null },
      offsetXZ: { value: new THREE.Vector2(column.x,column.z) },
      ...shadows(kit,geometry,column),
      finish: { value: ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style) },
    },
  });
  const mesh = new THREE.Mesh(geometry, material);
  mesh.name = 'Navajo sandstone';
  mesh.userData.crosses = true;
  let chosen = column.layers.findIndex(layer=>layer.selected);
  kit.onSelection?.(id=>{
    const index = column.layers.findIndex(layer=>layer.item.id===id);
    if (index===chosen) return;
    chosen=index;
    const bed=geometry.attributes.stone;
    for (let i=0; i<bed.count; i++) bed.setZ(i,+(bed.getX(i)===index));
    bed.needsUpdate=true;
  });
  mesh.userData.unlit = true;
  mesh.position.set(column.x, 0, column.z);
  kit.root.add(mesh);
  kit.pick(mesh, hit => column.layers[geometry.attributes.stone.getX(hit.face.a)].item);
  return mesh;
}
