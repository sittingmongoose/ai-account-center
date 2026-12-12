import * as THREE from 'three';
import { arch } from './canyon-arch.js';
import { rim, foothills } from './canyon-arch-rim.js';

const { sin, cos, abs, hypot, PI } = Math;

export function sandstone(sequence,ground) {
  const cliffSamples = Float32Array.from({length:8600},sequence);
  const finSampleStart = 5872;
  let sample = 0;
  const draw = ()=>cliffSamples[sample++%cliffSamples.length];
  const vertices = [], shades = [], indices = [];
  function point(x,y,z,shade) {
    const clearance = .302*hypot(Math.max(0,abs(x)-36),Math.max(0,abs(z)-14));
    const height = Math.min(y,clearance-.04);
    vertices.push(x,height,z);
    const light = ground && height<9 ? THREE.MathUtils.smoothstep(height-ground(x,z),-.41,2.8) : 1;
    return shades.push(shade*(.57+.43*light))-1;
  }
  function join(a,b,n,reverse=false) {
    for (let i=0;i<n;i++) {
      const j = (i+1)%n;
      if (reverse) indices.push(a+i,a+j,b+i,b+i,a+j,b+j);
      else indices.push(a+i,b+i,a+j,a+j,b+i,b+j);
    }
  }
  function fin(x,z,rx,rz,h,yaw,taper) {
    const seed = 2*PI*draw(), sides = rx>5 ? 11 : 8;
    const c = cos(yaw), s = sin(yaw);
    const neck = .39+.17*draw();
    const edge = Array.from({length:sides},(_,i)=>{
      const a = 2*PI*(i+.27*draw())/sides;
      const cut = draw()**3;
      const flute = 1+.15*sin(a*3+seed)+.074*cos(5*a-seed)-.31*cut;
      const crest = 1-.18*cut+.06*sin(a*3)+.08*cos(a+seed);
      return {u:cos(a),v:sin(a),cut,flute,crest};
    });
    const layers = [
      [0,2.17,.42],[.275,1.31,.71],[neck,.94,.99],[neck+.054,.64,.45],
      [.822,.55,.74],[.88,.66,.97],[1,.49,1],
    ];
    let last;
    for (const [t,w,ao] of layers) {
      const start = shades.length;
      for (const {u,v,cut,flute,crest} of edge) {
        const r = w*flute*(1+.14*(draw()-.5))*(1-t*t*taper);
        const dx = rx*(u*r+.24*t*sin(seed));
        const dz = rz*(v*r+.28*u*u*r+.17*t*cos(seed));
        point(x+c*dx-s*dz,t ? h*t*crest : -3,z+s*dx+c*dz,ao*(1-.52*cut));
      }
      if (last!==undefined) join(last,start,sides);
      last = start;
    }
    const top = point(x+c*rx*.24*sin(seed)-s*rz*.17*cos(seed),h*1.03,
      z+s*rx*.24*sin(seed)+c*rz*.17*cos(seed),1);
    for (let i=0;i<sides;i++) indices.push(top,last+(i+1)%sides,last+i);
  }
  arch(point,join,draw);
  arch(point,join,draw,true);
  rim(point,indices,draw);
  sample = finSampleStart;
  for (const outcrop of [
    [-80,-54,6,4,12,-.41,.24],[-75,-55,2,2.9,14,-.49,.4],
    [-44,-74,4.1,5,7,.45,.32],[-42,-70,2.3,2.8,9,.35,.54],
    [-59,-114,5.1,7.9,16.8,-.84,.17],[-53,-113,2.8,3.1,19,-.79,.39],
    [-49,-111,1.5,2.7,12.4,-.72,.46],[-42,-109,6,4,8,-.7,.32],
    [-21,-64,6,4,6.5,.23,.24],[-16,-63,1.9,3.4,8.9,.16,.39],
    [9,-77,7,4.8,11,.83,.31],[14,-70,2.6,4.3,13,.7,.47],
    [19,-71,2,3.4,9.6,.54,.18],[29,-66,6.3,4.2,8.4,.74,.38],
    [43,-48,8.2,5.8,9.6,.61,.23],[52,-43,3,6,7.7,-.35,.37],
    [74,7,8,13,9,.44,.2],[-69,-19,7.4,6,8,-.49,.45],[-76,30,6.4,11,10,.28,.28],
    [-44,60,5,6,11,.37,.23],[-37,60,2,4,12.4,.43,.57],
    [2,72,12.7,9,14,.47,.24],[16,68,6.6,4.9,9,.47,.11],
    [62,52,5.5,6,10.6,-.36,.44],[67,48,3,4,7.8,-.4,.28],
    [-65,-112,1.9,3.2,12.3,-.68,.43],[19,-88,4.7,5.6,19,.36,.16],
  ]) fin(...outcrop);
  foothills(point,indices);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('shade',new THREE.Float32BufferAttribute(shades,1));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}
