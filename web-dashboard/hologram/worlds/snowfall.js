import { prepareLayout } from './scene-view.js';
import { rotorPowder, rotorTracks } from './powder-wake.js';
import { chaletTerrace } from './snow-terrace.js';
import { architecture } from './architecture.js';
import { scenery, sceneryCopy, scenerySet } from './scenery.js';
import { alpineNormals } from './alpine-ice.js';
import { boughMotion, snowPack } from './powder-wind.js';
import { powderGeometry, powderCloud } from './powder-cloud.js';
import * as THREE from 'three';
import { carvedGeometry, finishMaterial, surfaceDetail } from './sculpture.js';
import { artwork } from './artwork.js';
import { cabinX, cabinZ, clearance, outerRange, snowfield, snowLevel, valleyRandom, shadows, contours, valleyUniforms } from './snow-valley.js';
import { scenicDepth, scenicProfile } from './scenic-depth.js';
import { instanceRange, layers, ownMaterial, sharedRange } from './crossing.js';
import { eyeRoom } from './raindrops.js';
import { floorLayer } from '../projection.js';
import { rescueSortie } from './alpine-sortie.js';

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
  function geometry(order=indices) {
    const g = new THREE.BufferGeometry();
    g.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    if (wooded) g.setAttribute('pigment',new THREE.Float32BufferAttribute(pigments,4));
    g.setAttribute('layerData',new THREE.Float32BufferAttribute(depths,2));
    if (wooded) g.setAttribute('flex',new THREE.Float32BufferAttribute(bends,4));
    g.setIndex(order);
    alpineNormals(g);
    return g;
  }
  return {vertex,triangle,target,geometry,shed,tips,indices};
}

const dooryard = 26;
const drifts = 64;
const flurry = 2900, storeys = 4;
const lowerEdge = {at:70,slope:.9};
const openings = [
  {columns:1900,left:-62,right:82,back:52,front:232},
  {columns:420,left:-20,right:48,back:-16,front:15},
];
const lodgeScale = 1.16;
const chimney = [cabinX+1.46*lodgeScale,.24+5.04*lodgeScale,cabinZ-.76*lodgeScale,0];

