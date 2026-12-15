import { architecture } from './architecture.js';
import { scenerySet } from './scenery.js';
import { alpineNormals } from './alpine-ice.js';
import { boughMotion } from './powder-wind.js';
import { powderGeometry, powderCloud } from './powder-cloud.js';
import * as THREE from 'three';
import { carvedGeometry, finishMaterial, surfaceDetail } from './sculpture.js';
import { artwork } from './artwork.js';
import { cabinX, cabinZ, clearance, snowfield, shadows, valleyUniforms } from './snow-valley.js';

const { cos, min, max, hypot } = Math;
const clamp = value => max(0,min(1,value));

function batch(wooded=false) {
  const bends = [], tips = [];
  function shed(crest,pillow) {
    tips.push([crest,pillow]);
  }
  const positions = [], pigments = [], depths = [], indices = [], landings = [];
  function vertex(x,y,z,color,snow=0,depth=0,shade=1,flex) {
    if (wooded) {
      if (flex) bends.push(flex[0],flex[1],flex[2],flex[3]);
      else bends.push(0,0,0,0);
      pigments.push(color[0],color[1],color[2],snow);
    }
    positions.push(x,y,z);
    depths.push(depth,shade);
    return positions.length/3-1;
  }
  function triangle(a,b,c,catchSnow=false) {
    if (catchSnow) landings.push(indices.length);
    indices.push(a,b,c);
  }
  function target(random,bend) {
    const first = landings[Math.floor(random()*landings.length)];
    const u = Math.sqrt(random()), v = random()*u;
    const result = [0,0,0,0];
    for (let i=0;i<3;i++) {
      const w = i===0 ? 1-u : i===1 ? u-v : v;
      const id = indices[first+i];
      for (let k=0;k<3;k++) result[k]+=positions[3*id+k]*w;
      if (wooded) for (let k=0;k<4;k++) bend[k]+=bends[4*id+k]*w;
      result[3]+=depths[2*id]*w;
    }
    return result;
  }
  function geometry() {
    const g = new THREE.BufferGeometry();
    g.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    if (wooded) g.setAttribute('pigment',new THREE.Float32BufferAttribute(pigments,4));
    g.setAttribute('layerData',new THREE.Float32BufferAttribute(depths,2));
    if (wooded) g.setAttribute('flex',new THREE.Float32BufferAttribute(bends,4));
    g.setIndex(indices);
    alpineNormals(g);
    return g;
  }
  return {vertex,triangle,target,geometry,shed,tips};
}

const lodgeScale = 1.16;
const chimney = [cabinX+1.46*lodgeScale,.24+5.04*lodgeScale,cabinZ-.76*lodgeScale,0];

function lodge(textures) {
  const shape=carvedGeometry({textures},'Chalet',artwork.chalet);
  const position=shape.attributes.position.clone();
  const coat=shape.attributes.finish;
  const layer=new Float32Array(position.count*2);
  for(let i=0;i<position.count;i++) {
    const rise=coat.getX(i)===9 ? coat.getY(i)*(.24*lodgeScale/255) : 0;
    position.setXYZ(i,cabinX+position.getX(i)*lodgeScale,
      .24+position.getY(i)*lodgeScale-rise,cabinZ+position.getZ(i)*lodgeScale);
    layer[i*2]=rise;
    layer[i*2+1]=1;
  }
  shape.setAttribute('position',position);
  shape.setAttribute('layerData',new THREE.BufferAttribute(layer,2));
  const landings=[];
  const index=shape.index.array;
  for(let i=0;i<shape.userData.farCount;i+=3) {
    const a=index[i],b=index[i+1],c=index[i+2];
    if (position.getY(a)>2.6 && layer[a*2]>0 && layer[b*2]>0 && layer[c*2]>0 &&
      shape.attributes.normal.getY(a)>.4) landings.push(i);
  }
  if (!landings.length) throw new Error('Missing snow receiver');
  return {
    shape,
    target(random) {
      const i=landings[Math.floor(random()*landings.length)];
      const t=Math.sqrt(random()),u=random()*t;
      const result=[0,0,0,0];
      for(const [id,weight] of [[index[i],1-t],[index[i+1],t-u],[index[i+2],u]]) {
        result[0]+=position.getX(id)*weight;
        result[1]+=position.getY(id)*weight;
        result[2]+=position.getZ(id)*weight;
        result[3]+=layer[id*2]*weight;
      }
      return result;
    },
  };
}

