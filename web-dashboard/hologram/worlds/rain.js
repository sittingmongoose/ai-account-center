import * as THREE from 'three';
import { backdrop } from './firmament.js';
import { jets } from './fountain-show.js';
import { artwork } from './artwork.js';
import { roadWater, spray, wake } from './tyre-water.js';

const weather = `
  uniform float seconds;
  vec3 hash(vec2 p) {
    vec3 q = fract(p.xyx*vec3(.1031,.103,.0973));
    q += dot(q,q.yzx+33.33);
    return fract((q.xxy+q.yzz)*q.zyx);
  }
`;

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
  ${roadWater}
  ${wake}
  uniform float show;
  uniform vec4 foundations[3];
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
    float s=age/life;
    float wave=.022+.026*spot.z;
    float behind=(.085+.115*spot.z)*(1.-(1.-s)*(1.-s))-r;
    float packet=exp(-max(0.,behind)/(wave*(1.3+seed.y)))*smoothstep(-aa-.006,0.,behind)
      *(1.-s)*(.55+.45*seed.y)/(1.+.6*aa/wave);
    float phase=behind*6.283/wave;
    float crown=(1.-smoothstep(0.,.045,age))*(1.-smoothstep(.012,.03+aa,r));
    float ring=packet*pool;
    return vec3(ring*cos(phase)*(gap/max(.001,r)),ring*max(0.,sin(phase))+crown*(.6-.4*pool));
  }
  void main() {
    vec2 p = plaza.xz;
    vec2 axis=vec2(sin(heading),-cos(heading));
    float back = dot(p,axis);
    if (back>104.) discard;
    float virtualDepth=max(.0,back-47.);
    p=47.*axis+(p-47.*axis)/max(.22,1.-.0134*virtualDepth);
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
      float grit = (.37+min(.52,color.r*2.9))*(.83+.28*hash(floor(tile)).z);
      surface = mix(vec3(.17,.197,.235)*(grit*(1.-.38*seam)),color*.53,lane);
      vec2 court=p-vec2(1.,36.5);
      float radius=length(court);
      if(radius<12.76+softness && p.y>19. && lane<.5){
        float rot=atan(court.x,court.y);
        float sector=rot*7.6394373;
        float paving=fract(radius*.67+.23);
        float edge=stripe(paving-.51,.022,softness*.67);
        float cut=stripe(fract(sector+floor(radius*.67)*.5)-.5,.025,softness*7.64/max(1.,radius));
        mediump vec3 graphite=mix(vec3(.092,.151,.219),vec3(.244,.258,.282),.5+.5*cos(6.283*paving));
        float arms=smoothstep(.38,1.,cos(rot*8.));
        float star=stripe(radius-3.73*arms,.167,softness)*smoothstep(1.,1.36,radius);
        brass=max(max(stripe(radius-5.21,.09,softness),stripe(radius-5.58,.037,softness)),star);
        brass=max(brass,stripe(radius-12.68,.074,softness));
        float fill=1.-smoothstep(12.67,12.72,radius);
        surface=mix(surface,graphite*(grit*(1.-.55*max(edge,cut))),fill);
        surface=mix(surface,vec3(.82,.472,.18)*(.65+.78*bumps.y),brass);
        float jet=rot*1.27323954+.052*bumps.y;
        float spillRadius=max(0.,radius-4.79);
        float side=fract(jet);
        float seed=mod(floor(jet),8.);
        vec3 glow=jetSpill(seed,side,spillRadius)+jetSpill(mod(seed+1.,8.),1.-side,spillRadius);
        bounce=glow*(1.+brass+bumps.x)*fill*exp(-.19*spillRadius)*(1.-.6*max(edge,cut));
      }
    }
    float along = abs(p.y-11.) < cross ? p.x : p.y;
    if(slope<3.11+softness) {
      float curb = stripe(slope-3.04,.06,softness);
      float junction = max(cross,abs(p.y-11.));
      float marks = stripe(slope,.044,softness)*step(.47,fract(along*.4))*step(4.7,junction);
      marks += stripe(slope-2.73,.046,softness)*step(3.9,junction);
      float zebra = min(abs(p.x+12.),min(abs(p.x-26.),abs(p.x-37.)));
      float bands = 1.-smoothstep(.105,.115+softness,abs(fract(p.y*1.94)-.5)*.5);
      marks += stripe(zebra,.89,softness)*stripe(p.y-11.,2.56,softness)*bands;
      surface += vec3(.29,.295,.28)*((marks+.55*curb)*(.83+bumps.y*1.45));
      float grate = stripe(slope-2.79,.18,softness)*stripe(mod(along+3.,9.)-4.5,.49,softness);
      surface *= 1.-grate*(.52+.45*step(.45,fract(along*9.)));
    }
    float drainage = gutter(slope);
    float water = smoothstep(-.045,.016,depthAt(p,seconds));
    vec4 trackFlow = vec4(0.);
    if (water>0.) trackFlow = wheelWake(p,seconds,softness)*water*show;
    water *= 1.-.67*trackFlow.z;
    float pool = smoothstep(.15,.85,water);
    vec3 splash = impact(p*.72,seconds,27.73,softness*.72,pool);
    if (pool>0.) splash += .8*impact(p*1.83+vec2(.37,.61),seconds*1.21,61.7,softness*1.83,pool);
    vec2 flow = texture2D(grain,uv*.38+vec2(-.18,.06)*seconds).rg-.5;
    vec2 rough = mix(bumps*1.15,broad*.36+flow*.26,water);
    rough += splash.xy*.075+drainage*sin(along*4.-seconds*7.+broad.y*2.6)*vec2(.022,.013);
    rough += trackFlow.xy*.061;
    vec2 reflection = projected.xy/max(projected.w,.01)*.5+.5;
    vec2 spec = reflection+vec2(.19,.49)*rough;
    float edge = .5-max(abs(spec.x-.5),abs(spec.y-.5));
    float valid = smoothstep(0.,.046,edge)*step(.01,projected.w);
    float blur = (.009-.006*water)*(.6+abs(bumps.y));
    vec4 picture = texture2D(planar,spec)*.48
      +texture2D(planar,spec+vec2(-blur*.33,blur))*.26
      +texture2D(planar,spec+vec2(blur*.33,-blur))*.26;
    vec3 night = vec3(.039,.061,.091);
    vec3 reflected = picture.rgb*valid + night*(1.-picture.a*valid);
    float rim = max(0.,1.-grazing);
    float fresnel = .08+.7*rim*rim*rim;
    float wet = min(.87,.105+.32*water+fresnel*.61);
    float shadow = 0.;
    float wallGlow = 0.;
    mediump vec3 spill=vec3(0.);
    if(abs(p.x)<35. && abs(p.y+4.)<16.) for(int i=0;i<3;i++) {
      vec4 center = foundations[i];
      float d = length(max(abs(p-center.xy)-vec2(5.55,4.87),0.));
      shadow += exp(-d*1.1);
      wallGlow += center.z * exp(-d*.31)*(1.-smoothstep(7.,10.,d));
      spill += marquee(p,center,softness,broad+flow);
    }
    mediump vec3 light = vec3(.22,.29,.42)+vec3(1.95,.91,.32)*(wallGlow*show);
    vec3 result = mix(surface*light,reflected,wet);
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
    float district=smoothstep(28.,56.,extent)*(1.-nearCourt*.93);
    float framing=smoothstep(-35.,24.,back);
    if(district>0.) {
      float avenue=smoothstep(18.,38.,-p.y)*(1.-smoothstep(4.2,9.9,cross));
      vec3 side=sideStreets(p,seconds,flow,softness);
      result=mix(result,side,district*(1.-.88*avenue)*(.36+.64*framing));
      if(avenue>.0) {
        float regular=abs(fract(p.y*.102)-.5)*9.8;
        float lamps=exp(-1.6*regular-3.2*abs(cross-3.49));
        float block=hash(vec2(floor(p.y*.102),sign(p.x-31.5))).g;
        lamps*=.11+.29*block;
        float upstream=step(31.5,p.x);
        float shift=seconds*mix(4.9,-6.2,upstream);
        float phase=(p.y+shift)*.077+upstream*.46;
        vec3 plate=hash(vec2(floor(phase),upstream+81.));
        float nose=(fract(phase)-.35-.29*plate.x)*12.987;
        float head=abs(nose);
        float wheel=abs(abs(cross-1.43)-.41);
        vec3 beam=mix(vec3(1.,.073,.012),vec3(.78,.85,1.),upstream);
        float cars=(exp(-2.79*head-8.9*wheel)+.071*exp(-.83*head-2.3*wheel))*(.34+.59*plate.g);
        float chassis=stripe(cross-1.43,.53,softness)*stripe(nose-(1.-upstream*2.)*1.23,1.11,softness);
        result*=1.-.64*chassis;
        result+=vec3(.047,.063,.083)*chassis*plate.r;
        vec3 road=vec3(.017,.037,.073)+vec3(.069,.046,.032)*cos(.26*p.y)*.21;
        road+=vec3(.136,.073,.035)*exp(-.32*regular-2.1*abs(cross-3.53))*(.27+.79*block);
        road+=(beam*cars*1.14+vec3(.98,.43,.126)*lamps)*(.79+.47*flow.r);
        result+=road*avenue*(1.-smoothstep(81.,111.,-p.y));
      }
    }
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

