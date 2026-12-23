import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { canyon } from '../hologram/worlds/canyon.js';
import { bedrock } from '../hologram/worlds/canyon-shelves.js';
import { functionSource, program } from './glsl-float.mjs';

function setting(t,textures,items=[]) {
  const root = new THREE.Group(), cleanup = [], animations = [];
  canyon({
    root,textures,phase:{time:{value:0}},exhibit:{id:'daily',items,max:100},
    color:()=> '#ffbb77',label:()=>new THREE.Mesh(new THREE.PlaneGeometry(6,2)),
    animate:fn=>animations.push(fn),pick:()=>{},
    tick:fn=>fn(0),release:fn=>cleanup.push(fn),
  });
  function dispose() {
    const resources = new Set();
    for (const mesh of root.children) {
      resources.add(mesh.geometry);
      resources.add(mesh.material);
      if (mesh.isInstancedMesh) resources.add(mesh);
    }
    for (const resource of resources) resource.dispose();
    for (const fn of cleanup.splice(0)) fn();
    root.clear();
  }
  t.after(dispose);
  return {root,dispose,frame:t=>animations.forEach(fn=>fn(t))};
}

test('the left arch frames an open window from the survey camera and every cliff crest joins a buried foot',t=>{
  const {root} = setting(t);
  const cliff = root.getObjectByName('Painted cliffs');
  const {geometry} = cliff;
  const eye = new THREE.Vector3(154*Math.cos(.49)*Math.sin(.36),16+154*Math.sin(.49),154*Math.cos(.49)*Math.cos(.36));
  const stone = new THREE.Mesh(geometry,cliff.material);
  function blocked(offset,y) {
    const target = new THREE.Vector3(-61+.866*offset,y,-66-.5*offset);
    const distance = target.distanceTo(eye);
    const ray = new THREE.Raycaster(eye,target.sub(eye).normalize(),0,distance+8);
    return ray.intersectObject(stone).length>0;
  }
  for (const x of [-5,0,5]) {
    assert.equal(blocked(x,8),false);
    assert.equal(blocked(x,14),true);
  }
  for (const x of [-13,13]) assert.equal(blocked(x,7),true);
  const {position} = geometry.attributes;
  const links = Array.from({length:position.count},()=>[]);
  const index = geometry.index.array;
  for (let i=0;i<index.length;i+=3) {
    const a=index[i], b=index[i+1], c=index[i+2];
    links[a].push(b,c);
    links[b].push(a,c);
    links[c].push(a,b);
  }
  const buried = new Set();
  for (let i=0;i<position.count;i++) if (position.getY(i)<0) buried.add(i);
  for (const vertex of buried) for (const next of links[vertex]) buried.add(next);
  assert.equal(buried.size,position.count);
});

test('all instances fit the triangle budget and leave the dates and spires visible',t=>{
  const {root} = setting(t);
  let triangles=0, lowStones=0;
  const matrix = new THREE.Matrix4(), point = new THREE.Vector3();
  for (const mesh of root.children) {
    assert.equal(mesh.userData.light,true);
    const {position} = mesh.geometry.attributes;
    const count = mesh.isInstancedMesh ? mesh.count : 1;
    triangles += Math.min((mesh.geometry.index||position).count,mesh.geometry.drawRange.count)/3*count;
    if (!mesh.isInstancedMesh) continue;
    for (let i=0;i<count;i++) {
      mesh.getMatrixAt(i,matrix);
      for (let j=0;j<position.count;j++) {
        const {x,y,z} = point.fromBufferAttribute(position,j).applyMatrix4(matrix);
        const distance = Math.hypot(Math.max(0,Math.abs(x)-36),Math.max(0,Math.abs(z)-14));
        assert.ok(y<.31*distance);
        assert.ok(Math.abs(x+y*.86/.46)<=52 && Math.abs(z+y*.55/.46)<=40);
        if (!j && distance===0) lowStones++;
      }
    }
  }
  assert.ok(lowStones>30);
  assert.ok(triangles<=40000,String(triangles));
});

