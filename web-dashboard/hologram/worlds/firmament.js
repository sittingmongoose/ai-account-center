import * as THREE from 'three';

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
    if (bearing.z<=0.) return textureGrad(plate,l,lx,ly).rgb;
    if (bearing.z>=1.) return textureGrad(plate,r,rx,ry).rgb;
    return mix(textureGrad(plate,l,lx,ly).rgb,textureGrad(plate,r,rx,ry).rgb,bearing.z);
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
      vec3 eye=cameraPosition;
      float yaw=atan(eye.x,length(eye.yz+vec2(0.,123.)));
      float pitch=atan(eye.y,eye.z+76.);
      float u=.349+2.93*(asin(clamp(ray.x,-1.,1.))+yaw);
      v=.314+6.73*(atan(ray.y,-ray.z)+pitch);
      distant=texture2D(panorama,vec2(photoLongitude(u),clamp(v,.0,1.))).rgb;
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

export function firmament(textures) {
  const uniforms = {
    blueHour:{value:0},
    stormCrown:{value:new THREE.Vector3(12,53,-6)},
    panorama:{value:null},outlook:{value:.366},cityNight:{value:0},
    daylight: {value: null}, tint: {value: new THREE.Vector3()}, haze: {value: new THREE.Vector3()},
    time: {value: 0}, shift: {value: 0}, slope: {value: 0}, squall: {value: 0},
  };
  const surface = new THREE.ShaderMaterial({
    side: THREE.BackSide, depthWrite: false,
    uniforms,
    vertexShader: `
      varying vec3 aim;
      void main() {
        aim = position;
        vec4 p = projectionMatrix * vec4(mat3(viewMatrix) * position,1.);
        gl_Position = p.xyww;
      }
    `,
    fragmentShader: `
      ${nightSky}
      uniform float cityNight, blueHour;
      uniform vec3 stormCrown;
      uniform sampler2D daylight;
      uniform vec3 tint, haze;
      uniform float time, shift, slope, squall;
      varying vec3 aim;
      void main() {
        vec3 d = normalize(aim);
        float elevation = asin(clamp(d.y,-1.,1.))+slope;
        float u = atan(d.x,-d.z)/6.2831853*(1.+2.*squall)+.6+shift;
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
        if (blueHour>.5) {
          vec2 q=vec2(atan(d.x,-d.z)*.78,.13+elevation*1.02);
          if(outlook>.6) {
            q.x=2.59*(asin(clamp(d.x,-1.,1.))+atan(cameraPosition.x,length(cameraPosition.yz+vec2(0.,123.))));
            q.y=.099+4.9*(atan(d.y,-d.z)+atan(cameraPosition.y,cameraPosition.z+76.));
          }
          q.x=photoLongitude(.56+q.x+.022*sin(.03*time));
          vec3 bank=texture2D(panorama,vec2(q.x,max(.081,q.y))).rgb;
          float glow=exp(-5.7*abs(q.y-.173));
          sky=vec3(.028,.048,.121)+bank*vec3(.118,.128,.169)+glow*vec3(.18,.048,.013);
          sky=mix(vec3(.141,.164,.266),sky,smoothstep(-.048,.27,q.y));
        }
        if (cityNight>.5) sky = farCity(d,time);
        if (cityNight<-.5) {
          float lon = atan(d.x,-d.z);
          float lat = asin(clamp(d.y,-1.,1.));
          vec3 bearing=normalize(stormCrown-cameraPosition);
          float deck=asin(clamp(bearing.y,-1.,1.));
          float yaw=atan(bearing.x,-bearing.z);
          float around=atan(sin(lon-yaw),cos(lon-yaw))*cos(deck);
          float angle=lat-deck;
          float vertical=.39+angle*outlook;
          float altitude=vertical<.074 ? .027+.047*exp((vertical-.074)*21.28)
            : vertical>.90 ? .90+.096*(1.-exp((.90-vertical)*10.41)) : vertical;
          float drift=.008*sin(.095*time+5.5*angle)+.005*cos(.06*time+3.4*around);
          vec2 lookup = vec2(.54+around*outlook*.421+drift,altitude);
          lookup.x = photoLongitude(lookup.x);
          vec3 cell = texture2D(panorama,clamp(lookup,0.,1.)).rgb;
          sky = cell*(1.22+cell*.79)+light*vec3(.34,.48,.81)*(.08+cell);
          float backlight=1.-smoothstep(.08,.61,lookup.x);
          vec3 dusk=mix(vec3(.157,.178,.21),vec3(1.22,.49,.155),backlight);
          float haze=1.-smoothstep(-.018,.152,vertical);
          sky=mix(sky,dusk,haze*.88);
          sky+=vec3(.132,.049,.015)*backlight*exp(-6.*abs(vertical-.12));
        }
        gl_FragColor = vec4(sky,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const group = new THREE.Mesh(new THREE.SphereGeometry(1,32,16),surface);
  group.frustumCulled = false;
  group.renderOrder = 1000;
  group.raycast = () => {};
  return {
    group,
    restore() { group.material = surface; },
    anchor(rig) {
      if (rig?.kind==='columns') uniforms.stormCrown.value.set(12,53,-32).applyMatrix4(rig.root.matrixWorld);
    },
    set(rig, clock, effects, folded) {
      group.visible = !!rig;
      if (!rig) { group.material=surface; return; }
      group.material = rig.sky ?? surface;
      if (rig.sky) {
        rig.sky.uniforms.horizon.value = folded ? .565 : .003;
        return;
      }
      const [image, tint, haze, shift, slope] = weathers[rig.kind];
      const city = rig.kind === 'skyline';
      const storm = rig.kind === 'columns';
      uniforms.cityNight.value = storm ? -1 : Number(city);
      const evening = rig.kind === 'deck';
      uniforms.blueHour.value = Number(evening);
      uniforms.panorama.value = city ? textures.acquire('metropolitan') : storm ? textures.acquire('supercell') :
        evening ? textures.acquire('sealine') : null;
      uniforms.outlook.value = storm ? folded ? 5.1 : 3.2 : folded ? .763 : .344;
      if (rig.mirror?.outlook) rig.mirror.outlook.value = uniforms.outlook.value;
      uniforms.daylight.value = textures.acquire(image);
      uniforms.tint.value.fromArray(tint);
      uniforms.haze.value.fromArray(haze);
      uniforms.time.value = effects ? clock : 0;
      uniforms.shift.value = shift;
      uniforms.slope.value = folded ? .64+slope*.49 : slope;
      uniforms.squall.value = image === 'storm' ? 1 : 0;
    },
  };
}