export function plaza(kit, towers, traffic) {
  const foundations = Array.from({length:3},(_,i) => {
    const building = towers[i];
    return building ? new THREE.Vector4(building.position.x,building.position.z,
      Math.min(1,(building.userData.value || 0)/6),building.userData.door??0) : new THREE.Vector4(500,500,0,0);
  });
  const water = kit.mirror = {skyAxis:{value:new THREE.Vector2()},skyOffset:{value:new THREE.Vector3()},metropolis:{value:new THREE.Vector4()},heading:{value:0},panorama:{value:kit.textures?.acquire('metropolitan') ?? null},outlook:{value:.344},planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const uniforms = {
    ...water, seconds:kit.phase.time, show:{value:1}, foundations:{value:foundations},
    gravel:{value:kit.textures?.acquire('asphalt') ?? null},
    ...traffic,
  };
  const plane = new THREE.PlaneGeometry(700,700).rotateX(-Math.PI/2);
  const material = new THREE.ShaderMaterial({
    uniforms,
    vertexShader: `
      uniform mat4 projector;
      varying vec3 plaza, eye;
      varying vec4 projected;
      void main() {
        vec4 p = modelMatrix*vec4(position,1.);
        plaza = position;
        eye = cameraPosition-p.xyz;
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

export function rain(kit) {
  const grid = new THREE.InstancedBufferGeometry();
  const coordinates = [];
  for (let x=-41;x<=41;x++) for(let z=-44;z<=29;z++) coordinates.push(x,z);
  grid.setAttribute('position',new THREE.Float32BufferAttribute([-1,0,0,1,0,0,-1,1,0,1,1,0],3));
  grid.setIndex([0,1,2,2,1,3]);
  grid.setAttribute('site',new THREE.InstancedBufferAttribute(new Float32Array(coordinates),2));
  grid.instanceCount = coordinates.length/2;
  const drops = new THREE.Mesh(grid,new THREE.ShaderMaterial({
    uniforms:{seconds:kit.phase.time,viewer:{value:new THREE.Vector3(0,40,150)}},
    side:THREE.DoubleSide, forceSinglePass:true, depthWrite:false, transparent:true,
    vertexShader: `
      ${weather}
      uniform vec3 viewer;
      attribute vec2 site;
      varying vec2 film;
      varying float opacity;
      void main() {
        vec3 seed = hash(site+27.73);
        float clock = seconds*(.54+.21*seed.z)+seed.x;
        float fraction = fract(clock);
        vec2 target = (site+(hash(site+(floor(clock)+1.)*1.75).xy-.5)*.59+.5)/.72;
        float height = 71.+seed.y*28.;
        float y = (1.-fraction)*height;
        float wind = .18+.044*sin(seconds*1.4+site.y*.17)+seed.x*.063;
        vec3 velocity = vec3(wind,1.,.085);
        vec3 center = vec3(target.x,.01,target.y)+velocity*y;
        vec3 right = normalize(cross(viewer-center,velocity));
        float speed = (.54+.21*seed.z)*height;
        float catchLight = 1.-smoothstep(1.,18.,length(vec2(min(abs(center.x-31.5),abs(center.z-11.)),y-3.1)));
        float depth = smoothstep(-42.,38.,center.z);
        float span = (.012+.018*seed.y)*speed;
        float radius = (.027+.026*seed.y)*mix(1.,1.6,depth);
        vec3 drop = center+velocity*position.y*span+right*position.x*radius;
        film = position.xy;
        float bands = .75+.25*sin(center.x*.143+center.z*.16+seconds*1.32);
        float veil = 1.-smoothstep(34.+seed.z*24.,height-1.,y);
        opacity = (.081+.29*seed.z)*smoothstep(.0,3.,y+.15)*veil*bands*(.72+catchLight*.89);
        gl_Position = projectionMatrix*modelViewMatrix*vec4(drop,1.);
      }
    `,
    fragmentShader: `
      varying vec2 film;
      varying float opacity;
      void main() {
        float dist = abs(film.x);
        float mask = (1.-smoothstep(.05,.99,dist))*(1.-smoothstep(.06,1.,film.y));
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
  kit.animate(t => drops.visible = t > .03);
}