function surface(uniforms,terrain=false) {
  return new THREE.ShaderMaterial({
    side: THREE.DoubleSide, uniforms,
    vertexShader: `
      uniform float buildup;
      ${terrain ? '' : boughMotion}
      ${terrain ? 'varying float accumulation;' : 'uniform float clock; attribute vec4 flex, pigment; varying vec4 finish; varying vec3 view;'}
      attribute vec2 layerData;
      varying vec3 p, n;
      varying float shade;
      void main() {
        n = normal;
        shade = layerData.y;
        ${terrain ? `
        accumulation = layerData.x/.64;
        p = position + vec3(0.,layerData.x*buildup,0.);
        ` : `
        finish = pigment;
        float shed = shedFraction(clock,flex);
        p = bent(position,layerData.x,flex,clock,buildup,shed);
        view = (cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix);
        finish.a *= (.84+.16*buildup)*(1.-.89*shed);
        `}
        gl_Position = projectionMatrix*(modelViewMatrix*vec4(p,1.));
      }
    `,
    fragmentShader: `
      varying vec3 p, n;
      varying float shade, accumulation;
      uniform float buildup, sunrise;
      ${artwork.alps.grain}
      ${artwork.alps.valleyFinish(cabinX,cabinZ)}
      void main() {
        mediump vec3 mn = n;
        mediump vec3 up = normalize(mn+vec3(0.,.0001,0.));
        up = up.y<0. ? -up : up;
        mediump vec3 sun = ${artwork.alps.sunriseDirection};
        mediump float rise = sunrise;
        mediump vec3 color = valley(up,sun,rise);
        gl_FragColor = vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `
  });
}

function particles(field, branches, roof, random, ground) {
  const origins = [], motion = [], slides = [], bends = [];
  function seed(target,kind,width,duration,offset=random(),slide=[0,0,0,0],bend=[0,0,0,0]) {
    bends.push(...bend);
    origins.push(...target);
    slides.push(...slide);
    motion.push(kind,width,duration,offset);
  }
  for (let i=0;i<2900;i++) {
    const receiver = i<85 ? roof : i<560 ? branches : field;
    const bend = [0,0,0,0];
    const target = receiver.target(random,bend);
    const front = clamp((target[2]-9)/27);
    const size = (.061+random()**3*.125)*(1+.55*front);
    seed(target,0,size,8.5+random()*9.5,random(),undefined,bend);
  }
  for (let i=0;i<28;i++) seed(chimney,1,.32+random()*.52,5.3,i/28);
  for (let i=0;i<64;i++) {
    const x = (random()-.5)*141;
    const z = i<41 ? -27-random()*39 : 19+random()*28;
    seed([x,ground(x,z)+.81,z,ground(x,z,true)],2,2.7+random()*6.4,13+random()*12);
  }
  for (let i=0;i<9;i++) {
    const x = (i%2 ? 1 : -1)*(5+random()*27), z = 14+random()*17;
    const dx = ground(x-.5,z)-ground(x+.5,z);
    const dz = ground(x,z-.5)-ground(x,z+.5);
    const scale = 2.75/max(.05,hypot(dx,dz));

    for (let j=0;j<10;j++) {
      const u = x+random()*.57, v = z+random()*.39;
      const tx = u+dx*scale, tz = v+dz*scale;
      seed([u,ground(u,v),v,ground(u,v,true)],3,.43+random()*.72,6+i*.61,(i*.19+j*.008)%1,
        [tx,ground(tx,tz),tz,ground(tx,tz,true)]);
    }
  }
  return {
    origin:new Float32Array(origins), motion:new Float32Array(motion),
    flex:new Float32Array(bends), descent:new Float32Array(slides),
  };
}

function flakes(get) {
  const g = new THREE.InstancedBufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute([-1,-1,0,1,-1,0,1,1,0,-1,1,0],3));
  g.setIndex([0,1,2,2,3,0]);
  for (const name of ['origin','motion','flex','descent']) {
    g.setAttribute(name,new THREE.InstancedBufferAttribute(get(name),4));
  }
  g.instanceCount = g.attributes.origin.count;
  return g;
}

