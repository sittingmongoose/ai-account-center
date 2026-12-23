import assert from 'node:assert/strict';
import test from 'node:test';
import { createHash } from 'node:crypto';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';

const mounts=[
  [130.851,{x:17.143,y:228.392,z:138.96}],
  [126.02,{x:15,y:247,z:182}],
];

const surfaces=['Painted dunes','Painted cliffs','Yucca and scree','Alluvial talus','Navajo sandstone','Survey cairns','Survey stakes'];
const {smoothstep}=THREE.MathUtils;

function placeTerrain(p,uniforms) {
  if (!uniforms.foreshorten) return;
  const {direction:{value:d},foreshorten:{value:f}}=uniforms;
  const r=Math.hypot(p.x,p.z), front=p.x*d.x+p.z*d.y;
  if (r<=60) return;
  const skirt=d.lengthSq()*(1-smoothstep(front,-35,43))*smoothstep(r,94,136);
  const scale=(1-f*smoothstep(front,-11,73)*(1-60/r))*(1+.68*skirt);
  p.set(p.x*scale,p.y*(1-.84*skirt),p.z*scale);
}

function visibleRelief(scene,eye,opening) {
  const width=68*3, height=52*3;
  const field=new Float64Array(width*height).fill(-Infinity);
  const layer=new Uint8Array(field.length);
  const instance=new THREE.Matrix4(),p=new THREE.Vector3();
  const half=(180-opening)*Math.PI/360;
  const arc=3.1*(Math.tan(half)/half-1);
  for(const mesh of scene.getObjectByName('Painted dunes').parent.children) {
    const kind=surfaces.indexOf(mesh.name);
    if (kind<0 || !mesh.visible) continue;
    const {attributes:{position},index}=mesh.geometry;
    const coords=new Float64Array(3*position.count);
    for(let j=0;j<(mesh.count??1);j++) {
      if (mesh.isInstancedMesh) mesh.getMatrixAt(j,instance);
      for(let i=0;i<position.count;i++) {
        p.fromBufferAttribute(position,i);
        if (mesh.isInstancedMesh) p.applyMatrix4(instance);
        placeTerrain(p,mesh.material.uniforms);
        p.applyMatrix4(mesh.matrixWorld);
        const k=eye.y/(eye.y-p.y);
        coords[i*3]=(eye.x+(p.x-eye.x)*k+34)*3-.5;
        coords[i*3+1]=(eye.z+(p.z-eye.z)*k-arc-8)*3-.5;
        coords[i*3+2]=k;
      }
      for(let i=0;i<index.count;i+=3) {
        const a=3*index.getX(i),b=3*index.getX(i+1),c=3*index.getX(i+2);
        const x=coords[a],y=coords[a+1],u=coords[b]-x,v=coords[b+1]-y,s=coords[c]-x,t=coords[c+1]-y;
        const det=u*t-v*s;
        if (det===0 || det>0 && mesh.material.side!==THREE.DoubleSide) continue;
        const left=Math.max(0,Math.ceil(x+Math.min(0,u,s))),right=Math.min(width-1,Math.floor(x+Math.max(0,u,s)));
        const top=Math.max(0,Math.ceil(y+Math.min(0,v,t))),bottom=Math.min(height-1,Math.floor(y+Math.max(0,v,t)));
        for(let row=top;row<=bottom;row++) for(let col=left;col<=right;col++) {
          const m=((col-x)*t-(row-y)*s)/det,n=((row-y)*u-(col-x)*v)/det;
          if (m<0 || n<0 || m+n>1) continue;
          const k=coords[a+2]*(1-m-n)+coords[b+2]*m+coords[c+2]*n;
          const h=eye.y*(1-1/k), at=row*width+col;
          if (field[at]<h) {
            field[at]=h;
            layer[at]=kind;
          }
        }
      }
    }
  }
  assert.ok(field.every(Number.isFinite));
  const cells=Array.from({length:9},()=>[]);
  const cliffs=new Uint16Array(9);
  let scarps=0;
  for(let i=0;i<field.length;i++) {
    const x=i%width, y=Math.floor(i/width);
    const cell=3*Math.floor(3*y/height)+Math.floor(3*x/width);
    cells[cell].push(field[i]);
    if (layer[i]===surfaces.indexOf('Painted cliffs')) cliffs[cell]++;
    if (y>height*2/3 && (x>0 && Math.abs(field[i]-field[i-1])>1 || Math.abs(field[i]-field[i-width])>1)) scarps++;
  }
  for(const heights of cells) heights.sort((a,b)=>a-b);
  const at=h=>cells.map(values=>+(100*values.filter(y=>y>h).length/values.length).toFixed(2));
  const quantile=q=>cells.map(values=>+values[Math.floor(values.length*q)].toFixed(2));
  const offset95=cells.map(values=>{
    const offsets=values.map(h=>Math.abs(8*h/(eye.y-h))).sort((a,b)=>a-b);
    return +offsets[Math.floor(.95*offsets.length)].toFixed(4);
  });
  return {high:at(5),raised:at(3),banks:at(1),low:quantile(.05),mid:quantile(.5),top:quantile(.95),offset95,scarps,
    rock:Array.from(cliffs)};
}

