import { prepareLayout } from './scene-view.js';
import * as THREE from 'three';
import { optionalScenery, scenerySet } from './scenery.js';
import { architecture } from './architecture.js';
import { sandstone, cliffFragment } from './canyon-cliffs.js';
import { bedrock } from './canyon-shelves.js';
import { thicket, arroyo, runnel, brushVertex, brushFragment } from './canyon-brush.js';
import { grainSampling } from './canyon-rock.js';
import { shadowShader, shadowUniforms, emptyShadowUniforms } from './canyon-rock-shadow.js';
import { sunDepth, mesaShadows, surveyShadows } from './canyon-shadows.js';
import { backdrop, lastScenery, skyPlane } from './firmament.js';
import { artwork } from './artwork.js';
import { leafLanes, windblownLeaves } from './canyon-leaves.js';
import { balloons, balloonShade } from './canyon-balloon.js';
import { layers, ownMaterial, separate } from './crossing.js';

function decor(kit, name, geometry, material, sites) {
  const mesh = sites ? new THREE.InstancedMesh(geometry, material, typeof sites==='number' ? sites : sites.length/16) : new THREE.Mesh(geometry, material);
  if (typeof sites==='number') mesh.frustumCulled = false;
  else if (sites) mesh.instanceMatrix.array.set(sites);
  mesh.userData.light = true;
  mesh.raycast = () => {};
  mesh.name = name;
  kit.root.add(mesh);
  return mesh;
}