export const cliffFragment = `
  uniform mat4 modelMatrix;

  vec3 faceMap(vec3 q,vec3 weights) {
    return texture2D(photo,q.zy,-.4).rgb*weights.x+texture2D(photo,q.xz,-.4).rgb*weights.y
      +texture2D(photo,q.xy,-.4).rgb*weights.z;
  }
  void main() {
    vec3 dx = dFdx(p), dy = dFdy(p);
    vec3 area = cross(dx,dy);
    vec3 facet = normalize(area);
    vec3 N = normalize(mix(n,facet,.39));
    vec3 weights = N*N;
    weights *= weights;
    weights /= dot(weights,vec3(1.));
    float wash = noiseAt(.27*p.xz+.058*p.y);
    float vein = noiseAt(1.27*p.xz+.071*p.y+.34*wash);
    float bed = p.y+.45*wash+.119*vein+.51*sin(.129*p.x+.082*p.z)+.038*p.x;
    vec3 q = vec3(p.x,bed,p.z)*vec3(.063,.094,.063);
    vec3 pigment = albedo(faceMap(q,weights));
    vec3 bump = relief(q.zy).zyx*weights.x+relief(q.xz).xzy*weights.y+relief(q.xy)*weights.z;
    N = normalize(N+.92*(bump-N*dot(bump,N)));

    float along = .73*p.x-.54*p.z;
    float strata = noiseAt(vec2(along*.126,bed*2.76));
    float varnish = smoothstep(.62,.84,vein+.23*(wash-.5))*smoothstep(.14,.78,strata+.23);
    float joint = noiseAt(vec2(along*1.11+.17*wash,bed*.15));
    float split = 1.-smoothstep(.018,.036+.45*fwidth(joint),abs(joint-.47));
    split *= smoothstep(.48,.73,wash+.18*vein)*(1.-smoothstep(.13,.38,fwidth(joint)));
    float sweep = bed+.77*sin(.28*along+.21*bed+wash);
    float lamina = noiseAt(vec2(.26*along,5.7*sweep));
    float seam = noiseAt(vec2(.051*along,.59*bed+.24*wash));
    float shelf = smoothstep(.42,.68,seam+.12*(strata-.5));
    float lip = smoothstep(.42,.56,seam)-smoothstep(.56,.69,seam);
    float groove = smoothstep(.39,.51,joint)-smoothstep(.51,.65,joint);
    float carve = .19*vein+.17*wash+.071*strata+.023*lamina-.118*groove+.33*shelf;
    vec3 gradient = dFdx(carve)*cross(dy,facet)+dFdy(carve)*cross(facet,dx);
    N = normalize(N-gradient/max(.00001,length(area)+.82*length(gradient)));
    float ochre = smoothstep(2.6,5.4,bed+vein)-smoothstep(6.8,9.3,bed+wash);
    float chalk = smoothstep(.62,.88,lamina+.23*vein)*smoothstep(.36,.74,strata);
    vec3 rock = mix(vec3(.58,.131,.072),vec3(.83,.289,.117),ochre*.69+.31*wash);
    rock += vec3(.22,.137,.081)*chalk+vec3(.25,.124,.044)*shelf;
    float grainDepth = .96+.48*(wash-.5)+.39*(strata-.5)+.35*(lamina-.5)+.37*(vein-.5);
    rock *= pigment*max(.19,grainDepth-.39*varnish-.49*split-.14*groove-.24*lip);

    float offset = .115+.24*smoothstep(40.,98.,length(p.xz));
    float exposure = 1.-max(max(mesaShade(p,wash),sceneShade(p+offset*facet)),passingShade(p));
    float direct = max(0.,dot(N,sun))*smoothstep(-.28,.23,dot(facet,sun))*exposure;
    float sky = max(0.,N.y);
    vec3 view = normalize((cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix));
    float grazing = 1.-clamp(dot(normalize(n),view),0.,1.);
    float edge = grazing*grazing*grazing*smoothstep(-.38,.37,dot(N,sun))*exposure;
    float bounce = max(0.,-N.y);
    vec3 light = vec3(.199,.215,.39)+sky*vec3(.36,.34,.46)+direct*vec3(3.16,1.96,.89);
    light += vec3(.38,.158,.071)*bounce+vec3(.31,.147,.069)*max(0.,-N.x)*(.25+.75*ao);
    float cavity = (.65+.35*smoothstep(.17,3.9,p.y))*ao*(.77+.23*exposure);
    vec3 rgb = (rock*light+vec3(.029,.009,.024))*cavity;
    rgb += vec3(1.36,.597,.197)*edge*ao*(.41+.76*wash);
    float veil = 1.-smoothstep(2.,9.,p.y)*(1.-smoothstep(114.,166.,length(p.xz)))*(.76-.39*clamp(ao,0.,1.));
    gl_FragColor = vec4(mix(rgb,desertAir(rgb,p),veil),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