for(const days of [1,9]) test('the foreland breaks the plane at both seats with a calibrated '+days+'-date chart',t=>{
  const chart=exhibit('stack');
  chart.items=chart.items.slice(0,days*3);
  const {scene,frame}=foldedWorld(t,chart);
  const readings=[];
  for (const [opening,seat] of mounts) for (const yaw of [0,28]) {
    const anchors=()=>scene.getObjectByName('Painted dunes').parent.children
      .filter(mesh=>['Navajo sandstone','Painted dunes','Painted cliffs'].includes(mesh.name))
      .map(mesh=>mesh.matrixWorld.toArray());
    let reference;
    for (const shift of [0,-8,8]) {
      const eye={...seat,x:seat.x+shift};
      frame(eye,yaw,opening,0,seat,0,false);
      const metrics=visibleRelief(scene,eye,opening);
      if (!shift) reference=anchors();
      else assert.deepEqual(anchors(),reference);
      t.diagnostic(JSON.stringify({days,opening,yaw,shift,...metrics}));
      readings.push({opening,yaw,shift,...metrics});
    }
  }
  for(const metrics of readings) {
    const {high,raised,banks,scarps,low,rock,yaw}=metrics;
    const where=JSON.stringify(metrics);
    assert.ok(scarps>150,where);
    assert.ok(raised.slice(6).every(n=>n>14),where);
    if (!yaw) {
      assert.ok(low.slice(3,6).every(h=>h<-.8),where);
      assert.ok(rock.slice(3,6).every(n=>n>0),where);
      assert.ok(banks.slice(3,6).every(n=>n>10),where);
      assert.ok(high.slice(6).every(n=>n>0),where);
      assert.ok(rock.slice(6).every(n=>n>700),where);
    }
  }
});

test('the survey, grain, column shadows and animated flight paths return to the same seat',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const floor=scene.getObjectByName('Painted dunes');
  const {grain,depths,aerostats,overflight}=floor.material.uniforms;
  const actors=['Survey label','Navajo sandstone','Sunrise balloon','Far balloon','Soaring swifts','Swift shadows','Red-tailed hawk'];
  const keep=floor.parent.children.filter(m=>actors.includes(m.name));
  assert.equal(keep.length,23);
  const geometry=createHash('sha256'),poses=createHash('sha256');
  for(const mesh of keep) {
    geometry.update(mesh.name);
    for(const attr of [mesh.geometry.index,...Object.values(mesh.geometry.attributes)]) if(attr) geometry.update(attr.array);
  }
  geometry.update(grain.value.image.data);
  geometry.update(depths.value.image.data);
  let frames=0;
  for(const [opening,seat] of mounts) for(const turn of [0,28]) for(const time of [0,6.6,59.6]) {
    let before;
    for(const shift of [0,-8,8,0]) {
      frame({...seat,x:seat.x+shift},turn,opening,0,seat,time,time>0);
      const sample=JSON.stringify([floor.matrixWorld.toArray(),...keep.map(m=>m.matrixWorld.toArray()),
        ...aerostats.value.map(v=>v.toArray()),...overflight.value.map(v=>v.toArray())]);
      if(!shift) {
        if(before) assert.equal(sample,before);
        before=sample;
      }
      poses.update(sample);
      frames++;
    }
  }
  t.diagnostic(JSON.stringify({frames,geometry:geometry.digest('hex'),poses:poses.digest('hex')}));
});

