import { scenicDepth, scenicProfile, stageReach } from './scenic-depth.js';
import * as THREE from 'three';
import { platform } from './metro-layout.js';
import { shaderFloat } from './motion-phase.js';
import { protection, slant, wind } from './skyline-shelter.js';
import { backdrop } from './firmament.js';
import { jets } from './fountain-show.js';
import { artwork } from './artwork.js';
import { roadWater, spray, wake } from './tyre-water.js';
import { mirrorSampler } from './mirror.js';
import { footings, footingLight } from './tower-footings.js';
import { columns, eyeRoom, raindrops } from './raindrops.js';

const siteScale = .72, sky = {left:-45,right:45,back:-32,front:58};
const lean = slant.map(slope=>slope*siteScale);

const weather = `
  uniform float seconds;
  ${protection}
  vec3 hash(vec2 p) {
    vec3 q = fract(p.xyx*vec3(.1031,.103,.0973));
    q += dot(q,q.yzx+33.33);
    return fract((q.xxy+q.yzz)*q.zyx);
  }
`;

const shower = `
  ${weather}
  ${wind}
  ${scenicProfile}
  vec3 dropSeed(vec2 site) { return hash(site+27.73); }
  float dropRate(vec2 site) { return .54+.21*dropSeed(site).z; }
  float dropPhase(vec2 site) { return seconds*dropRate(site)+dropSeed(site).x; }
  vec2 dropTarget(vec2 site,float visit) { return (site+(hash(site+visit*1.75).xy-.5)*.59+.5)/${siteScale}; }
  float streetCatch(vec3 p) { return 1.-smoothstep(1.,18.,length(vec2(min(abs(p.x-31.5),abs(p.z-11.)),p.y-3.1))); }
  float shelterOver(vec2 target) {
    vec2 axis=-normalize(vec2(modelMatrix[0].z,modelMatrix[2].z));
    float flatten=streetScale(dot(target,axis));
    return ceiling(shelterAt(target,blocksAt(target,axis,flatten),flatten));
  }
`;

const hall = [platform.x-platform.length/2, platform.z, platform.length/2, platform.width/2];

