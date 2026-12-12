import * as THREE from 'three';

const lighting = `
  uniform float daylight, twilight, sweepAngle, reveal;
  uniform vec3 sun, viewer, reefScale, reefOrigin;
  uniform highp sampler3D brine;
  varying vec3 p;
  vec3 scatter(vec3 n, float air) {
    vec3 view = normalize((viewer-p)*reefScale);
    vec3 normal = normalize(n/reefScale);
    vec3 coast = p*reefScale+reefOrigin;
    vec2 lamp = normalize(coast.xz-vec2(-5.,-9.));
    float beam = smoothstep(.931,.999,dot(lamp,vec2(cos(sweepAngle),sin(sweepAngle))));
    float crest = smoothstep(.38,6.9,p.y);
    float edge = 1.-abs(dot(normal,view));
    vec3 key = normalize(mix(vec3(-.66,.411,-1.),sun,daylight));
    float rim = pow(max(0.,dot(view,-key)),4.);
    float light = max(0.,dot(normal,key))+.68*rim*(.32+edge);
    vec3 blue = vec3(.082,.173,.282)+vec3(.44,.57,.74)*(.35*crest+.82*light);
    vec3 white = vec3(.31,.55,.74)+vec3(1.81,1.62,1.41)*light;
    float facing = clamp(.54-.39*normal.x+.25*normal.y,.12,1.);
    float nearCape = 1.-smoothstep(13.,28.,coast.x);
    float lit = (.21+.79*crest)*(.21+.79*nearCape)*(.35+facing+.26*edge);
    vec3 amber = vec3(1.,.53,.245)*(twilight*(.29+light)+(1.-daylight)*lit*(.33+.85*beam));
    return (mix(blue,white,daylight)+amber)*air;
  }
`;

