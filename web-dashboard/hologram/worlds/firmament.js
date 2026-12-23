import * as THREE from 'three';
import { artwork } from './artwork.js';
import { farWall } from '../recess.js';
import { windowSeat } from './scene-view.js';

const panoramaDepth = (_, config) => config.viewResponse === 'window' ? 0 : 34;

const plans = new WeakMap();

const skyShare = .5;
export const rearWall = { axis:new THREE.Vector2(.72,.694), foot:new THREE.Vector2(39,-28), depth:30 };

export function skyStep({ growth = 1 } = {}) {
  return growth**(1-skyShare);
}

export function skyEye(pass,out) {
  return out.copy(pass.camera.position).multiplyScalar(skyStep(pass));
}

export function wallDistance({ y, z }) {
  const { axis, foot, depth } = rearWall;
  return (y-foot.x)*axis.x+(z-foot.y)*axis.y+depth;
}

function groundPlan({ attributes:{ position } }) {
  const points = Array.from({length:position.count},(_,i)=>[position.getX(i),position.getZ(i)]).sort((a,b)=>a[0]-b[0] || a[1]-b[1]);
  const inside = ([ax,az],[bx,bz],[cx,cz]) => (bx-ax)*(cz-az)<=(bz-az)*(cx-ax);
  const edge = () => points.reduce((line,point)=>{
    while (line.length>1 && inside(line.at(-2),line.at(-1),point)) line.pop();
    line.push(point);
    return line;
  },[]);
  const front = edge();
  points.reverse();
  return [...front,...edge()];
}

export function lastScenery(root,name) {
  const mesh = root.getObjectByName(name);
  if (!plans.has(mesh.geometry)) plans.set(mesh.geometry,groundPlan(mesh.geometry));
  mesh.updateWorldMatrix(true,false);
  const m = mesh.matrixWorld.elements;
  return plans.get(mesh.geometry).reduce((far,[x,z])=>Math.min(far,x*m[2]+z*m[10]+m[14]),Infinity);
}

export function skyPlane() {
  const skyOffset = {value:new THREE.Vector3()}, skyAxis = {value:new THREE.Vector2()};
  const origin = new THREE.Vector3(), viewer = new THREE.Vector3();
  return {
    uniforms:{skyOffset,skyAxis},
    place(phase,depth,wall) {
      const config = phase?.config, pass = phase?.passes?.[0];
      const eye = pass && skyEye(pass,viewer);
      const chair = wall && windowSeat(phase);
      if (chair) {
        skyAxis.value.set(0,1/(eye.z-wall()));
        skyOffset.value.copy(eye).sub(chair);
        return origin.copy(chair);
      }
      const seat = config?.seat;
      if (!eye || config?.mode!=='duo' || depth===0) {
        skyOffset.value.set(0,0,0);
        skyAxis.value.set(0,0);
        return;
      }
      if (depth===null) {
        skyOffset.value.copy(eye).sub(pass.camera.position);
        skyAxis.value.copy(rearWall.axis).divideScalar(wallDistance(eye));
        return;
      }
      const tilt = (config.angle-90)*Math.PI/180;
      const y = Math.sin(tilt), z = Math.cos(tilt);
      origin.set(0,seat?.y ?? config.eyeY ?? eye.y,seat?.z ?? config.eyeZ ?? eye.z);
      const behind = typeof depth==='function' ? depth(origin.y*y+origin.z*z,config) : depth;
      const room = farWall(config,phase.passes);
      const span = Math.max(1,eye.y*y+eye.z*z+(room===null ? behind : Math.max(behind,room)));
      skyAxis.value.set(y/span,z/span);
      skyOffset.value.copy(eye).sub(origin);
      return origin;
    },
  };
}

export const backdrop = `
  uniform vec3 skyOffset;
  uniform vec2 skyAxis;
  vec3 skyRay(vec3 ray) {
    return ray-dot(ray.yz,skyAxis)*skyOffset;
  }
`;

export const skyWindow = `
  vec2 skyAt(vec3 ray) {
    vec3 origin=cameraPosition-vec3(0.,39.,-28.);
    vec2 axis=vec2(.72,.694);
    float travel=(dot(origin.yz,axis)+30.)/max(.01,-dot(ray.yz,axis));
    vec3 projected=origin+ray*travel;
    return vec2(projected.x,dot(projected.yz,vec2(axis.y,-axis.x)));
  }
`;

