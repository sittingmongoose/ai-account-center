import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const seats=[
  [130.851,{x:17.143,y:228.392,z:138.96}],
  [126.02,{x:15,y:247,z:182}],
];

function heightField(root,names) {
  const triangles=new Map(),offset=(x,z)=>Math.floor(x)+512*Math.floor(z);

  for(const mesh of root.children){
    if (!names.includes(mesh.name)) continue;
    const {attributes:{position},index}=mesh.geometry;
    const site=new THREE.Matrix4();
    const name=mesh.name;
    for(let j=0;j<(mesh.count??1);j++) {
      if (mesh.isInstancedMesh) mesh.getMatrixAt(j,site);
      const points=Array.from({length:position.count},(_,i)=>new THREE.Vector3().fromBufferAttribute(position,i).applyMatrix4(site));
      for(let i=0;i<index.count;i+=3) {
        const a=points[index.getX(i)],b=points[index.getX(i+1)],c=points[index.getX(i+2)];
        const u=b.x-a.x,v=b.z-a.z,s=c.x-a.x,t=c.z-a.z;
        const det=u*t-v*s;
        if(Math.abs(det)<1e-9) continue;
        const tri={name,a,u,v,s,t,det,by:b.y-a.y,cy:c.y-a.y};
        for(let z=Math.floor(Math.min(a.z,b.z,c.z));z<=Math.max(a.z,b.z,c.z);z++){
          for(let x=Math.floor(Math.min(a.x,b.x,c.x));x<=Math.max(a.x,b.x,c.x);x++){
            const at=offset(x,z);
            if(!triangles.has(at))triangles.set(at,[]);
            triangles.get(at).push(tri);
          }
        }
      }
    }
  }
  return (x,z,hit)=>{
    let top=-Infinity;
    for(const tri of triangles.get(offset(x,z))??[]){
      const {a,u,v,s,t,det,by,cy}=tri;
      const dx=x-a.x,dz=z-a.z,p=(dx*t-dz*s)/det,q=(u*dz-v*dx)/det;
      if(p<0||q<0||p+q>1) continue;
      const y=a.y+by*p+cy*q;
      if(y>top){
        top=y;
        if(hit)hit.tri=tri;
      }
    }
    return top;
  }
}

const {sin,cos}=Math;
const {smoothstep}=THREE.MathUtils;

function sampleHawk(bird,visit) {
  const {position,plumage}=bird.geometry.attributes;
  const {stroke:{value:s},trim:{value:t},rudder:{value:r}}=bird.material.uniforms;
  const p=new THREE.Vector3();
  function turn(a,b,angle,u=0,v=0) {
    const c=cos(angle),sn=sin(angle),h=p[a]-u,k=p[b]-v;
    p[a]=u+h*c-k*sn;
    p[b]=v+h*sn+k*c;
  }
  bird.updateMatrix();
  for(let i=0;i<position.count;i++) {
    p.fromBufferAttribute(position,i);
    const part=plumage.getX(i),x=Math.abs(p.x), side=Math.sign(p.x);
    if(part<4.5) {
      const amount=smoothstep(-p.z,.45,1.12);
      p.y-=.145;
      p.z+=.8;
      turn('x','y',t.z*amount);
      turn('y','z',t.y*amount);
      turn('x','z',t.x*amount);
      p.y+=.145;
      p.z-=.8;
    } else if(part<6.5) {
      turn('y','z',s.z*smoothstep(x,1.15,4.78),.05,-.34);
      turn('x','z',s.w*side*smoothstep(x,2.37,3.44),2.46*side,-.44);
      turn('x','y',side*(s.y*smoothstep(x,2.1,2.92)+t.w*smoothstep(x,2.41,4.98)),2.48*side,.09);
      turn('x','y',(s.x*side+r.w)*smoothstep(x,.28,.84),.32*side,.05);
    } else {
      turn('x','z',side*(.665-r.x)*(plumage.getW(i)+.5)/5.5,0,.839);
      turn('x','y',r.y);
      turn('y','z',r.z,0,.84);
    }
    visit(p.applyMatrix4(bird.matrix),i);
  }
}

const terrain=['Painted dunes','Painted cliffs'];