function castTerrain(t,scene) {
  const material=new THREE.MeshBasicMaterial({side:THREE.DoubleSide});
  const meshes=[];
  scene.traverse(mesh=>{
    const name=mesh.name==='Painted ledge' ? 'Painted cliffs' : mesh.name;
    if (!surfaces.slice(0,4).includes(name)) return;
    const local=mesh.isInstancedMesh ? new THREE.InstancedMesh(mesh.geometry,material,mesh.count) : new THREE.Mesh(mesh.geometry,material);
    if (mesh.isInstancedMesh) local.instanceMatrix=mesh.instanceMatrix;
    local.name=name;
    meshes.push(local);
  });
  t.after(()=>{
    for (const mesh of meshes) if (mesh.isInstancedMesh) mesh.dispose();
    material.dispose();
  });
  const ray=new THREE.Raycaster();
  return (origin,direction,only)=>{
    ray.set(origin,direction);
    return ray.intersectObjects(only ? meshes.filter(mesh=>mesh.name===only) : meshes);
  };
}

const down=new THREE.Vector3(0,-1,0);
const sun=new THREE.Vector3(-.86,.46,-.55).normalize();

test('each side of the near wash has connected upper and lower sandstone beds with exposed undersides',t=>{
  const {scene}=foldedWorld(t,exhibit('stack'));
  const cast=castTerrain(t,scene);
  const ledges=[];
  for (const x of [-24,-3,18]) {
    let thickness=0;
    const origin=new THREE.Vector3(x,32,0);
    for (let i=0;i<80;i++) {
      origin.z=26+i*.15;
      const hits=cast(origin,down,'Painted cliffs');
      if(hits.length<3 || hits[1].face.normal.y>=0 || hits[0].face.normal.y<=0 || hits[2].face.normal.y<=0) continue;
      const floor=cast(origin,down,'Painted dunes')[0].point.y;
      const [cap,lip,step]=hits.map(hit=>hit.point.y);
      if (cap>lip && step>floor && lip>step) thickness=Math.max(thickness,cap-lip);
    }
    ledges.push(thickness);
  }
  t.diagnostic(JSON.stringify({ledges}));
  assert.ok(ledges.every(d=>d>.2),'missing exposed undercuts '+ledges);
});

test('incised banks, standing stone and open sand agree with the sun depth atlas',t=>{
  const {scene}=foldedWorld(t,exhibit('stack'));
  const cast=castTerrain(t,scene);
  const {width,height,data}=scene.getObjectByName('Painted dunes').material.uniforms.sceneryDepth.value.image;
  const probes=[];
  for (const [x,z,shadow] of [
    [-13.25,8,true],[-13.25,10,false],[12.25,8,true],[12.25,10,false],
    [-13.25,25,true],[-8.15,25,false],[-8.15,32,true],[-13.25,32,false],
  ]) {
    const {point:p}=cast(new THREE.Vector3(x,32,z),down)[0];
    const plane=p.clone().addScaledVector(sun,-p.y/sun.y);
    const i=Math.floor((.5+plane.x/192)*width),j=Math.floor((.5+plane.z/128)*height);
    const h=.1*data[j*width+i]-2;
    const blocker=cast(p.clone().addScaledVector(sun,.03),sun)[0];
    probes.push([x,z,+p.y.toFixed(3),+h.toFixed(1),blocker?.object.name??null]);
    assert.equal(!!blocker,shadow,JSON.stringify(probes));
    assert.equal(h-p.y>.24,shadow,JSON.stringify(probes));
  }
  t.diagnostic(JSON.stringify({probes}));
});