export const skyPlate = `
  float photoLongitude(float u) {
    float x = u-.5;
    float edge = max(0.,abs(x)-.32);
    return .5+clamp(x,-.32,.32)+sign(x)*(.178*edge)/(.178+edge);
  }
  vec3 photoBearings(vec2 ray,float origin,float scale) {
    float arc=atan(max(.000001,abs(ray.x)),-ray.y);
    if (arc<1.57) return vec3(vec2(photoLongitude(origin+scale*sign(ray.x)*arc)),step(0.,ray.x));
    float overlap=1.-smoothstep(2.56,3.14159265,arc);
    return vec3(photoLongitude(origin-scale*arc),photoLongitude(origin+scale*arc),.5+.5*sign(ray.x)*overlap);
  }
  vec3 photoSample(sampler2D plate,vec3 bearing,float h) {
    vec2 l=vec2(bearing.x,h),r=vec2(bearing.y,h);
    vec2 lx=dFdx(l),ly=dFdy(l),rx=dFdx(r),ry=dFdy(r);
    bool right=bearing.z>=1.;
    vec3 base=textureGrad(plate,right?r:l,right?rx:lx,right?ry:ly).rgb;
    if (bearing.z<=0. || right) return base;
    return mix(base,textureGrad(plate,r,rx,ry).rgb,bearing.z);
  }
`;

export const nightSky = `
  ${skyPlate}
  uniform sampler2D panorama;
  uniform float outlook;
  vec3 farCity(vec3 ray,float clock) {
    float zenith = asin(clamp(ray.y,-1.,1.));
    vec3 distant;
    float v = (zenith + outlook)*2.21;
    if (outlook>.6) {
      vec3 anchor=cameraPosition+vec3(0.,22.,111.);
      vec2 axis=normalize(vec2(.52,.86));
      vec3 plane=anchor+ray*dot(anchor.yz,axis)/max(.15,-dot(ray.yz,axis));
      float u=.363+plane.x*.00543;
      v=.27+dot(plane.yz,vec2(axis.y,-axis.x))*.01357;
      float drift=smoothstep(.41,.78,v)*smoothstep(.071,.19,length(vec2((u-.122)*2.5,v-.846)));
      u+=drift*(.006*sin(clock*.147)+.0032*sin(clock*.41+v*6.));
      vec2 uv=vec2(u,clamp(v,.0,1.));
      vec2 dx=dFdx(uv),dy=dFdy(uv);
      float seam=fract(u+.05);
      distant=textureGrad(panorama,vec2(fract(u),uv.y),dx,dy).rgb;
      if(seam<.10){
        float t=seam*10.;
        vec3 a=textureGrad(panorama,vec2(.95+.048*t,uv.y),dx,dy).rgb;
        vec3 b=textureGrad(panorama,vec2(.002+.048*t,uv.y),dx,dy).rgb;
        distant=mix(a,b,smoothstep(.1,.9,t));
      }
      float skyline=1.-smoothstep(.261,.435,v);
      distant=mix(distant,vec3(.021,.042,.076),skyline*.57);
      distant+=vec3(.059,.019,.013)*skyline*exp(-8.*abs(u-.16));
    } else {
      distant=photoSample(panorama,photoBearings(ray.xz,.584,.95492966),clamp(v,.0,1.));
    }
    float flash = mod(clock+2.1,17.9);
    float lightning = exp(-10.*abs(flash-6.))+.42*exp(-11.*abs(flash-6.29));
    distant *= vec3(1.21,1.24,1.32)+.78*distant;
    distant *= 1.+lightning*smoothstep(.34,.72,v)*2.1;
    distant = mix(distant,vec3(.009,.017,.026),smoothstep(.855,1.21,v));
    return mix(vec3(.013,.017,.023),distant,smoothstep(-.035,.16,v));
  }
`;

const weathers = {
  skyline: ['storm', [.055,.079,.105], [.073,.077,.094], .074, .425],
  columns: ['supercell', [.9,.78,.65], [.85,.56,.32], .021, .51],
  ring: ['cloud', [.61,1.13,1.62], [.13,.58,.62], .05, .42],
  ribbon: ['sunrise', [.98,.65,.6], [.56,.51,.62], -.15, .48],
  stack: ['dusk', [.95,.48,.29], [.86,.4,.19], .11, .52],
  beams: ['sunrise', [.85,.57,.56], [.22,.43,.53], -.106, .6],
  deck: ['dusk', [.105,.143,.31], [.12,.102,.164], .01, .45],
  heat: ['sunrise', [.48,.38,.58], [.28,.32,.51], .064, .53],
};

const outskirts = { skyline: 'Outer boroughs', columns: 'Prairie and wagon road', ribbon: 'Snowfields', deck: 'Mist over Higashiyama' };