const street = () => `
  uniform sampler2D panorama;
  uniform float outlook, heading;
  uniform vec4 metropolis;
  ${backdrop}
  ${artwork.night.stormSky}
  varying vec3 plaza;
  varying vec3 eye;
  varying vec4 projected;
  uniform sampler2D gravel, planar;
  ${mirrorSampler}
  ${roadWater}
  ${wake}
  uniform float show;
  uniform vec4 foundations[3];
  ${footingLight}
  ${weather}
  ${jets}
  vec3 jetSpill(float seed,float offset,float radius){
    float age=showLaunch(seed)-jetFlight(seed);
    float lobe=1.-smoothstep(.01,.46,offset);
    float corona=1.-smoothstep(0.,.77,offset);
    float crest=radius-5.4*age;
    float wave=exp(-.77*crest*crest)*smoothstep(0.,.08,age)*(1.-smoothstep(1.26,1.6,age));
    float wash=wave*(1.-smoothstep(.28,.72,offset));
    vec3 tint=mix(vec3(.07,.69,1.12),vec3(1.24,.58,.14),smoothstep(.34,.96,showTone(seed,1.)));
    return tint*(.035*corona+.13*lobe+.135*wash)*showGain(seed);
  }
  ${artwork.night.network}
  float stripe(float d, float width, float aa) {
    return 1.-smoothstep(width-aa,width+aa,abs(d));
  }
  float stoneTone(float seed,float face) {
    return .83+.28*mix(.5,seed,face);
  }
  float lampLobe(float distance,float wheel) {
    float lobe=(1.-smoothstep(2.4,3.2,distance))*(exp(-2.79*distance-8.9*wheel)+.071*exp(-.83*distance-2.3*wheel));
    return lobe;
  }
  vec3 impact(vec2 p,float t,float salt,float aa,float pool) {
    vec2 cell=floor(p);
    vec3 seed=hash(cell+salt);
    float clock=t*(.54+.21*seed.z)+seed.x;
    float age=fract(clock);
    vec3 spot=hash(cell+floor(clock)*1.75+salt-27.73);
    float life=.36+.3*spot.z;
    if(age>=life) return vec3(0.);
    vec2 gap=fract(p)-((spot.xy-.5)*.59+.5);
    float r=length(gap);
    if(r>=.205) return vec3(0.);
    float s=age/life;
    float wave=.022+.026*spot.z;
    float behind=(.085+.115*spot.z)*(1.-(1.-s)*(1.-s))-r;
    float footprint=aa/wave;
    float resolved=1./(1.+6.*footprint*footprint);
    float crest=1.-smoothstep(0.,aa+.65*wave,abs(behind));
    float packet=exp(-max(0.,behind)/(wave*(1.3+seed.y)))*smoothstep(-aa-.006,0.,behind)
      *(1.-s)*(.55+.45*seed.y)/(1.+.6*footprint);
    float phase=max(0.,behind)*6.283/wave;
    float crown=(1.-smoothstep(.012,.053,age))*(1.-smoothstep(.012,.03+aa,r));
    float contact=smoothstep(0.,.016,age)*(1.-smoothstep(.18,.205,r));
    float ring=packet*pool;
    float tilt=ring*mix(.46*crest,cos(phase),resolved);
    float glint=ring*mix(.53*crest,max(0.,sin(phase)),resolved);
    return contact*vec3(tilt*(gap/max(aa+.5*wave,r)),glint+crown*(.6-.4*pool));
  }
  vec2 runoff(vec2 p,vec2 drains,float depth,float horizontal,float softness) {
    vec2 downstream=drains*.0068+p*.0013+depth*.011+seconds*.0038;
    vec2 bank=p*.014+depth*.005;
    float lod=log2(max(1.,softness*11.));
    vec2 stream=vec2(0.);
    if(horizontal>0.) stream+=horizontal*textureLod(grain,vec2(downstream.x,bank.y),lod).rg;
    if(horizontal<1.) stream+=(1.-horizontal)*textureLod(grain,vec2(bank.x,downstream.y),lod).rg;
    return stream-vec2(.498,.492);
  }
  void main() {
    vec2 p = plaza.xz;
    vec2 axis=vec2(sin(heading),-cos(heading));
    float back = dot(p,axis);
    if (back>104.) discard;
    float flatten=streetScale(back);
    p=blocksAt(p,axis,flatten);
    float extent = length(p);
    float grazing = abs(normalize(eye).y);
    vec2 uv = p*vec2(.116,.11);
    float softness = max(.004,length(fwidth(p))*.46);
    mediump vec3 color = texture2D(gravel,uv).rgb;
    vec2 bumps = texture2D(grain,uv).rg-.5;
    vec2 broad = texture2D(grain,p*.019).rg-.5;
    float slope = roadSlope(p);
    float lane = 1.-smoothstep(2.93,3.02,slope);
    float cross = abs(p.x-31.5);
    mediump vec3 surface = color*.53;
    float brass=0.;
    mediump vec3 bounce=vec3(0.);
    if(lane<1.) {
      vec2 tile = p * vec2(1.12,1.66);
      vec2 line = abs(fract(tile)-.5);
      float seam = 1.-smoothstep(.007,.012+softness,min(line.x,line.y));
      float grit = .37+min(.52,color.r*2.9);
      float slab = stoneTone(hash(floor(tile+.5)).z,1.-seam);
      surface = mix(vec3(.17,.197,.235)*(grit*slab*(1.-.38*seam)),color*.53,lane);
      vec2 court=p-vec2(1.,36.5);
      float radius=length(court);
      if(radius<12.76+softness && p.y>19. && lane<.5){
        float rot=atan(court.x,court.y);
        float sector=rot*7.6394373;
        float course=radius*.67+.23;
        float paving=fract(course);
        float ring=floor(course-.51);
        float wedge=sector+ring*.5;
        float radial=softness*.67;
        float angular=softness*7.6394373/max(1.,radius);
        float spoke=fract(wedge)-.5;
        float band=smoothstep(0.,.022+radial,abs(paving-.51));
        float edge=stripe(paving-.51,.022,radial);
        float cut=stripe(spoke,.025,angular)*band;
        float face=band*smoothstep(0.,.025+angular,abs(spoke));
        float tint=stoneTone(hash(vec2(mod(floor(wedge+.5),48.),ring)).z,face);
        mediump vec3 graphite=mix(vec3(.092,.151,.219),vec3(.244,.258,.282),.5+.5*cos(6.283*paving));
        float arms=smoothstep(.38,1.,cos(rot*8.));
        float star=stripe(radius-3.73*arms,.167,softness)*smoothstep(1.,1.36,radius);
        brass=max(max(stripe(radius-5.21,.09,softness),stripe(radius-5.58,.037,softness)),star);
        brass=max(brass,stripe(radius-12.68,.074,softness));
        float fill=1.-smoothstep(12.67,12.72,radius);
        surface=mix(surface,graphite*(grit*tint*(1.-.55*max(edge,cut))),fill);
        surface=mix(surface,vec3(.82,.472,.18)*(.65+.78*bumps.y),brass);
        float jet=rot*1.27323954+.052*bumps.y;
        float spillRadius=max(0.,radius-4.79);
        float side=fract(jet);
        float seed=mod(floor(jet),8.);
        vec3 glow=jetSpill(seed,side,spillRadius)+jetSpill(mod(seed+1.,8.),1.-side,spillRadius);
        bounce=glow*(1.+brass+bumps.x)*fill*exp(-.19*spillRadius)*(1.-.6*max(edge,cut));
      }
    }
    float horizontal = smoothstep(-.72,.72,cross-abs(p.y-11.));
    vec2 drains = abs(mod(p+3.,9.)-4.5);
    if(slope<3.11+softness) {
      float along = mix(p.y,p.x,horizontal);
      float curb = stripe(slope-3.04,.06,softness);
      float junction = max(cross,abs(p.y-11.));
      float marks = stripe(slope,.044,softness)*step(.47,fract(along*.4))*step(4.7,junction);
      marks += stripe(slope-2.73,.046,softness)*step(3.9,junction);
      float zebra = min(abs(p.x+12.),min(abs(p.x-26.),abs(p.x-37.)));
      float bands = 1.-smoothstep(.105,.115+softness,abs(fract(p.y*1.94)-.5)*.5);
      marks += stripe(zebra,.89,softness)*stripe(p.y-11.,2.56,softness)*bands;
      surface += vec3(.29,.295,.28)*((marks+.55*curb)*(.83+bumps.y*1.45));
      vec2 grate = (1.-smoothstep(.49-softness,.49+softness,drains))*(.52+.45*step(.45,fract(p*9.)));
      surface *= 1.-stripe(slope-2.79,.18,softness)*mix(grate.y,grate.x,horizontal);
    }
    float drainage = gutter(slope);
    float depth = depthAt(p,seconds);
    float water = standingWater(depth);
    vec4 trackFlow = vec4(0.);
    if (water>0.) trackFlow = wheelWake(p,seconds,softness)*water*show;
    water *= 1.-.67*trackFlow.z;
    float pool = smoothstep(.15,.85,water);
    vec3 splash = impact(p*.72,seconds,27.73,softness*.72,pool);
    if (pool>0.) splash += .8*impact(p*1.83+vec2(.37,.61),seconds*1.21,61.7,softness*1.83,pool)*smoothstep(0.,.12,pool);
    vec4 shade = shelterAt(plaza.xz,p,flatten);
    splash *= 1.-smoothstep(.1,1.8,ceiling(shade));
    vec2 flow = bumps;
    if (drainage>0.) flow = mix(bumps,runoff(p,drains,depth,horizontal,softness),drainage);
    vec2 rough = mix(bumps*1.15,broad*.36+flow*.26,water);
    rough += splash.xy*.012+drainage*flow*.91;
    rough += trackFlow.xy*.061;
    flow += splash.xy*.08;
    vec2 reflection = projected.xy/max(projected.w,.01)*.5+.5;
    vec2 warp=rough*vec2(.19,.49);
    vec2 spec = reflection+warp;
    float edge = .5-max(abs(spec.x-.5),abs(spec.y-.5));
    float valid = smoothstep(0.,.046,edge)*step(.01,projected.w);
    float blur = (.009-.006*water)*(.6+abs(bumps.y));
    vec4 picture = mirrorImage(spec,vec2(-.33,1.)*blur);
    vec3 night = vec3(.039,.061,.091);
    vec3 reflected = picture.rgb*valid + night*(1.-picture.a*valid);
    float rim = max(0.,1.-grazing);
    float fresnel = .08+.7*rim*rim*rim;
    float wet = min(.87,.105+.32*water+fresnel*.61);
    float shadow = 0.;
    float wallGlow = 0.;
    mediump vec3 spill=vec3(0.);
    for(int i=0;i<3;i++) {
      vec4 center = foundations[i];
      vec2 offset=plaza.xz-center.xy;
      if(landings[i].w==0. || max(abs(offset.x),abs(offset.y))>landings[i].w+footingReach) continue;
      float d = footingDistance(offset,i);
      shadow += exp(-d*1.1);
      wallGlow += center.z * exp(-d*.31)*(1.-smoothstep(7.,footingReach,d));
      spill += marquee(plaza.xz,center,landings[i].xyz,softness,broad+flow);
    }
    mediump vec3 light = vec3(.22,.29,.42)+vec3(1.95,.91,.32)*(wallGlow*show);
    vec3 result = mix(surface*light,reflected,wet);
    result *= 1.-.43*shade.g;
    result += vec3(.34,.155,.041)*shade.a*(.72+.41*water+.46*flow.x)*(1.-.59*shade.b);
    result += (vec3(.1,.13,.16)+reflected*.85)*splash.z;
    result += trackFlow.w*vec3(.15,.197,.24);
    result *= 1.-.81*min(1.,shadow);
    result += spill*show*(.41+.68*water);
    result += bounce*(.72+.73*water+.64*flow.x);
    float nearCourt=smoothstep(17.,28.,p.y)*(1.-smoothstep(51.,73.,p.y));
    if(nearCourt>0.) {
      vec2 sconce=vec2(abs(p.x)-17.5,p.y-25.);
      float warmth=exp(-.26*length(sconce));
      result+=nearCourt*(vec3(.242,.133,.058)*(warmth*(.81+.68*flow.y))+vec3(.105,.084,.047)*brass);
    }
    float district=smoothstep(28.,56.,extent)*(1.-nearCourt*.93)
      *smoothstep(0.,9.,min(max(abs(p.x)-56.,abs(p.y-11.)-12.),
                            max(abs(p.x-31.5)-9.,abs(p.y-6.)-36.)));
    const vec4 station=vec4(${hall.map(shaderFloat).join(',')});
    vec2 outside=abs(plaza.xz-station.xy)-station.zw;
    district=min(district,smoothstep(0.,station.w,max(outside.x,outside.y)));
    float framing=smoothstep(-35.,24.,back);
    float avenue=smoothstep(30.,42.,-p.y)*(1.-smoothstep(2.93,3.12,cross))*(1.-smoothstep(81.,111.,-p.y));
    float walkway=smoothstep(30.,42.,-p.y)*(1.-smoothstep(4.2,9.9,cross))*(1.-smoothstep(81.,111.,-p.y));
    if(district+walkway>0.) {
      result=sideStreets(p,seconds,flow,softness,result,district*(1.-walkway),.36+.64*framing);
      if(walkway>.0) {
        float regular=abs(fract(p.y*.102)-.5)*9.8;
        float lamps=exp(-1.6*regular-3.2*abs(cross-3.49));
        float block=mix(.5,hash(vec2(floor(p.y*.102),sign(p.x-31.5))).g,smoothstep(0.,.3,cross)*(1.-smoothstep(3.9,4.9,regular)));
        lamps*=.11+.29*block;
        float upstream=step(31.5,p.x);
        float shift=seconds*mix(4.9,-6.2,upstream);
        float phase=(p.y+shift)*.077+upstream*.46;
        vec3 plate=hash(vec2(floor(phase),upstream+81.));
        float fraction=fract(phase);
        float axial=(fraction-.35-.29*plate.x)*(2.*upstream-1.)/.077;
        float whiteRange=abs(axial-1.23);
        float redRange=abs(axial+1.23);
        float wheel=abs(abs(cross-1.43)-.41);
        float centerLine=smoothstep(.12,.58,cross);
        vec3 lampsAtCar=vec3(.78,.85,1.)*lampLobe(whiteRange,wheel)
          +vec3(1.,.073,.012)*lampLobe(redRange,wheel)*.68;
        float cars=avenue*centerLine*(.34+.59*plate.g);
        float chassis=avenue*centerLine*stripe(cross-1.43,.53,softness)*stripe(axial,1.11,min(softness,2.9));
        vec3 road=vec3(.017,.037,.073)+vec3(.069,.046,.032)*cos(.26*p.y)*.21;
        road+=vec3(.136,.073,.035)*exp(-.32*regular-2.1*abs(cross-3.53))*(.27+.79*block);
        road+=(vec3(.98,.43,.126)*lamps)*(.79+.47*flow.r);
        result+=road*walkway;
        if(chassis>0.){
          vec2 local=vec2((cross-1.43)/.53,axial/1.11);
          float corners=1.-smoothstep(.85,1.11,abs(local.x)+.226*smoothstep(.66,.998,abs(local.y)));
          result=mix(result,saloon(local,plate.b,softness/.53),chassis*corners);
        }
        result+=lampsAtCar*cars*1.14*(.79+.47*flow.r);
      }
    }
    result *= 1.-.76*shade.b;
    vec2 tunnel=coverDistance(plaza.xz);
    result=mix(result,vec3(.002,.004,.008),smoothstep(-.24,.07,tunnel.y)*smoothstep(.51,4.21,tunnel.x)*rise.y);
    if(extent>84. && back>0.) {
      float behind=dot(axis,p);
      vec3 distanceTint=mix(vec3(.023,.038,.063),vec3(.045,.058,.091),smoothstep(84.,145.,extent));
      result=mix(result,distanceTint,smoothstep(84.,170.,extent)*.94*framing);
      if(behind>107.) result=mix(result,clouds(-normalize(skyRay(eye)),seconds,metropolis+vec4(skyOffset,0.),heading),smoothstep(107.,162.,behind));
    }
    gl_FragColor = vec4(result,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const openSky={shelter:{value:null},rise:{value:new THREE.Vector3()}};

export function plaza(kit, towers, traffic, shelter=openSky) {
  const foundations = Array.from({length:3},(_,i) => {
    const building = towers[i];
    return building ? new THREE.Vector4(building.position.x,building.position.z,
      Math.min(1,(building.userData.value || 0)/6),building.userData.door??0) : new THREE.Vector4(500,500,0,0);
  });
  const water = kit.mirror = {skyAxis:{value:new THREE.Vector2()},skyOffset:{value:new THREE.Vector3()},metropolis:{value:new THREE.Vector4()},heading:{value:0},panorama:{value:kit.textures?.acquire('metropolitan') ?? null},outlook:{value:.344},planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const uniforms = {
    ...water, ...scenicDepth(kit), seconds:kit.phase.time, show:{value:1}, foundations:{value:foundations},
    ...footings(kit,towers),
    gravel:{value:kit.textures?.acquire('asphalt') ?? null},
    ...traffic,...shelter,
  };
  const plane = new THREE.PlaneGeometry(700,700,1,2).rotateX(-Math.PI/2);
  plane.attributes.position.setZ(2,-stageReach).setZ(3,-stageReach);
  const material = new THREE.ShaderMaterial({
    uniforms,
    vertexShader: `
      ${scenicProfile}
      uniform mat4 projector;
      varying vec3 plaza, eye;
      varying vec4 projected;
      void main() {
        vec2 axis=scenicLift.w>0. ? scenicPlane.xz : vec2(0.,-1.);
        float row=scenicLift.w>0. && position.z==-${stageReach}. ? scenicPlane.w : position.z;
        plaza=vec3(-axis.y*position.x-axis.x*row,0.,axis.x*position.x-axis.y*row);
        vec4 p=modelMatrix*scenicPoint(vec4(plaza,1.));
        eye=cameraPosition*p.w-p.xyz;
        projected = projector*p;
        gl_Position = projectionMatrix*viewMatrix*p;
      }
    `,
    fragmentShader: street(),
  });
  const ground = new THREE.Mesh(plane,material);
  ground.name = 'Rain garden';
  ground.raycast = () => {};
  ground.userData.light = true;
  kit.root.add(ground);
  const drops = spray(kit,traffic);
  kit.animate(t => {
    uniforms.show.value = THREE.MathUtils.smootherstep(t,.1,.94);
    drops.visible = t>0;
    drops.scale.y = Math.max(.001,t);
  });
}

export function rain(kit, shelter=openSky) {
  const grid = new THREE.InstancedBufferGeometry();
  const storeys = 2, tallest = 99;
  const coordinates = columns(sky,{lean,reach:tallest,storeys}).filter(({rank})=>rank<.3).flatMap(({x,z,storeys})=>storeys.flatMap(storey=>[x,z,storey]));
  grid.setAttribute('position',new THREE.Float32BufferAttribute([-1,0,0,1,0,0,-1,1,0,1,1,0],3));
  grid.setIndex([0,1,2,2,1,3]);
  grid.setAttribute('site',new THREE.InstancedBufferAttribute(new Float32Array(coordinates),3));
  grid.instanceCount = coordinates.length/3;
  const drops = new THREE.Mesh(grid,new THREE.ShaderMaterial({
    uniforms:{...shelter,...scenicDepth(kit),seconds:kit.phase.time,viewer:{value:new THREE.Vector3(0,40,150)}},
    side:THREE.DoubleSide, forceSinglePass:true, depthWrite:false, transparent:true,
    vertexShader: `
      ${shower}
      ${eyeRoom}
      uniform vec3 viewer;
      attribute vec3 site;
      varying vec2 film;
      varying float opacity;
      void main() {
        vec3 seed = dropSeed(site.xy);
        float clock = dropPhase(site.xy);
        vec2 target = dropTarget(site.xy,floor(clock)+1.+site.z);
        float height = ${tallest-28}.+seed.y*28.;
        float y = (site.z+1.-fract(clock))*height;
        vec2 slope = rainSlope(seconds,site.y,seed.x);
        vec3 velocity = vec3(slope.x,1.,slope.y);
        vec3 center = vec3(target.x,.01,target.y)+velocity*y;
        vec3 right = normalize(cross(viewer-center,velocity));
        float speed = dropRate(site.xy)*height;
        float catchLight = streetCatch(center);
        float depth = smoothstep(-42.,38.,center.z);
        float span = (.012+.018*seed.y)*speed;
        float radius = (.027+.026*seed.y)*mix(1.,1.6,depth);
        float exposure=1.66;
        vec3 drop = center+velocity*(position.y*exposure-.32)*span+right*position.x*(radius*1.045);
        film = position.xy;
        float bands = .75+.25*sin(center.x*.143+center.z*.16+seconds*1.32);
        float arriving = site.z<${storeys-1}. ? 1. : smoothstep(0.,.2,fract(clock));
        opacity = (.081+.24*seed.z)*smoothstep(.0,3.,y+.15)*arriving*bands*(.72+catchLight*.89);
        float roof = shelterOver(target);
        if(roof>0.) opacity *= smoothstep(roof-.13,roof+.03,drop.y);
        vec4 view = modelViewMatrix*scenicPoint(vec4(drop,1.));
        opacity *= eyeRoom(view.xyz/view.w);
        gl_Position = projectionMatrix*view;
      }
    `,
    fragmentShader: `
      varying vec2 film;
      varying float opacity;
      void main() {
        float dist = abs(film.x);
        float shutter=smoothstep(0.,.39,film.y)*(1.-smoothstep(.29,1.,film.y));
        float mask = (1.-smoothstep(.05,.99,dist))*(.68*shutter);
        vec3 reflected = mix(vec3(.53,.71,.96),vec3(1.,.81,.65),smoothstep(.18,.48,opacity));
        gl_FragColor = vec4(reflected, opacity*mask);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  drops.name = 'Cloudburst';
  drops.frustumCulled = false;
  drops.userData.light = true;
  drops.raycast = () => {};
  drops.renderOrder = 5;
  kit.root.add(drops);
  kit.prepareView(eye => drops.material.uniforms.viewer.value.copy(eye));
  const {drops:large,splashes} = raindrops({
    field:sky,stride:4,lean,storeys:3,reach:58,
    uniforms:{...shelter,...scenicDepth(kit),seconds:kit.phase.time},
    rules:`${shower}
      float dropLevel(vec2 target) { return max(.01,shelterOver(target)); }
      vec3 dropSlant(vec2 target,float seed) {
        vec2 slope=rainSlope(seconds,target.y*.72,seed);
        return vec3(slope.x,1.,slope.y);
      }
      vec3 dropLight(vec3 p) { return mix(vec3(.67,.86,1.16),vec3(1.42,1.05,.72),streetCatch(p)); }
      float dropCover(vec3 p) { return 0.; }
    `,
    place:p=>`scenicPoint(vec4(${p},1.))`,
    finish:`
      #include <tonemapping_fragment>
      #include <colorspace_fragment>
    `,
  });
  for (const [name,mesh] of [['Large raindrops',large],['Raindrop splashes',splashes]]) {
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    kit.root.add(mesh);
  }
  kit.animate(t => { drops.visible = large.visible = splashes.visible = t > .03; });
}