const output = `
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const waveVertex = `
  attribute vec4 fold;
  attribute vec4 tangentPair;
  uniform vec2 swells, impacts;
  uniform float seconds;
  varying vec3 p, upward;
  varying vec4 flow;
  float runup(float age) {
    return smoothstep(.0,.43,age)*(1.-smoothstep(.47,2.65,age));
  }
  void main() {
    if (position.y>1.5) {
      float u = position.x, s = position.z;
      vec2 age = mod(impacts+5.6-tangentPair.w-.31*u,5.6);
      float surge = runup(age.x)+.68*runup(age.y);
      float chop = sin(3.7*s+4.9*seconds-11.*u)+.52*sin(6.8*s-3.3*seconds+16.*u);
      float spill = smoothstep(.0,.68,u);
      vec2 xz = fold.xy+tangentPair.xy*(.28+.72*surge)*spill;
      float y = fold.z+(.08+.16*surge)*chop+surge*(.24+.49*spill+tangentPair.z);
      p = vec3(xz.x,y,xz.y);
      upward = normalize(vec3(tangentPair.x,1.+spill,tangentPair.y));
      float fade = smoothstep(.0,.12,u)*(1.-smoothstep(.69,1.,u))*fold.w;
      flow = vec4(u,fade*(.41+.59*surge),-1.-surge,s);
      gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
      return;
    }
    float s = position.z;
    float age = mix(swells.x,swells.y,position.y);
    float z = -6.+7.7*s;
    float lag = s*s*1.12+.27*s+.064*sin(2.23*z+seconds);
    float t = age-lag;
    float birth = smoothstep(-3.54,-1.16,t)*(1.-smoothstep(1.49,1.96,age));
    float body = birth*(1.-smoothstep(-.02,1.66,t))*(1.-smoothstep(.52,1.,abs(s)));
    float plunge = smoothstep(-1.52,.21,t);
    float height = (1.48+2.03*smoothstep(-2.1,-.07,t))*(1.-position.y*.39);
    float ruffle = .14*sin(z*1.71+seconds*2.7)+.109*sin(4.5*z-4.*seconds)+.068*sin(11.*z-3.*seconds);
    height *= body*(1.+ruffle);
    float x = 11.83+.45*s+.2*sin(z*1.18)+4.55*clamp(-t,0.,3.54)-.71*max(0.,t);
    vec2 section = mix(fold.xy,fold.zw,plunge);
    vec2 tangent = mix(tangentPair.xy,tangentPair.zw,plunge);
    float aeration = smoothstep(.16,.72,section.y)*plunge;
    p = vec3(x+section.x+ruffle*(.48+1.45*aeration),section.y*height-.035,z);
    upward = normalize(vec3(-tangent.y*height,tangent.x,.0001));
    flow = vec4(position.x,body,aeration,t);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const waveFragment = lighting+`
  varying vec3 upward;
  varying vec4 flow;
  uniform float seconds;
  void main() {
    bool wash = flow.z<0.;
    vec3 stream = vec3(p.z,flow.x*12.+flow.w*3.4,flow.w);
    if (wash) stream = vec3(flow.w+.18*sin(10.*flow.x+seconds*3.),flow.x*5.-seconds*2.9,seconds*.69);
    vec3 rolls = texture(brine,stream*vec3(.041,.028,.053)).rgb-.5;
    vec3 lace = texture(brine,(stream+rolls*.46)*vec3(.16,.071,.085)).rgb-.5;
    vec3 grain = texture(brine,stream*.49+lace*.24).rgb-.5;
    float bubble = rolls.r+.48*lace.b+.3*grain.g;
    float cap = wash ? .79 : smoothstep(.12,.8,flow.z+.72*bubble);
    float vein = 1.-smoothstep(.02,.14,abs(bubble+.22*rolls.b));
    float foam = clamp(cap*(.72+.7*bubble+.43*vein)+.26*vein*smoothstep(.44,.81,flow.z+rolls.g),0.,1.);
    vec3 view = normalize((viewer-p)*reefScale);
    vec3 face = normalize(cross(dFdx(p),dFdy(p)));
    vec3 n = normalize(upward);
    if (dot(view,n/reefScale)<0.) n = -n;
    n = normalize(n+.45*face+.26*rolls+.28*lace+.13*grain);
    vec3 normal = normalize(n/reefScale);
    float rim = pow(1.-clamp(dot(normal,view),0.,1.),3.);
    float shine = pow(max(0.,dot(reflect(-view,normal),sun)),92.)*daylight;
    float high = smoothstep(.0,2.86,p.y);
    vec3 sea = mix(vec3(.003,.019,.042),vec3(.009,.13,.181),high)*(.7+1.54*daylight);
    vec3 sky = scatter(n,.31*rim+.085*high+.06*lace.r);
    vec3 color = mix(sea+sky,scatter(n,.59+.49*cap+.73*bubble+.28*vein),foam);
    color += vec3(1.7,1.34,.9)*shine;
    float weight = smoothstep(.0,.31,p.y)*smoothstep(.0,.32,flow.y);
    if (wash) {
      float lacework = smoothstep(-.18,.18,bubble+.22*vein-.17*(1.+flow.z));
      weight = smoothstep(.0,.23,p.y)*flow.y*(.14+.86*lacework);
    }
    gl_FragColor = vec4(color,reveal*weight*(.61+.34*foam+.04*rim));
`+output;

function front() {
  const position = [], fold = [], tangent = [], index = [];
  const profile = [
    [-4.5,0,-4.5,0],[-2.6,.11,-2.34,.09],[-1.57,.29,-.53,.27],[-.94,.56,-.05,.53],
    [-.56,.83,-.28,.76],[-.23,.95,-.91,.79],[-.08,.99,-1.24,.55],[.04,1,-1.39,.74],
    [.31,.99,-1.08,.97],[.85,.92,-.41,1.04],[1.71,.73,.84,.91],[2.9,.45,2.68,.55],
    [4.73,.19,4.64,.21],[6.29,.065,6.35,.071],[7.85,0,7.85,0],
  ];
  const points = profile.map(row=>new THREE.Vector4(...row));
  for (const [secondary,spans,steps] of [[0,80,2],[1,52,1]]) {
    for (let i=0;i<profile.length;i++) {
      const a = points[Math.max(0,i-1)], b = points[i];
      const c = points[Math.min(i+1,points.length-1)], d = points[Math.min(i+2,points.length-1)];
      const slope = new THREE.Vector4().subVectors(c,a);
      const next = new THREE.Vector4().subVectors(d,b);
      for (let k=0;k<(i===points.length-1 ? 1 : steps);k++) {
        const t = k/steps;
        const shape = b.clone().lerp(c,t).addScaledVector(slope,.5*t*(1-t)**2).addScaledVector(next,-.5*t*t*(1-t));
        const direction = slope.clone().lerp(next,t);
        for (let j=0;j<=spans;j++) {
          const v = position.length/3;
          position.push((i+t)/(profile.length-1),secondary,2*j/spans-1);
          fold.push(...shape);
          tangent.push(...direction);
          if ((i||k) && j) index.push(v-spans-2,v-1,v,v,v-spans-1,v-spans-2);
        }
      }
    }
  }
  const ledges = [
    [4.5,-1.28,2.83,.19],[5.8,-1.19,2.06,.16],[7.1,-1.41,1.97,.32],
    [8.1,-1.77,1.64,.49],[9.43,-1.91,1.42,.29],[10.38,-2.47,1.2,.74],
    [10.97,-3.62,1.39,.87],[11.89,-4.79,1.36,.8],[12.16,-6.38,1.11,1.],
    [11.38,-7.93,1.23,.96],[11.66,-9.26,1.05,.9],
  ];
  const spans = (ledges.length-1)*5;
  for (let j=0;j<=spans;j++) {
    const k = Math.min(ledges.length-2,Math.floor(j/5));
    const [x,z,h,dx] = ledges[k].map((a,i)=>THREE.MathUtils.lerp(a,ledges[k+1][i],j/5-k));
    const dz = Math.sqrt(1-dx*dx);
    const fade = Math.min(1,j/5,(spans-j)/5);
    for (let i=0;i<=12;i++) {
      const v = position.length/3, u = i/12;
      const reach = u*(1.84+1.46*u+.27*Math.sin(j*1.5));
      const y = h*(1-THREE.MathUtils.smoothstep(u,.04,.59))+.15+.12*Math.sin(j*.83+6*u);
      position.push(u,2,j*.32);
      fold.push(x+reach*dx,z+reach*dz,y,fade);
      tangent.push(dx,dz,0,.22+.027*Math.abs(j-38));
      if (i && j) index.push(v-14,v-1,v,v,v-13,v-14);
    }
  }
  for (let j=0;j<=26;j++) {
    const along = j/26;
    const x = 10.74+11.26*along;
    const z = -6.58+3.15*along+.26*Math.sin(.98*j);
    const fade = Math.min(1,j/4,(26-j)/7);
    for (let i=0;i<=9;i++) {
      const v = position.length/3, u = i/9;
      const curl = Math.exp(-31*(u-.47)**2)*(.92-.25*along+.17*Math.cos(1.5*j));
      position.push(u,2,18+j*.45);
      fold.push(x,z+3.9*(u-.59),.07+.26*curl,fade);
      tangent.push(-.31,.95,curl,.014*j);
      if (i && j) index.push(v-11,v-1,v,v,v-10,v-11);
    }
  }
  return geometry({position:[position,3],fold:[fold,4],tangentPair:[tangent,4]},index);
}

function geometry(attributes,index) {
  const mesh = new THREE.BufferGeometry();
  for (const [key,[data,count]] of Object.entries(attributes)) {
    mesh.setAttribute(key,new THREE.Float32BufferAttribute(data,count));
  }
  if (index) mesh.setIndex(index);
  return mesh;
}

const flight = `
  attribute vec4 launch;
  attribute vec3 velocity;
  uniform vec2 impacts;
  varying vec3 p;
  float age() {
    return mix(impacts.x,impacts.y,launch.y)-launch.x;
  }
  vec3 airborne(vec3 source,vec3 v,float t) {
    return source+t*(v-vec3(.47,4.905,.09)*t);
  }
`;

const sheetVertex = flight+`
  attribute vec3 film;
  varying vec4 trail;
  varying vec3 salt;
  void main() {
    float s = film.x, u = film.y;
    float elapsed = age();
    float t = max(0.,elapsed-(1.-u)*launch.z);
    float seed = launch.w;
    float yaw = .79*sin(seed)+.46*sin(3.25*u+seed)+s*.37;
    vec3 across = vec3(cos(yaw),.31*sin(3.*seed+4.*u),sin(yaw));
    float scallop = sin(5.*s+seed+3.4*u)+.58*sin(14.*u+seed+9.*s);
    vec3 v = velocity*(.55+.45*u);
    v.y += .49*scallop;
    p = airborne(position,v,t);
    float width = film.z*(.34+1.39*t)*(.89+.16*scallop);
    p += across*width*(s+.22*sin(11.*u+seed));
    p.xz += vec2(sin(13.*u+seed),cos(6.*u-seed))*.23*t;
    float strength = smoothstep(.0,.1,t)*(1.-smoothstep(.65,1.86,t));
    trail = vec4(s,u,strength,t);
    salt = vec3(seed+s*film.z*1.88,4.3*u,seed*.4+t*.55);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    if (elapsed<=0. || elapsed>=launch.z+1.86) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const sheetFragment = lighting+`
  varying vec4 trail;
  varying vec3 salt;
  void main() {
    vec3 a = texture(brine,salt*vec3(.11,.054,.21)).rgb-.5;
    vec3 b = texture(brine,salt*vec3(.43,.19,.42)+a*.094).rgb-.5;
    vec3 c = texture(brine,salt*vec3(1.32,.52,.77)+b*.12).rgb-.5;
    float froth = a.x+.59*b.g+.32*c.r;
    float fringe = abs(trail.x)+.42*b.r+.26*c.b;
    float edge = (1.-smoothstep(.48,1.,fringe))*(1.-smoothstep(.84,1.,abs(trail.x)));
    float holes = smoothstep(-.29,.035,froth-.23*trail.y-.17*trail.w+.21);
    float tip = 1.-smoothstep(.81,1.,trail.y+.23*b.g+.17*c.b);
    float weight = edge*holes*tip*trail.z*smoothstep(.02,.38,p.y);
    vec3 face = normalize(cross(dFdx(p),dFdy(p)));
    vec3 n = normalize(.53*face+.85*a+.67*b+vec3(-.13,.29,0.));
    float silver = smoothstep(.09,.39,froth+.47*c.g);
    vec3 color = scatter(n,.71+.67*froth+.34*trail.y+.62*silver);
    gl_FragColor = vec4(color,.83*weight*reveal);
`+output;

const mistVertex = flight+`
  attribute vec3 origin;
  varying vec3 center, radii;
  varying vec3 vapor;
  void main() {
    float t = max(0.,age());
    float haze = step(launch.z,0.);
    float drift = 1.-exp(-1.26*t);
    float rise = (1.-exp(-1.87*t))*.54;
    center = origin+velocity*vec3(drift*.97,rise,drift*.97);
    center += vec3(.59*t*t,-mix(.66,.134,haze)*t*t,-.25*t);
    float radius = abs(launch.z)*(.31+1.16*drift);
    radii = vec3(1.+.31*t+.45*haze,1.17-.61*haze,.96)*radius;
    p = center+position*radii;
    float strength = smoothstep(.0,.44,t)*(1.-smoothstep(.89,3.21+haze*1.27,t));
    vapor = vec3(strength,launch.w+t*.57,haze);
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
    if (vapor.x<=0.) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const mistFragment = lighting+`
  varying vec3 center, radii;
  varying vec3 vapor;
  void main() {
    vec3 ray = normalize((p-viewer)/radii);
    vec3 entry = (p-center)/radii;
    vec3 nearest = entry-ray*dot(entry,ray);
    float chord = 1.-dot(nearest,nearest);
    if (chord<=0. || vapor.x<=0.) discard;
    float r = sqrt(chord);
    vec3 q = nearest-ray*r*.57;
    float density = 0.;
    vec3 eddy = vec3(0.);
    for (int i=0;i<3;i++) {
      vec3 offset = q*vec3(1.17,.86,1.)+vec3(-vapor.y,-vapor.y,0.);
      vec3 billow = textureLod(brine,offset*.078,0.).rgb-.5;
      float detail = textureLod(brine,offset*.29+billow*.13,0.).r-.5;
      float y = center.y+q.y*radii.y;
      density += smoothstep(.0,.43,y)*smoothstep(.31,1.08,chord+1.27*billow.g+.73*detail);
      eddy += billow;
      q += ray*r*.57;
    }
    vec3 n = normalize(nearest-ray*r+.66*eddy);
    vec3 color = scatter(n,.92+.32*n.y+.22*eddy.x);
    float opacity = mix(.108,.046,vapor.z)*vapor.x*r*density;
    gl_FragColor = vec4(color,reveal*opacity);
`+output;

const dropVertex = flight+`
  uniform float pixels;
  varying vec4 bead;
  varying float gleam;
  void main() {
    float t = max(0.,age());
    p = airborne(position,velocity,t);
    vec4 v = modelViewMatrix*vec4(p,1.);
    vec2 motion = (modelViewMatrix*vec4(velocity-vec3(.94,9.81,.18)*t,0.)).xy;
    float speed = length(motion);
    float size = .5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz)*launch.z/max(1.,-v.z);
    float stretch = 1.+min(2.15,.111*speed);
    float weight = smoothstep(.0,.16,t)*smoothstep(.03,.39,p.y);
    weight *= min(1.,.19+size)*(.39+.61*launch.w);
    bead = vec4(motion/max(.0001,speed),stretch,weight);
    gleam = launch.w;
    gl_PointSize = clamp(max(size,1.11)*stretch,1.4,24.);
    gl_Position = projectionMatrix*v;
    if (weight<=0.) gl_Position = vec4(2.,2.,2.,1.);
  }
`;

const dropFragment = lighting+`
  varying vec4 bead;
  varying float gleam;
  void main() {
    vec2 coord = (gl_PointCoord-.5)*vec2(2.,-2.);
    float across = dot(coord,vec2(-bead.y,bead.x));
    float d = dot(coord,coord)+across*across*(bead.z*bead.z-1.);
    float alpha = 1.-smoothstep(.14,1.,d);
    vec3 color = scatter(normalize(viewer-p),1.31+2.84*gleam*gleam+.58*alpha);
    gl_FragColor = vec4(color,alpha*bead.w*reveal);
`+output;

function fans(random) {
  const plumes = [];
  function fan(count,small,x,z,lift,thrust,spread,start) {
    for (let i=0;i<count;i++) {
      const s = 2*i/(count-1)-1;
      const origin = [
        x+.76*s+.71*(random()-.5),
        x>13 ? .22+.41*random() : .65+.64*random(),
        z+1.45*(random()-.5)+.49*s,
      ];
      const velocity = [
        thrust+spread*s+.65*(random()-.5),
        lift*(1-.34*s*s)*(.87+.13*random()),
        (random()-.55)*3.63,
      ];
      const delay = start+.16*random()+.21*s*s;
      plumes.push({origin,velocity,small,delay,seed:31*random()});
    }
  }
  fan(15,0,11.21,-6.62,12.47,1.27,5.76,0);
  fan(7,0,14.56,-5.38,8.18,2.82,4.13,.29);
  fan(5,0,18.52,-4.34,5.36,2.31,3.32,.47);
  fan(3,0,9.41,-2.54,5.88,.55,2.94,.5);
  fan(8,1,11.42,-6.24,9.85,2.46,5.87,.06);
  fan(4,1,16.46,-5.65,6.46,2.18,4.13,.34);
  fan(2,1,10.53,-3.49,6.25,.83,2.6,.45);
  return plumes;
}

function ribbons(random,plumes) {
  const source = [], speed = [], launch = [], film = [], index = [];
  for (const {origin,velocity,small,delay,seed} of plumes) {
    for (let strand=0;strand<3;strand++) {
      const columns = strand ? 1 : 4;
      const rows = strand ? 9 : 14;
      const width = strand ? .081+.127*random() : .81+.68*random();
      const duration = .61+.54*random();
      const v = velocity.map((x,i)=>x+(strand ? (random()-.5)*(i===1 ? .52 : 1.03) : 0));
      for (let i=0;i<=rows;i++) {
        for (let j=0;j<=columns;j++) {
          const k = source.length/3;
          source.push(...origin);
          speed.push(...v);
          launch.push(delay,small,duration,seed+strand*1.15);
          film.push(2*j/columns-1,i/rows,width);
          if (i && j) index.push(k-columns-2,k-1,k,k,k-columns-1,k-columns-2);
        }
      }
    }
  }
  return geometry({position:[source,3],velocity:[speed,3],launch:[launch,4],film:[film,3]},index);
}

function mist(random,plumes) {
  const origin = [], velocity = [], launch = [];
  for (const plume of plumes) {
    for (let i=0;i<2;i++) {
      origin.push(...plume.origin);
      velocity.push(...plume.velocity.map(v=>v*(i ? .34 : .74+.24*random())));
      const radius = i ? -(.73+.49*random()) : .79+.64*random();
      launch.push(plume.delay+i*.24,plume.small,radius,plume.seed+i);
    }
  }
  const hull = new THREE.IcosahedronGeometry(1.27,0);
  const cloud = new THREE.InstancedBufferGeometry();
  cloud.setAttribute('position',hull.attributes.position);
  cloud.setAttribute('origin',new THREE.InstancedBufferAttribute(new Float32Array(origin),3));
  cloud.setAttribute('velocity',new THREE.InstancedBufferAttribute(new Float32Array(velocity),3));
  cloud.setAttribute('launch',new THREE.InstancedBufferAttribute(new Float32Array(launch),4));
  cloud.instanceCount = launch.length/4;
  return cloud;
}

function droplets(random,plumes) {
  const source = [], speed = [], launch = [];
  for (let i=0;i<3800;i++) {
    const {origin,velocity,small,delay} = plumes[i%plumes.length];
    const jitter = random()**2;
    source.push(...origin.map(x=>x+.24*(random()-.5)));
    speed.push(velocity[0]+(random()-.43)*(1.48+4.13*jitter),
      Math.min(12.79,velocity[1]*(.74+.31*random())+jitter*2.46),
      velocity[2]+(random()-.5)*(1.31+2.45*jitter));
    launch.push(delay+random()**2*.87,small,.034+random()**3*.117,random());
  }
  return geometry({position:[source,3],velocity:[speed,3],launch:[launch,4]});
}

export function breakers(kit,light) {
  let seed = 31904;
  const random = () => (seed = (Math.imul(seed,1664525)+1013904223)>>>0)/4294967296;
  const data = new Uint8Array(32**3*4);
  for (let i=0;i<data.length;i++) data[i]=random()*256;
  const noise = new THREE.Data3DTexture(data,32,32,32);
  noise.wrapS = noise.wrapT = noise.wrapR = THREE.RepeatWrapping;
  noise.magFilter = THREE.LinearFilter;
  noise.minFilter = THREE.LinearMipmapLinearFilter;
  noise.generateMipmaps = noise.needsUpdate = true;
  kit.release(()=>noise.dispose());
  const uniforms = {
    ...light, brine:{value:noise}, seconds:kit.phase.time, reveal:{value:1},
    reefScale:{value:kit.root.scale}, reefOrigin:{value:kit.root.position},
    swells:{value:new THREE.Vector2()}, impacts:{value:new THREE.Vector2()},
    viewer:{value:new THREE.Vector3(0,48,150)}, pixels:{value:1600},
  };
  const effects = [];
  function add(name,shape,vertexShader,fragmentShader,side=THREE.DoubleSide,Type=THREE.Mesh) {
    const material = new THREE.ShaderMaterial({
      vertexShader,fragmentShader,uniforms,side,transparent:true,depthWrite:false,forceSinglePass:true,
    });
    const mesh = new Type(shape,material);
    mesh.name = name;
    mesh.frustumCulled = false;
    mesh.userData.light = mesh.userData.unlit = true;
    mesh.raycast = ()=>{};
    mesh.renderOrder = effects.length+1;
    kit.root.add(mesh);
    effects.push(mesh);
    return mesh;
  }
  const plumes = fans(random);
  add('Shoaling curl',front(),waveVertex,waveFragment);
  add('Breaking sheets',ribbons(random,plumes),sheetVertex,sheetFragment);
  add('Salt mist',mist(random,plumes),mistVertex,mistFragment,THREE.FrontSide);
  const drops = add('Spindrift',droplets(random,plumes),dropVertex,dropFragment,THREE.FrontSide,THREE.Points);
  const viewport = new THREE.Vector4();
  drops.onBeforeRender = renderer => {
    uniforms.pixels.value = renderer.getCurrentViewport(viewport).w;
  };
  kit.detail((quality,pixels)=>{
    drops.geometry.setDrawRange(0,quality<.85 || pixels<800 ? 2400 : 3800);
  });
  kit.prepareView(eye=>uniforms.viewer.value.copy(eye).sub(kit.root.position).divide(kit.root.scale));
  kit.animate(t=>{
    uniforms.reveal.value = THREE.MathUtils.smootherstep(t,.07,.81);
    for (const mesh of effects) mesh.visible = uniforms.reveal.value>0;
  });
  function update(time) {
    const age = THREE.MathUtils.euclideanModulo(time+1,5.6);
    const second = THREE.MathUtils.euclideanModulo(time-1.65,5.6);
    uniforms.impacts.value.set(age,second);
    uniforms.swells.value.set(age<2 ? age : age-5.6,second<2 ? second : second-5.6);
  }
  kit.tick(update);
  update(kit.phase.time.value);
}