export function firmament(textures) {
  const plane = skyPlane(), viewer = new THREE.Vector3();
  const uniforms = {
    ...plane.uniforms,
    blueHour:{value:0},metropolis:{value:new THREE.Vector4()},heading:{value:0},
    stormCrown:{value:new THREE.Vector3(12,53,-6)},
    panorama:{value:null},outlook:{value:.366},cityNight:{value:0},
    daylight: {value: null}, tint: {value: new THREE.Vector3()}, haze: {value: new THREE.Vector3()},
    time: {value: 0}, shift: {value: 0}, slope: {value: 0}, squall: {value: 0},
  };
  const vertexShader = `
      ${backdrop}
      varying vec3 aim;
      void main() {
        aim = skyRay(position);
        vec4 p = projectionMatrix * vec4(mat3(viewMatrix) * position,1.);
        gl_Position = p.xyww;
      }
    `;
  const layer = fragmentShader => new THREE.ShaderMaterial({
    side: THREE.BackSide, depthWrite: false, uniforms, vertexShader, fragmentShader,
  });
  const surface = layer(`
      ${skyWindow}
      uniform float outlook;
      uniform sampler2D daylight;
      uniform vec3 tint, haze;
      uniform float time, shift, slope, squall;
      varying vec3 aim;
      void main() {
        vec3 d = normalize(aim);
        float elevation = asin(clamp(d.y,-1.,1.))+slope;
        float u = atan(d.x,-d.z)/6.2831853*(1.+2.*squall)+.6+shift;
        if(outlook>.6){
          vec2 beyond=skyAt(d);
          u=.6+shift+beyond.x*.00153;
          elevation=.184+.0074*beyond.y;
        }
        float v = max(elevation,0.)*(.91+.64*squall);
        vec2 uv = vec2(u+time*.00047, v);
        vec3 sky = (exp2(texture2D(daylight,uv).rgb*8.)-1.)/16.;
        float flash = mod(time+2.1,17.9);
        float cloud = smoothstep(.14,.68,sky.g);
        sky = mix(sky,pow(sky*1.65,vec3(2.4))*.63,squall*.86);
        float light = exp(-14.*abs(flash-6.))+.4*exp(-11.*abs(flash-6.29));
        sky *= tint * (1.+light*squall*cloud*1.45);
        sky = mix(sky,haze,(1.-smoothstep(-.03,.145,elevation))*.63);
        sky = mix(sky,haze*vec3(.28,.35,.47),smoothstep(.0,.56,-elevation));
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `);
  const citySurface = layer(`
      uniform sampler2D panorama;
      uniform float outlook,heading;
      uniform vec4 metropolis;
      ${artwork.night.stormSky}
      uniform vec3 skyOffset;
      uniform float time;
      varying vec3 aim;
      void main() {
        vec3 d = normalize(aim);
        vec3 sky = clouds(d,time,metropolis+vec4(skyOffset,0.),heading);
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `);
  const eveningSurface = layer(`
      uniform sampler2D panorama;
      uniform float outlook,heading;
      uniform vec4 metropolis;
      ${artwork.evening}
      uniform vec3 skyOffset;
      uniform float time;
      varying vec3 aim;
      void main() {
        vec3 d = normalize(aim);
        vec3 sky = twilight(d,metropolis+vec4(skyOffset,0.),heading,time);
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `);
  const stormSurface = layer(`
      ${skyPlate}
      uniform sampler2D panorama;
      uniform float outlook,heading;
      ${backdrop}
      uniform vec3 stormCrown;
      uniform float time;
      varying vec3 aim;
      void main() {
        vec3 d = normalize(aim);
        float flash = mod(time+2.1,17.9);
        float light = exp(-14.*abs(flash-6.))+.4*exp(-11.*abs(flash-6.29));
        float lon = atan(d.x,-d.z);
        float lat = asin(clamp(d.y,-1.,1.));
        vec3 bearing=normalize(skyRay(stormCrown-cameraPosition));
        float deck=asin(clamp(bearing.y,-1.,1.));
        float yaw=atan(bearing.x,-bearing.z);
        float around=atan(sin(lon-yaw),cos(lon-yaw))*cos(deck);
        float angle=lat-deck;
        float reverse=smoothstep(-.21,.26,-cos(heading));
        float side=abs(sin(heading));
        float vertical=.254+angle*outlook*.83-.068*reverse-.075*side;
        float altitude=vertical<.074 ? .027+.047*exp((vertical-.074)*21.28)
          : vertical>.77 ? .77+.225*(vertical-.77)/(.225+vertical-.77) : vertical;
        float drift=.008*sin(.095*time+5.5*angle)+.005*cos(.06*time+3.4*around);
        float slide=.482+.21*side*sin(heading);
        float track=around*outlook*.419+drift;
        vec2 lookup=vec2(photoLongitude(slide+track),altitude);
        vec3 cell=texture2D(panorama,lookup).rgb;
        if(reverse>0.) {
          vec2 rear=vec2(photoLongitude(slide-track),altitude);
          cell=mix(cell,texture2D(panorama,rear).rgb,reverse);
          lookup.x=mix(lookup.x,rear.x,reverse);
        }
        vec3 sky = cell*(1.22+cell*.79)+light*vec3(.34,.48,.81)*(.08+cell);
        float backlight=1.-smoothstep(.08,.61,lookup.x);
        vec3 dusk=mix(vec3(.157,.178,.21),vec3(1.22,.49,.155),backlight);
        float haze=1.-smoothstep(-.044,.232,vertical);
        float shafts=smoothstep(.055,.25,cell.r)*backlight;
        float ray=sin(318.*around-vertical*27.+time*.18)+sin(487.*around-vertical*47.+time*.31);
        sky=mix(sky,dusk,haze*.88);
        sky+=dusk*shafts*(.12+.036*ray)*(1.-smoothstep(.12,.33,vertical));
        sky+=vec3(.132,.049,.015)*backlight*exp(-6.*abs(vertical-.12));
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `);
  surface.addEventListener('dispose', () => {
    citySurface.dispose();
    eveningSurface.dispose();
    stormSurface.dispose();
  });
  const group = new THREE.Mesh(new THREE.SphereGeometry(1,32,16),surface);
  group.frustumCulled = false;
  group.renderOrder = 1000;
  group.raycast = () => {};
  return {
    group,
    restore() { group.material = surface; },
    anchor(rig) {
      const name=outskirts[rig?.kind], wall=name && (()=>lastScenery(rig.root,name));
      const panorama=rig?.kind==='skyline' || rig?.kind==='deck';
      const origin=plane.place(rig?.phase,panorama ? panoramaDepth : rig?.kind==='columns' ? 21 : null,wall);
      if(panorama){
        const m=rig.root.matrixWorld.elements;
        const pass=rig.phase.passes?.[0];
        const {x,y,z}=pass ? skyEye(pass,viewer).sub(pass.camera.position) : viewer.set(0,0,0);
        const city=uniforms.metropolis.value.set(m[12]-x,m[13]-y,m[14]-z,Math.hypot(m[0],m[2]));
        uniforms.heading.value=rig.root.rotation.y;
        if(rig.kind==='skyline'){
          rig.mirror.metropolis.value.copy(city);
          rig.mirror.skyOffset.value.copy(uniforms.skyOffset.value);
          rig.mirror.skyAxis.value.copy(uniforms.skyAxis.value);
          rig.mirror.heading.value=rig.root.rotation.y;
        }
      }
      if (rig?.kind==='columns') {
        const m=rig.root.matrixWorld;
        const lean=rig.phase.stormBank;
        const crown=uniforms.stormCrown.value.set(12,53,-32);
        if (lean) crown.addScaledVector(lean,53);
        crown.applyMatrix4(m);
        const yaw=rig.root.rotation.y;
        const rear=lean?.lengthSq() ? THREE.MathUtils.smoothstep(-Math.cos(yaw),-.18,.65) : 1;
        const horizon=m.elements[14]-(32+53*Math.hypot(lean?.x??0,lean?.z??0))*m.getMaxScaleOnAxis();
        crown.z+=rear*(horizon-crown.z);
        if (windowSeat(rig.phase)) crown.lerpVectors(origin,crown,(origin.z-wall())/(origin.z-crown.z));
        uniforms.heading.value=yaw;
      }
    },
    set(rig, clock, effects, folded) {
      group.visible = !!rig;
      if (!rig) { group.material=surface; return; }
      if (rig.sky) {
        group.material = rig.sky;
        rig.sky.uniforms.horizon.value = folded ? .565 : .003;
        return;
      }
      const [image, tint, haze, shift, slope] = weathers[rig.kind];
      const city = rig.kind === 'skyline';
      const storm = rig.kind === 'columns';
      const evening = rig.kind === 'deck';
      group.material = city ? citySurface : evening ? eveningSurface : storm ? stormSurface : surface;
      uniforms.cityNight.value = storm ? -1 : Number(city);
      uniforms.blueHour.value = Number(evening);
      uniforms.panorama.value = city ? textures.acquire('metropolitan') : storm ? textures.acquire('supercell') :
        evening ? rig.weather : null;
      uniforms.outlook.value = storm ? folded ? 5.1 : 3.2 : folded ? .763 : .344;
      if (rig.mirror?.outlook) rig.mirror.outlook.value = uniforms.outlook.value;
      uniforms.daylight.value = city || evening || storm ? null : textures.acquire(image);
      uniforms.tint.value.fromArray(tint);
      uniforms.haze.value.fromArray(haze);
      uniforms.time.value = effects ? clock : 0;
      uniforms.shift.value = shift;
      uniforms.slope.value = folded ? .64+slope*.49 : slope;
      uniforms.squall.value = image === 'storm' ? 1 : 0;
    },
  };
}
