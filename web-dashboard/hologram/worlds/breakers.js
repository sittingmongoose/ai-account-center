import { impactAge, firstSwell, followingSwell, wavePeriod } from './coast-clock.js';
import { artwork } from './artwork.js';
import { drift } from './drift.js';
import * as THREE from 'three';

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

const {impact} = artwork.surf, outwash = [14.56,-5.38];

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
  fan(15,0,...impact,12.47,1.27,5.76,0);
  fan(7,0,...outwash,8.18,2.82,4.13,.29);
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
  function add(name,shape,{vertexShader,fragmentShader},side=THREE.DoubleSide,Type=THREE.Mesh) {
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
  add('Shoaling curl',front(),artwork.surf.wave);
  add('Breaking sheets',ribbons(random,plumes),artwork.surf.sheet);
  add('Salt mist',mist(random,plumes),artwork.surf.mist,THREE.FrontSide);
  const drops = add('Spindrift',droplets(random,plumes),artwork.surf.drop,THREE.FrontSide,THREE.Points);
  const flung = drift({name:'Flung spray',count:420,density:260000,uniforms,...artwork.surf.flung});
  kit.root.add(flung);
  effects.push(flung);
  const viewport = new THREE.Vector4();
  drops.onBeforeRender = renderer => {
    uniforms.pixels.value = renderer.getCurrentViewport(viewport).w;
  };
  kit.detail((quality,pixels)=>{
    drops.geometry.setDrawRange(0,quality<.85 || pixels<800 ? 2400 : 3800);
  });
  kit.prepareView(eye=>{
    uniforms.viewer.value.copy(eye).sub(kit.root.position).divide(kit.root.scale);
    kit.soundAt?.(0,kit.root,impact[0],1,impact[1]);
    kit.soundAt?.(1,kit.root,outwash[0],.42,outwash[1]);
  });
  kit.animate(t=>{
    uniforms.reveal.value = THREE.MathUtils.smootherstep(t,.07,.81);
    for (const mesh of effects) mesh.visible = uniforms.reveal.value>0;
  });
  function update(time) {
    const age = impactAge(time,firstSwell);
    const second = impactAge(time,followingSwell);
    uniforms.impacts.value.set(age,second);
    uniforms.swells.value.set(age<2 ? age : age-wavePeriod,second<2 ? second : second-wavePeriod);
  }
  kit.tick(update);
  update(kit.phase.time.value);
}