function stoneContact(height) {
  const site=new THREE.Matrix4(),p=new THREE.Vector3();
  let above=-Infinity,below=Infinity,buried=0,detached=0,total=0;
  return {
    examine(mesh) {
      const {position}=mesh.geometry.attributes;
      for(let i=0;i<mesh.count;i++) {
        mesh.getMatrixAt(i,site);
        let gap=Infinity,peak=-Infinity;
        for(let j=0;j<position.count;j++) {
          p.fromBufferAttribute(position,j).applyMatrix4(site);
          const delta=p.y-height(p.x,p.z);
          gap=Math.min(gap,delta);
          peak=Math.max(peak,delta);
        }
        if(gap>=0) detached++;
        if(peak<=0) buried++;
        above=Math.max(above,gap);
        below=Math.min(below,peak);
        total++;
      }
    },
    result(){return {total,buried,detached,highestFoot:above,lowestCrest:below};},
  };
}

test('talus, yuccas, saguaros, branches and wind sheets sit on the rendered wash and caprock',t=>{
  const {scene}=foldedWorld(t,exhibit('stack'));
  const basin=scene.getObjectByName('Painted dunes').parent;
  const height=heightField(basin,terrain);
  let count=0,stones=0,placed=0,roots=0,twigs=0,cacti=0,flowers=0,bases=0;
  let worst=-Infinity,maxRoot=-Infinity,drift=-Infinity;
  const hit={},contact=stoneContact(height);
  for(const mesh of basin.getObjectsByProperty('name','Alluvial talus')) {
    contact.examine(mesh);
    for(let i=0;i<mesh.count;i++) {
      const m=mesh.instanceMatrix.array.subarray(16*i);
      const floor=height(m[12],m[14],hit);
      const error=Math.abs(m[13]+.073*m[5]-floor);
      worst=Math.max(worst,error);
      if(hit.tri.name==='Painted cliffs') placed++;
      if(m[14]>6 && m[14]<10) stones++;
      count++;
    }
  }
  const {position:p,trait}=basin.getObjectByName('Yucca and scree').geometry.attributes;
  for(let i=0;i<p.count;i++) {
    const tag=trait.getZ(i),level=trait.getY(i);
    const gap=p.getY(i)-height(p.getX(i),p.getZ(i));
    if(tag===1 && !level || tag===3 && level<0) {
      maxRoot=Math.max(maxRoot,gap);
      if(tag===1) roots++;
      else twigs++;
    }
    if(tag===0 && !level && !trait.getX(i)) {
      let base=gap;
      for(let j=i+1;j<i+10;j++) base=Math.min(base,p.getY(j)-height(p.getX(j),p.getZ(j)));
      maxRoot=Math.max(maxRoot,base);
      cacti++;
    }
    if(tag===4 && level===1 && !trait.getX(i)) flowers++;
  }
  const wind=basin.getObjectByName('Crosswind');
  const {position:q,uv}=wind.geometry.attributes;
  for(let i=0;i<q.count;i++) if(!uv.getY(i)) {
    drift=Math.max(drift,Math.abs(q.getY(i)+.27-height(q.getX(i),q.getZ(i))));
    bases++;
  }
  const loose=contact.result();
  t.diagnostic(JSON.stringify({count,stones,placed,roots,twigs,cacti,flowers,bases,worst,maxRoot,drift,loose}));
  assert.equal(loose.detached,0);
  assert.equal(loose.buried,0);
  assert.ok(count>=348 && stones>=76 && roots>=46 && twigs>=210 && cacti>=8 && bases>=117);
  assert.ok(maxRoot<0,'exposed plant root '+maxRoot);
  assert.ok(worst<.0001,'detached talus '+worst);
  assert.ok(drift<.0001,'raised gust foot '+drift);
  assert.ok(placed>0 && flowers>0);
  assert.equal(wind.material.uniforms.time,basin.getObjectByName('Sunrise balloon').material.uniforms.time);
});

test('all four legs per date enter the triangulated ground throughout a full turn',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const stakes=scene.getObjectByName('Survey stakes');
  const cairns=scene.getObjectByName('Survey cairns');
  const height=heightField(stakes.parent,terrain);
  const sweeps=[];
  const m=new THREE.Matrix4(),p=new THREE.Vector3();
  for (const [opening,seat] of seats) {
    let exposed=0,worst=-Infinity,at,legs=0;
    const contact=stoneContact(height);
    for(let yaw=0;yaw<360;yaw++) {
      frame(seat,yaw,opening);
      contact.examine(cairns);
      for(let i=0;i<stakes.count;i++) {
        if(i%5===4) continue;
        stakes.getMatrixAt(i,m);
        p.set(0,-.5,0).applyMatrix4(m);
        assert.ok(p.y>-50);
        const gap=p.y-height(p.x,p.z);
        if(gap>worst) {worst=gap;at=[yaw,i,p.x,p.z];}
        if(gap>0) exposed++;
        legs++;
      }
    }
    const sweep={opening,legs,exposed,worst,at,cairns:contact.result()};
    t.diagnostic(JSON.stringify(sweep));
    sweeps.push(sweep);
  }
  for(const {exposed,worst,cairns} of sweeps) {
    assert.equal(cairns.detached,0);
    assert.equal(cairns.buried,0,'cairns fully buried '+cairns.buried);
    assert.equal(exposed,0,'stake centers above the basin '+exposed);
    assert.ok(worst<-.05);
  }
});

