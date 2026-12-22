import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gzipSync } from 'node:zlib';
import * as THREE from 'three';
import { createProjection, landscapeScale } from '../hologram/projection.js';
import { alley } from '../hologram/worlds/alley.js';
import { neighborhood } from '../hologram/worlds/kyoto-neighborhood.js';
import { streetPoint } from '../hologram/worlds/kyoto-site.js';

function scene(t){
  const root=new THREE.Group(),views=[],maps=new Map();
  const phase={time:{value:0},folded:true};
  const kit={
    root,phase,exhibit:{items:[]},prepareView:fn=>views.push(fn),
    textures:{acquire(key){
      if(!maps.has(key)) maps.set(key,new THREE.Texture());
      return maps.get(key);
    }},
  };
  const street=alley(kit,[]);
  const before=root.children.length;
  const textures=maps.size;
  neighborhood(THREE,kit,street);
  assert.equal(root.children.length,before+1);
  assert.equal(maps.size,textures);
  const mesh=root.children.at(-1);
  t.after(()=>{
    for(const child of root.children){
      child.geometry.dispose();
      child.material.dispose();
      child.dispose?.();
    }
    for(const texture of maps.values()) texture.dispose();
  });
  return {kit,mesh,street,views};
}

test('the hillside is one finite indexed draw with the street projection, grain and no picking',t=>{
  const {kit,mesh,street}=scene(t);
  const {geometry,material}=mesh;
  assert.equal(mesh.userData.light,true);
  assert.equal(mesh.castShadow,false);
  assert.equal(mesh.frustumCulled,false);
  assert.equal(material.transparent,false);
  assert.equal(material.side,THREE.DoubleSide);
  assert.equal(material.uniforms.grain.value,kit.textures.acquire('grain'));
  assert.equal(material.uniforms.vista,street.vista);
  assert.ok(material.vertexShader.includes(street.perspective));
  assert.ok(material.vertexShader.includes(street.depth));
  assert.match(material.vertexShader,/modelViewMatrix\s*\*\s*street\(p\)/);
  assert.match(material.vertexShader,/smoothstep\(0\.,48\.,distanceBack\)/);
  assert.match(material.fragmentShader,/if\(p.y<0\.\) discard/);
  assert.equal(geometry.groups.length,0);
  const hits=[];
  mesh.raycast(new THREE.Raycaster(),hits);
  assert.deepEqual(hits,[]);
  const {position,finish}=geometry.attributes;
  const index=geometry.index.array;
  assert.ok(index.length/3<=18000);
  const module=readFileSync(new URL('../hologram/worlds/kyoto-neighborhood.js',import.meta.url));
  assert.ok(gzipSync(module).length<=5057+5000);
  for(const attr of Object.values(geometry.attributes)){
    assert.equal(attr.count,position.count);
    assert.ok(attr.array.every(Number.isFinite));
  }
  assert.ok(index.every(i=>i<position.count));
  const triangle=new THREE.Triangle();
  const counts=Array(10).fill(0);
  for(let i=0;i<index.length;i+=3){
    const a=index[i],b=index[i+1],c=index[i+2];
    assert.equal(finish.getX(a),finish.getX(b));
    assert.equal(finish.getX(a),finish.getX(c));
    counts[finish.getX(a)]++;
    triangle.setFromAttributeAndIndices(position,a,b,c);
    assert.ok(triangle.getArea()>.001);
  }
  assert.ok(counts.slice(0,9).every(n=>n>100));
  assert.equal(counts[9],19*4);
});

test('only fully submerged folded lots bypass terrace rasterization',t=>{
  const {mesh:{geometry,material}}=scene(t);
  const {position,finish,lotCenter}=geometry.attributes;
  const indices=geometry.index.array;
  const gate=material.vertexShader.match(/float distanceBack=dot\(axis,vista.z>0.\?lotCenter:p.xz\);\s*if\(([^{}]+)\)\{\s*gl_Position=vec4\(2\.,0\.,0\.,1\.\);\s*return;\s*\}\s*p.y=mix\(-1\.,p.y,smoothstep\(0\.,48\.,distanceBack\)\);/);
  assert.ok(gate,'Buried lots still reach the rasterizer');
  const clipped=Function('vista','finish','distanceBack','return '+gate[1]);
  const materials=new Set();
  let slopes=0,buried=0;
  for(let i=0;i<indices.length;i+=3){
    const a=indices[i],kind=finish.getX(a);
    materials.add(kind);
    const x=lotCenter.getX(a),z=lotCenter.getY(a);
    for(let j=i;j<i+3;j++){
      const v=indices[j];
      assert.equal(finish.getX(v),kind);
      assert.equal(lotCenter.getX(v),kind===5?position.getX(v):x);
      assert.equal(lotCenter.getY(v),kind===5?position.getZ(v):z);
    }
    if(kind===5) slopes++;
    if(clipped({z:.005},{x:kind},-z)) buried++;
  }
  assert.ok(slopes>0&&buried>indices.length/6);
  for(const x of materials) for(const z of [0,.005]) for(const d of [-96,-.0001,0,.0001,24,48,96]){
    const weight=THREE.MathUtils.smoothstep(d,0,48);
    assert.equal(clipped({z},{x},d),z>0&&x!==5&&weight===0);
  }
});

