import * as THREE from 'three';
import { scenerySet } from './scenery.js';
import { sandstone, cliffFragment } from './canyon-cliffs.js';
import { thicket, arroyo, brushVertex, brushFragment } from './canyon-brush.js';
import { shadowShader, shadowUniforms } from './canyon-rock-shadow.js';
import { sunDepth, mesaShadows } from './canyon-shadows.js';
import { balloons, balloonShade } from './canyon-balloon.js';

function decor(kit, name, geometry, material, sites) {
  const mesh = sites ? new THREE.InstancedMesh(geometry, material, sites.length/16) : new THREE.Mesh(geometry, material);
  if (sites) mesh.instanceMatrix.array.set(sites);
  mesh.userData.light = true;
  mesh.raycast = () => {};
  mesh.name = name;
  kit.root.add(mesh);
  return mesh;
}

function windSheets(draw,ground) {
  const vertices = [], coords = [], seeds = [], indices = [];
  const spans = 8;
  for (let i=0;i<13;i++) {
    const x = draw()*95-52, z = (i%2 ? -1 : 1)*(18+draw()*14);
    const width = 13+15*draw(), height = 1.4+3.1*draw();
    const slope = draw()*.43-.17;
    for (let j=0;j<=spans;j++) {
      const u = j/spans;
      const sx = x+(u-.5)*width;
      const sz = z+(u-.5)*width*slope+1.24*Math.sin(6*u+i);
      const k = seeds.length;
      for (const v of [0,1]) {
        vertices.push(sx+2.8*v,ground(sx,sz)-.27+height*v,sz+1.6*v);
        coords.push(u,v);
        seeds.push(i);
      }
      if (j) indices.push(k-2,k,k-1,k-1,k,k+1);
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('uv',new THREE.Float32BufferAttribute(coords,2));
  geometry.setAttribute('seed',new THREE.Float32BufferAttribute(seeds,1));
  geometry.setIndex(indices);
  return geometry;
}

function wind(kit,grain,geometry) {
  const gusts = decor(kit,'Crosswind',geometry,new THREE.ShaderMaterial({
    uniforms: {grain:{value:grain},time:kit.phase.time},
    transparent:true, depthWrite:false, side:THREE.DoubleSide, forceSinglePass:true,
    vertexShader:`
      attribute float seed;
      varying vec2 coord;
      varying vec3 p;
      varying float strength;
      uniform float time;
      void main() {
        coord = uv;
        p = position;
        float wave = fract(time*.161+seed*.618);
        strength = smoothstep(0.,.2,wave)*(1.-smoothstep(.69,1.,wave));
        p.x += (wave-.5)*15.;
        p.y += uv.y*.74*sin(seed+uv.x*8.-3.*time);
        p.z += uv.y*.85*sin(seed+time*1.8);
        gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.);
      }
    `,
    fragmentShader:`
      uniform sampler2D grain;
      uniform float time;
      varying vec2 coord;
      varying vec3 p;
      varying float strength;
      void main() {
        vec2 q = vec2(p.x-time*5.4,p.y+.48*sin(p.x*.53-time*2.1)+p.z*.27);
        float density = texture2D(grain,q*vec2(.0015,.005)).r;
        float plume = texture2D(grain,q*vec2(.0047,.024)+density*.003).r;
        float grit = texture2D(grain,q*vec2(.012,.051)).r;
        float soften = 1.-smoothstep(.16,.5,abs(coord.x-.5));
        float lift = 1.-smoothstep(.08,.55+.44*density,coord.y);
        float a = strength*soften*lift*smoothstep(0.,.09,coord.y)*smoothstep(.42,1.24,density+.42*plume+.19*grit);
        gl_FragColor = vec4(1.86,.692,.19,a*.54);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  gusts.frustumCulled = false;
}

function flock(kit) {
  const geometry = new THREE.BufferGeometry();
  const count = 7;
  const position = new THREE.BufferAttribute(new Float32Array(count*9*3),3);
  geometry.setAttribute('position',position);
  const indices = [];
  for (let i=0;i<count;i++) {
    const k = i*9;
    for (const j of [0,1,2,1,2,3,2,3,4,0,1,5,1,5,6,5,6,7,1,8,0]) indices.push(k+j);
  }
  geometry.setIndex(indices);
  const birds = decor(kit,'Soaring swifts',geometry,new THREE.MeshBasicMaterial({color:0x291925,side:THREE.DoubleSide}));
  const shadows = decor(kit,'Swift shadows',geometry,new THREE.MeshBasicMaterial({
    color:0x491e21,side:THREE.DoubleSide,transparent:true,opacity:.48,depthWrite:false,forceSinglePass:true,
  }));
  birds.frustumCulled = shadows.frustumCulled = false;
  shadows.scale.y = .001;
  shadows.position.set(13,.018,6);
  kit.tick(t => {
    for (let i=0;i<count;i++) {
      const a = t*.21-i*.083;
      const x = 31*Math.sin(a)+2*Math.sin(11*i);
      const y = 19+3*Math.cos(a*2+i*.67)+.72*i;
      const z = 7+2.41*Math.cos(a)+1.8*Math.sin(i*2);
      const flap = .39*Math.sin(t*9+i*4)*Math.max(0,Math.cos(t*1.7+i));
      const heading = Math.atan2(-2.41*Math.sin(a),31*Math.cos(a));
      const forward = Math.cos(heading), side = Math.sin(heading);
      function vertex(j,u,v,h) {
        position.setXYZ(i*9+j,x+u*forward-v*side,y+h+v*side*.47,z+u*side+v*forward);
      }
      vertex(0,.35,0,0);
      vertex(1,-.23,0,0);
      for (const sign of [-1,1]) {
        const j = sign<0 ? 2 : 5;
        vertex(j,.21,sign*.42,.14+flap*.36);
        vertex(j+1,-.06,sign*.38,.13+flap*.36);
        vertex(j+2,-.25,sign*.89,.18+flap);
      }
      vertex(8,-.49,.14,.04);
    }
    position.needsUpdate = true;
  });
}

const { smoothstep } = THREE.MathUtils;

const valley = 'vec3(.56,.283,.245)';
const rimDistance = 132;
const fullResolution = [52,40];
const outerScale = [.41,.21];
const transition = 10;

function shadowCaster(geometry) {
  const position = geometry.attributes.position.clone();
  function inset(distance,axis) {
    const excess = Math.max(0,Math.abs(distance)-fullResolution[axis]);
    const bend = Math.min(excess,transition);
    return Math.sign(distance)*(1-outerScale[axis])*(excess-bend+.5*bend*bend/transition);
  }
  for (let i=0;i<position.count;i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    position.setXYZ(i,x-inset(x+y*.86/.46,0),y,z-inset(z+y*.55/.46,1));
  }
  return {attributes:{position},index:geometry.index};
}

function daybreak(kit,grain,foreshorten) {
  const dip = {value:.24};
  kit.prepareView?.(eye=>{
    const distance = Math.hypot(eye.x,eye.z)+rimDistance;
    foreshorten.value = kit.phase.folded ? .5*smoothstep(Math.atan2(eye.y-3,distance),.49,.84) : 0;
    dip.value = Math.atan2(eye.y-3,distance-(rimDistance-60)*foreshorten.value);
  });
  kit.sky = new THREE.ShaderMaterial({
    uniforms:{grain:{value:grain},time:kit.phase.time,horizon:{value:.003},dip},
    side:THREE.BackSide,depthWrite:false,
    vertexShader:`
      varying vec3 bearing;
      void main() {
        bearing = position;
        vec4 clip = projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position = clip.xyww;
      }
    `,
    fragmentShader:`
      uniform float time,horizon,dip;
      uniform sampler2D grain;
      varying vec3 bearing;
      float airNoise(vec2 p) {
        vec2 t = fract(p);
        return texture2D(grain,(floor(p)+t*t*(3.-2.*t)+.5)/256.).r;
      }
      vec3 rangeAt(vec3 sky,vec2 q,float seed,float base,float rise,vec3 rock) {
        float hills = airNoise(vec2(q.x*3.7,seed));
        float crest = airNoise(vec2(q.x*9.+hills,seed+5.));
        float ribs = airNoise(vec2(q.x*38.+crest,seed+8.));
        float chip = airNoise(vec2(q.x*161.,seed+3.));
        float mass = .48*hills+.52*crest+.19*(ribs-.5);
        float steps = .19*smoothstep(.36,.45,mass)+.31*smoothstep(.59,.64,mass);
        float ridge = base+rise*(.43*mass+steps+.09*ribs+.047*chip);
        float depth = ridge-q.y;
        float aa = clamp(.53*fwidth(depth),.0015,.013);
        float fan = smoothstep(.024,.145,depth+.083*(ribs-.5));
        float bed = q.y+.022*hills+.009*crest+.003*ribs;
        float ledge = airNoise(vec2(q.x*17.+seed,bed*107.));
        float scar = airNoise(vec2(q.x*69.+2.4*fan+ledge*.37,bed*27.+seed));
        float face = airNoise(vec2(q.x*24.+1.8*fan,bed*8.+seed));
        float relief = .23*ribs+.43*face+.21*scar+.13*ledge;
        float slope = dFdx(relief+ridge)/max(.001,abs(dFdx(q.x)));
        float sunward = smoothstep(1.,17.,slope);
        float crown = 1.-smoothstep(0.,.006+.009*scar,abs(depth));
        float key = sunward*(.27+.48*face+.25*ledge)+.61*crown;
        vec3 bank = rock*(.27+1.08*relief+.21*ledge);
        bank += vec3(.39,.142,.061)*key*(.46+steps);
        bank = mix(bank,vec3(.75,.317,.261),.12+.48*fan+.2*smoothstep(.06,.26,depth));
        return mix(sky,bank,smoothstep(-aa,aa,depth));
      }
      void main() {
        vec3 ray = normalize(bearing);
        float duo = step(.3,horizon);
        float span = mix(.18,.066-.018*smoothstep(.52,.87,dip),duo);
        float azimuth = atan(ray.x,-ray.z)+mix(.22,0.,duo);
        float elevation = asin(clamp(ray.y,-1.,1.));
        vec2 q = vec2(azimuth*mix(1.92,3.31,duo),(elevation+dip)/span);
        vec3 sky = mix(vec3(1.64,.704,.319),vec3(.266,.535,.838),smoothstep(.45,.89,q.y));
        sky = mix(sky,vec3(.037,.165,.435),smoothstep(.77,1.19,q.y));
        vec2 w = vec2(q.x-time*.0018,q.y+.042*sin(q.x*5.));
        float cloud = airNoise(w*vec2(4.,16.));
        float lace = airNoise(w*vec2(13.,45.)+.6*cloud);
        float curls = airNoise(w*vec2(41.,132.)+lace);
        float cirrus = smoothstep(.5,.84,.61*cloud+.27*lace+.12*curls);
        vec3 vapor = mix(vec3(1.85,.831,.426),vec3(.76,.608,.712),smoothstep(.57,.94,q.y));
        sky = mix(sky,vapor,cirrus*.76);
        vec2 delta = (q-vec2(-.236,.679))*vec2(mix(2.86,.265/span,duo),1.);
        float r = length(delta);
        float halo = exp(-3.45*r);
        sky += vec3(1.56,.792,.287)*halo+vec3(1.3,.803,.392)*exp(-13.*r);
        sky += vec3(4.3,3.82,2.36)*(1.-smoothstep(.088,.097,r))*(1.-.47*cirrus);
        if (q.y<.61) {
          sky = rangeAt(sky,q,17.,.194,.321,vec3(.561,.33,.404));
          sky = rangeAt(sky,q,51.,.109,.328,vec3(.324,.156,.238));
          sky = rangeAt(sky,q,97.,.036,.286,vec3(.169,.066,.109));
        }
        sky += vec3(.583,.254,.097)*halo;
        gl_FragColor = vec4(mix(${valley},sky,smoothstep(.045,.177,q.y)),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
}

function dunes(x,z) {
  const d = Math.max(Math.abs(x)-36,Math.abs(z)-14,0);
  const ripple = Math.sin(.47*z+.089*x+1.6*Math.sin(.13*x+.04*z));
  const wave = Math.sin(.14*z-.037*x+.86*Math.sin(.13*z+.06*x));
  const ridge = .5+.5*Math.sin(.24*z+.054*x+.96*Math.sin(.12*x));
  const edge = Math.abs(z-arroyo(x));
  const bank = smoothstep(edge,.74,2.91);
  const pan = smoothstep(d,0,11);
  const hills = smoothstep(d,11,45);
  const drift = .35+.31*wave+.22*ripple+.61*ridge**3;
  const fan = 1.21+1.16*wave+2.14*ridge**2+.45*Math.sin(.16*x-.21*z);
  const gravel = Math.sin(.88*x+.33*z)*Math.cos(.56*z-.38*x);
  const bed = .36*bank-.53*(1-bank)+.18*gravel;
  const runnel = smoothstep(z,5.97,8.1)*(1-smoothstep(z,8.2,11.6));
  return -.027-.29*runnel*(.91+.24*gravel)+pan*(drift*bank+bed)+hills*fan;
}

function basin() {
  const columns = 80, rows = 74;
  const geo = new THREE.PlaneGeometry(2,2,columns,rows);
  const position = geo.attributes.position;
  const reach = (t,scale) => scale*t + 520*Math.pow(t,13);
  for (let i=0;i<position.count;i++) {
    const x = reach(position.getX(i),64), z = -reach(position.getY(i),49);
    position.setXYZ(i,x,dunes(x,z),z);
  }
  const stride = columns+1;
  const xs = Array.from({length:stride},(_,i)=>position.getX(i));
  const zs = Array.from({length:rows+1},(_,i)=>position.getZ(i*stride));
  geo.computeVertexNormals();
  function cell(axis,value) {
    let low = 0, high = axis.length-1;
    while (high-low>1) {
      const mid = (low+high)>>1;
      if (axis[mid]>value) high = mid;
      else low = mid;
    }
    return low;
  }
  function ground(x,z) {
    const col = cell(xs,x), row = cell(zs,z);
    const u = (x-xs[col])/(xs[col+1]-xs[col]);
    const v = (z-zs[row])/(zs[row+1]-zs[row]);
    const a = row*stride+col;
    const b = position.getY(a+1), c = position.getY(a+stride);
    return u+v<=1 ? position.getY(a)*(1-u-v)+b*u+c*v
      : position.getY(a+stride+1)*(u+v-1)+b*(1-v)+c*(1-u);
  }
  return {geo,ground};
}

const terrainVertex = `
  attribute float shade;
  uniform float foreshorten;
  varying vec3 p,n;
  varying float ao;
  void main() {
    p = position;
    n = normal;
    ao = shade;
    #ifdef USE_INSTANCING
      p = (instanceMatrix*vec4(p,1.)).xyz;
      mat3 basis = mat3(instanceMatrix);
      n = normalize(basis*(normal/vec3(dot(basis[0],basis[0]),dot(basis[1],basis[1]),dot(basis[2],basis[2]))));
    #endif
    vec3 site = p;
    site.xz *= 1.-foreshorten*max(0.,1.-60./max(1.,length(p.xz)));
    gl_Position = projectionMatrix*modelViewMatrix*vec4(site,1.);
  }
`;

const atmosphere = `
  const vec3 sun = normalize(vec3(-.86,.46,-.55));
  uniform sampler2D sceneryDepth;
  vec2 shadowUV(vec3 point) {
    vec2 projected = point.xz-point.y*sun.xz/sun.y;
    vec2 excess = max(vec2(0.),abs(projected)-vec2(${fullResolution}));
    vec2 bend = min(excess,${transition}.);
    projected -= sign(projected)*(1.-vec2(${outerScale}))*(excess-bend+.5*bend*bend/${transition}.);
    return projected/vec2(192.,128.)+.5;
  }
  float occluder(vec2 uv) {
    return texture2D(sceneryDepth,uv).r*25.5-2.;
  }
  float sceneShade(vec3 point) {
    vec2 uv = shadowUV(point);
    float margin = max(abs(uv.x-.5),abs(uv.y-.5));
    float bias = smoothstep(.29,.44,margin);
    return (1.-smoothstep(.483,.5,margin))*smoothstep(.055+.14*bias,.31+.64*bias,occluder(uv)-point.y);
  }
  vec3 desertAir(vec3 color,vec3 p) {
    float d = length(p.xz);
    float sunset = smoothstep(.39,.98,dot(p.xz,vec2(-.84,-.54))/max(1.,d));
    float dust = (1.-smoothstep(.5,12.,p.y))*smoothstep(54.,119.,d);
    vec3 air = mix(vec3(.164,.166,.341),vec3(.621,.282,.22),sunset);
    float haze = .29*smoothstep(43.,123.,d)+.32*smoothstep(91.,157.,d);
    color = mix(color,air,haze);
    color += vec3(.61,.298,.165)*dust*(.13+.34*sunset);
    return mix(color,${valley},smoothstep(112.,${rimDistance}.,d)*(1.-smoothstep(4.,12.,p.y)));
  }
`;

const surface = `
  varying vec3 p,n;
  varying float ao;
  uniform sampler2D grain,photo,normalPhoto;
  uniform vec3 baseColor;
  float noiseAt(vec2 q) { return texture2D(grain,q/256.).r; }
  vec3 albedo(vec3 sampleColor) {
    if (sampleColor.r<.001) return vec3(1.);
    vec3 ratio = (sampleColor+.055)/(baseColor+.055);
    return clamp(pow(ratio,vec3(1.57)),.29,1.88);
  }
  vec3 relief(vec2 uv) {
    vec3 sampleNormal = texture2D(normalPhoto,uv).rgb;
    return sampleNormal.b<.001 ? vec3(0.) : vec3(sampleNormal.rg*2.-1.,0.);
  }
`;

const sandFragment = `
  float castShadow(vec2 uv,float height) {
    return smoothstep(.025,.24,occluder(uv)-height);
  }
  float pebble(vec2 uv) {
    vec2 q = floor(uv);
    vec2 r = fract(uv)-.5;
    float seed = noiseAt(q+.5);
    r += (fract(seed*vec2(13.8,4.3))-.5)*.39;
    float rock = 1.-smoothstep(.07,.26,length(r*vec2(.91,1.29)));
    float shade = 1.-smoothstep(.08,.33,length(r-vec2(.11,.064)));
    return smoothstep(.48,.74,seed)*(rock*(.49-3.7*dot(r,vec2(.86,.55)))-shade*.81);
  }
  void main() {
    vec2 q = p.xz;
    if (length(q)>${rimDistance}.) discard;
    float rolling = noiseAt(q*.089);
    float drift = noiseAt(q*vec2(.25,.52)+1.12*rolling);
    float crust = noiseAt(q*1.43+drift);
    float grit = noiseAt(q*6.8+.43*crust);
    float sandbar = 21.7+2.7*sin(.139*q.x)+1.27*sin(.32*q.x+.56)+.077*q.x;
    float bend = (rolling-.5)*1.14+(drift-.5)*.78+(crust-.5)*.37;
    float creek = q.y-sandbar+bend;
    float fork = creek+4.7*sin(.105*q.x+.37)+2.;
    float flank = abs(q.y+23.+3.7*sin(.118*q.x)+3.1*bend);
    float runnel = abs(q.y-8.17-.55*sin(.23*q.x)-bend);
    float wash = min(min(abs(creek),1.95*abs(fork)),min(flank,2.61*runnel));
    float arroyo = 1.-smoothstep(.55,3.3,wash);
    float channel = 1.-smoothstep(.17,.76,wash);
    float rim = smoothstep(.48,1.05,wash)-smoothstep(1.05,1.88,wash);
    float ripples = q.y*7.8+rolling*9.1+drift*2.8+1.16*q.x+2.3*sin(.47*q.x+.15*q.y);
    float dune = (1.-smoothstep(.5,2.8,fwidth(ripples)))*smoothstep(.19,.66,drift)*(1.-.82*arroyo);
    float ripple = (sin(ripples)+.33*sin(2.*ripples+.51*crust))*dune;
    float gravel = smoothstep(.51,.77,crust+.19*grit)*(.26+.64*arroyo+.4*rolling);
    vec2 uv = q*.084+.032*vec2(rolling,drift);
    vec2 fine = vec2(-q.y,q.x)*.267+.013*crust;
    vec3 photoSand = albedo(texture2D(photo,uv).rgb);
    vec3 coarse = relief(uv);
    vec3 detail = relief(fine);
    vec3 N = normalize(n+coarse.xzy+(.52+.29*gravel)*vec3(detail.y,0.,-detail.x)+vec3(.048,0.,.19)*ripple);
    float key = max(0.,dot(N,sun));
    float coverage = mesaShade(p,drift);
    vec2 depthUV = shadowUV(p);
    vec2 delta = vec2(1./1536.,1./1024.)*(.31+.61*smoothstep(40.,91.,length(q)));
    float shade = .25*(castShadow(depthUV+delta,p.y)+castShadow(depthUV-delta,p.y)
      +castShadow(depthUV+vec2(-delta.x,delta.y),p.y)+castShadow(depthUV+vec2(delta.x,-delta.y),p.y));
    shade *= 1.-smoothstep(.483,.5,max(abs(depthUV.x-.5),abs(depthUV.y-.5)));
    coverage = max(max(coverage,shade),passingShade(p));
    vec2 scatter = mat2(.87,.49,-.49,.87)*q*1.83+.45*vec2(rolling,drift);
    float chips = pebble(scatter)*(1.-smoothstep(.37,.92,max(fwidth(q.x),fwidth(q.y))*1.83));
    float fans = smoothstep(.42,.81,rolling*.72+drift*.28);
    float silt = smoothstep(.28,.79,noiseAt(q*vec2(.032,.073)+.28*bend)+.14*ripple);
    float trail = noiseAt(vec2(q.x*.39+.081*q.y,q.y*2.13+.26*q.x+2.3*rolling));
    float lag = smoothstep(.43,.83,.67*trail+.33*crust)*(.34+.66*arroyo);
    vec3 mineral = mix(vec3(.804,.387,.174),vec3(.593,.193,.093),fans);
    mineral = mix(mineral,vec3(.83,.499,.242),silt*.54);
    mineral = mix(mineral,vec3(.389,.117,.079),arroyo);
    mineral += rim*vec3(.21,.088,.039)+channel*vec3(.19,.09,.047);
    mineral = mix(mineral,vec3(.226,.086,.062),lag*.48);
    float textureDepth = .78+.32*rolling+.29*(drift-.5)+.21*(crust-.5)+.34*(grit-.5);
    mineral *= photoSand*max(.25,textureDepth-.38*gravel+chips*(.38+.53*gravel));
    vec3 light = vec3(.325,.394,.668)+key*vec3(2.21,1.82,1.34);
    vec3 sand = mineral*mix(light,vec3(.155,.228,.47)+key*.22,coverage);
    sand += coverage*vec3(.035,.023,.071);
    gl_FragColor = vec4(mix(desertAir(sand,p),${valley},smoothstep(125.,${rimDistance}.,length(q))),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function desert(kit,grain,mesas,radius,draw) {
  const foreshorten = {value:0};
  daybreak(kit,grain,foreshorten);
  const aerostats = balloons(kit,foreshorten);
  let depths;
  const get = scenerySet('basin',()=>{
    const {geo:dunes,ground} = basin();
    const cliffs = sandstone(draw,ground);
    const {geometry:brush,rocks} = thicket(draw,ground);
    depths = sunDepth(shadowCaster(cliffs),shadowCaster(brush),rocks);
    const parts = {dunes,cliffs,brush,wind:windSheets(draw,ground)};
    rocks.forEach(({shape,sites},i)=>{
      const matrices = new Float32Array(sites.length*16);
      sites.forEach((matrix,j)=>matrix.toArray(matrices,j*16));
      parts['rock'+i] = shape;
      parts['sites'+i] = matrices;
    });
    return parts;
  });
  const cliffs = get('cliffs');
  depths ??= sunDepth();
  kit.release(()=>depths.dispose());
  const light = atmosphere+shadowShader+mesaShadows;
  const shadows = {
    sceneryDepth:{value:depths},
    grain:{value:grain},mesas:{value:mesas},radius:{value:radius},offsetXZ:{value:new THREE.Vector2()},
    ...(shadowUniforms(kit) ?? {depths:{value:null},reveal:{value:0}}),
  };
  function terrain(name,color,fragment) {
    return new THREE.ShaderMaterial({
      vertexShader:terrainVertex,fragmentShader:light+surface+balloonShade+fragment,
      uniforms:{
        ...shadows,aerostats,foreshorten,baseColor:{value:new THREE.Vector3(...color)},
        photo:{value:kit.textures?.acquire?.(name) ?? null},
        normalPhoto:{value:kit.textures?.acquire?.(name+'-relief') ?? null},
      },
    });
  }
  const rock = terrain('sandstone',[.484,.316,.192],cliffFragment);
  decor(kit,'Painted cliffs',cliffs,rock);
  decor(kit,'Painted dunes',get('dunes'),terrain('arid',[.502,.342,.269],sandFragment));
  decor(kit,'Yucca and scree',get('brush'),new THREE.ShaderMaterial({
    uniforms:{...shadows,aerostats},side:THREE.DoubleSide,vertexShader:brushVertex,
    fragmentShader:light+balloonShade+brushFragment,
  }));
  for (const i of [0,1]) decor(kit,'Alluvial talus',get('rock'+i),rock,get('sites'+i));
  wind(kit,grain,get('wind'));
  flock(kit);
}