test('the posed hawk clears the banks and brush at the mounted seats, both flight limits and the intermediate low approach',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const hawk=scene.getObjectByName('Red-tailed hawk');
  const height=heightField(hawk.parent,[...terrain,'Yucca and scree','Alluvial talus']);
  const hit={};
  for (const [opening,seat] of [...seats,[130.851,{x:0,y:100,z:79}],[130.851,{x:0,y:100,z:236}],[130.851,{x:0,y:100,z:356}]]) {
    let minimum=Infinity,at,vertices=0;
    for(let i=0;i<66*120;) {
      frame(seat,0,opening,0,seat,i/120);
      sampleHawk(hawk,(p,j)=>{
        const gap=p.y-height(p.x,p.z,hit);
        if(gap<minimum) {
          minimum=gap;
          at=[i/120,j,p.x,p.y,p.z,hit.tri.name];
        }
        vertices++;
      });
      i+=hawk.position.y<15 || hawk.position.z>=30 ? 1 : 6-i%6;
    }
    t.diagnostic(JSON.stringify({seat,vertices,minimum,at}));
    assert.ok(Number.isFinite(minimum) && minimum>.25,JSON.stringify({minimum,at}));
  }
});

test('all seven swift shadows remain on the same flat receiver while crossing the basin',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('stack'));
  const [opening,seat]=seats[0];
  const swifts=scene.getObjectByName('Soaring swifts');
  const shadow=scene.getObjectByName('Swift shadows');
  const height=heightField(swifts.parent,terrain);
  const p=new THREE.Vector3();
  const {position}=shadow.geometry.attributes;
  let min=Infinity,max=-Infinity,flight=Infinity,planeError=0;
  for(let i=0;i<90*4;i++) {
    frame(seat,0,opening,0,seat,i/4);
    for(let j=0;j<position.count;j++) {
      p.fromBufferAttribute(position,j);
      flight=Math.min(flight,p.y-height(p.x,p.z));
      p.applyMatrix4(shadow.matrix);
      const floor=height(p.x,p.z);
      const gap=p.y-floor;
      if (Math.abs(p.x)<33 && p.z>=-12 && p.z<=4) {
        planeError=Math.max(planeError,Math.abs(floor+.027));
        assert.ok(gap>.009 && gap<.012);
      }
      min=Math.min(min,gap);
      max=Math.max(max,gap);
    }
  }
  t.diagnostic(JSON.stringify({flight,min,max,planeError}));
  assert.ok(flight>1);
  assert.ok(planeError<1e-7);
  assert.ok(Math.abs(min-.00794864646)<1e-7);
  assert.ok(Math.abs(max-.01029451364)<1e-7);
});

test('the full date and total clear the dunes and cliff faces across the side approaches',t=>{
  for(const count of [1,3,7,9]) for(const totals of [false,true]) {
    const chart=exhibit('stack');
    chart.items=chart.items.slice(0,3*count);
    for(const item of chart.items) item.stackTotal=totals ? 'Total' : undefined;
    const {scene,frame}=foldedWorld(t,chart);
    const labels=scene.getObjectsByProperty('name','Survey label');
    const height=heightField(scene.getObjectByName('Painted dunes').parent,terrain);
    const p=new THREE.Vector3();
    const hit={};
    const clearance=new Map();
    assert.equal(labels.length,count);
    for(const [opening,seat] of seats) for(let yaw=0;yaw<360;yaw++) {
      frame(seat,yaw,opening,0,seat);
      for(const label of labels) {
        const {width:w,height:h}=label.geometry.parameters;
        for(let i=-5;i<=5;i++) for(let j=-2;j<=2;j++) {
          p.set(w*i/10,h*j/4,0).applyMatrix4(label.matrix);
          const gap=p.y-height(p.x,p.z,hit);
          const surface=hit.tri.name;
          if((clearance.get(surface)?.gap??Infinity)>gap) clearance.set(surface,{gap,opening,yaw,x:p.x,z:p.z});
        }
      }
    }
    for(const [surface,worst] of clearance) {
      assert.ok(worst.gap>0,JSON.stringify({surface,count,totals,...worst}));
    }
    assert.ok(clearance.has('Painted dunes'));
  }
});
