import * as THREE from 'three';
import { nightSky } from './firmament.js';
import { roadWater, spray, wake } from './tyre-water.js';

const weather = `
  uniform float seconds;
  vec3 hash(vec2 p) {
    vec3 q = fract(p.xyx*vec3(.1031,.103,.0973));
    q += dot(q,q.yzx+33.33);
    return fract((q.xxy+q.yzz)*q.zyx);
  }
  vec3 impact(vec2 cell, float t) {
    vec3 seed = hash(cell+27.73);
    float clock = t*(.54+.21*seed.z)+seed.x;
    return vec3((hash(cell+floor(clock)*1.75).xy-.5)*.59+.5,fract(clock));
  }
`;

const street = `
  ${nightSky}
  varying vec3 plaza;
  varying vec3 eye;
  varying vec4 projected;
  uniform sampler2D gravel, planar;
  ${roadWater}
  ${wake}
  uniform float show;
  uniform vec3 foundations[3];
  ${weather}
  float stripe(float d, float width, float aa) {
    return 1.-smoothstep(width-aa,width+aa,abs(d));
  }
  float square(vec2 p, vec2 radius) {
    vec2 edge = abs(p)-radius;
    return length(max(edge,0.))+min(max(edge.x,edge.y),0.);
  }
  void main() {
    vec2 p = plaza.xz;
    float extent = length(p);
    if (extent>116.) discard;
    float grazing = abs(normalize(eye).y);
    vec2 uv = p*vec2(.116,.11);
    float softness = max(.004,length(fwidth(p))*.46);
    vec3 color = texture2D(gravel,uv).rgb;
    vec2 bumps = texture2D(grain,uv).rg-.5;
    vec2 broad = texture2D(grain,p*.019).rg-.5;
    float slope = roadSlope(p);
    float lane = 1.-smoothstep(2.93,3.02,slope);
    float cross = abs(p.x-31.5);
    float along = abs(p.y-11.) < cross ? p.x : p.y;
    float curb = stripe(slope-3.04,.06,softness);
    vec2 tile = p * vec2(1.12,1.66);
    vec2 line = abs(fract(tile)-.5);
    float seam = 1.-smoothstep(.007,.012+softness,min(line.x,line.y));
    float grit = (.37+min(.52,color.r*2.9))*(.83+.28*hash(floor(tile)).z);
    vec3 surface = mix(vec3(.17,.197,.235)*grit*(1.-.38*seam),color*.53,lane);
    float junction = max(cross,abs(p.y-11.));
    float marks = stripe(slope,.044,softness)*step(.47,fract(along*.4))*step(4.7,junction);
    marks += stripe(slope-2.73,.046,softness)*step(3.9,junction);
    float zebra = min(abs(p.x+12.),min(abs(p.x-26.),abs(p.x-37.)));
    float bands = 1.-smoothstep(.105,.115+softness,abs(fract(p.y*1.94)-.5)*.5);
    marks += stripe(zebra,.89,softness)*stripe(p.y-11.,2.56,softness)*bands;
    surface += vec3(.29,.295,.28)*(marks+.55*curb)*(.83+bumps.y*1.45);
    float drainage = gutter(slope);
    float water = smoothstep(-.045,.016,depthAt(p,seconds));
    vec4 trackFlow = vec4(0.);
    if (water>0.) trackFlow = wheelWake(p,seconds,softness)*water*show;
    water *= 1.-.67*trackFlow.z;
    float grate = stripe(slope-2.79,.18,softness)*stripe(mod(along+3.,9.)-4.5,.49,softness);
    surface *= 1.-grate*(.52+.45*step(.45,fract(along*9.)));
    vec2 cell = p*.72;
    vec3 splash = impact(floor(cell),seconds);
    vec2 gap = fract(cell)-splash.xy;
    float r = length(gap);
    float ring = r-splash.z*.62;
    float impulse = (1.-smoothstep(.0,.047,abs(ring)))*(1.-smoothstep(.08,.33,splash.z));
    vec2 outward = gap/max(.001,r);
    float travelling = sin(along*4.-seconds*7.+broad.y*2.6);
    vec2 flow = texture2D(grain,uv*.38+vec2(-.18,.06)*seconds).rg-.5;
    vec2 rough = mix(bumps*1.15,broad*.36+flow*.26,water);
    rough += impulse*outward*.057+drainage*travelling*vec2(.022,.013);
    rough += trackFlow.xy*.106;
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
    float fresnel = .08+.7*pow(max(0.,1.-grazing),3.);
    float wet = min(.87,.105+.32*water+fresnel*.61);
    float shadow = 0.;
    float wallGlow = 0.;
    for(int i=0;i<3;i++) {
      vec3 center = foundations[i];
      float d = max(0.,square(p-center.xy,vec2(5.55,4.87)));
      shadow += exp(-d*1.1);
      wallGlow += center.z * exp(-d*.31);
    }
    vec3 light = vec3(.22,.29,.42)+vec3(1.95,.91,.32)*wallGlow*show;
    vec3 result = mix(surface*light,reflected,wet);
    result += impulse*vec3(.116,.158,.185)*(.3+.7*water);
    result += trackFlow.w*vec3(.15,.197,.24);
    result *= 1.-.76*min(1.,shadow);
    vec3 atmosphere = vec3(.019,.024,.033);
    result = mix(result,atmosphere,smoothstep(34.,72.,extent)*.76);
    if (extent > 34.) {
      vec3 distant = farCity(-normalize(eye),seconds);
      result = mix(result,distant,smoothstep(34.,86.,extent));
    }
    gl_FragColor = vec4(result,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function plaza(kit, towers, traffic) {
  const foundations = Array.from({length:3},(_,i) => {
    const building = towers[i];
    return building ? new THREE.Vector3(building.position.x,building.position.z,
      Math.min(1,(building.userData.value || 0)/6)) : new THREE.Vector3(500,500,0);
  });
  const water = kit.mirror = {panorama:{value:kit.textures?.acquire('metropolitan') ?? null},outlook:{value:.344},planar:{value:null},projector:{value:new THREE.Matrix4()}};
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
    fragmentShader: street,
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