test('the foreground fins and far terraces block sunlight at the ground beyond both ends of the central shadow map',t=>{
  const {root} = setting(t);
  const floor = root.getObjectByName('Painted dunes');
  const depth = floor.material.uniforms.sceneryDepth.value;
  const {width,height,data} = depth.image;
  const material = new THREE.MeshBasicMaterial({side:THREE.DoubleSide});
  t.after(()=>material.dispose());
  const ground = new THREE.Mesh(floor.geometry,material);
  const cliffs = new THREE.Mesh(root.getObjectByName('Painted cliffs').geometry,material);
  const sun = new THREE.Vector3(-.86,.46,-.55).normalize();
  for (const [x,z,blocked] of [[17,82,true],[26,82,false],[-17,-110,true],[-7,-110,false]]) {
    const vertical = new THREE.Raycaster(new THREE.Vector3(x,40,z),new THREE.Vector3(0,-1,0));
    const [{point}] = vertical.intersectObject(ground);
    const ray = new THREE.Raycaster(point,sun);
    assert.equal(ray.intersectObject(cliffs).length>0,blocked);
    const projected = point.clone().addScaledVector(sun,-point.y/sun.y);
    const row = Math.sign(z)*(45+.21*(Math.abs(projected.z)-45));
    const i = Math.floor((projected.x/192+.5)*width);
    const j = Math.floor((row/128+.5)*height);
    assert.equal(data[j*width+i]*.1-2>point.y+.24,blocked);
  }
});

test('the sand and cliff surfaces borrow separate photo pairs and release only their own shadow atlas',t=>{
  const maps = new Map();
  let releases = 0;
  const textures = {acquire(name) {
    const map = new THREE.Texture();
    map.addEventListener('dispose',()=>releases++);
    maps.set(name,map);
    return map;
  }};
  let freed = 0;
  const {root,dispose} = setting(t,textures);
  t.after(()=>{ for (const map of maps.values()) map.dispose(); });
  assert.equal(maps.size,4);
  for (const [name,key] of [['Painted dunes','arid'],['Painted cliffs','sandstone']]) {
    const {uniforms} = root.getObjectByName(name).material;
    assert.equal(uniforms.photo.value,maps.get(key));
    assert.equal(uniforms.normalPhoto.value,maps.get(key+'-relief'));
  }
  const map = root.getObjectByName('Painted dunes').material.uniforms.sceneryDepth.value;
  map.addEventListener('dispose',()=>freed++);
  const {data,width,height} = map.image;
  const footprint = (x,z)=>data[Math.floor((z/128+.5)*height)*width+Math.floor((x/192+.5)*width)];
  assert.ok(footprint(-21+2*.86/.46,29+2*.55/.46)>36);
  assert.equal(footprint(0,0),0);
  dispose();
  assert.equal(releases,0);
  assert.equal(freed,1);
});

test('spires, cliffs, plants and sand share one measured silhouette as the survey finishes rising',t=>{
  const {root,frame} = setting(t,undefined,[
    {id:'day',at:0,row:0,label:'Day',value:85,state:'measured'},
  ]);
  const source = root.getObjectByName('Navajo sandstone').material.uniforms;
  for (const name of ['Painted dunes','Painted cliffs','Yucca and scree','Alluvial talus']) {
    const {uniforms} = root.getObjectByName(name).material;
    assert.equal(uniforms.depths,source.depths);
    assert.equal(uniforms.reveal,source.reveal);
    assert.deepEqual(uniforms.offsetXZ.value.toArray(),[0,0]);
  }
  const floor = root.getObjectByName('Painted dunes').material.uniforms;
  assert.notEqual(floor.depths.value,floor.sceneryDepth.value);
  assert.ok(floor.depths.value.image.data.some(value=>value>0));
  frame(.2);
  assert.equal(floor.reveal.value,0);
  assert.ok(floor.mesas.value[0].z>0);
  frame(1);
  assert.equal(floor.reveal.value,1);
});