function weather(uniforms,g) {
  const material = new THREE.ShaderMaterial({
    uniforms, transparent:true, depthWrite:false,
    vertexShader: `
      uniform float clock, buildup, reveal;
      uniform vec4 air[4];
      ${boughMotion}
      attribute vec4 origin, motion, flex;
      attribute vec4 descent;
      varying vec2 coord;
      varying vec4 vapor;
      varying float kind, spin;
      void main() {
        coord = position.xy;
        kind = motion.x;
        float seed = motion.w;
        float age = fract(clock/motion.z+seed);
        vec3 p = origin.xyz;
        p.y += origin.w*buildup;
        vec2 size = vec2(motion.y);
        spin = seed*61.+clock*.43;
        float opacity = sin(age*3.14159);
        vec3 color = vec3(1.12,1.24,1.51);
        if (kind<.5) {
          p = bent(origin.xyz,origin.w,flex,clock,buildup,shedFraction(clock,flex));
          float fall = max(0.,1.-age*1.035);
          float phase = clock*(.68+.71*seed)+seed*69.;
          float flutter = smoothstep(.0,.23,fall);
          float pressure = gust(clock,p.xz);
          float sweep = -.22*fall*(26.+18.*seed)+flutter*(.73*sin(phase)+1.73*pressure);
          p += vec3(sweep,fall*(26.+18.*seed)+flutter*.24*cos(phase*1.8),
                    -.21*sweep+flutter*.52*cos(phase*1.7));
          vec3 hub=air[0].xyz;
          vec3 d=vec3(p.x,air[3].x*p.y+air[3].y,p.z)-hub;
          float wash=(1.-smoothstep(0.,20.,-d.y))*smoothstep(.0,3.,-d.y);
          wash*=air[2].w*smoothstep(.42,1.21,air[0].w)*(1.-smoothstep(32.,132.,dot(d.xz,d.xz)));
          wash*=flutter;
          vec2 outward=d.xz*inversesqrt(1.+dot(d.xz,d.xz));
          p.xz+=wash*(2.4*outward+.87*vec2(-outward.y,outward.x));
          p.y-=wash*(1.68+.35*sin(phase));
          spin+=2.*wash;
          spin += .64*pressure+.38*sin(phase);
          size *= vec2(.86+.14*cos(spin*4.),1.+.16*pressure)*mix(.42,1.,smoothstep(0.,.023,fall));
          opacity = smoothstep(0.,.13,age)*(1.-smoothstep(.966,1.,age))*(.58+.36*seed);
          float glimmer = pow(.5+.5*sin(phase*2.6),8.);
          color = mix(vec3(.86,1.06,1.35),vec3(1.95,1.41,.95),glimmer);
        } else if (kind<1.5) {
          float plume = age*(4.6*age+.94*gust(clock-1.3*age,p.xz));
          p += vec3(plume+.28*sin(age*9.),age*4.7,.45*sin(age*5.)-.21*plume);
          size *= .38+age*1.8;
          opacity *= .29;
          color = mix(vec3(1.27,.81,.57),vec3(.63,.73,.98),smoothstep(.0,.64,age));
        } else if (kind<2.5) {
          float pressure = gust(clock,p.xz);
          float sweep = age*12.-6.+1.24*pressure;
          p += vec3(sweep,.35*pressure,-.21*sweep);
          size *= vec2(1.5+.42*pressure,.18+.11*pressure);
          opacity *= (.11+.13*pressure)*(.62+.38*buildup);
          color = mix(vec3(.56,.69,.94),vec3(1.24,.929,.79),smoothstep(5.,24.,p.y));
        } else {
          float slide = min(1.,age*3.);
          p = mix(p,descent.xyz+vec3(0.,descent.w*buildup,0.),slide*slide);
          p.y += .64*sin(slide*3.14);
          size *= vec2(.21+slide,.16+.49*slide);
          opacity = .22*sin(slide*3.14159)*smoothstep(.1,.64,buildup);
        }
        if (kind<.5) {
          float plane = sin(spin+seed*49.);
          size.x *= .49+.57*abs(plane);
          size.y *= .75+.49*seed;
          opacity *= .76+.19*abs(plane);
          color += .28*pow(abs(plane),16.);
        }
        vapor = vec4(color,opacity*reveal);
        vec4 view = modelViewMatrix*vec4(p,1.);
        view.xy += coord*size*length(modelViewMatrix[0].xyz);
        gl_Position = projectionMatrix*view;
      }
    `,
    fragmentShader: `
      varying vec2 coord;
      varying vec4 vapor;
      varying float kind, spin;
      ${artwork.alps.grain}
      void main() {
        float r = dot(coord,coord);
        float density;
        if (kind<.5) {
          vec2 p = mat2(cos(spin),sin(spin),-sin(spin),cos(spin))*coord;
          float edge = max(abs(p.x),max(abs(.5*p.x+.866*p.y),abs(.5*p.x-.866*p.y)));
          float flake = 1.-smoothstep(.11,.59,edge+.08*p.y);
          density = min(1.,.66*exp(-3.5*r)+.57*flake+.11*(1.-abs(p.y)));
        } else {
          vec2 p = coord*vec2(3.4,2.8)+spin*vec2(-.36,.18);
          density = .33+.58*noiseAt(p)+.23*noiseAt(p*2.8);
        }
        gl_FragColor = vec4(vapor.rgb,vapor.a*density*(1.-smoothstep(.06,1.,r)));
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `
  });
  const mesh = new THREE.Mesh(g,material);
  mesh.frustumCulled = false;
  return mesh;
}

