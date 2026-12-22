
const { sin, cos, PI, abs, pow, exp } = Math;

export const rayPath = {
  period: 44, phase: -1.4489, beats: 24,
  rx: 10, rz: 9.5, coveWidth: 5.55, coveReach: 13.8, y: -1.13, yAmp: .13,
  halfSpan: 5.6, flap: .38, rollScale: .032, rollMax: .26, counterFlex: .78,
};

const P = rayPath;
const F = x => Number.isInteger(x) ? x + '.' : String(x);

function buildRay(THREE) {
  const positions = [], marks = [], indices = [];
  function vert(x, y, z, part, u, v, w) {
    positions.push(x, y, z);
    marks.push(part, u, v, w);
    return positions.length / 3 - 1;
  }
  function grid(rows, flip) {
    for (let i = 0; i + 1 < rows.length; i++) {
      for (let j = 0; j + 1 < rows[i].length; j++) {
        const a = rows[i][j], b = rows[i][j + 1], c = rows[i + 1][j], d = rows[i + 1][j + 1];
        if (flip) indices.push(a, c, b, b, c, d);
        else indices.push(a, b, c, b, d, c);
      }
    }
  }
  function rings(rows, sides) {
    for (let i = 0; i + 1 < rows.length; i++) {
      for (let k = 0; k < sides; k++) {
        const a = rows[i][k], b = rows[i][(k + 1) % sides];
        const c = rows[i + 1][k], d = rows[i + 1][(k + 1) % sides];
        indices.push(a, b, c, b, d, c);
      }
    }
  }
  const rib = [
    [0,[3.49,3.141,2.897,2.66,2.32,1.18,-.18,-2.17,-2.91],[-.131,-.036,.281,.436,.495,.51,.46,.21,.04],[-.131,-.251,-.34,-.38,-.365,-.31,-.29,-.17,.04]],
    [.28,[3.284,3.082,2.855,2.62,2.25,1.17,-.24,-2.19,-2.94],[-.128,-.013,.255,.405,.457,.48,.37,.17,.01],[-.128,-.247,-.33,-.37,-.34,-.29,-.27,-.18,.01]],
    [.53,[3.006,2.906,2.749,2.49,2.14,1.12,-.35,-2.14,-2.88],[-.085,.105,.294,.389,.368,.375,.285,.13,-.04],[-.085,-.215,-.307,-.339,-.314,-.28,-.252,-.15,-.04]],
    [.692,[2.807,2.704,2.584,2.413,2.11,1.09,-.38,-2.12,-2.81],[-.017,.172,.336,.405,.331,.35,.273,.128,-.052],[-.017,-.142,-.29,-.319,-.303,-.28,-.23,-.15,-.052]],
    [.818,[2.69,2.538,2.331,2.14,2.003,1.024,-.396,-2.08,-2.79],[.024,.226,.244,.22,.268,.33,.248,.131,-.046],[.024,-.126,-.214,-.247,-.263,-.27,-.245,-.18,-.046]],
  ];
  const foil = [[.92,2.16,-2.76],[1.34,1.98,-2.41],[2.21,1.687,-1.814],[3.31,1.29,-1.174],
    [4.29,.881,-.69],[5.04,.498,-.34],[5.524,.153,-.126],[P.halfSpan,.069,-.121]];
  const chord = [0, .055, .141, .252, .385, .544, .72, .888, 1];
  for(const [z,front,back] of foil){
    const v=z/P.halfSpan;
    const thickness=.575*(1.06-.96*pow(v,1.49));
    const face=s=>chord.map(u=>{
      const lift=.145*sin(PI*u)*(.65-v)+.084*v*v-.09*sin(PI*v)*(.24+u)-.02;
      return lift+s*thickness*pow(sin(PI*pow(u,.735)),.8);
    });
    rib.push([z,chord.map(u=>front+(back-front)*u),face(.54),face(-.46)]);
  }
  const tops = [], bellies = [];
  const stations = rib.length*2-1;
  for(let i=1-rib.length;i<rib.length;i++){
    const [z,xs,above,below]=rib[abs(i)];
    const side=z*Math.sign(i),v=side/P.halfSpan;
    const row=(ys,sign)=>xs.map((x,j)=>vert(x,ys[j],side,x>2.26?1:0,(xs[0]-x)/(xs[0]-xs.at(-1)),v,sign));
    tops.push(row(above,1));
    bellies.push(row(below,-1));
  }
  grid(tops,false);
  grid(bellies,true);
  for (const side of [0, stations - 1]) {
    for (let j = 0; j + 1 < chord.length; j++) {
      const a = tops[side][j], b = tops[side][j + 1], c = bellies[side][j], d = bellies[side][j + 1];
      if (side) {
        if (j > 0) indices.push(a, b, c);
        if (j + 2 < chord.length) indices.push(b, d, c);
      } else {
        if (j > 0) indices.push(a, c, b);
        if (j + 2 < chord.length) indices.push(b, c, d);
      }
    }
  }
  for(const side of [-1,1]){
    const socket=(x,h,z)=>vert(x,h,side*z,1,.109+.18*(2.459-x),side*z/P.halfSpan,.5);
    const summit=socket(2.496,.342,.821);
    let base=[];
    for(let row=0;row<2;row++){
      const orbit=[];
      for(let i=0;i<8;i++){
        const a=i*PI/4;
        const x=cos(a), y=sin(a);
        orbit.push(socket(2.482+(row?.107:.164)*x,(row?.317:.166)+(row?.071:.086)*y-.026*x,(row?.789:.665)-(row?.046:.071)*y+.008*x));
      }
      if(row){
        for(let i=0;i<8;i++){
          const j=(i+1)%8;
          const face=(a,b,c)=>side>0 ? indices.push(a,b,c) : indices.push(a,c,b);
          face(base[i],base[j],orbit[j]);
          face(orbit[j],orbit[i],base[i]);
          face(orbit[i],orbit[j],summit);
        }
      }
      base=orbit;
    }
    const fin=[[-2.55,.092,-.015],[-2.885,.084,-.054],[-3.57,.112,-.159],
      [-3.948,.352,-.146],[-3.992,.61,-.116],[-3.842,.948,-.092],
      [-3.494,1.022,-.041],[-2.915,.907,-.025],[-2.563,.613,.012]];
    const patch=(top)=>fin.map(([x,z,y])=>vert(x,y,z*side,0,.935-x*.013,z*side/P.halfSpan,top));
    const rim=patch(1);
    const peak=vert(-3.21,.014,side*.57,0,.975,side*.57/P.halfSpan,1);
    const keel=vert(-3.21,-.204,side*.57,0,.975,side*.57/P.halfSpan,-1);
    const sole=patch(-1);
    for(let i=0;i<rim.length;i++){
      const j=(i+1)%rim.length;
      if(side>0) indices.push(peak,rim[i],rim[j],keel,sole[j],sole[i]);
      else indices.push(peak,rim[j],rim[i],keel,sole[i],sole[j]);
    }
  }
  const tail = [];
  for (let j = 0; j <= 10; j++) {
    const s = j / 10;
    const x = -2.05 - 9.104 * pow(s, 1.066);
    const r = .068 * pow(1 - s,.72) + .009 + .057 * exp(-s * 13);
    const row = [];
    for (let k = 0; k < 5; k++) {
      const a = k * 2 * PI / 5;
      row.push(vert(x, .003 - .033*s + r * sin(a), r * cos(a), 2, s, cos(a), sin(a)));
    }
    tail.push(row);
  }
  rings(tail, 5);
  const tip = vert(-11.34, -.03, 0, 2, 1, 0, 0);
  for (let k = 0; k < 5; k++) indices.push(tail[10][k], tail[10][(k + 1) % 5], tip);
  const finBase = vert(-2.28, .076, 0, 2, .05, 0, 1);
  const finRear = vert(-3.25, -.012, 0, 2, .142, 0, 1);
  const finPeak = vert(-2.85, .419, 0, 2, .10, 0, 1);
  indices.push(finBase, finRear, finPeak);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geometry.setAttribute('mark', new THREE.Float32BufferAttribute(marks, 4));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

export const raySwim = `
  varying vec3 skinPoint;
  void pose() {
    detail = mark;
    skinPoint = position;
    float a = 6.2831853 * fract(seconds / ${F(P.period)}) + ${F(P.phase)};
    float rx = horizon > .3 ? ${F(P.coveWidth)} : ${F(P.rx)};
    float rz = horizon > .3 ? ${F(P.coveReach)} : ${F(P.rz)};
    float sa = sin(a);
    float ca = cos(a);
    float s2 = sin(2. * a + 1.1);
    float c2 = cos(2. * a + 1.1);
    float burst = .5 + .5 * sin(2. * a + .8);
    float env = .3 + .7 * burst * burst;
    float wb = ${F(P.beats)} * a;
    vec3 center = vec3(rx * sa, ${F(P.y)} + ${F(P.yAmp)} * s2 + .04 * env * sin(wb - .8), rz * (1. + ca) - 1.);
    vec3 vel = vec3(rx * ca, ${F(2 * P.yAmp)} * c2, -rz * sa);
    vec3 fwd = normalize(vel);
    vec3 flank = normalize(cross(fwd, vec3(0., 1., 0.)));
    vec3 up = cross(flank, fwd);
    vec3 acc = vec3(-rx * sa, ${F(-4 * P.yAmp)} * s2, -rz * ca);
    float roll = clamp(${F(P.rollScale)} * dot(acc, flank), ${F(-P.rollMax)}, ${F(P.rollMax)});
    float cr = cos(roll);
    float sr = sin(roll);
    mat3 frame = mat3(fwd, up * cr + flank * sr, flank * cr - up * sr);
    vec3 b = position;
    vec3 bn = normal;
    float part = mark.x;
    float u = mark.y;
    float v = mark.z;
    if (part < 1.5) {
      float av = abs(v);
      float ph = wb - 2.6 * av - 1.1 * u;
      float swing = .083 * sin(3.*a + 1.) * smoothstep(1.3,3.6,b.x);
      float ripple = .076 * env * sin(wb - 1.8*u - 1.2*av + .7) * sin(3.141593*u);
      b.y += ${F(P.flap)} * env * pow(av,1.25) * sin(ph) + ripple
        + ${F(P.counterFlex)} * roll * position.z;
      b.xz += vec2(-swing * b.z - .10 * env * av*av * sin(ph-.5), swing*(b.x-1.55));
      float tilt = -sign(v) * env * pow(av,.25) * (.085*sin(ph)-.177*av*cos(ph)) - ${F(P.counterFlex)}*roll;
      bn = normalize(vec3(bn.x, bn.y - tilt * bn.z, bn.z + tilt * bn.y));
    } else {
      float s = u;
      b.z += .55 * pow(s, 1.5) * sin(.5 * wb - 3.2 * s + .4) * (.35 + .65 * env) + 1.44 * roll * s * s;
      b.y += .16 * s * sin(.5 * wb - 2.4 * s);
    }
    float pitch = .06 * env * sin(wb - 1.2) * (part > 1.5 ? 1. - .58*u*u : 1.);
    b = vec3(b.x + pitch * b.y, b.y - pitch * b.x, b.z);
    p = center + frame * b;
    if(horizon > .3) {
      float d = abs(length(p.xz - vec2(0.,3.15)) - 18.8);
      float dive = 1. - smoothstep(5.4,8.4,d);
      p.y -= dive * (.29 + .52 * (p.y + 1.13));
      bn.y *= 1. + dive;
    }
    n = frame * bn;
  }
`;

export const rayHead = 1.79;

export const raySpot = {
  margin: .335, compression: .09, radius: .106, variation: .07,
  support: .271, spread: .58, areaCorrection: .2, average: .07,
};

export const raySkin = `
  varying vec3 skinPoint;
  vec3 albedo() {
    float u = detail.y;
    if (detail.x > 1.5) {
      return mix(vec3(.009,.012,.026),vec3(.087,.104,.127),.42+.19*sin(u*46.));
    }
    float x=skinPoint.x;
    float z=abs(skinPoint.z);
    float h=skinPoint.y;
    vec2 g=skinPoint.xz*vec2(3.04,3.37);
    g+=vec2(.18,-.27)*sin(g.yx*.74)+.65*sin(g.yx*.29);
    float footprint=max(.024,.55*length(fwidth(g)));
    float throat=1.-smoothstep(.708,1.025,z);
    vec3 pearl=vec3(.71,.78,.73)*(.94+.033*cos(x*4.+z*5.));
    if(detail.w<0.) {
      float gills=smoothstep(.7,.99,cos(36.*(x-.6*z*z)))*smoothstep(.4,.59,z)
        *(1.-smoothstep(.94,1.24,z))*(1.-smoothstep(1.55,1.72,x))*smoothstep(.68,.84,x);
      float disk=length(vec2((x-2.245)*.91,(z-.493)*.76));
      float pores=smoothstep(.92,.993,cos(135.*disk))*smoothstep(.95,.994,sin(183.*z));
      float grin=1.-smoothstep(.03,.064,abs(x-2.966+.683*z*z));
      float nostril=length(vec2((x-2.951+.28*z)*11.,(z-.29)*23.));
      float mouth=max(grin*(1.-smoothstep(.425,.587,z)),1.-smoothstep(.54,1.14,nostril));
      return pearl*(1.-.61*gills-.08*pores)*mix(1.,.028,mouth);
    }
    float wing=smoothstep(.82,1.87,z);
    float keel=1.-smoothstep(.029,.32,z);
    float border=min(min(u,1.-u),1.-z/5.6);
    float hem=wing*(1.-smoothstep(.008,.072,border));
    vec2 cell=floor(g);
    vec3 bits=fract(cell.xyx*vec3(.1031,.11369,.13787));
    bits+=dot(bits,bits.yzx+19.19);
    float hash=fract((bits.x+bits.y)*bits.z);
    vec2 site=${F(raySpot.margin)}+${F(1-2*raySpot.margin)}*fract(hash*vec2(11.23,31.65));
    vec2 d=fract(g)-site;
    d.x*=${F(1-raySpot.compression)}+${F(raySpot.compression)}*cos(.7*g.y);
    float r=${F(raySpot.radius)}+${F(raySpot.variation)}*hash;
    float blur=min(${F(raySpot.support)}-r,footprint*${F(raySpot.spread)});
    float fleck=1.-smoothstep(r-blur,r+blur,length(d));
    float grain=sin(16.3*g.x+7.8*g.y)*sin(14.9*g.y-3.6*g.x);
    float crown=(1.-smoothstep(1.57,2.53,x))*(1.-.82*keel);
    float dots=(1.-hem)*mix(.044,.934,crown)*step(.059,hash);
    float coverage=r*r/(r*r+${F(raySpot.areaCorrection)}*blur*blur);
    dots*=mix(fleck*coverage,${F(raySpot.average)},smoothstep(.205,.57,footprint));
    vec3 back=mix(vec3(.007,.011,.021),vec3(.015,.024,.041),wing);
    back+=vec3(.017,.013,.011)*(.93*keel+.47*hem+.35*cos(3.7*x+z));
    back+=vec3(.014,.017,.019)*(.35+.28*grain)*(1.-smoothstep(.09,.29,footprint));
    vec3 color=mix(back,vec3(.77,.84,.79),dots);
    if(x>${F(rayHead)}) {
      float crownMask=smoothstep(${F(rayHead)},2.29,x)*throat;
      float fold=smoothstep(2.876,3.326,x);
      float bill=h-.025+.161*fold+.021*cos(11.*z);
      float cheek=smoothstep(.5,.823,z)*.079;
      float chin=1.-smoothstep(-.027,.014,bill-cheek);
      color*=1.-.43*fold;
      color+=vec3(.053,.043,.035)*crownMask*(1.-smoothstep(.3,.62,h))*(1.-fold);
      color=mix(color,pearl*.986,chin*crownMask);
      float rostrum=x+.735*z;
      float ledge=smoothstep(2.756,3.108,x);
      float cleft=h+.035*ledge+.082*smoothstep(3.108,3.492,rostrum)-.039+.042*cos(8.9*z);
      float lip=(1.-smoothstep(.014,.035,abs(cleft)))*smoothstep(2.63,2.935,x);
      lip*=(1.-smoothstep(3.344,3.506,rostrum))*throat;
      color=mix(color,pearl*.86,(1.-smoothstep(-.043,-.015,cleft))*crownMask*smoothstep(2.556,2.95,x));
      color=mix(color,vec3(.004,.008,.014),lip);
      color+=vec3(.054,.064,.08)*fold*smoothstep(3.162,3.477,rostrum);
      vec2 pore=vec2((x-2.163+.285*(z-.78))*8.75,(z-.778+.019*(x-2.16))*14.61);
      float channel=length(pore);
      channel+=max(0.,.075-h)*9.5;
      color+=vec3(.047,.039,.032)*(1.-smoothstep(.99,1.37,channel));
      color*=.027+.973*smoothstep(.642,1.08,channel);
    }
    if(detail.w>.4 && detail.w<.6) {
      vec2 iris=vec2((x-2.484)*9.44,(h-.328+.211*(x-2.488))*12.11-(z-.813)*4.5);
      float eye=length(iris);
      vec3 onyx=mix(vec3(.027,.031,.029),vec3(.108,.084,.044),1.-smoothstep(.898,1.24,eye));
      onyx=mix(onyx,vec3(.001,.003,.007),1.-smoothstep(.733,.914,eye));
      color=mix(onyx,color,smoothstep(1.074,1.319,eye));
      color+=vec3(.73,.81,.91)*(1.-smoothstep(.087,.223,length(iris-vec2(.27,.352))));
    }
    return color;
  }
`;

const shadowVertex = `
  uniform float seconds, horizon;
  attribute vec4 mark;
  varying vec3 p, n;
  varying vec4 detail;
  varying float fade;
  ${raySwim}
  float shoal(vec2 q) {
    return -2.12 - 1.97 * (1. - smoothstep(6., 16., length(q - vec2(0., 4.))));
  }
  float sand(vec2 q,vec2 stepSize) {
    vec2 cell = q/stepSize;
    vec2 offset = fract(cell), base = floor(cell)*stepSize;
    float farCorner = step(1.,offset.x + offset.y);
    offset = mix(offset,1.-offset.yx,farCorner);
    float edge = shoal(base+stepSize*farCorner);
    vec2 dh = vec2(shoal(base+vec2(stepSize.x,0.)),shoal(base+vec2(0.,stepSize.y)))-edge;
    return edge+dot(dh,offset);
  }
  void main() {
    pose();
    vec2 cell = vec2(100./62.,100./60.) * (horizon > .3 ? vec2(2.83,1.86) : vec2(1.));
    vec2 direction = vec2(.3784,.8378);
    float height = p.y - shoal(p.xz);
    height = p.y - sand(p.xz + direction * height,cell);
    height = p.y - sand(p.xz + direction * height,cell);
    vec2 projected = p.xz + direction * height;
    float clearance = horizon>.3 ? .132 : .063;
    float bed = sand(projected,cell);
    fade = clamp(1.18 - .30 * (p.y - bed), .22, 1.);
    gl_Position = projectionMatrix * modelViewMatrix * vec4(projected.x, bed + clearance, projected.y, 1.);
  }
`;

const shadowFragment = `
  uniform float reveal;
  varying vec3 p, n;
  varying vec4 detail;
  varying float fade;
  void main() {
    float edge = 1.;
    if (detail.x < .5) {
      edge = (1. - smoothstep(.80, 1., abs(detail.z))) * smoothstep(0., .10, detail.y) * (1. - smoothstep(.86, 1., detail.y));
    } else if (detail.x > 1.5) {
      edge = .7 * (1. - detail.y * .75);
    }
    float broken = .92 + .08 * sin(p.x * 2.1 + p.z * 1.7);
    float tilt = .9 + .1 * abs(normalize(n).y);
    gl_FragColor = vec4(vec3(.004, .030, .045), .56 * fade * edge * broken * tilt * reveal);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function spottedRay(THREE,kit,light,mount) {
  const geometry = THREE.scenery('spotted-ray', () => buildRay(THREE));
  mount(kit.root, light, 'Spotted eagle ray', geometry, raySwim, raySkin, `
    float sandlight=(1.-smoothstep(-.41,.42,N.y))*.36+.057;
    float cheek=smoothstep(1.72,2.34,skinPoint.x)*(1.-smoothstep(.81,1.,abs(skinPoint.z)));
    lit+=base*vec3(.82,.84,.78)*(sandlight+.15*cheek)*contact;
    float ink=smoothstep(0.,.52,N.y)*(1.-smoothstep(.035,.3,base.g));
    ink*=1.-.63*smoothstep(1.69,2.53,skinPoint.x);
    lit*=mix(1.,.245,ink);
  `);
  const shadow = new THREE.Mesh(geometry, new THREE.ShaderMaterial({
    uniforms: { seconds: light.seconds, horizon: light.horizon, reveal: light.reveal },
    transparent: true, depthWrite: false,
    vertexShader: shadowVertex, fragmentShader: shadowFragment,
  }));
  shadow.name = 'Spotted eagle ray shadow';
  shadow.userData.light = true;
  shadow.renderOrder = -20;
  shadow.raycast = () => {};
  kit.root.add(shadow);
}