test('sand contact follows the bottom edges of the spires, fins and loose rock without filling an empty day',t=>{
  const items = Array.from({length:9},(_,at)=>({
    at,row:0,id:String(at),label:'Day '+at,state:'measured',value:at===4 ? 0 : 86,
  }));
  const {root,frame,dispose} = setting(t,undefined,items);
  frame(1);
  const {grain,sandGrain} = root.getObjectByName('Painted dunes').material.uniforms;
  const source = grain.value.image;
  assert.ok(sandGrain,'The ground lacks a contact field for the rock outlines');
  const {data,width,height} = sandGrain.value.image;
  assert.equal(sandGrain.value.format,THREE.RGFormat);
  for (let y=0;y<height;y++) for (let x=0;x<width;x++) {
    assert.equal(data[2*(y*width+x)],source.data[y*source.width+x%source.width]);
  }
  const cell = (v,n)=>(Math.floor(v*6.8+.215)+n)%n;
  const contact = (x,z)=>data[2*(cell(z,height)*width+cell(x,width))+1];
  const spires = root.children.filter(mesh=>mesh.name==='Navajo sandstone');
  assert.equal(spires.length,8);
  let edges=0, shaded=0;
  for (const mesh of spires) {
    const {attributes:{position:p},index} = mesh.geometry;
    for (let i=0;i<index.count;i+=3) {
      const base = [0,1,2].map(k=>index.getX(i+k)).filter(j=>p.getY(j)===0);
      if (base.length!==2) continue;
      const [a,b] = base;
      const x = mesh.position.x+.5*(p.getX(a)+p.getX(b));
      const z = mesh.position.z+.5*(p.getZ(a)+p.getZ(b));
      edges++;
      assert.ok(contact(x,z)>0);
      if (contact(x,z)>100) shaded++;
      assert.equal(contact(x,z+16),0);
    }
  }
  t.diagnostic(JSON.stringify({edges,shaded}));
  assert.ok(edges>900 && shaded>.95*edges);
  for (let z=-10;z<10;z+=.25) assert.equal(contact(0,z),0);
  let released=0;
  sandGrain.value.addEventListener('dispose',()=>released++);
  dispose();
  assert.equal(released,1);
});

test('narrow sandstone fins retain a broad exposed foot on both high and low dunes',t=>{
  const {root}=setting(t);
  const sand=bedrock(root.getObjectByName('Painted dunes').geometry);
  const stone=bedrock(root.getObjectByName('Painted cliffs').geometry);
  for (const [x,z] of [[-16,-63],[-49,-111],[-53,-113]]) {
    const base=sand(x,z);
    let sampled=0,exposed=0;
    for (let i=-15;i<=15;i++) for (let j=-15;j<=15;j++) {
      if (i*i+j*j>225) continue;
      const u=x+i/10,v=z+j/10;
      sampled++;
      if (stone(u,v)>Math.max(base+1.5,sand(u,v))) exposed++;
    }
    t.diagnostic(JSON.stringify({x,z,base,sampled,exposed}));
    assert.ok(stone(x,z)>base+4);
    assert.ok(exposed>sampled/2,`fin at ${x},${z} rests on only ${exposed}/${sampled} samples`);
  }
});