function lodge(textures) {
  const shape=carvedGeometry({textures},'Chalet',artwork.chalet);
  const coat=shape.attributes.finish;
  const rise=i=>coat.getX(i)===9 ? coat.getY(i)*(.24*lodgeScale/255) : 0;
  const position=new THREE.BufferAttribute(scenery('carved-Chalet/lodge',()=>{
    const moved=shape.attributes.position.clone();
    for(let i=0;i<moved.count;i++) {
      moved.setXYZ(i,cabinX+moved.getX(i)*lodgeScale,
        .24+moved.getY(i)*lodgeScale-rise(i),cabinZ+moved.getZ(i)*lodgeScale);
    }
    return moved.array;
  }),3);
  const layer=new Float32Array(position.count*2);
  for(let i=0;i<position.count;i++) {
    layer[i*2]=rise(i);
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
      ${terrain ? `varying float accumulation; varying vec3 valleyEye; uniform mat4 valleyFrame, valleyRoot; ${scenicProfile}` : 'uniform float clock; attribute vec4 flex, pigment; varying vec4 finish; varying vec3 view;'}
      attribute vec2 layerData;
      varying vec3 p, n;
      varying float shade;
      void main() {
        n = normal;
        shade = layerData.y;
        ${terrain ? `
        accumulation = layerData.x/.64;
        p = position + vec3(0.,layerData.x*buildup,0.);
        vec3 scale2=vec3(dot(modelMatrix[0].xyz,modelMatrix[0].xyz),
          dot(modelMatrix[1].xyz,modelMatrix[1].xyz),dot(modelMatrix[2].xyz,modelMatrix[2].xyz));
        valleyEye = ((cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix))/max(vec3(.0001),scale2);
        gl_Position = projectionMatrix*(viewMatrix*(valleyRoot*scenicPoint(valleyFrame*vec4(p,1.))));
        ` : `
        finish = pigment;
        float shed = shedFraction(clock,flex);
        p = bent(position,layerData.x,flex,clock,buildup,shed);
        view = (cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix);
        finish.a *= (.84+.16*buildup)*(1.-.89*shed);
        gl_Position = projectionMatrix*(modelViewMatrix*vec4(p,1.));
        `}
      }
    `,
    fragmentShader: `
      varying vec3 p, n;
      varying float shade, accumulation;
      varying vec3 valleyEye;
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

function openAir(ground) {
  const random = valleyRandom();
  const inView = (z,offset,storey) => z<lowerEdge.at+lowerEdge.slope*(26+18*offset)*(1+1.035*storey);
  const falls = openings.flatMap(({columns,left,right,back,front})=>Array.from({length:columns},()=>{
    const x = left+(right-left)*random(), z = back+(front-back)*random(), offset = random();
    const size = (.061+random()**3*.125)*1.55, duration = 8.5+random()*9.5;
    let storey = 0;
    while (storey<storeys && !inView(z,offset,storey)) storey++;
    return [[x,inView(z,1,0) ? ground(x,z) : 0,z,0],-storey,size,duration,offset];
  }));
  return falls.filter(([,level])=>level>-storeys).sort((a,b)=>b[1]-a[1]);
}

function particles(field, branches, roof, random, ground) {
  const origins = [], motion = [], slides = [], bends = [];
  function seed(target,kind,width,duration,offset=random(),slide=[0,0,0,0],bend=[0,0,0,0]) {
    bends.push(...bend);
    origins.push(...target);
    slides.push(...slide);
    motion.push(kind,width,duration,offset);
  }
  for (let i=0;i<flurry;i++) {
    const receiver = i<85 ? roof : i<560 ? branches : field;
    const bend = [0,0,0,0];
    const target = receiver.target(random,bend);
    const front = clamp((target[2]-9)/27);
    const size = (.061+random()**3*.125)*(1+.55*front);
    seed(target,0,size,8.5+random()*9.5,random(),undefined,bend);
  }
  for (const flake of openAir(ground)) seed(...flake);
  for (let i=0;i<28;i++) seed(chimney,1,.32+random()*.52,5.3,i/28);
  const drifting = origins.length;
  for (let i=0;i<drifts;i++) {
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
  function settled(values) {
    return Float32Array.of(...values.slice(0,drifting),...values.slice(drifting+4*drifts),...values.slice(drifting,drifting+4*drifts));
  }
  return { origin:settled(origins), motion:settled(motion), flex:settled(bends), descent:settled(slides) };
}

function flakes(get) {
  const g = new THREE.InstancedBufferGeometry(), lowest = get('motion');
  g.setAttribute('position',new THREE.Float32BufferAttribute([-1.7321,-1,0,1.7321,-1,0,0,2,0],3));
  g.setIndex([0,1,2]);
  const passing = Array.from({length:storeys-1},(_,level)=>{
    let columns = flurry;
    while (lowest[4*columns]<=0 && lowest[4*columns]>-1-level) columns++;
    return columns;
  });
  const aloft = passing.reduce((sum,columns)=>sum+columns,0);
  for (const name of ['origin','motion','flex','descent']) {
    const grounded = get(name), values = new Float32Array(4*aloft+grounded.length);
    let start = 0;
    for (const columns of passing) {
      values.set(grounded.subarray(0,4*columns),start);
      start += 4*columns;
    }
    values.set(grounded,start);
    g.setAttribute(name,new THREE.InstancedBufferAttribute(values,4));
  }
  const {motion} = g.attributes;
  let flake = 0;
  for (const [level,columns] of passing.entries()) for (let i=0;i<columns;i++) motion.setX(flake++,-1-level);
  g.instanceCount = motion.count;
  return g;
}

function weather(uniforms,g) {
  const material = new THREE.ShaderMaterial({
    uniforms, transparent:true, depthWrite:false,
    vertexShader: `
      uniform float clock, buildup, reveal;
      uniform vec4 air[4];
      ${boughMotion}
      ${eyeRoom}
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
          float storey = -kind;
          float fall = max(0.,1.+1.035*(storey-age));
          float phase = clock*(.68+.71*seed)+seed*69.+2.4*(floor(clock/motion.z+seed)+storey);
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
          opacity = (storey<${storeys-1}. ? 1. : smoothstep(0.,.13,age))*(storey>0. ? 1. : 1.-smoothstep(.966,1.,age))*(.58+.36*seed);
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
        if (vapor.a==0.) {
          gl_Position = vec4(2.,2.,2.,1.);
          return;
        }
        vec4 view = modelViewMatrix*vec4(p,1.);
        vapor.a *= eyeRoom(view.xyz);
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
        float fade = 1.-smoothstep(.06,1.,r);
        float density = 0.;
        if (kind<.5) {
          vec2 p = mat2(cos(spin),sin(spin),-sin(spin),cos(spin))*coord;
          float edge = max(abs(p.x),max(abs(.5*p.x+.866*p.y),abs(.5*p.x-.866*p.y)));
          float flake = 1.-smoothstep(.11,.59,edge+.08*p.y);
          density = min(1.,.66*exp(-3.5*r)+.57*flake+.11*(1.-abs(p.y)));
        } else if (fade>0.) {
          vec2 p = coord*vec2(3.4,2.8)+spin*vec2(-.36,.18);
          density = .33+.58*noiseAt(p)+.23*noiseAt(p*2.8);
        }
        gl_FragColor = vec4(vapor.rgb,vapor.a*density*fade);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `
  });
  const mesh = new THREE.Mesh(g,material);
  mesh.frustumCulled = false;
  return mesh;
}

function valleyTrees({geometry,material}) {
  const {start,count} = geometry.drawRange;
  return new THREE.Mesh(sharedRange(geometry,start+count,geometry.index.count-start-count),ownMaterial(material));
}

function groundDrift({geometry,material}) {
  const total = geometry.instanceCount, shape = new THREE.InstancedBufferGeometry();
  geometry.instanceCount -= drifts;
  shape.setIndex(geometry.index);
  for (const [name,attribute] of Object.entries(geometry.attributes))
    shape.setAttribute(name,attribute.isInstancedBufferAttribute ? instanceRange(attribute,geometry.instanceCount,total) : attribute);
  shape.instanceCount = drifts;
  const mesh = new THREE.Mesh(shape,material);
  mesh.frustumCulled = false;
  return mesh;
}

const landscapes = new WeakMap();

function landscape(textures,circuit) {
  const cached = landscapes.get(textures);
  if (cached) return cached;
  const roof = lodge(textures);
  let trees, ground;
  const get = scenerySet('snow',()=>{
    const random = valleyRandom();
    const field = batch(), branches = batch(true);
    ground = snowfield(field,random);
    trees = ground.trees;
    const stands = [[],[]];
    for (const tree of trees) {
      const first = branches.indices.length;
      artwork.alps.forest(branches,[tree],ground,random);
      stands[Number(hypot(tree.x-cabinX,tree.z-cabinZ)>dooryard)].push(...branches.indices.slice(first));
    }
    const range = batch();
    outerRange(range,ground);
    const grove = branches.geometry(stands.flat());
    grove.setDrawRange(0,stands[0].length);
    return {
      field:field.geometry(), range:range.geometry(), branches:grove, terrace:chaletTerrace(), powder:powderGeometry(grove,branches.tips,ground),
      ...particles(field,branches,roof,random,ground),
      wake:rotorTracks(circuit,ground,random),
    };
  });
  const shapes = {
    field:get('field'), range:get('range'), branches:get('branches'), roof:roof.shape, terrace:get('terrace'),
    powder:get('powder'), weather:flakes(get), wake:get('wake'), shadows:shadows(trees,ground), contours:contours(ground),
  };
  if (textures) landscapes.set(textures,shapes);
  return shapes;
}

function valleyReach(kit,flight,field) {
  const sweep=[], toRoot=new THREE.Matrix4(), reached=new WeakMap();
  const span=128;
  function coordinates(position) {
    if(position.isBufferAttribute && !position.normalized && !position.isFloat16BufferAttribute) return position;
    const array=new Float64Array(3*position.count);
    for(let i=0,k=0;i<position.count;i++,k+=3) {
      array[k]=position.getX(i);
      array[k+1]=position.getY(i);
      array[k+2]=position.getZ(i);
    }
    return {array,itemSize:3,count:position.count};
  }
  function extent({array,itemSize,count}) {
    const bounds=new Float64Array(6*Math.ceil(count/span));
    for(let b=0,start=0;b<bounds.length;b+=6,start+=span) {
      const end=min(start+span,count)*itemSize;
      let lx=Infinity,ly=Infinity,lz=Infinity,hx=-Infinity,hy=-Infinity,hz=-Infinity;
      for(let k=start*itemSize;k<end;k+=itemSize) {
        const x=array[k],y=array[k+1],z=array[k+2];
        lx=min(lx,x); ly=min(ly,y); lz=min(lz,z);
        hx=max(hx,x); hy=max(hy,y); hz=max(hz,z);
      }
      bounds[b]=lx; bounds[b+1]=ly; bounds[b+2]=lz;
      bounds[b+3]=hx; bounds[b+4]=hy; bounds[b+5]=hz;
    }
    return bounds;
  }
  function farthest({array,itemSize},start,end,fx,fy,fz) {
    let far=-Infinity;
    for(let k=start*itemSize,stop=end*itemSize;k<stop;k+=itemSize) far=max(far,fx*array[k]+fy*array[k+1]+fz*array[k+2]);
    return far;
  }
  function reach(position,fx,fy,fz,f0,boundary) {
    let last=reached.get(position);
    const version=position.isInterleavedBufferAttribute ? position.data.version : position.version;
    if(last && last.version===version) {
      if(last.fx===fx && last.fy===fy && last.fz===fz && last.f0===f0 && last.floor===boundary) return last.best;
      last.bounds??=extent(last.source);
    } else {
      const source=coordinates(position);
      last={version,source,bounds:last ? null : extent(source)};
      reached.set(position,last);
    }
    let best=boundary;
    const {source,bounds}=last;
    if(!bounds) best=max(best,f0+farthest(source,0,source.count,fx,fy,fz));
    else {
      const ox=fx>0?3:0, oy=fy>0?4:1, oz=fz>0?5:2;
      for(let start=0,b=0;b<bounds.length;start+=span,b+=6) {
        const top=fx*bounds[b+ox]+fy*bounds[b+oy]+fz*bounds[b+oz];
        if(f0+top<=best) continue;
        best=max(best,f0+farthest(source,start,min(start+span,source.count),fx,fy,fz));
      }
    }
    last.fx=fx;last.fy=fy;last.fz=fz;last.f0=f0;last.floor=boundary;last.best=best;
    return best;
  }
  let crew=0;
  flight.plane.traverse(node=>{
    if(!node.geometry) return;
    if(!node.geometry.boundingSphere) node.geometry.computeBoundingSphere();
    const {center,radius}=node.geometry.boundingSphere;
    crew=max(crew,1.225*(center.length()+radius));
  });
  for(let seconds=0;seconds<flight.circuit.period;seconds+=.25) {
    flight.tick(seconds);
    sweep.push(flight.plane.position.clone());
  }
  flight.tick(0);
  function align(plane) {
    const across=hypot(plane.x,plane.y,plane.z);
    let boundary=-Infinity;
    for(const p of sweep) boundary=max(boundary,plane.x*p.x+plane.y*p.y+plane.z*p.z+crew*across);
    kit.root.traverse(node=>{
      if(!node.geometry?.attributes?.position || node.material===field.material) return;
      for(let o=node;o!==kit.root;o=o.parent) if(o===flight.plane) return;
      toRoot.identity();
      for(let o=node;o!==kit.root;o=o.parent) {
        if(o.matrixAutoUpdate) o.updateMatrix();
        toRoot.premultiply(o.matrix);
      }
      const e=toRoot.elements, {position}=node.geometry.attributes;
      const fx=plane.x*e[0]+plane.y*e[1]+plane.z*e[2], fy=plane.x*e[4]+plane.y*e[5]+plane.z*e[6];
      const fz=plane.x*e[8]+plane.y*e[9]+plane.z*e[10], f0=plane.x*e[12]+plane.y*e[13]+plane.z*e[14];
      boundary=reach(position,fx,fy,fz,f0,boundary);
    });
    plane.w=-boundary;
    return 0;
  }
  return {align};
}

export function snowfall(kit) {
  const uniforms = {clock:{value:0}, buildup:{value:0}, reveal:{value:1}, sunrise:{value:0}};
  const flight=artwork.mountainRescue(architecture,kit,uniforms), sortie=rescueSortie(kit,flight,uniforms.reveal);
  const shapes = landscape(kit.textures,flight.circuit);
  const map = shapes.shadows.clone(), relief = shapes.contours.clone();
  kit.release?.(()=>{
    map.dispose();
    relief.dispose();
  });
  const cable = artwork.alps.tramway({
    Vector4:THREE.Vector4, BufferGeometry:THREE.BufferGeometry, Float32BufferAttribute:THREE.Float32BufferAttribute,
    Mesh:THREE.Mesh, ShaderMaterial:THREE.ShaderMaterial, DoubleSide:THREE.DoubleSide,
  },uniforms);
  const group = new THREE.Group();
  if (kit.phase) {
    const level=kit.phase.relief=snowLevel(relief), spot=new THREE.Vector3();
    kit.phase.poseSubject=()=>{ group.scale.y=1; };
    kit.phase.land=position=>{
      kit.root.updateWorldMatrix(true,false);
      kit.root.worldToLocal(spot.copy(position));
      return kit.root.localToWorld(spot.setY(level(spot.x,spot.z))).y;
    };
  }
  prepareLayout(kit,eye=>{
    const limit = min(1,.99*eye.y/max(1,clearance(eye.x,eye.z)));
    const inspection = THREE.MathUtils.smoothstep(kit.phase?.closeup ?? 0,.12,.77);
    group.scale.y = limit + (1-limit)*inspection;
    range.visible = !!kit.phase?.folded;
    flight.receive(group);
    kit.soundAt?.(2,flight.plane,0,0,0);
    const tram=cable.tram.value;
    kit.soundAt?.(0,cable.mesh,tram.x,tram.y,tram.z);
    kit.soundAt?.(1,cable.mesh,tram.x,tram.y-3.15,tram.z);
  });
  const field = new THREE.Mesh(shapes.field.clone());
  const terrain = surface({...uniforms,air:flight.air,tram:cable.tram,...valleyUniforms(kit),shadowField:{value:map},valleyRelief:{value:relief},
    ...(kit.phase ? scenicDepth(kit,valleyReach(kit,flight,field)) : {scenicLift:{value:new THREE.Vector4()},scenicPlane:{value:new THREE.Vector4()}}),valleyFrame:{value:group.matrix},valleyRoot:{value:kit.root.matrixWorld}},true);
  field.material = terrain;
  const range = new THREE.Mesh(shapes.range.clone(),terrain);
  const material = surface(uniforms);
  artwork.alps.spruce(material);
  function add(name,node) {
    node.name = name;
    if (node.material.transparent) node.renderOrder = 38;
    node.raycast = () => {};
    node.userData.light = true;
    group.add(node);
  }
  add('Snowfields',field);
  field.userData.covers=field.userData.bluff=true;
  const grove = new THREE.Mesh(shapes.branches.clone(),material);
  add('Spruce grove',grove);
  const cabin=shapes.roof.clone();
  sceneryCopy(cabin.attributes.position.array,shapes.roof.attributes.position.array);
  surfaceDetail(kit,cabin);
  const finish=finishMaterial(kit,'SNOW',uniforms);
  add('Chalet',new THREE.Mesh(cabin,finish));
  const falling=weather({...uniforms,air:flight.air},shapes.weather.clone());
  add('Spindrift',falling);
  add('Bough powder',powderCloud(uniforms,shapes.powder.clone()));
  surfaceDetail(kit,cable.mesh.geometry);
  cable.mesh.userData.roams='air';
  add('Glacier lift',cable.mesh);
  add('Chalet terrace',new THREE.Mesh(shapes.terrace.clone(),finish));
  for (const node of group.children) if (['Spruce grove','Chalet','Chalet terrace','Glacier lift'].includes(node.name)) node.userData.crosses=true;
  const wake=rotorPowder({...uniforms,air:flight.air,clock:sortie.clock,reveal:sortie.powder},shapes.wake.clone(),flight.circuit.period);
  add('Rotor powder',wake.mesh);
  add('Valley spruces',valleyTrees(grove));
  for (const name of ['Spruce grove','Valley spruces']) group.getObjectByName(name).userData.floods=true;
  add('Ground drift',groundDrift(falling));
  group.getObjectByName('Ground drift').renderOrder=layers.held;
  add('Outer range',range);
  range.layers.set(floorLayer);
  range.visible=false;
  field.userData.beneath=range.userData.beneath=true;
  kit.root.add(group);
  kit.root.add(flight.plane);
  kit.tick(seconds=>{
    uniforms.clock.value = seconds;
    cable.update(seconds);
    uniforms.sunrise.value = .5-.5*cos(seconds*.056);
    uniforms.buildup.value = snowPack(seconds);
    sortie.tick(seconds);
    wake.update(sortie.clock.value);
  });
  kit.animate(t=>{
    uniforms.reveal.value = clamp(t);
    group.visible = t>0;
    group.position.y = -9*(1-clamp(t))**3;
  });
}