test('each side and the rear have lit paper, lamps, trees, finials and roofs at three depths outside the street',t=>{
  const {mesh}=scene(t);
  const {position,finish}=mesh.geometry.attributes;
  const plots=[90,180,270].map(degrees=>({degrees,roofs:new Set(),surfaces:new Set(),light:[],bounce:[]}));
  for(let i=0;i<position.count;i++){
    const x=position.getX(i),z=position.getZ(i),kind=finish.getX(i);
    const r=Math.hypot(x,z);
    const angle=(360+Math.atan2(x,-z)*180/Math.PI)%360;
    assert.ok(r>47);
    assert.ok(angle>26&&angle<334);
    assert.ok(Math.abs(x)>26||z>54);
    for(const plot of plots){
      if(Math.abs(plot.degrees-angle)>28) continue;
      plot.surfaces.add(kind);
      if(kind===1){
        plot.roofs.add(r<109?0:r<153?1:2);
        plot.bounce.push(finish.getZ(i));
      }
      if(kind===2) plot.light.push(finish.getY(i));
    }
  }
  for(const {roofs,surfaces,light,bounce} of plots){
    assert.equal(roofs.size,3);
    assert.equal(surfaces.size,10);
    assert.ok(Math.max(...light)>10*Math.min(...light));
    assert.ok(Math.max(...bounce)>.05);
  }
});

test('the temple and shop stairs descend from solid plinths to the actual hillside or street',t=>{
  const {mesh:{geometry}}=scene(t);
  const {position,finish}=geometry.attributes;
  const terrain=[],flights=[];
  for(let i=0;i<geometry.index.count;i+=3){
    const [a,b,c]=geometry.index.array.subarray(i,i+3);
    if(finish.getX(a)===5) terrain.push(new THREE.Triangle().setFromAttributeAndIndices(position,a,b,c));
  }
  const point=i=>new THREE.Vector3().fromBufferAttribute(position,i);
  for(let i=0;i<position.count;i++){
    if(finish.getX(i)!==7) continue;
    if(i===0||finish.getX(i-1)!==7) flights.push([]);
    const [a,b,c,d]=[16,17,18,19].map(j=>point(i+j));
    for(let j=0;j<4;j++){
      const foot=point(i+4*j),top=[a,b,c,d][j];
      assert.ok(foot.y<0);
      assert.equal(foot.x,top.x);
      assert.equal(foot.z,top.z);
      assert.equal(top.y,a.y);
    }
    flights.at(-1).push({back:a.lerp(b,.5),front:c.clone().lerp(d,.5),edge:new THREE.Line3(c,d)});
    i+=19;
  }
  assert.equal(flights.length,67);
  const stairs=flights.filter(f=>f.length>1);
  assert.equal(stairs.length,22);
  assert.equal(stairs.filter(f=>f.length>4).length,3);
  for(const [base,...flight] of stairs){
    const foot=flight.at(-1).front;
    const ray=new THREE.Ray(foot.clone().setY(100),new THREE.Vector3(0,-1,0));
    const hit=new THREE.Vector3();
    let grade=0;
    for(const {a,b,c} of terrain){
      if(ray.intersectTriangle(a,b,c,false,hit)) grade=Math.max(grade,hit.y);
    }
    const rise=(base.front.y-grade)/flight.length;
    assert.ok(rise>.25&&rise<.63,String(rise));
    let edge=base.edge.closestPointToPoint(flight[0].back,true,new THREE.Vector3());
    for(const {back,front} of flight){
      assert.ok(edge.distanceTo(back)<.0001);
      assert.ok(Math.abs(back.distanceTo(front)-(flight.length>3?.8:1))<.0001);
      edge=front.clone().setY(front.y-rise);
    }
    assert.ok(Math.abs(edge.y-grade)<.0001);
  }
});