test('airborne dust follows the basin between anchors without spanning steep drops',t=>{
  const {root}=setting(t);
  const sand=bedrock(root.getObjectByName('Painted dunes').geometry);
  const stone=bedrock(root.getObjectByName('Painted cliffs').geometry);
  const wind=root.getObjectByName('Crosswind');
  const {position:p,seed,uv,supply}=wind.geometry.attributes;
  const active=new Set();
  let previous,bridged=-Infinity,steep=0,open=0;
  for (let i=0;i<p.count;i++) {
    if (uv.getY(i)) continue;
    const sheet=seed.getX(i);
    if (previous!==undefined && seed.getX(previous)===sheet) {
      const a=new THREE.Vector3().fromBufferAttribute(p,previous);
      const b=new THREE.Vector3().fromBufferAttribute(p,i);
      const load=Math.max(supply?.getX(previous)??1,supply?.getX(i)??1);
      if (load>0) {
        active.add(sheet);
        if (Math.abs(b.y-a.y)>Math.hypot(b.x-a.x,b.z-a.z)) steep++;
        for (let j=1;j<100;j++) {
          const {x,y,z}=a.clone().lerp(b,j/100);
          bridged=Math.max(bridged,y-Math.max(sand(x,z),stone(x,z)));
        }
      }
      if (load===1) open++;
    }
    previous=i;
  }
  t.diagnostic(JSON.stringify({bridged,steep,open,gusts:active.size}));
  assert.ok(bridged<=0,`dust bridges ${bridged} above terrain`);
  assert.equal(steep,0);
  assert.equal(active.size,13);
  assert.ok(open>100);
  assert.match(wind.material.vertexShader,/strength\s*=\s*supply\s*\*/);
});

const unit = v=>{ const l=Math.hypot(...v); return v.map(c=>c/l); };
const mix = (a,b,t)=>a.map((v,c)=>v+(b[c]-v)*t);
const dot = (a,b)=>a.reduce((sum,v,c)=>sum+v*b[c],0);
const sun = unit([-.86,.46,-.55]);

function rockLight({fragmentShader,uniforms}) {
  const main = fragmentShader.slice(fragmentShader.lastIndexOf('void main()'));
  const set = name=>main.match(new RegExp(`^ *(?:float|vec3) ${name} = [^;]+;`,'m'))?.[0] ?? '';
  const {data,width,height} = uniforms.sceneryDepth.value.image;
  const texel = (x,y)=>data[Math.min(height-1,Math.max(0,y))*width+Math.min(width-1,Math.max(0,x))]/255;
  function textureLod(_,[u,v]) {
    const x=u*width-.5, y=v*height-.5, i=Math.floor(x), j=Math.floor(y), s=x-i, t=y-j;
    return Array(4).fill((texel(i,j)*(1-s)+texel(i+1,j)*s)*(1-t)+(texel(i,j+1)*(1-s)+texel(i+1,j+1)*s)*t);
  }
  const shader = program([
    ...['shadowUV','occluder','sceneShade'].map(name=>functionSource(fragmentShader,name)),
    `float sunlight(vec3 p,vec3 n,vec3 facet) {
      ${['radial','nUnit','N','facing','offset'].map(set).join('\n')}
      float exposure = 1.-${main.match(/sceneShade\((?:[^()]|\([^()]*\))*\)/)[0]};
      ${['nds','direct'].map(set).join('\n')}
      return direct;
    }`,
  ],{sun,sceneryDepth:0,clearShade:uniforms.clearShade.value.toArray()},{textureLod,normalize:unit});
  return (...args)=>shader.call('sunlight',args);
}

function meshEdges({geometry},matrix=new THREE.Matrix4()) {
  const {position,normal} = geometry.attributes, faces=geometry.index.array, turn=new THREE.Matrix3().getNormalMatrix(matrix);
  const v = new THREE.Vector3();
  const points = Array.from({length:position.count},(_,i)=>v.fromBufferAttribute(position,i).applyMatrix4(matrix).toArray());
  const normals = Array.from({length:position.count},(_,i)=>v.fromBufferAttribute(normal,i).applyMatrix3(turn).normalize().toArray());
  const edges = new Map(), u = new THREE.Vector3();
  for (let i=0;i<faces.length;i+=3) {
    const corner=[...faces.slice(i,i+3)], [a,b,c]=corner.map(k=>points[k]);
    u.fromArray(b).sub(v.fromArray(a));
    const flat=u.cross(v.fromArray(c).sub(new THREE.Vector3(...a))).normalize().toArray();
    corner.forEach((k,j)=>{
      const next=corner[(j+1)%3], key=Math.min(k,next)+':'+Math.max(k,next);
      const edge=edges.get(key) ?? {ends:[k,next],faces:[]};
      edge.faces.push({flat,corner});
      edges.set(key,edge);
    });
  }
  return {points,normals,edges:[...edges.values()].filter(({faces})=>faces.length===2)};
}