test('long banks that cross the bend of the sun depth atlas leave open sand in the sun and keep the shade of real stone',t=>{
  const {scene}=foldedWorld(t,exhibit('stack'));
  const cast=castTerrain(t,scene);
  const {width,height,data}=scene.getObjectByName('Painted dunes').material.uniforms.sceneryDepth.value.image;
  let lit=0, shaded=0, highest=-Infinity;
  for (let x=-44;x<=44;x+=4) for (let z=50;z<=60;z+=2) {
    const {point:p,object}=cast(new THREE.Vector3(x,60,z),down)[0];
    if (object.name!=='Painted dunes') continue;
    const plane=p.clone().addScaledVector(sun,-p.y/sun.y);
    if (Math.abs(plane.x)>52 || plane.z<50) continue;
    const i=Math.floor((.5+plane.x/192)*width),j=Math.floor((.5+(45+.21*(plane.z-45))/128)*height);
    const over=.1*data[j*width+i]-2-p.y;
    const stone=cast(p.clone().addScaledVector(sun,.03),sun)[0];
    if (!stone) {
      const near=[[-1,0],[1,0],[0,-1],[0,1]].some(([a,b])=>cast(new THREE.Vector3(p.x+a,p.y+.2,p.z+b),sun).length);
      if (near) continue;
      lit++;
      highest=Math.max(highest,over);
    } else if (stone.point.y-p.y>2) {
      shaded++;
      assert.ok(over>.24,`stone shade missing at ${x},${z}: ${over}`);
    }
  }
  t.diagnostic(JSON.stringify({lit,shaded,highest}));
  assert.ok(lit>25 && shaded>10,`${lit} lit and ${shaded} shaded probes`);
  assert.ok(highest<.12,`open sand is shaded by a bank ${highest} above it`);
});

test('the hawk shadow crosses, disappears behind and climbs real stone in both mounted views',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const cast=castTerrain(t,scene);
  const floor=scene.getObjectByName('Painted dunes');
  const away=sun.clone().negate();
  const {overflight,aerostats}=floor.material.uniforms;
  for (const [opening,seat] of mounts) for (const yaw of [0,28]) {
    const trail=[];
    for (const time of [6.6,52,57.4,58.2,58.8,59.6,60]) {
      frame(seat,yaw,opening,0,seat,time,true);
      const center=new THREE.Vector3().copy(overflight.value[0]);
      assert.ok(center.distanceTo(scene.getObjectByName('Red-tailed hawk').position)<1e-6);
      const {point,object}=cast(center,away)[0];
      const eye=floor.worldToLocal(new THREE.Vector3().copy(seat));
      const seen=cast(eye,point.clone().sub(eye).normalize())[0];
      const world=floor.localToWorld(point.clone());
      const gap=seen.point.distanceTo(point);
      trail.push([time,object.name,+world.y.toFixed(2),+gap.toFixed(2)]);
    }
    t.diagnostic(JSON.stringify({opening,yaw,trail}));
    const [right,wash,bank,behind,left,crest,step]=trail;
    assert.equal(wash[1],'Painted dunes');
    assert.ok(wash[2]<-1 && bank[2]>0);
    assert.ok(behind[3]>1);
    assert.ok(left[2]<crest[2] && crest[2]>step[2] && crest[2]>3);
    assert.equal(right[1],'Painted cliffs');
    for (const hit of [wash,bank,left,crest,step]) assert.ok(hit[3]<.05,hit.join(','));
  }
  for (const name of surfaces.slice(0,4)) {
    const {material}=scene.getObjectByName(name);
    assert.equal(material.uniforms.overflight,overflight,name);
    assert.equal(material.uniforms.aerostats,aerostats,name);
    assert.match(material.fragmentShader,/hawkShade\((p|receiver)\)/);
    assert.match(material.fragmentShader,/passingShade\((p|receiver)\)/);
  }
});