test('every maple grows from a buried trunk into separate tilted sprays at different depths',t=>{
  const {mesh:{geometry,material},kit}=scene(t);
  const {position,finish}=geometry.attributes;
  const maples=[];
  for(let i=0;i<position.count;i++){
    const kind=finish.getX(i);
    if(kind===7&&finish.getX(i-1)!==7) maples.push({branches:[],sprays:[]});
    if(kind===8) maples.at(-1).branches.push(new THREE.Vector3().fromBufferAttribute(position,i));
    if(kind!==4||finish.getY(i)<.29) continue;
    const [a,b,c,d]=[0,1,2,3].map(j=>new THREE.Vector3().fromBufferAttribute(position,i+j));
    const normal=new THREE.Triangle(a,b,c).getNormal(new THREE.Vector3());
    assert.ok(Math.abs(normal.y)>.55);
    assert.ok(a.distanceTo(b)<11);
    const anchor=a.lerp(b,.5).lerp(d.lerp(c,.5),.39);
    maples.at(-1).sprays.push(anchor);
    assert.ok(Math.abs(b.y-c.y)>1);
    assert.ok(Math.hypot(b.x-c.x,b.z-c.z)>1);
    i+=3;
  }
  assert.equal(maples.length,67);
  for(const {branches,sprays} of maples){
    assert.ok(branches.some(v=>v.y<0));
    assert.ok(sprays.length>=9);
    for(const anchor of sprays) assert.ok(branches.some(v=>anchor.distanceTo(v)<.12));
    const span=new THREE.Box3().setFromPoints(sprays).getSize(new THREE.Vector3());
    assert.ok(span.x>1&&span.y>2&&span.z>1,JSON.stringify(span));
  }
  const {data}=material.uniforms.grove.value.image;
  for(const left of [0,256]){
    let leaves=0;
    for(let y=256;y<512;y++) for(let x=left;x<left+256;x++){
      if(data[(y*512+x)*4+3]) leaves++;
    }
    assert.ok(leaves>65536*.3&&leaves<65536*.7);
  }
  assert.equal(material.uniforms.clock,kit.phase.time);
});

test('the full wind sweep of every hillside maple clears its own tiles and the adjoining roofs',t=>{
  const {mesh:{geometry}}=scene(t);
  const {position,finish}=geometry.attributes;
  const index=geometry.index.array;
  const roofs=[],maples=[];
  const gust=new THREE.Vector3(.56,0,.31).multiplyScalar(1.28);
  const sway=new THREE.Vector3(gust.x,.23,gust.z);
  for(let i=0;i<index.length;i+=3){
    const a=index[i],kind=finish.getX(a);
    if(kind!==1&&kind!==8&&!(kind===4&&finish.getY(a)>.29)) continue;
    const face=Array.from(index.subarray(i,i+3),j=>new THREE.Vector3().fromBufferAttribute(position,j));
    const bounds=new THREE.Box3().setFromPoints(face);
    if(kind!==1) bounds.expandByVector(sway);
    (kind===1?roofs:maples).push({face,bounds,i});
  }
  function clear(branch,tile){
    const edges=face=>face.map((p,i)=>p.clone().sub(face[(i+1)%3]));
    const a=edges(branch),b=edges(tile);
    const cross=(p,q)=>new THREE.Vector3().crossVectors(p,q);
    const axes=[cross(...a),cross(...b),...a.flatMap(p=>b.map(q=>cross(p,q)))];
    return axes.some(axis=>{
      const left=branch.map(p=>p.dot(axis)),right=tile.map(p=>p.dot(axis));
      const wind=Math.abs(gust.dot(axis))+.23*Math.abs(axis.y);
      return Math.max(...left)+wind<Math.min(...right)||Math.min(...left)-wind>Math.max(...right);
    });
  }
  let checked=0;
  for(const tree of maples) for(const roof of roofs){
    if(!tree.bounds.intersectsBox(roof.bounds)) continue;
    checked++;
    assert.ok(clear(tree.face,roof.face),`maple ${tree.i/3} crosses roof ${roof.i/3}`);
  }
  assert.ok(checked>0);
});