test('The sun crosses every canyon rock and arch without a step at a mesh edge',t=>{
  const {root} = setting(t);
  const cliffs = root.getObjectByName('Painted cliffs'), light = rockLight(cliffs.material);
  const place = ([x,,z])=>Math.abs(x)<60 && z>15 && z<57 ? 'front rocks' : Math.hypot(x+61,z+66)<30 ? 'left arch'
    : Math.hypot(x-38,z+95)<36 ? 'right arch' : 'outer walls';
  const found = {}, seen = {};
  function check(mesh,matrix,name=place) {
    const {points,normals,edges} = meshEdges(mesh,matrix);
    for (const {ends:[a,b],faces:[one,other]} of edges) {
      const at=mix(points[a],points[b],.5), n=mix(normals[a],normals[b],.5);
      if (at[1]<0) continue;
      const key=name(at);
      seen[key]=(seen[key] ?? 0)+1;
      const jump=Math.abs(light(at,n,one.flat)-light(at,n,other.flat));
      if (jump>.05) found[key]=(found[key] ?? 0)+1;
    }
  }
  check(cliffs);
  const stones = root.children.filter(node=>node.name==='Alluvial talus');
  for (const stone of stones) for (let i=0;i<stone.count;i+=7) check(stone,new THREE.Matrix4().fromArray(stone.instanceMatrix.array,16*i),()=>'loose stones');
  assert.deepEqual(Object.keys(seen).sort(),['front rocks','left arch','loose stones','outer walls','right arch']);
  assert.deepEqual(found,{},'the sunlight steps at mesh edges, out of '+JSON.stringify(seen));
  assert.ok(light([0,200,0],sun,sun)>.99,'rock that faces the sun is fully lit');
  assert.ok(light([0,200,0],[0,1,0],[0,1,0])>.4,'a flat top keeps its light');
  assert.equal(light([0,200,0],sun.map(v=>-v),sun.map(v=>-v)),0,'rock that turns away is dark');
});

test('A front rock rolls into its own shade behind the crest without a hard line',t=>{
  const {root} = setting(t);
  const cliffs = root.getObjectByName('Painted cliffs'), light = rockLight(cliffs.material);
  const {points,normals,edges} = meshEdges(cliffs);
  const crest = edges.find(({ends})=>ends.every(k=>Math.abs(points[k][0]+16)<.1 && points[k][1]>8 && points[k][2]>41));
  const shady = crest.faces.find(({flat})=>dot(flat,sun)<0), [a,b] = crest.ends, c = shady.corner.find(k=>!crest.ends.includes(k));
  const falls = [];
  for (let s=.1;s<.95;s+=.1) {
    const from=k=>mix(k[a],k[b],s), to=k=>k[c], reach=Math.hypot(...from(points).map((v,i)=>v-to(points)[i]));
    let last, steepest=0;
    for (let d=0;d<Math.min(3,reach);d+=.25) {
      const now=light(mix(from(points),to(points),d/reach),mix(from(normals),to(normals),d/reach),shady.flat);
      steepest=Math.max(steepest,(last ?? now)-now);
      last=now;
    }
    falls.push(steepest);
  }
  falls.sort((x,y)=>x-y);
  assert.ok(falls[falls.length>>1]<.06,'light lost per quarter unit behind the crest: '+falls.map(v=>v.toFixed(2)));
});