const landscapes = new WeakMap();

function landscape(textures) {
  const cached = landscapes.get(textures);
  if (cached) return cached;
  const roof = lodge(textures);
  let trees;
  const get = scenerySet('snow',()=>{
    let state = 37986;
    const random = () => (state = (Math.imul(state,1664525)+1013904223)>>>0)/4294967296;
    const field = batch(), branches = batch(true);
    const ground = snowfield(field);
    trees = artwork.alps.planting(random,ground);
    artwork.alps.forest(branches,trees,ground,random);
    const grove = branches.geometry();
    return {
      field:field.geometry(), branches:grove, powder:powderGeometry(grove,branches.tips,ground),
      ...particles(field,branches,roof,random,ground),
    };
  });
  const shapes = {
    field:get('field'), branches:get('branches'), roof:roof.shape,
    powder:get('powder'), weather:flakes(get), shadows:shadows(trees),
  };
  if (textures) landscapes.set(textures,shapes);
  return shapes;
}

export function snowfall(kit) {
  const shapes = landscape(kit.textures);
  const map = shapes.shadows.clone();
  kit.release?.(()=>map.dispose());
  const uniforms = {clock:{value:0}, buildup:{value:0}, reveal:{value:1}, sunrise:{value:0}};
  const cable = artwork.alps.tramway({
    Vector4:THREE.Vector4, BufferGeometry:THREE.BufferGeometry, Float32BufferAttribute:THREE.Float32BufferAttribute,
    Mesh:THREE.Mesh, ShaderMaterial:THREE.ShaderMaterial, DoubleSide:THREE.DoubleSide,
  },uniforms);
  const flight=artwork.mountainRescue(architecture,kit,uniforms);
  const terrain = surface({...uniforms,air:flight.air,tram:cable.tram,...valleyUniforms(kit),shadowField:{value:map}},true);
  const material = surface(uniforms);
  artwork.alps.spruce(material);
  const group = new THREE.Group();
  function add(name,node) {
    node.name = name;
    if (node.material.transparent) node.renderOrder = 38;
    node.raycast = () => {};
    node.userData.light = true;
    group.add(node);
  }
  add('Snowfields',new THREE.Mesh(shapes.field.clone(),terrain));
  add('Spruce grove',new THREE.Mesh(shapes.branches.clone(),material));
  const cabin=shapes.roof.clone();
  surfaceDetail(kit,cabin);
  add('Chalet',new THREE.Mesh(cabin,finishMaterial(kit,'SNOW',uniforms)));
  add('Spindrift',weather({...uniforms,air:flight.air},shapes.weather.clone()));
  add('Bough powder',powderCloud(uniforms,shapes.powder.clone()));
  surfaceDetail(kit,cable.mesh.geometry);
  add('Glacier lift',cable.mesh);
  kit.root.add(group);
  kit.root.add(flight.plane);
  kit.prepareView?.(eye=>{
    const limit = min(1,.99*eye.y/max(1,clearance(eye.x,eye.z)));
    const inspection = THREE.MathUtils.smoothstep(kit.phase?.closeup ?? 0,.12,.77);
    group.scale.y = limit + (1-limit)*inspection;
    flight.receive(group);
    kit.soundAt?.(2,flight.plane,0,0,0);
    const tram=cable.tram.value;
    kit.soundAt?.(0,cable.mesh,tram.x,tram.y,tram.z);
    kit.soundAt?.(1,cable.mesh,tram.x,tram.y-3.15,tram.z);
  });
  kit.tick(seconds=>{
    uniforms.clock.value = seconds;
    cable.update(seconds);
    uniforms.sunrise.value = .5-.5*cos(seconds*.056);
    uniforms.buildup.value = clamp(seconds/32);
    flight.tick(seconds);
  });
  kit.animate(t=>{
    uniforms.reveal.value = clamp(t);
    group.visible = t>0;
    group.position.y = -9*(1-clamp(t))**3;
  });
}