test('folded turns keep the pagoda opening, side coverage and parallax across three roof layers',t=>{
  const {kit:{root,phase},mesh,street,views}=scene(t);
  const {position,finish,lotCenter}=mesh.geometry.attributes;
  const size={width:1024,height:1024,bufferWidth:1024,bufferHeight:1024,bottom:880};
  const config={mode:'duo'};
  const scale=landscapeScale(config,{kind:'deck'},size);
  root.scale.setScalar(scale);
  root.position.z=26*scale;
  const eye=new THREE.Vector3(0,260,350);
  phase.passes=createProjection().update({...size,config,eye});
  const camera=phase.passes[0].camera;
  const eyes=[-50,50].map(x=>createProjection().update({...size,config,eye:new THREE.Vector3(x,260,350)})[0].camera);
  const p=new THREE.Vector3();
  for(let degrees=0;degrees<360;degrees+=5){
    root.rotation.y=degrees*Math.PI/180;
    root.updateMatrixWorld(true);
    const local=root.worldToLocal(eye.clone());
    for(const update of views) update(local);
    assert.deepEqual(mesh.material.uniforms.viewer.value,local);
    const {x,y}=street.vista.value;
    const bins=new Set();
    const layers=[90,180,270].includes(degrees)?[[],[],[]]:null;
    let peak=-1,nearest=Infinity;
    for(let i=0;i<position.count;i++){
      const kind=finish.getX(i);
      if(kind!==1&&kind!==6) continue;
      p.fromBufferAttribute(position,i);
      const depth=x*p.x+y*p.z;
      const block=x*lotCenter.getX(i)+y*lotCenter.getY(i);
      p.y=THREE.MathUtils.lerp(-1,p.y,THREE.MathUtils.smoothstep(block,0,48));
      if(p.y<0) continue;

      streetPoint(p,street.vista.value).applyMatrix4(mesh.matrixWorld);
      if(layers&&kind===1&&depth>54){
        const [a,b]=eyes.map(view=>p.clone().project(view));
        if(Math.max(Math.abs(a.x),Math.abs(a.y),Math.abs(b.x),Math.abs(b.y))<.85){
          const r=Math.hypot(position.getX(i),position.getZ(i));
          layers[r<113?0:r<153?1:2].push(b.x-a.x);
        }
      }
      p.project(camera);
      if(Math.abs(p.x)>=1||Math.abs(p.y)>=1) continue;
      if(Math.abs(p.x)<.48) nearest=Math.min(nearest,depth);
      if(degrees===0) assert.ok(Math.abs(p.x)>.48);
      if(kind===1) bins.add(Math.floor((p.x+1)*10));
      else peak=Math.max(peak,p.y);
    }
    assert.ok(nearest>38);
    if(degrees>=75&&degrees<=285) assert.ok(bins.size>=18,String(degrees));
    if(layers){
      assert.ok(peak>.58);
      assert.ok(layers.every(layer=>layer.length>100));
      const [near,mid,far]=layers.map(layer=>layer.reduce((a,b)=>a+b,0)/layer.length);
      assert.ok(near>0&&mid-near>.02&&far-mid>.02);
    }
  }
  assert.equal(position.version,0);
});

test('static geometry replays while each view owns its eye, finish and street uniforms',t=>{
  const saved=new Map();
  const scenery=(name,build)=>{
    if(!saved.has(name)) saved.set(name,build());
    return saved.get(name);
  };
  function instantiate(style){
    const root=new THREE.Group(),vista={value:new THREE.Vector4()};
    let view;
    neighborhood(THREE,{root,style,prepareView:fn=>view=fn},{scenery,vista,perspective:'',depth:''});
    const [mesh]=root.children;
    assert.equal(mesh.material.uniforms.vista,vista);
    t.after(()=>{mesh.material.uniforms.grove.value.dispose();mesh.material.dispose();});
    return {mesh,view,uniforms:mesh.material.uniforms};
  }
  const first=instantiate('cinematic'),second=instantiate('holographic');
  t.after(()=>first.mesh.geometry.dispose());
  assert.deepEqual([...saved.keys()].sort(),['kyoto/grove','kyoto/neighborhood']);
  assert.equal(first.uniforms.grove.value.image.data,saved.get('kyoto/grove'));
  assert.equal(second.uniforms.grove.value.image.data,first.uniforms.grove.value.image.data);
  assert.notEqual(first.uniforms.grove.value,second.uniforms.grove.value);
  assert.equal(first.mesh.geometry,second.mesh.geometry);
  assert.notEqual(first.uniforms.cool.value,second.uniforms.cool.value);
  const old=first.uniforms.viewer.value.clone();
  const eye=new THREE.Vector3(45,120,240);
  second.view(eye);
  assert.deepEqual(second.uniforms.viewer.value,eye);
  assert.deepEqual(first.uniforms.viewer.value,old);
});