function windSheets(draw,ground) {
  const vertices = [], coords = [], seeds = [], travel = [], indices = [];
  const supply = [], burial = .27;
  for (let i=0;i<13;i++) {
    const x = draw()*95-52, z = (i%2 ? -1 : 1)*(18+draw()*14);
    const width = 13+15*draw(), height = 1.4+3.1*draw();
    const slope = draw()*.43-.17;
    const length = width+15, spans = Math.ceil(length);
    for (let j=0;j<=spans;j++) {
      const u = j/spans;
      const sx = x+(u-.5)*length;
      const sz = z+(sx-x)*slope+1.24*Math.sin(6*u+i);
      const foot = ground(sx,sz)-burial;
      const k = seeds.length;
      let dust = 255;
      if (j) {
        const prev = 3*(k-2);
        const dx = sx-vertices[prev], dz = sz-vertices[prev+2];
        const mid = ground(sx-dx*.5,sz-dz*.5)-burial;
        const grade = 2*Math.max(Math.abs(foot-mid),Math.abs(vertices[prev+1]-mid))/Math.hypot(dx,dz);
        dust = Math.round(255*(1-smoothstep(grade,.32,.7)));
        supply[k-1] = supply[k-2] = Math.min(supply[k-2],dust);
        indices.push(k-2,k,k-1,k-1,k,k+1);
      }
      for (const v of [0,1]) {
        vertices.push(sx+.35*height*v,foot+height*v,sz+.12*height*v);
        supply.push(dust);
        travel.push(15/width);
        coords.push(u,v);
        seeds.push(i);
      }
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('uv',new THREE.Float32BufferAttribute(coords,2));
  geometry.setAttribute('seed',new THREE.Float32BufferAttribute(seeds,1));
  geometry.setAttribute('travel',new THREE.Float32BufferAttribute(travel,1));
  geometry.setAttribute('supply',new THREE.Uint8BufferAttribute(supply,1,true));
  geometry.setIndex(indices);
  return geometry;
}

function wind(kit,grain,geometry) {
  const gusts = decor(kit,'Crosswind',geometry,new THREE.ShaderMaterial({
    uniforms: {grain:{value:grain},time:kit.phase.time},
    transparent:true, depthWrite:false, side:THREE.DoubleSide, forceSinglePass:true,
    vertexShader:`
      attribute float seed,travel,supply;
      varying vec2 coord;
      varying vec3 p;
      varying float strength;
      uniform float time;
      void main() {
        coord = uv;
        p = position;
        float wave = fract(time*.161+seed*.618);
        strength = supply*smoothstep(0.,.2,wave)*(1.-smoothstep(.69,1.,wave));
        coord.x += (uv.x-wave)*travel;
        p.y += uv.y*.74*sin(seed+uv.x*8.-3.*time);
        p.z += uv.y*.32*sin(seed+time*1.8);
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
        float density = texture2D(grain,q*vec2(.0028,.007)).r;
        float plume = texture2D(grain,q*vec2(.008,.024)+density*.003).r;
        float grit = texture2D(grain,q*vec2(.012,.051)).r;
        float soften = 1.-smoothstep(.16,.5,abs(coord.x-.5));
        float lift = 1.-smoothstep(.08,.55+.44*density,coord.y);
        float a = strength*soften*lift*smoothstep(0.,.09,coord.y)*smoothstep(.42,1.24,density+.42*plume+.19*grit);
        gl_FragColor = vec4(1.08,.54,.25,a*.22);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  gusts.frustumCulled = false;
}

const { smoothstep } = THREE.MathUtils;

const rimDistance = 132;
const fullResolution = [52,40];
const outerScale = [.41,.21];
const transition = 10;

const straight = .0625;

function shadowInset(distance,axis) {
  const excess = Math.max(0,Math.abs(distance)-fullResolution[axis]);
  const bend = Math.min(excess,transition);
  return Math.sign(distance)*(1-outerScale[axis])*(excess-bend+.5*bend*bend/transition);
}

function shadowCaster(geometry) {
  const points = Array.from(geometry.attributes.position.array), index = [], halves = new Map();
  const cast = [[0,.86/.46],[2,.55/.46]];
  const inset = (i,axis)=>{ const [side,lean]=cast[axis]; return shadowInset(points[3*i+side]+lean*points[3*i+1],axis); };
  function halfway(a,b) {
    const key = a<b ? a*2**26+b : b*2**26+a;
    if (!halves.has(key)) {
      const m = points.length/3;
      for (let k=0;k<3;k++) points.push((points[3*a+k]+points[3*b+k])/2);
      const bent = [0,1].some(axis=>Math.abs(inset(m,axis)-(inset(a,axis)+inset(b,axis))/2)>straight);
      if (!bent) points.length -= 3;
      halves.set(key,bent ? m : -1);
    }
    return halves.get(key);
  }
  const waiting = [];
  for (let i=0;i<geometry.index.array.length;i+=3) {
    waiting.push(geometry.index.array.slice(i,i+3));
    while (waiting.length) {
      const [a,b,c] = waiting.pop(), sides = [halfway(a,b),halfway(b,c),halfway(c,a)];
      const cut = sides.findIndex(m=>m>=0);
      if (cut<0) index.push(a,b,c);
      else {
        const corners = [a,b,c], from = corners[cut], to = corners[(cut+1)%3], apex = corners[(cut+2)%3], m = sides[cut];
        waiting.push([from,m,apex],[m,to,apex]);
      }
    }
  }
  const position = new THREE.Float32BufferAttribute(points,3);
  for (let i=0;i<position.count;i++) {
    const across = inset(i,0), along = inset(i,1);
    position.setX(i,position.getX(i)-across);
    position.setZ(i,position.getZ(i)-along);
  }
  return {attributes:{position},index:{array:index}};
}

const skyReach = 32;
const skyParallax = .075;

function skyDepth(seated,{tabletop,gentle}) {
  return tabletop && gentle ? Math.min(skyReach,seated*skyParallax/(1-skyParallax)) : skyReach;
}

function daybreak(kit,grain,foreshorten) {
  const plane = skyPlane();
  const dip = {value:.24}, heading = {value:0};
  const direction = {value:new THREE.Vector2(0,-1)};
  prepareLayout(kit,eye=>{
    const seat = plane.place(kit.phase,skyDepth,()=>lastScenery(kit.root,'Painted dunes'));
    if (seat) eye = kit.root.worldToLocal(seat);
    heading.value = kit.root.rotation.y;
    if (kit.phase.folded) direction.value.set(-eye.x,-eye.z).normalize();
    else direction.value.set(0,0);
    const distance = Math.hypot(eye.x,eye.z)+rimDistance;
    foreshorten.value = kit.phase.folded ? .58*smoothstep(Math.atan2(eye.y-3,distance),.49,.84) : 0;
    dip.value = Math.atan2(eye.y-3,distance-(rimDistance-60)*foreshorten.value);
  });
  kit.sky = new THREE.ShaderMaterial({
    uniforms:{...plane.uniforms,grain:{value:grain},time:kit.phase.time,horizon:{value:.003},dip,heading},
    side:THREE.BackSide,depthWrite:false,
    vertexShader:`
      ${backdrop}
      varying vec3 bearing;
      void main() {
        bearing = skyRay(position);
        vec4 clip = projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position = clip.xyww;
      }
    `,
    fragmentShader:`
      uniform float time,horizon,dip,heading;
      uniform sampler2D grain;
      varying vec3 bearing;
      float airNoise(vec2 p) {
        vec2 t = fract(p);
        return textureLod(grain,(floor(p)+t*t*(3.-2.*t)+.5)/256.,0.).r;
      }
      vec4 rangeAt(bool visible,vec2 q,float seed,float base,float rise,vec3 rock,vec4 env,vec2 bend,vec2 sunDir,vec2 dir) {
        float glow = env.x, warmth = env.y, hazeAmt = env.z, mistLift = env.w;
        vec2 path = bend;
        const float maxHeight = 1.032;
        const float widthScale = .45;
        const float maxAA = .009;
        const float edgePad = maxAA+maxAA/widthScale+.001;
        float depth = -1.;
        float headland, spur, tooth, fleck, wall, tier;
        if (q.y<=base+rise*maxHeight+edgePad && (visible || q.y>=base-edgePad)) {
          headland = airNoise(path*4.2+seed);
          spur = airNoise(path*13.3+vec2(headland,seed+1.));
          tooth = airNoise(path*61.+seed+2.);
          fleck = airNoise(path*181.+seed+3.);
          float mass = .63*headland+.31*spur+.06*tooth;
          wall = smoothstep(.51,.60,mass);
          tier = smoothstep(.69,.77,mass+.12*(spur-.5));
          float stack = smoothstep(.73,.80,spur+.19*tooth);
          float ridge = base+rise*(.4*mass+.29*wall+.13*tier+.13*stack+.043*tooth+.038*fleck);
          depth = ridge-q.y;
        }
        float aa = clamp(widthScale*fwidth(depth),.001,maxAA);
        if (visible && depth>-aa) {
          float fan = smoothstep(.075,.22,depth+.035*(spur-.5));
          float cap = 1.-smoothstep(.003,.034,depth);
          float bed = q.y+.012*headland+.007*spur+.004*tooth;
          vec2 tangent = vec2(dir.y,dir.x);
          vec2 radial = vec2(dir.x,-dir.y);
          vec2 gully = path+tangent*(.028*bed+.023*fan*(spur-.5));
          float ledge = airNoise(gully*54.+radial*(bed*65.)+seed);
          float crack = airNoise(gully*260.+radial*(bed*96.)+.83*ledge);
          vec2 column = gully*72.+radial*(bed*5.7)+seed+.13*ledge;
          float plane = airNoise(column);
          float planeShift = airNoise(column+tangent*.46);
          float cut = airNoise(gully*210.+.38*crack+radial*(bed*22.)+seed);
          float course = abs(fract(bed*15.+.18*ledge)-.5)+.42*abs(fract(bed*31.+.13*plane)-.5)-.355;
          float lip = smoothstep(.06,.24,course)*(1.-.78*fan);
          float undercut = smoothstep(.06,.24,-course)*(1.-.74*fan);
          float slopeX = clamp((plane-planeShift)*4.1+(cut-.5)*2.5+(crack-.5)*.64,-1.68,1.68)*(1.-.42*fan);
          float slopeY = mix(.15,.54,fan)+.22*lip+.24*cap;
          float ndl = (sunDir.x+slopeX*sunDir.y+slopeY*.46)*inversesqrt(1.+slopeX*slopeX+slopeY*slopeY);
          float lit = smoothstep(-.34,.68,ndl);
          float strata = .44*plane+.39*ledge+.17*cut;
          vec3 ochre = mix(rock*vec3(.86,.74,.78),rock*vec3(1.52,1.14,.70),smoothstep(.24,.76,ledge+.18*(plane-.5)))+rock*vec3(.36,.28,.19)*lip*smoothstep(.32,.78,crack);
          ochre *= .74+.34*strata+.11*crack-.27*undercut-.15*smoothstep(.66,.92,cut)*(1.-.55*fan);
          vec3 bank = mix(ochre*mix(vec3(.37,.31,.58),vec3(.54,.39,.53),warmth)+vec3(.028,.017,.038),ochre*(vec3(.38,.33,.50)+vec3(1.1,.67,.38)*lit),.25+.75*lit);
          bank = mix(bank,mix(rock*vec3(.60,.39,.44),rock*vec3(1.18,.68,.38),(.28+.72*lit)*(.58+.42*warmth)),fan*(.50+.20*ledge));
          float edge = (1.-smoothstep(0.,.0045+.004*fleck,depth))*(.45+.55*wall+.28*tier);
          float brow = (1.-smoothstep(.002,.024,depth))*(.35+.65*lip)*smoothstep(-.38,.45,ndl+.52*glow);
          bank += mix(vec3(.92,.44,.25),vec3(1.94,.96,.36),clamp(glow+.42*warmth,0.,1.))*(edge*(.14+.43*glow+.18*lit)+brow*(.13+.26*glow));
          vec3 dust = (mix(vec3(.415,.27,.455),vec3(.78,.408,.354),warmth)+vec3(.53,.24,.06)*glow)*mistLift;
          bank = mix(bank,dust,clamp(hazeAmt+.19*fan*mistLift+.13*glow*mistLift-.04*cap-.068*cut,0.,.72));
          return vec4(bank,smoothstep(-aa,aa,depth));
        }
        return vec4(0.);
      }
      vec3 badlands(vec2 q,vec3 bank,float glow,float warmth,vec2 sunDir,vec2 dir) {
        vec2 flatQ = dir*(86.-17.*q.y);
        float shelf = airNoise(flatQ);
        float cover = (1.-smoothstep(-.10,.116,q.y+.055*(shelf-.5)))*.66;
        if (cover==0.) return bank;
        float wash = airNoise(flatQ*2.7+vec2(.48*shelf,.34*shelf));
        float ravine = airNoise(flatQ*5.8+.36*wash+1.4*shelf);
        float bench = smoothstep(.34,.74,shelf+.24*wash);
        float stepLip = smoothstep(.46,.62,wash+.18*(ravine-.5));
        float lit = smoothstep(-.4,.7,sunDir.x+.35*(stepLip-.5));
        vec3 sand = mix(vec3(.20,.11,.18),vec3(.74,.33,.18),.24+.46*bench+.30*stepLip)*(.72+.38*lit+.15*(ravine-.5));
        sand += vec3(.48,.21,.08)*(glow*.75+.25*warmth)*(.45+.55*stepLip);
        return mix(bank,sand,cover);
      }
      void main() {
        vec3 ray = normalize(bearing);
        float duo = step(.3,horizon);
        float span = mix(.18,.066-.018*smoothstep(.52,.87,dip),duo);
        float azimuth = atan(ray.x,-ray.z)+heading+mix(.22,0.,duo);
        vec2 dir = vec2(sin(azimuth),cos(azimuth));
        vec2 compass = vec2(dir.x,1.-dir.y)*mix(1.92,3.31,duo);
        float elevation = asin(clamp(ray.y,-1.,1.));
        vec2 q = vec2(compass.x,(elevation+dip)/span);
        vec2 sunDir = vec2(.842*dir.x-.539*dir.y,-(.842*dir.y+.539*dir.x));
        vec2 delta = vec2((compass.x+.323)*mix(2.86,.265/span,duo),q.y-.662);
        float glow = exp(-2.25*length(vec3(delta*vec2(.58,1.32),1.55*(compass.y-.015))));
        float warmth = 1.-smoothstep(.08,4.6,compass.y);
        vec4 front, middle, distant;
        bool openSky = true;
        if (q.y<.77) {
          float spire = 0., thumb = 0.;
          if (q.x>-.40 && q.x<-.31) {
            float flankNoise = airNoise(vec2(54.*q.x,12.));
            float flank = abs(q.x+.365+.006*flankNoise);
            spire = .166*(1.-smoothstep(.011,.025,flank))*(.68+.32*(1.-smoothstep(.008,.016,flank)))*warmth;
            thumb = .126*(1.-smoothstep(.003,.012,abs(q.x+.331+.003*flankNoise)))*warmth;
          }
          front = rangeAt(true,q,97.,.016,.274,vec3(.36,.15,.12),vec4(glow,warmth,.31,.68),compass,sunDir,dir);
          middle = rangeAt(front.a<1.,q,10.,.157+spire+thumb,.328,vec3(.44,.18,.145),vec4(glow,warmth,.41,.91),compass,sunDir,dir);
          distant = rangeAt(front.a<1. && middle.a<1.,q,28.,.245,.328,vec3(.58,.25,.21),vec4(glow,warmth,.58,1.24),compass,sunDir,dir);
          openSky = front.a<1. && middle.a<1. && distant.a<1.;
        }
        vec3 sky = vec3(0.);
        if (openSky) {
          float r = length(vec3(delta,1.87*(compass.y-.015)));
          float corona = exp(-12.*r);
          float canopy = exp2(-mix(.325,.21,duo)*max(q.y,.03));
          vec2 dome = dir*(14.9*canopy)+vec2(-.0045,.0016)*time;
          vec2 wind = vec2(dome.x*.94-dome.y*.34,(dome.x*.34+dome.y*.94)*1.48);
          float billow = airNoise(wind*vec2(1.63,1.9)-time*.0022);
          float sunBillow = airNoise((wind+vec2(-.08,.084))*vec2(1.63,1.9)-time*.0022);
          vec2 swirl = wind+vec2(.106*billow+.032*sin(3.2*wind.y),.15*billow-.027*cos(2.8*wind.x));
          float cloud = airNoise(swirl*vec2(4.6,5.8));
          float lace = airNoise(swirl*vec2(11.8,14.8)+.84*cloud-.32*billow);
          float curls = airNoise(swirl*31.+lace+.82*cloud);
          float deck = smoothstep(.38,.814,.47*billow+.28*cloud+.16*lace+.09*curls)*smoothstep(.28,.56,q.y);
          float wisp = smoothstep(.52,.81,.32*billow+.32*cloud+.36*lace)*smoothstep(.52,1.12,q.y);
          float cirrus = clamp(deck+.46*wisp*(1.-.55*deck),0.,1.);
          float cloudLit = clamp(.46+1.83*(billow-sunBillow)+.37*(lace-.5)+.24*(curls-.5)-.32*(cloud-.5),0.,1.);
          float h = q.y-.072*glow+.028*(cloud-.5);
          vec3 horizonGlow = mix(mix(vec3(.86,.44,.47),vec3(.76,.44,.54),smoothstep(-.15,.92,-sunDir.x)*.36),vec3(1.52,.68,.26),warmth);
          sky = mix(horizonGlow,mix(vec3(.44,.38,.60),vec3(.92,.50,.48),warmth*.82),smoothstep(.28,.65,h));
          sky = mix(sky,mix(vec3(.13,.33,.67),vec3(.24,.45,.79),warmth*.45),smoothstep(.56,.96,h));
          sky = mix(sky,vec3(.049,.15,.346),smoothstep(.86,1.42,h));
          float limb = max(0.,1.-max(0.,q.y-.20)*1.35);
          sky += vec3(.54,.25,.16)*limb*limb*limb*(.26+.74*warmth);
          vec3 cloudLitCol = mix(mix(vec3(.91,.69,.68),vec3(1.76,.91,.51),clamp(warmth*.76+glow*.55,0.,1.)),vec3(.88,.70,.78),smoothstep(.80,1.42,h)*.46);
          vec3 vapor = mix(mix(vec3(.14,.21,.37),vec3(.41,.27,.43),clamp(warmth*.65+glow*.35,0.,1.)),cloudLitCol,smoothstep(.21,.92,cloudLit));
          float silver = cirrus*(1.-smoothstep(.45,.72,billow+.16*lace))*(.12+.58*cloudLit);
          sky = mix(sky,vapor,cirrus*(.81-.38*smoothstep(.65,1.3,h)))+vec3(1.26,.60,.24)*silver*(.24+.76*warmth+.56*glow);
          sky += vec3(1.24,.56,.18)*glow*.78+vec3(1.95,1.06,.38)*corona*.86;
          float sun = 1.-smoothstep(.071,.080,r);
          vec3 disk = mix(vec3(2.85,1.28,.35),vec3(4.36,3.68,1.76),smoothstep(-.08,.062,delta.y));
          sky = mix(sky,disk,sun*(1.-.46*cirrus));
        }
        if (q.y<.77) {
          sky = mix(sky,distant.rgb,distant.a);
          sky = mix(sky,middle.rgb,middle.a);
          sky = mix(sky,front.rgb,front.a);
          if (q.y<.17) sky = badlands(q,sky,glow,warmth,sunDir,dir);
          sky = mix(sky,vec3(.25,.19,.30),.28*(1.-warmth)*(1.-smoothstep(.20,.50,q.y)));
        }
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
  return direction;
}

function dunes(x,z) {
  const d = Math.max(Math.abs(x)-36,Math.abs(z)-14,0);
  const ripple = Math.sin(.47*z+.089*x+1.6*Math.sin(.13*x+.04*z));
  const wave = Math.sin(.14*z-.037*x+.86*Math.sin(.13*z+.06*x));
  const ridge = .5+.5*Math.sin(.24*z+.054*x+.96*Math.sin(.12*x));
  const waterline = arroyo(x);
  const edge = Math.abs(z-waterline);
  const bank = smoothstep(edge,.74,2.91);
  const pan = smoothstep(d,0,11);
  const hills = smoothstep(d,11,45);
  const drift = .35+.31*wave+.22*ripple+.61*ridge**3;
  const fan = 1.21+1.16*wave+2.14*ridge**2+.45*Math.sin(.16*x-.21*z);
  const gravel = Math.sin(.88*x+.33*z)*Math.cos(.56*z-.38*x);
  const bed = .36*bank-.53*(1-bank)+.18*gravel;
  const scour = smoothstep(z,5.97,8.1)*(1-smoothstep(z,8.2,11.6));
  const sand = -.027-.29*scour*(.91+.24*gravel)+pan*(drift*bank+bed)+hills*fan;
  const channel = Math.abs(z-runnel(x));
  const cut = (1-smoothstep(channel,.28,1.91))*(1-smoothstep(Math.abs(x),33,40));
  const rise = Math.max(0,z-14);
  const rim = smoothstep(edge,.6,1.93)*(1-smoothstep(z,waterline,waterline+2.2));
  const rib = smoothstep(.71*ripple+.29*gravel,-.62,.24);
  const scarp = Math.min(2.5,.294*rise)*(.82+.18*rib);
  const side = Math.abs(z-waterline+4.7*Math.sin(.105*x+.37)+2);
  const splice = (1-smoothstep(side,.34,1.58))*smoothstep(z,14,16.4);
  const flood = (1-smoothstep(edge,.49,2.25))*smoothstep(z,14.5,17.3);
  const south = Math.abs(z-(33.6+1.13*Math.sin(.18*x)+.57*ripple));
  const braid = smoothstep(x,-9,7)*(1-smoothstep(x,36,45));
  const terrace = sand+rim*Math.max(0,scarp-sand)*smoothstep(rise,0,1.1);
  const notch = Math.max(.77*splice,flood)*(1-smoothstep(Math.abs(x),40,49));
  const dry = terrace-notch*(terrace+1.64-.17*gravel)-cut*(1.21+.22*ripple+.13*gravel);
  return dry-braid*(1-smoothstep(south,.91,3.52))*(dry+1.49+.18*gravel);
}

const columns=80,rows=74,margin=9,apron=5;
const centerX=columns/2,centerZ=rows/2,coreX=centerX-margin,coreZ=centerZ-margin;

function basinFaces(geo) {
  const stride=columns+1, left=19, right=61, top=28, bottom=40;
  const plane=geo.index.array;
  const faces=[],banks=[];
  for(let index=0;index<plane.length;index+=6){
    const cell=index/6;
    const u=cell%columns, v=Math.floor(cell/columns);
    const ring=Math.max(Math.abs(u+.5-centerX)-coreX,Math.abs(v+.5-centerZ)-coreZ);
    if(ring>1 && ring<apron+1) continue;
    if(u>=left && u<right && v>=top && v<bottom) continue;
    for(let j=0;j<6;j++) {
      const id=plane[index+j];
      faces.push(id);
      if (ring<0 && v>bottom) banks.push(id);
    }
  }
  for (let ring=1;ring<=apron;ring++) {
    const w=coreX+ring,h=coreZ+ring;
    const inner=ring===1 ? 1 : 3, outer=ring===apron ? 1 : 3;
    for (const [u,v,step,half] of [[-w,-h,1,w],[w,-h,stride,h],[w,h,-1,w],[-w,h,-stride,h]]) {
      let a=(centerZ+v)*stride+centerX+u;
      let b=a+Math.sign(v)*stride+Math.sign(u);
      if (inner>1) {
        const p = geo.attributes.position;
        for (let k=inner;k<2*half;k+=inner) {
          const at=a+step*k;
          p.setY(at,Math.min(p.getY(at),p.getY(at-step),p.getY(at+step)));
        }
      }
      let i=0,j=0;
      while (i<2*half || j<2*(half+1)) {
        const di=Math.min(inner,2*half-i),dj=Math.min(outer,2*(half+1)-j);
        if ((i+di*.5)*(half+1)<(j+dj*.5)*half) {
          faces.push(a,a+step*di,b);
          a+=step*di;
          i+=di;
        } else {
          faces.push(b,a,b+step*dj);
          b+=step*dj;
          j+=dj;
        }
      }
    }
  }
  const center=(top+bottom)/2*stride+centerX;
  for(let u=left;u<right;u++){
    const a=top*stride+u,b=bottom*stride+u;
    faces.push(a,center,a+1,b,b+1,center);
  }
  for(let v=top;v<bottom;v++){
    const a=v*stride+left,b=v*stride+right;
    faces.push(a,a+stride,center,b,center,b+stride);
  }
  geo.setIndex(faces);
  return {attributes:geo.attributes,index:{array:banks}};
}

function sandHeight(geometry) {
  const height=bedrock(geometry,'basin/dunes-grid');
  return (x,z)=>{
    const y=height(x,z);
    return y===-Infinity ? dunes(x,z) : y;
  };
}

function caprock(cliffs,ground) {
  const ledges=bedrock(cliffs,'basin/cliffs-grid');
  return (x,z)=>Math.max(ground(x,z),ledges(x,z));
}

function basin() {
  const geo = new THREE.PlaneGeometry(2,2,columns,rows);
  const position = geo.attributes.position;
  const stride = columns+1;
  const reach = (t,scale) => scale*t + 520*Math.pow(t,13);
  const {sin,cos,hypot,atan2} = Math;
  const xAt = u=>reach(u/centerX,64);
  const zAt = v=>reach(v/centerZ,49)+9*Math.sign(v)*Math.max(0,Math.abs(v)-coreZ+1);
  const xs = Array.from({length:stride},(_,i)=>xAt(i-centerX));
  const zs = Array.from({length:rows+1},(_,i)=>zAt(i-centerZ));
  const radii = [0,0,0,104,113,120,125,127,130,135];
  const relief = [0,0,0,.04,.17,.38,.62,1,.975,0];
  for (let i=0;i<position.count;i++) {
    const u = i%stride-centerX, v = Math.floor(i/stride)-centerZ;
    const ring = Math.max(Math.abs(u)-coreX,Math.abs(v)-coreZ);
    let x = xs[u+centerX], z = zs[v+centerZ];
    if (ring<=0) {
      position.setXYZ(i,x,dunes(x,z),z);
      continue;
    }
    const s = u/(coreX+ring), t = v/(coreZ+ring);
    x = xAt(s*coreX);
    z = zAt(t*coreZ);
    const d = hypot(x,z), blend = Math.min(1,ring/3);
    const a = atan2(x/d*(1-blend)+s*blend,-z/d*(1-blend)-t*blend);
    const spur = sin(13*a+1.7*cos(7*a))+.48*sin(37*a)+.32*sin(83*a);
    const saddle = 1-smoothstep(Math.abs(a+.135),.18,.34);
    const r = ring<4 ? d+(104-d)*blend : radii[ring]+2*spur-4.7*saddle;
    if ((ring===1 || ring>apron+1) && s===t && Math.abs(s)===1) {
      const corner = s<0 ? i : i-stride-1;
      const start = 6*(corner-Math.floor(corner/stride));
      geo.index.array.set([corner,corner+stride,corner+stride+1,corner,corner+stride+1,corner+1],start);
    }
    x = r*sin(a);
    z = -r*cos(a);
    const mass = .5+.24*sin(9*a-.8)+.19*cos(17*a)+.16*spur;
    const tower = smoothstep(mass,.36,.69);
    const crown = sin(7*a+.3)-.6*cos(12*a+1.62);
    const peak = 6.2+3.9*mass-2.65*saddle+(1-saddle)*(3.68*tower+1.12*crown)+.79*sin(97*a);
    const low = 6.8+4*mass-3.4*saddle+5*(1-saddle)*smoothstep(mass,.52,.64)+1.2*sin(97*a);
    const height = ring===margin ? -3.2 : dunes(x,z)*(1-smoothstep(r,111,129))
      +(ring<=4 ? low : peak)*relief[ring]*(.89+.11*saddle)+(ring>4 ? .67*sin(ring*1.37+12*a)+.87*cos(21*a+ring*.57) : 0);
    position.setXYZ(i,x,height,z);
  }
  const banks=basinFaces(geo);
  geo.computeVertexNormals();
  geo.deleteAttribute('uv');
  const ground=sandHeight(geo);
  function cavities(surface) {
    const tops=new Float32Array(position.count),shade=new Uint8Array(position.count);
    for (let j=margin;j<=rows-margin;j++) for (let i=margin;i<=columns-margin;i++) {
      const k=j*stride+i;
      tops[k]=surface(xs[i],zs[j]);
    }
    const adjacent=[-stride-1,-stride,-stride+1,-1,1,stride-1,stride,stride+1];
    for (let j=margin+1;j<rows-margin;j++) for (let i=margin+1;i<columns-margin;i++) {
      const k=j*stride+i,y=position.getY(k);
      let weight=0;
      for (const offset of adjacent) {
        const other=k+offset;
        const rise=Math.max(0,tops[other]-y);
        const run=Math.hypot(position.getX(other)-xs[i],position.getZ(other)-zs[j]);
        weight+=rise/Math.hypot(run,rise);
      }
      shade[k]=Math.round(255*Math.min(1,.24*weight+.42*smoothstep(tops[k]-y,0,1.7)));
    }
    geo.setAttribute('shade',new THREE.Uint8BufferAttribute(shade,1,true));
  }
  return {geo,ground,banks,cavities};
}

const terrainVertex = `
  attribute float shade;
  uniform float foreshorten;
  uniform vec2 direction;
  varying vec3 p,n,receiver;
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
    receiver = p;
    float radius = length(p.xz);
    float front = dot(p.xz,direction);
    float bend = smoothstep(-11.,73.,front);
    receiver.xz *= 1.-bend*foreshorten*max(0.,1.-60./max(1.,radius));
    float skirt = dot(direction,direction)*(1.-smoothstep(-35.,43.,front))*smoothstep(94.,136.,radius);
    receiver.xz *= 1.+skirt*.68;
    receiver.y *= 1.-skirt*.84;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(receiver,1.);
  }
`;

const atmosphere = `
  const vec3 sun = normalize(vec3(-.86,.46,-.55));
  uniform sampler2D sceneryDepth;
  uniform vec4 clearShade;
  vec2 shadowUV(vec3 point) {
    vec2 projected = point.xz-point.y*sun.xz/sun.y;
    vec2 excess = max(vec2(0.),abs(projected)-vec2(${fullResolution}));
    vec2 bend = min(excess,${transition}.);
    projected -= sign(projected)*(1.-vec2(${outerScale}))*(excess-bend+.5*bend*bend/${transition}.);
    return projected/vec2(192.,128.)+.5;
  }
  float occluder(vec2 uv) {
    return textureLod(sceneryDepth,uv,0.).r*25.5-2.;
  }
  float sceneShade(vec3 point,float penumbra) {
    vec2 uv = shadowUV(point);
    float margin = max(abs(uv.x-.5),abs(uv.y-.5));
    if (margin>=.5 || (point.y>-2.055 && uv.x>=clearShade.x && uv.x<=clearShade.z && uv.y>=clearShade.y && uv.y<=clearShade.w)) return 0.;
    float bias = smoothstep(.29,.44,margin);
    return (1.-smoothstep(.483,.5,margin))*smoothstep(.055+.14*bias,.31+.64*bias+penumbra,occluder(uv)-point.y);
  }
  vec3 desertAir(vec3 color,vec3 p) {
    float d = length(p.xz);
    if (d<=46.) return color;
    float sunset = smoothstep(.39,.98,dot(p.xz,vec2(-.84,-.54))/max(1.,d));
    float dust = (1.-smoothstep(.4,7.4,p.y))*smoothstep(60.,122.,d);
    vec3 air = mix(vec3(.205,.188,.378),vec3(.78,.375,.252),sunset);
    float haze = (.23*smoothstep(46.,126.,d)+.44*smoothstep(98.,154.,d))*(1.-.28*smoothstep(5.,18.,p.y));
    color = mix(color,air,haze);
    color += vec3(.55,.30,.19)*dust*(.11+.34*sunset);
    return color;
  }
`;

const surface = `
  varying vec3 p,n,receiver;
  varying float ao;
  uniform sampler2D grain,photo,normalPhoto;
  uniform vec3 baseColor;
  ${grainSampling}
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

const gritScale = 6.8, gritWarp = .43;
const gritWidth = 512, gritHeight = 256;

export function contactGrain(grain) {
  const pixels = new Uint8Array(2*gritWidth*gritHeight);
  const source = grain.image;
  for (let y=0;y<gritHeight;y++) for (let x=0;x<gritWidth;x++) {
    pixels[2*(y*gritWidth+x)] = source.data[y*source.width+x%source.width];
  }
  const texture = new THREE.DataTexture(pixels,gritWidth,gritHeight,THREE.RGFormat);
  texture.wrapS = grain.wrapS;
  texture.wrapT = grain.wrapT;
  texture.magFilter = grain.magFilter;
  texture.minFilter = grain.minFilter;
  texture.generateMipmaps = grain.generateMipmaps;
  texture.needsUpdate = true;

  function trace(x,z,points,start,count,peak) {
    const spread = gritScale*Math.min(1.7,.32+peak*.53);
    const strength = 255*smoothstep(peak,0,.3);
    const center = .5*(1-gritWarp);
    for (let i=0;i<count;i++) {
      const a = (start+i)*3, b = (start+(i+1)%count)*3;
      const u = (x+points[a])*gritScale-center, v = (z+points[a+2])*gritScale-center;
      const dx = (points[b]-points[a])*gritScale, dy = (points[b+2]-points[a+2])*gritScale;
      const length2 = dx*dx+dy*dy;
      const x0 = Math.ceil(Math.min(u,u+dx)-spread), x1 = Math.floor(Math.max(u,u+dx)+spread);
      const y0 = Math.ceil(Math.min(v,v+dy)-spread), y1 = Math.floor(Math.max(v,v+dy)+spread);
      for (let j=y0;j<=y1;j++) for (let k=x0;k<=x1;k++) {
        const t = length2 ? Math.min(1,Math.max(0,((k-u)*dx+(j-v)*dy)/length2)) : 0;
        const d2 = ((k-u-t*dx)**2+(j-v-t*dy)**2)/(spread*spread);
        if (d2>=1) continue;
        const index = 2*((j+gritHeight)%gritHeight*gritWidth+(k+gritWidth)%gritWidth)+1;
        pixels[index] = Math.max(pixels[index],strength*(1-d2)**2/(1+6*d2));
      }
    }
  }
  return {texture,trace};
}

const sandFragment = `
  uniform vec3 site;
  uniform sampler2D sandGrain;
  const mat3 bell = mat3(.5,.5,0.,-1.,1.,0.,.5,-1.,.5);
  float castShade(vec2 uv,float level) {
    vec2 at = uv*vec2(1536.,1024.);
    vec2 f = fract(at);
    vec3 across = bell*vec3(1.,f.x,f.x*f.x), along = bell*vec3(1.,f.y,f.y*f.y);
    ivec2 cell = ivec2(at);
    float shade = 0.;
    for (int j=0;j<3;j++) {
      ivec2 row = cell+ivec2(0,j-1);
      vec3 heights = vec3(texelFetchOffset(sceneryDepth,row,0,ivec2(-1,0)).r,texelFetch(sceneryDepth,row,0).r,texelFetchOffset(sceneryDepth,row,0,ivec2(1,0)).r);
      shade += along[j]*dot(across,smoothstep(2.025,2.24,heights*25.5-level));
    }
    return shade;
  }
  float pebble(vec2 uv,bool needed) {
    vec2 q = floor(uv);
    vec2 r = fract(uv)-.5;
    float seed = noiseAt(q+.5);
    if (!needed) return 0.;
    float density = smoothstep(.48,.74,seed);
    if (density==0.) return 0.;
    r += (fract(seed*vec2(13.8,4.3))-.5)*.39;
    float rock = 1.-smoothstep(.07,.26,length(r*vec2(.91,1.29)));
    float shade = 1.-smoothstep(.08,.33,length(r-vec2(.11,.064)));
    return density*(rock*(.49-3.7*dot(r,vec2(.86,.55)))-shade*.81);
  }
  void main() {
    vec2 q = p.xz;
    float radial=length(q);
    float rolling = noiseAt(q*.089);
    float drift = noiseAt(q*vec2(.25,.52)+1.12*rolling);
    float crust = noiseAt(q*1.43+drift);
    const vec2 period = vec2(${gritWidth}.,${gritHeight}.);
    vec2 grit = texture2D(sandGrain,(q*${gritScale}+${gritWarp}*crust)/period).rg;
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
    float ripple = dune>0. ? (sin(ripples)+.33*sin(2.*ripples+.51*crust))*dune : 0.;
    float gravel = smoothstep(.51,.77,crust+.19*grit.r)*(.26+.64*arroyo+.4*rolling);
    vec2 uv = q*.084+.032*vec2(rolling,drift);
    vec2 fine = vec2(-q.y,q.x)*.267+.013*crust;
    vec3 photoSand = albedo(texture2D(photo,uv).rgb);
    vec3 coarse = relief(uv);
    vec3 detail = relief(fine);
    vec3 N = normalize(n+coarse.xzy+(.52+.29*gravel)*vec3(detail.y,0.,-detail.x)+vec3(.048,0.,.19)*ripple);
    float key = max(0.,dot(N,sun));
    float coverage = mesaShade(p,drift);
    vec2 depthUV = shadowUV(p);
    float depthFade = 1.-smoothstep(.483,.5,max(abs(depthUV.x-.5),abs(depthUV.y-.5)));
    float shade = 0.;
    if (coverage<1. && depthFade>0. && (p.y<=-2.025 || depthUV.x<clearShade.x || depthUV.x>clearShade.z || depthUV.y<clearShade.y || depthUV.y>clearShade.w)) {
      shade = castShade(depthUV,p.y)*depthFade;
    }
    coverage = max(coverage,shade);
    if (coverage<.8) coverage = max(coverage,hawkShade(receiver));
    if (coverage<.72) coverage = max(coverage,passingShade(receiver));
    vec2 support = surveyShade(p);
    coverage = max(coverage,support.x);
    float contact = support.y;
    if (all(lessThan(abs(q),period*(.5/${gritScale})))) contact = max(contact,mix(.64,1.55,coverage)*reveal*grit.g);
    vec2 scatter = mat2(.87,.49,-.49,.87)*q*1.83+.45*vec2(rolling,drift);
    float chipFade = 1.-smoothstep(.37,.92,max(fwidth(q.x),fwidth(q.y))*1.83);
    float chips = pebble(scatter,chipFade>0.)*chipFade;
    float fans = smoothstep(.42,.81,rolling*.72+drift*.28);
    float silt = smoothstep(.28,.79,noiseAt(q*vec2(.032,.073)+.28*bend)+.14*ripple);
    float trail = noiseAt(vec2(q.x*.39+.081*q.y,q.y*2.13+.26*q.x+2.3*rolling));
    float lag = smoothstep(.43,.83,.67*trail+.33*crust)*(.34+.66*arroyo);
    vec3 mineral = mix(vec3(.804,.387,.174),vec3(.593,.193,.093),fans);
    mineral = mix(mineral,vec3(.83,.499,.242),silt*.54);
    mineral = mix(mineral,vec3(.389,.117,.079),arroyo);
    mineral += rim*vec3(.21,.088,.039)+channel*vec3(.19,.09,.047);
    mineral = mix(mineral,vec3(.226,.086,.062),lag*.48);
    float textureDepth = .78+.32*rolling+dot(vec3(.29,.21,.34),vec3(drift,crust,grit.r)-.5);
    mineral *= photoSand*max(.25,textureDepth-.38*gravel+chips*(.38+.53*gravel));
    vec3 light = vec3(.325,.394,.668)+key*vec3(2.21,1.82,1.34);
    vec3 sand = mineral*mix(light,vec3(.155,.228,.47)+key*.22,coverage);
    sand += coverage*vec3(.035,.023,.071);
    sand *= (1.-.46*contact)*(1.-ao*(.42+.32*coverage));
    sand += ao*mineral*vec3(.134,.052,.021);
    vec2 apron = q+p.y*q/max(radial,1.)*.92;
    float strata = noiseAt(apron*.24+1.7*rolling);
    float vein = p.y+.44*rolling+.16*drift+.11*crust+.36*(abs(fract(.012*q.x+.01*q.y)-.5)-.25);
    float bluff = (1.-smoothstep(.46,.94,n.y))*ao;
    float fence = smoothstep(91.,118.,radial+5.2*(rolling-.5)+.95*p.y);
    float ledge = grainWhen(apron*.054+vec2(.25*strata,.94*vein),bluff!=0. || fence>0.);
    if (bluff!=0.) {
      float rind = smoothstep(.19,.42,fract(vein*.87+ledge*.44));
      sand *= 1.+bluff*mix(vec3(-.39,-.55,-.41),vec3(.42,.27,.11),rind);
    }
    if (fence>0.) {
      float course = abs(fract(vein*.35+.26*ledge)-.5)+.52*abs(fract(vein*.78+.18*strata)-.5)-.38;
      float lip = smoothstep(.05,.24,course);
      float undercut = smoothstep(.06,.26,-course)*smoothstep(.26,.76,ledge);
      float rib = abs(fract(.027*(apron.x-apron.y)+.6*strata+.2*drift)-.5)-.25;
      vec3 rimN = normalize(n+.82*coarse.xzy+.44*vec3(detail.y,0.,-detail.x)+vec3(.32*(strata-.5)+.52*rib,.26*lip-.30*undercut,.32*(drift-.5)-.52*rib));
      float wallKey = max(0.,dot(rimN,sun))*(1.-coverage);
      float cliffZone = smoothstep(2.2,7.2,p.y+1.8*strata)*(1.-.42*smoothstep(.62,.92,rimN.y));
      float tier = fract(vein*.15+.09*strata);
      float ochre = smoothstep(.18,.44,tier)-smoothstep(.58,.82,tier);
      vec3 rockBase = (mix(vec3(.56,.152,.085),vec3(.88,.348,.142),.34*strata+.66*ochre)+vec3(.24,.145,.085)*lip*smoothstep(.35,.78,ledge))*photoSand*max(.30,.68+.34*strata+.22*lip+.20*drift-.24*undercut-.12*smoothstep(.65,.92,crust));
      vec3 rockLight = vec3(.20,.21,.39)+max(0.,rimN.y)*vec3(.29,.27,.40)+max(0.,-rimN.y)*vec3(.32,.135,.065)+vec3(2.48,1.52,.72)*wallKey+vec3(.34,.145,.075)*smoothstep(-.36,.52,dot(rimN,sun))*(1.-.65*coverage);
      vec3 stone = mix(mix(sand,rockBase*(vec3(.24,.24,.42)+vec3(1.85,1.22,.64)*wallKey+vec3(.28,.12,.06)),.52+.24*gravel),rockBase*rockLight+vec3(.028,.011,.030)*(1.-wallKey),smoothstep(.12,.68,cliffZone));
      float backSun = smoothstep(.22,.92,dot(q/max(radial,1.),vec2(-.84,-.54)));
      stone += vec3(.69,.29,.115)*smoothstep(5.4,11.6,p.y+1.4*strata)*smoothstep(.26,.82,rimN.y+.34*lip)*(.34+.66*backSun+.38*wallKey)*(1.-.55*coverage);
      sand = mix(sand,stone,fence*(.44+.56*max(cliffZone,(1.-cliffZone)*smoothstep(.24,.76,rimN.y))));
    }
    if (site.z>0.) {
      vec2 pool = (q-site.xy)/vec2(radius,6.);
      sand += site.z*max(0.,1.-.27*dot(pool,pool))*mineral*vec3(.87,.62,.18)*(.65+.6*crust);
    }
    gl_FragColor = vec4(desertAir(sand,p),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function surveySupports(kit,row,rock,get,layout,ground,cap) {
  const m = row.count, {sin,cos,min,max} = Math;
  const bar = new THREE.BoxGeometry();
  bar.setAttribute('shade',new THREE.Float32BufferAttribute(new Float32Array(24).fill(-.86),1));
  const stones = decor(kit,'Survey cairns',get('rock1'),rock,m);
  const stakes = decor(kit,'Survey stakes',bar,rock,m*5);
  stones.userData.overlay=stakes.userData.overlay=true;
  const stoneMatrices = stones.instanceMatrix.array;
  const stakeMatrices = stakes.instanceMatrix.array;
  const span = max(1,m-1);
  let reveal = 1, visCount = m, rev = -1, placedRev = -1;
  function supportMatrix(arr,index,c,sn,px,pz,k,x,y0,z0,sx,sy,sz,cx,r0) {
    const o = index*16;
    arr[o]=c*sx; arr[o+1]=0; arr[o+2]=-sn*sx; arr[o+3]=0;
    arr[o+4]=sn*r0*sy; arr[o+5]=cx*sy; arr[o+6]=c*r0*sy; arr[o+7]=0;
    arr[o+8]=sn*cx*sz; arr[o+9]=-r0*sz; arr[o+10]=c*cx*sz; arr[o+11]=0;
    arr[o+12]=px+c*x+sn*z0; arr[o+13]=k?y0:-99; arr[o+14]=pz-sn*x+c*z0; arr[o+15]=1;
  }
  const place = () => {
    const {yaw,pitch,z:rz,y,shift,scale,shown,center,spacing,tall,splay,swing,plates} = row;
    const w = cos(pitch), v = sin(pitch), c = cos(yaw), sn = sin(yaw);
    const step = spacing*(1-shift), hw = row.width*.5*scale, x0 = center-(m-1)*.5*step, b = .24*scale, df = (.12+.16*w)*scale;
    const sw = .32*scale*Math.sqrt(shown), b2 = b*2, yBack = y+v*b, zBack = -w*b, dfv = df*v, dfw = df*w;
    const dx0 = -.52*hw, dx1 = .52*hw, cDx0 = c*dx0, snDx0 = -sn*dx0, cDx1 = c*dx1, snDx1 = -sn*dx1;
    let vis = 0;
    for (let i=0;i<m;i++) {
      const k = +(reveal>.15+.19*i/span);
      const odd = i&1, px = x0+i*step+(odd ? -splay : splay), pz = rz+(odd ? -swing : swing);
      const hh = plates[i].half*scale;
      vis += k;
      const hhw = hh*w, hhv = hh*v;
      const dz = -.3*hhv-dfw, limit = y-hhw;
      const surface = cap(px+sn*dz,pz+c*dz);
      const base = min(ground(px,pz),surface,limit-b), beside = [-.6,.6].map(end=>cap(px+sn*dz+c*end*hw,pz+c*dz-sn*end*hw));
      const foot = base-b, hc = min(max(surface+.3*scale,...beside),limit-.12*scale)-foot, f = odd ? -1 : 1;
      supportMatrix(stoneMatrices,i,c,sn,px,pz,k,0,foot,dz,hw*.86*f,hc,(-.64*hhv+.68*scale)*f,1,0);
      let j = i*5;
      const top0 = y-.94*hhw+dfv, zOff0 = -.94*hhv-dfw, snZ0 = sn*zOff0, cZ0 = c*zOff0;
      const toe00 = min(foot,ground(px+cDx0+snZ0,pz+snDx0+cZ0)-b);
      supportMatrix(stakeMatrices,j++,c,sn,px,pz,k,dx0,(toe00+top0)*.5,zOff0,sw,top0-toe00,sw,1,0);
      const toe01 = min(foot,ground(px+cDx1+snZ0,pz+snDx1+cZ0)-b);
      supportMatrix(stakeMatrices,j++,c,sn,px,pz,k,dx1,(toe01+top0)*.5,zOff0,sw,top0-toe01,sw,1,0);
      const top1 = y+.34*hhw+dfv, zOff1 = .34*hhv-dfw, snZ1 = sn*zOff1, cZ1 = c*zOff1;
      const toe10 = min(foot,ground(px+cDx0+snZ1,pz+snDx0+cZ1)-b);
      supportMatrix(stakeMatrices,j++,c,sn,px,pz,k,dx0,(toe10+top1)*.5,zOff1,sw,top1-toe10,sw,1,0);
      const toe11 = min(foot,ground(px+cDx1+snZ1,pz+snDx1+cZ1)-b);
      supportMatrix(stakeMatrices,j++,c,sn,px,pz,k,dx1,(toe11+top1)*.5,zOff1,sw,top1-toe11,sw,1,0);
      supportMatrix(stakeMatrices,j,c,sn,px,pz,k,0,yBack,zBack,2*hw-.52*hh,1.78*hh,b2,w,v);
    }
    layout[0]=x0; layout[1]=max(.01,step); layout[2]=rz; layout[3]=vis;
    layout[4]=c; layout[5]=sn; layout[6]=w; layout[7]=v;
    layout[8]=y; layout[9]=scale; layout[10]=hw; layout[11]=tall;
    layout[12]=splay; layout[13]=swing; layout[14]=0; layout[15]=0;
    visCount = vis;
    placedRev = row.revision;
    stones.instanceMatrix.needsUpdate = stakes.instanceMatrix.needsUpdate = true;
  };
  kit.prepareView?.(()=>{
    if (!(stakes.layers.mask&1)) {
      layout[3]=0;
      rev=-1;
      visCount=-1;
    } else if (rev!==row.revision) {
      rev=row.revision;
      place();
    }
  });
  kit.animate(t=>{
    stones.visible = stakes.visible = t>.15;
    if (t!==reveal) {
      reveal=t;
      let shown = 0;
      if (t>.15) {
        while (shown<m && t>.15+.19*shown/span) shown++;
      }
      if (shown!==visCount || placedRev!==row.revision) place();
    }
  });
  place();
}

export function desert(kit,grain,mesas,radius,draw,site,row,sandGrain) {
  const foreshorten = {value:0};
  const direction = daybreak(kit,grain,foreshorten);
  const aerostats = balloons(kit,foreshorten);
  const overflight = artwork.redTail(architecture,kit,build=>optionalScenery('basin/hawk',build));
  let depths, floor, cap;
  const get = scenerySet('basin',()=>{
    const {geo:dunes,ground,banks,cavities} = basin();
    floor=ground;
    const cliffs = sandstone(draw,ground);
    const surface = caprock(cliffs,ground);
    cap=surface;
    cavities(surface);
    const {geometry:brush,rocks} = thicket(draw,surface);
    depths = sunDepth(shadowCaster(cliffs),shadowCaster(brush),rocks,shadowCaster(banks));
    const parts = {dunes,cliffs,brush,wind:windSheets(draw,surface),leaves:leafLanes(surface)};
    rocks.forEach(({shape,sites},i)=>{
      const matrices = new Float32Array(sites.length*16);
      sites.forEach((matrix,j)=>matrix.toArray(matrices,j*16));
      parts['rock'+i] = shape;
      parts['sites'+i] = matrices;
    });
    return parts;
  });
  const cliffs = get('cliffs'), sand = get('dunes');
  depths ??= sunDepth();
  kit.release(()=>depths.dispose());
  const light = atmosphere+shadowShader+mesaShadows+surveyShadows;
  const shadows = {
    sceneryDepth:{value:depths},clearShade:{value:depths.userData.clearShade},survey:{value:new Float32Array(16)},
    grain:{value:grain},mesas:{value:mesas},radius:{value:radius},offsetXZ:{value:new THREE.Vector2()},
    ...(shadowUniforms(kit) ?? emptyShadowUniforms()),
  };
  function terrain(name,color,fragment) {
    return new THREE.ShaderMaterial({
      vertexShader:terrainVertex,fragmentShader:light+surface+balloonShade+artwork.raptorShadow+fragment,
      uniforms:{
        ...shadows,aerostats,overflight,foreshorten,direction,site:{value:site},baseColor:{value:new THREE.Vector3(...color)},
        photo:{value:kit.textures?.acquire?.(name) ?? null},
        normalPhoto:{value:kit.textures?.acquire?.(name+'-relief') ?? null},
      },
    });
  }
  const rock = terrain('sandstone',[.484,.316,.192],cliffFragment);
  if (row?.count) {
    const supports=new THREE.ShaderMaterial({
      vertexShader:rock.vertexShader,fragmentShader:rock.fragmentShader,
      uniforms:{...rock.uniforms,survey:{value:new Float32Array(16)}},
    });
    floor ??= sandHeight(sand);
    row.surface = cap ?? caprock(cliffs,floor);
    surveySupports(kit,row,supports,get,shadows.survey.value,floor,row.surface);
  }
  const [ledge,distant] = separate(cliffs,(x,z)=>Math.abs(x)<60 && z>0 && z<55);
  decor(kit,'Painted cliffs',distant,rock);
  decor(kit,'Painted ledge',ledge,ownMaterial(rock)).userData.crosses=true;
  const arid = terrain('arid',[.502,.342,.269],sandFragment);
  arid.uniforms.sandGrain = {value:sandGrain};
  decor(kit,'Painted dunes',sand,arid).userData.covers=true;
  kit.phase.relief=dunes;
  kit.root.getObjectByName('Painted dunes').userData.beneath=true;
  decor(kit,'Yucca and scree',get('brush'),new THREE.ShaderMaterial({
    uniforms:{...shadows,aerostats,overflight},side:THREE.DoubleSide,vertexShader:brushVertex,
    fragmentShader:light+balloonShade+artwork.raptorShadow+brushFragment,
  })).userData.floods=true;
  for (const i of [0,1]) decor(kit,'Alluvial talus',get('rock'+i),rock,get('sites'+i)).userData.floods=true;
  wind(kit,grain,get('wind'));
  const reveal = {value:1};
  kit.animate(t=>{ reveal.value = THREE.MathUtils.smootherstep(t,.4,1); });
  kit.root.add(windblownLeaves({seconds:kit.phase.time,reveal},get('leaves')));
  kit.root.getObjectByName('Crosswind').renderOrder=layers.held;
  artwork.flock(architecture,kit);
}