test('dates stay selectable through turns and inspection, and reduced motion freezes the entire basin',t=>{
  let picks=0;
  for(const days of [1,9]) {
    const chart=exhibit('stack');
    chart.items=chart.items.slice(0,days*3);
    for(const item of chart.items) {
      item.label='Date '+item.col;
      item.stackTotal='Sum '+item.col;
    }
    const {stage,scene,frame,display}=foldedWorld(t,chart);
    const labels=scene.getObjectsByProperty('name','Survey label');
    const wind=scene.getObjectByName('Crosswind');
    const floor=scene.getObjectByName('Painted dunes');
    const stakes=scene.getObjectByName('Survey stakes');
    const {overflight,aerostats}=floor.material.uniforms;
    const shadow=()=>[wind.material.uniforms.time.value,...overflight.value.flatMap(v=>v.toArray()),...aerostats.value.flatMap(v=>v.toArray())];
    assert.equal(labels.length,days);
    for(const [opening,seat] of mounts) {
      for(let yaw=0;yaw<360;yaw++) for(const shift of [-8,0,8]) {
        const eye={...seat,x:seat.x+shift};
        frame(eye,yaw,opening,0,seat);
        for(const label of labels) {
          const col=Number(label.userData.text.split(' ')[1]);
          for(const u of [-.3,0,.3]) {
            const [x,y]=display(new THREE.Vector3(u*label.geometry.parameters.width,0,0).applyMatrix4(label.matrixWorld));
            assert.ok(x>0 && x<1 && y>0 && y<748/890);
            assert.equal(stage.point(x,y)?.item.id,chart.items[3*col].id,[days,opening,shift,yaw,col,u].join('/'));
            picks++;
          }
        }
      }
      frame(seat,28,opening,0,seat,0,false);
      const still=shadow();
      frame(seat,28,opening,0,seat,59.6,false);
      assert.deepEqual(shadow(),still);
      frame(seat,28,opening,0,seat,59.6,true);
      assert.notDeepEqual(shadow(),still);
      const cfg={...defaults,seat,mode:'duo',auto:true,tabletop:true,angle:opening,stripMm:0,bendRadius:3.1*360/((180-opening)*Math.PI)};
      for(const [spread,inspect] of [[1,false],[.5,false],[0,true],[0,false]]) {
        stage.frame(cfg,seat,1,59.6,true,500,{angle:.36,spread,inspect});
        scene.updateMatrixWorld(true);
        assert.ok(floor.matrixWorld.determinant()>0);
        assert.equal(!!stage.inspected,inspect);
        assert.equal(!!(stakes.layers.mask&1),!inspect);
        assert.equal(floor.material.uniforms.survey.value[3],inspect?0:days);
        if(!inspect) for(const label of labels) {
          const col=Number(label.userData.text.split(' ')[1]);
          const [x,y]=display(new THREE.Vector3().setFromMatrixPosition(label.matrixWorld));
          assert.equal(stage.point(x,y)?.item.id,chart.items[3*col].id,[days,opening,spread,col].join('/'));
          picks++;
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({picks}));
});

test('the apron remains watertight under the full range of terrain compression',t=>{
  const {scene}=foldedWorld(t,exhibit('stack'));
  const {index,attributes:{position:p}}=scene.getObjectByName('Painted dunes').geometry;
  const edges=new Map(),x=new Float64Array(p.count),z=new Float64Array(p.count);
  for(let i=0;i<index.count;i+=3) for(let j=0;j<3;j++) {
    const a=index.getX(i+j),b=index.getX(i+(j+1)%3);
    const key=Math.min(a,b)*p.count+Math.max(a,b);
    edges.set(key,(edges.get(key)??0)+1);
  }
  let rim=0;
  for(const [key,count] of edges) {
    if(count===2) continue;
    assert.equal(count,1);
    for(const v of [Math.floor(key/p.count),key%p.count]) assert.ok(Math.abs(p.getY(v)+3.2)<1e-6);
    rim++;
  }
  assert.ok(rim>0);
  let smallest=Infinity;
  const v=new THREE.Vector3(),direction=new THREE.Vector2();
  for(let turn=0;turn<360;turn+=3) for(const f of [0,.29,.58]) {
    const a=turn*Math.PI/180;
    direction.set(Math.sin(a),Math.cos(a));
    const uniforms={foreshorten:{value:f},direction:{value:direction}};
    for(let i=0;i<p.count;i++) {
      placeTerrain(v.fromBufferAttribute(p,i),uniforms);
      x[i]=v.x;
      z[i]=v.z;
    }
    for(let i=0;i<index.count;i+=3) {
      const a=index.getX(i),b=index.getX(i+1),c=index.getX(i+2);
      const area=(z[b]-z[a])*(x[c]-x[a])-(x[b]-x[a])*(z[c]-z[a]);
      smallest=Math.min(smallest,area);
    }
  }
  t.diagnostic(JSON.stringify({rim,smallest}));
  assert.ok(smallest>0);
});

test('turned plaques cast onto rock and sand without shading their own stands',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const [opening,seat]=mounts[0];
  const cast=castTerrain(t,scene);
  const labels=scene.getObjectsByProperty('name','Survey label');
  const layout=scene.getObjectByName('Painted dunes').material.uniforms.survey;
  const receivers={};
  const direction=sun.clone().negate();
  for(const yaw of [0,45]) {
    frame(seat,yaw,opening);
    const hits={};
    for (const label of labels) for (const u of [-.43,0,.43]) for (const v of [-.35,0,.35]) {
      const {width,height}=label.geometry.parameters;
      const from=new THREE.Vector3(width*u,height*v,0).applyMatrix4(label.matrix);
      const [hit]=cast(from,direction);
      const name=hit.object.name;
      hits[name]=(hits[name]??0)+1;
    }
    receivers[yaw]=hits;
  }
  t.diagnostic(JSON.stringify({receivers}));
  assert.ok(receivers[0]['Painted dunes']>0);
  assert.ok(receivers[45]['Painted dunes']>0 && receivers[45]['Painted cliffs']>0);
  assert.equal(layout.value[3],labels.length);
  for(const name of surfaces.slice(0,4)) {
    const {material}=scene.getObjectByName(name);
    assert.equal(material.uniforms.survey,layout,name);
    assert.match(material.fragmentShader,/surveyShade\(p\)/);
  }
  for(const name of ['Survey stakes','Survey cairns']) {
    const {material}=scene.getObjectByName(name);
    assert.equal(material.uniforms.survey.value[3],0);
  }
});

test('a full survey leaves the existing scene and triangle budgets intact',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const [opening,seat]=mounts[0];
  const root=scene.getObjectByName('Painted dunes').parent;
  const sizes={draws:0,dense:0,scenery:0,uniqueLight:0,sceneryBytes:0};
  const buffers=new Set();
  for(const mesh of root.children) {
    sizes.draws++;
    const {geometry:g}=mesh;
    const faces=Math.min((g.index??g.attributes.position).count,g.drawRange.count)/3;
    sizes.dense+=faces*(mesh.count??g.instanceCount??1);
    if(!mesh.userData.light) continue;
    sizes.uniqueLight+=faces;
    if(mesh.userData.overlay) continue;
    sizes.scenery+=faces*(mesh.count??g.instanceCount??1);
    for(const attr of [g.index,mesh.instanceMatrix,...Object.values(g.attributes)]) {
      if(attr && !buffers.has(attr.array)) {
        sizes.sceneryBytes+=attr.array.byteLength;
        buffers.add(attr.array);
      }
    }
  }
  const times=[];
  for(let i=0;i<360;i++) {
    const eye={...seat,x:seat.x+8*Math.sin(i*Math.PI/45)};
    const start=performance.now();
    frame(eye,i,opening,0,seat,i/6,true);
    times.push(performance.now()-start);
  }
  times.sort((a,b)=>a-b);
  const frameMs=[.5,.95,.99].map(f=>+times[Math.ceil(f*times.length)-1].toFixed(4));
  t.diagnostic(JSON.stringify({sizes,nodeFrameNoDrawMs:frameMs}));
  assert.equal(root.children.filter(mesh=>mesh.name==='Painted ledge').length,1);
  assert.ok(sizes.draws-1<33);
  assert.ok(sizes.dense<70000);
  assert.ok(sizes.scenery<=40000);
  assert.ok(sizes.uniqueLight<32000);
});
