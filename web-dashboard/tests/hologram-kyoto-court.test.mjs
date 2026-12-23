import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, Matrix4, Mesh, MeshBasicMaterial, PlaneGeometry, Raycaster, Triangle, Vector3, Vector4 } from 'three';
import { defaults } from '../hologram/projection.js';
import { streetPoint } from '../hologram/worlds/kyoto-site.js';
import { sampleHeroLeaf, HERO_LEAVES } from '../hologram/worlds/kyoto-maples.js';
import { signFactory } from '../hologram/worlds/silk-sign.js';
import { lanes, stepRoute } from '../hologram/worlds/promenade.js';
import { kinds } from '../hologram/worlds/figure-forms.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { walkers } from './fixtures/hologram-walkers.mjs';

const seats=[
  [130.851,new Vector3(17.143,228.392,138.96)],
  [126.02,new Vector3(15,247,182)],
];
const name='Festival bridge garden';
const samples=48;
const n=3*samples;
const layers=[1,3,5,8,12];

function street(t,style='cinematic',count=5,selected=count>>1){
  const chart=exhibit('deck');
  chart.items.length=count;
  const view=foldedWorld(t,chart,selected,style);
  const get=key=>view.scene.getObjectByName(key);
  const ground=get('Rain polished flagstones');
  const root=ground.parent;
  return {...view,chart,selected,get,root,ground,garden:get(name),vista:ground.material.uniforms.vista.value};
}

function project(mesh,seat,plate,vista,draw){
  const points=mesh.geometry.attributes.position;
  const index=mesh.geometry.index.array;
  const vertices=new Float64Array(points.count*3);
  const v=new Vector3(),m=new Matrix4();
  for(let instance=0;instance<(mesh.count??1);instance++){
    if(mesh.isInstancedMesh) mesh.getMatrixAt(instance,m);
    for(let i=0;i<points.count;i++){
      v.fromBufferAttribute(points,i);
      if(mesh.isInstancedMesh) v.applyMatrix4(m);
      if(vista) streetPoint(v,vista);
      v.applyMatrix4(mesh.matrixWorld);
      const scale=seat.y/(seat.y-v.y);
      vertices[3*i]=((v.x-seat.x)*scale+seat.x+34)*n/68-.5;
      vertices[3*i+1]=((v.z-seat.z)*scale+seat.z-plate.first)*n/plate.span-.5;
      vertices[3*i+2]=v.y*scale;
    }
    for(let k=0;k<index.length;k+=3){
      if(mesh.name===name&&[6,7].includes(mesh.geometry.attributes.finish.getX(index[k]))) continue;
      const a=index[k]*3,b=index[k+1]*3,c=index[k+2]*3;
      const x=vertices[a],y=vertices[a+1],p=vertices[b],q=vertices[b+1],r=vertices[c],s=vertices[c+1];
      const left=Math.max(0,Math.ceil(Math.min(x,p,r))),right=Math.min(n-1,Math.floor(Math.max(x,p,r)));
      const top=Math.max(0,Math.ceil(Math.min(y,q,s))),bottom=Math.min(n-1,Math.floor(Math.max(y,q,s)));
      if(left>right||top>bottom) continue;
      const u=p-x,v=q-y,w=r-x,f=s-y,det=u*f-v*w;
      if(Math.abs(det)<1e-9) continue;
      const h=vertices[a+2],dh=vertices[b+2]-h,eh=vertices[c+2]-h;
      for(let j=top;j<=bottom;j++) for(let i=left;i<=right;i++){
        const ab=((i-x)*f-(j-y)*w)/det,ac=(u*(j-y)-v*(i-x))/det;
        if(ab<0||ac<0||ab+ac>1) continue;
        const rise=h+ab*dh+ac*eh;
        draw(i+j*n,seat.y*rise/(seat.y+rise));
      }
    }
  }
}

function cover(view,seat,opening,yaw){
  const {get,root,vista,display}=view;
  const at=z=>(display(new Vector3(0,0,z))[1]-.5)*defaults.heightMm;
  const factor=52/(at(60)-at(8));
  const plate={first:8+(8-at(8))*factor,span:52*factor};
  const heights=new Float64Array(n*n),masks=new Uint8Array(n*n);
  const mark=(mesh,street,write)=>project(mesh,seat,plate,street,write);
  for(const key of ['Machiya and shoji','Japanese maple boughs',name]){
    const node=get(key);
    if(node)mark(node,vista,(i,h)=>{heights[i]=Math.max(heights[i],h);});
  }
  root.traverse(mesh=>{
    if(mesh.isMesh&&(mesh.parent.name==='Silk lantern'||mesh.name==='Braided hemp'))
      mark(mesh,null,(i,h)=>{if(mesh.parent.name==='Silk lantern'||h>heights[i]) masks[i]=1;});
  });
  const result=layers.map(()=>Array(9).fill(0));
  const points=[];
  let total=0,masked=0,error=0;
  for(let j=0;j<n;j++) for(let i=0;i<n;i++){
    const index=j*n+i,cell=Math.floor(j/samples)*3+Math.floor(i/samples);
    if(masks[index]){masked++;continue;}
    const h=heights[index];
    if(h<=0)continue;
    if(index%7===0){
      const x=-34+68*(i+.5)/n,z=plate.first+plate.span*(j+.5)/n;
      const point=new Vector3(x,0,z).lerp(seat,h/seat.y);
      points.push({point,x,z:8+52*(j+.5)/n});
    }
    total++;
    for(const [k,bound] of layers.entries()) if(h>bound) result[k][cell]++;
  }
  const rootMatrix=root.matrixWorld.clone(),fixed=vista.clone();
  for(const lean of [-8,8,0]){
    const eye=seat.clone();
    eye.x+=lean;
    view.frame(eye,yaw,opening,6.2,seat,6.2);
    assert.ok(root.matrixWorld.equals(rootMatrix)&&vista.equals(fixed));
    for(const sample of points){
      const [u,v]=display(sample.point);
      const x=(u-.5)*defaults.widthMm,z=(v-.5)*defaults.heightMm;
      error=Math.max(error,Math.abs(z-sample.z));
      if(lean<0)sample.left=x;
      else if(lean>0){
        const shift=x-sample.left;
        error=Math.max(error,Math.abs(-seat.y*shift/(16-shift)-sample.point.y),Math.abs(.5*(sample.left+x)-sample.x));
      }else error=Math.max(error,Math.abs(x-sample.x));
    }
  }
  const share=x=>Math.round(x*1000/(samples*samples))/10;
  return {samples:n*n,masked,total,leanChecks:points.length,error,byHeight:Object.fromEntries(result.map((cells,k)=>[layers[k],cells.map(share)]))};
}

test('rigid street relief across the mounted lower pane at both folds and turns',t=>{
  const view=street(t);
  const cases=[];
  for(const [opening,seat] of seats) for(const yaw of [0,28]){
    view.frame(seat,yaw,opening,6.2,seat,6.2);
    const data=cover(view,seat,opening,yaw);
    t.diagnostic(JSON.stringify({opening,yaw,...data}));
    cases.push(data);
  }
  for(const data of cases){
    const cells=data.byHeight[5];
    assert.ok(data.error<1e-8);
    assert.ok(cells.slice(3).every(fraction=>fraction>=25),'Raised surface is sparse across the street '+cells);
    for(let i=0;i<3;i++){
      assert.ok(cells.slice(i*3,i*3+3).some(fraction=>fraction>=25));
      assert.ok([0,3,6].some(j=>cells[i+j]>=25));
    }
  }
});

test('the six leaf landings retain the wet paving at the exact impact',t=>{
  const view=street(t);
  const ray=new Raycaster(new Vector3(),new Vector3(0,-1,0));
  for(const [i,[,,,x,,z,period,phase,fall]] of HERO_LEAVES.entries()){
    const leaf=sampleHeroLeaf(i,(1+fall-phase)*period+.01);
    assert.ok(leaf.ripple&&Math.hypot(leaf.x-x,leaf.z-z)<1e-6);
    ray.ray.origin.set(x,60,z);
    const hits=[];
    for(const node of [view.ground,view.garden].filter(Boolean)){
      new Mesh(node.geometry,node.material).raycast(ray,hits);
    }
    assert.ok(hits.length>0);
    assert.ok(Math.abs(Math.max(...hits.map(hit=>hit.point.y)))<=4*Number.EPSILON*ray.ray.origin.y);
    assert.ok(view.ground.material.vertexShader.includes('street(vec3(road.x,0.,road.y))'));
  }
});

function raw(mesh){
  assert.ok(mesh,'No foreground geometry above the flagstones');
  return new Mesh(mesh.geometry,mesh.material);
}

test('the stair, arched soffit and wet channel occupy distinct solid levels',t=>{
  const {garden,ground}=street(t);
  const stone=raw(garden),floor=raw(ground);
  const yaxis=new Vector3(0,-1,0);
  const sections=(x,z)=>new Raycaster(new Vector3(x,40,z),yaxis)
    .intersectObjects([stone,floor]).map(h=>+h.point.y.toFixed(3)+0);
  assert.deepEqual([8.7,10.2,11.75,13.45,15].map(z=>sections(-1.87,z)[0]),[1.5,3,4.5,6,7.25]);
  assert.deepEqual(sections(-1.87,18.5),[7.83,5.788,0]);
  assert.deepEqual(sections(6.15,18.5),[0]);
  for(const height of [.2,2.95,5.9]){
    const ray=new Raycaster(new Vector3(-9,height,19),new Vector3(1,0,0),0,16);
    assert.equal(ray.intersectObject(stone).length,0);
  }
  const blocked=new Raycaster(new Vector3(-9,7,19),new Vector3(1,0,0),0,16);
  assert.ok(blocked.intersectObject(stone).length>=2);
  assert.ok(garden.layers.isEnabled(reflections));
  assert.equal(garden.material.transparent,false);
  assert.equal(garden.material.depthWrite,true);
  assert.equal(garden.material.uniforms.vista,ground.material.uniforms.vista);
  assert.equal(new Raycaster(new Vector3(0,40,19),yaxis).intersectObject(garden).length,0);
});

function profiled(garden,vista){
  const stone=raw(garden);
  stone.geometry=stone.geometry.clone();
  const pos=stone.geometry.attributes.position,v=new Vector3();
  for(let i=0;i<pos.count;i++){
    streetPoint(v.fromBufferAttribute(pos,i),vista);
    pos.setXYZ(i,v.x,v.y,v.z);
  }
  stone.geometry.computeBoundingSphere();
  return stone;
}

test('seated rays reach every leaf at splash time, including the landing past the left bank',t=>{
  const view=street(t);
  const ray=new Raycaster(),direction=new Vector3();
  let count=0;
  for(const [opening,seat] of seats) for(const yaw of [0,28]){
    view.frame(seat,yaw,opening,6.2,seat,6.2);
    const mesh=profiled(view.garden,view.vista);
    for(const lean of [-8,0,8]){
      const eye=view.root.worldToLocal(seat.clone().setX(seat.x+lean));
      for(const [i,[,,,,,,period,phase,fall]] of HERO_LEAVES.entries()){
        const leaf=sampleHeroLeaf(i,(1+fall-phase)*period+.001);
        const point=streetPoint(new Vector3(leaf.x,leaf.y,leaf.z),view.vista);
        ray.set(eye,direction.subVectors(point,eye).normalize());
        ray.far=point.distanceTo(eye);
        const first=ray.intersectObject(mesh)[0];
        assert.ok(!first,JSON.stringify({i,opening,yaw,lean,blocked:first?.point.toArray()}));
        count++;
      }
    }
    mesh.geometry.dispose();
  }
  assert.equal(count,72);
});

function inside(points,ring){
  let margin=Infinity;
  for(const [i,a] of ring.entries()){
    const b=ring[(i+1)%ring.length],dx=b.x-a.x,dz=b.z-a.z;
    for(const p of points)margin=Math.min(margin,(dx*(p.z-a.z)-dz*(p.x-a.x))/Math.hypot(dx,dz));
  }
  return margin;
}

test('both lacquer collars enclose the last silk ring and the paper spans the opening on every facet',t=>{
  for(const style of ['cinematic','holographic','mechanical','sculpted']){
    const make=signFactory({style,phase:{time:{value:0}},pick(){},label:()=>new Mesh(new PlaneGeometry(),new MeshBasicMaterial())});
    const sign=make({label:'Paper',text:'11'},0);
    const {position,part}=sign.children[0].geometry.attributes;
    for(const side of [-1,1]){
      const ring=(kind,height)=>{
        const result=[];
        for(let i=0;i<position.count;i++){
          if(part.getX(i)===kind&&Math.abs(side*position.getY(i)-height)<.0001)result.push(new Vector3().fromBufferAttribute(position,i));
        }
        assert.ok(result.length>=12);
        return result;
      };
      const shoulder=ring(0,10*Math.sin(6*Math.PI/16)),end=ring(0,10*Math.sin(7*Math.PI/16));
      const throat=ring(1,9.56);
      const seal=shoulder.map((p,i)=>p.clone().lerp(end[i],(throat[0].y-p.y)/(end[i].y-p.y)));
      const lower=inside(throat,seal);
      const upper=Math.min(...[9.73,10.02].map(height=>inside(end,ring(1,height))));
      assert.ok(lower>0&&upper>0);
      const tip=end.map(p=>new Vector3(p.x*9.94*Math.sqrt(.34)/end[0].x,side*10,p.z*9.94*Math.sqrt(.34)/end[0].x));
      assert.ok(inside(tip,ring(1,10.02))>0);
      t.diagnostic(JSON.stringify({style,side,lower,upper}));
    }
    for(const child of sign.children){child.geometry.dispose();child.material.dispose();}
  }
});

function fromAtlas(map,x,z){
  const {data}=map.image;
  const read=i=>data[i*2]+256*data[i*2+1];
  const u=Math.floor((x+44)/2),v=Math.floor((z+26)/2);
  if(u<0||v<0||u>=44||v>=36)return 0;
  const cell=2*(44*v+u),start=2*read(cell),length=read(cell+1);
  const down=new Raycaster(new Vector3(x,60,z),new Vector3(0,-1,0));
  let top=0;
  for(let j=start;j<start+length;j++){
    const offset=read(j)*2;
    const vertex=i=>new Vector3((read(offset+i*2)-32768)/512,read(offset+6+i)/2048,(read(offset+i*2+1)-32768)/512);
    const hit=down.ray.intersectTriangle(vertex(0),vertex(1),vertex(2),false,new Vector3());
    if(hit) top=Math.max(top,hit.y);
  }
  return top;
}

test('slanted roofs, parapets, bare stone and open water receive rain at the mesh intersection',t=>{
  const {garden,get,ground}=street(t);
  const rain=get('Rain across Gion'),leaves=get('Fallen and drifting momiji');
  const roofs=rain.material.uniforms.roofs;
  assert.ok(roofs?.value,'Rain still lands at a fixed y=0 through elevated surfaces');
  assert.equal(leaves.material.uniforms.roofs,roofs);
  assert.match(rain.material.vertexShader,/head=vec3\(target.x,level,target.y\)\+slant\*h/);
  assert.match(rain.material.vertexShader,/target.x,level\+\.03/);
  assert.match(leaves.material.vertexShader,/o.y\+=plane.x/);
  const mesh=raw(garden);
  mesh.geometry=mesh.geometry.clone();
  const {index,attributes:{finish}}=mesh.geometry;
  mesh.geometry.setIndex([...index.array].filter(i=>![6,7].includes(finish.getX(i))));
  const ray=new Raycaster(new Vector3(),new Vector3(0,-1,0));
  let raised=0,base=0,maxError=0;
  function compare(x,z){
    ray.ray.origin.set(x,60,z);
    const actual=ray.intersectObject(mesh)[0]?.point.y??0;
    const encoded=fromAtlas(roofs.value,x,z);
    if(actual>.01) raised++;else base++;
    const error=Math.abs(actual-encoded);
    maxError=Math.max(error,maxError);
    assert.ok(error<.003,JSON.stringify({x,z,actual,encoded}));
  }
  for(const [x,z] of [[-7.51,19],[-7.49,19],[5.49,19],[5.51,19],[12.03,5.58],[13.5,10.25],[-31.87,-12.8],[14,24],[32,20],[-18,34]]) compare(x,z);
  const matrix=new Matrix4();
  for(let i=0;i<rain.count;i++){
    rain.getMatrixAt(i,matrix);
    compare((matrix.elements[12]+.452)/.46,(matrix.elements[14]+.625)/.46);
  }
  for(let i=0;i<leaves.count;i++){
    leaves.getMatrixAt(i,matrix);
    if(matrix.elements[13]<1) compare(matrix.elements[12],matrix.elements[14]);
  }
  assert.ok(raised>400&&base>1700);
  const field=ground.material.uniforms.court;
  assert.equal(garden.material.uniforms.court,field);
  const {data,width,height}=field.value.image;
  const sample=(x,z,channel)=>data[(Math.floor((z+26)*2)*width+Math.floor((x+44)*2))*4+channel];
  assert.ok(sample(1,19,0)>0);
  assert.equal(sample(10,19,0),0);
  assert.ok(sample(1,16,1)>0);
  assert.ok(sample(5.75,15,2)>sample(8.5,15,2));
  assert.ok(sample(-2.4,33,3)>sample(-18,36,3));
  for(let j=0;j<width*height;j++){
    const x=j%width,y=Math.floor(j/width);
    if(x===0||x===width-1||y===0||y===height-1) for(let c=0;c<4;c++)assert.equal(data[j*4+c],0,'clamped spill crosses the court at '+[x,y,c]);
  }
  t.diagnostic(JSON.stringify({raised,base,maxError}));
  mesh.geometry.dispose();
});

function mounted(opening,seat,stripMm=6.2){
  return {...defaults,mode:'duo',auto:true,tabletop:true,angle:opening,stripMm,seat,bendRadius:3.1*360/((180-opening)*Math.PI)};
}

test('both standards land on the road and clear every garden triangle throughout a turn',t=>{
  const {get,garden,stage,root,scene,vista}=street(t);
  const stand=get('Braided hemp'),wire=new Matrix4();
  const {attributes:{position,finish},index:{array:indices}}=raw(garden).geometry;
  const points=Array.from({length:position.count},()=>new Vector3());
  const foot=new Vector3(),axis=new Vector3(),near=new Vector3(),origin=new Vector3();
  const tri=new Triangle(),transform=new Matrix4();
  let minimum=Infinity,footError=0,poses=0;
  for(const [opening,seat] of seats)for(const strip of [0,6.2])for(const inspect of [false,true]){
    const config=mounted(opening,seat,strip);
    for(let turn=0;turn<360;turn+=2){
      stage.frame(config,seat,1,6.2,true,500,{angle:turn*Math.PI/180,inspect});
      scene.updateMatrixWorld(true);
      transform.copy(stand.matrixWorld).invert().multiply(root.matrixWorld);
      for(const j of [stand.count-14,stand.count-7]){
        stand.getMatrixAt(j,wire);
        foot.set(0,-.5,0).applyMatrix4(wire);
        axis.set(0,.5,0).applyMatrix4(wire).sub(foot).normalize();
        footError=Math.max(footError,Math.abs(foot.y),Math.abs(Math.abs(foot.x)-42));
        for(let i=0;i<points.length;i++){
          const v=points[i];
          streetPoint(v.fromBufferAttribute(position,i),vista).applyMatrix4(transform).sub(foot);
          v.addScaledVector(axis,-v.dot(axis));
        }
        for(let i=0;i<indices.length;i+=3){
          const a=indices[i],b=indices[i+1],c=indices[i+2];
          tri.set(points[a],points[b],points[c]);
          if(Math.min(tri.a.x,tri.b.x,tri.c.x)>4||Math.max(tri.a.x,tri.b.x,tri.c.x)<-4)continue;
          tri.closestPointToPoint(origin,near);
          const y=Math.min(position.getY(a),position.getY(b),position.getY(c));
          const wind=[6,7].includes(finish.getX(a))?.8:0;
          minimum=Math.min(minimum,near.length()-(y<2?1.215:.7)-wind);
        }
      }
      poses++;
    }
  }
  assert.ok(footError<1e-4,String(footError));
  assert.ok(minimum>0,String(minimum));
  t.diagnostic(JSON.stringify({poses,minimum,footError}));
});

test('umbrellas and pedestrians pass between the banks and beneath the cloth over complete circuits',t=>{
  const view=street(t);
  const {attributes:{position,finish},index:{array:indices}}=raw(view.garden).geometry;
  const spans=[];
  for(let j=0;j<indices.length;j+=3){
    const box=new Box3();
    for(let i=j;i<j+3;i++)box.expandByPoint(new Vector3().fromBufferAttribute(position,indices[i]));
    const kind=finish.getX(indices[j]);
    if(kind===6)box.expandByVector(new Vector3(.085,.09,.59));
    if(kind===7)box.expandByVector(new Vector3(.38,.066,.17));
    spans.push(box);
  }
  const [opening,seat]=seats[0], path=new Vector4(),gait=new Vector4();
  view.frame(seat,28,opening,6.2,seat,6.2);
  const {trail,gait:steps,feet,poise}=view.get('Evening promenade').material.uniforms, crowd=walkers(false), alone=crowd.mesh.material.uniforms;
  crowd.pose(6.2);
  for(const [i,plan] of lanes[0].entries()){
    stepRoute(plan,false,6.2,path,gait);
    assert.ok(path.equals(trail.value[i])&&gait.equals(steps.value[i]));
  }
  for(const [shown,own] of [[trail,alone.trail],[steps,alone.gait],[feet,alone.feet],[poise,alone.poise]]) assert.deepEqual(shown.value,own.value);
  const rate=30,widest=.63;
  for(const [i,plan] of lanes[0].entries()){
    const {cover,crown,vertices}=crowd.people[i],scale=plan[4];
    const spread=v=>Math.hypot(v.position[0]-crown.position[0],v.position[2]-crown.position[2]);
    const brim=Math.max(...cover.map(spread)),rim=cover.filter(v=>spread(v)>.9*brim);
    const carried=vertices.filter(v=>v.region===crown.region),finial=carried.reduce((a,b)=>b.position[1]>a.position[1]?b:a);
    const body=vertices.filter(v=>v.kind!==kinds.ground&&!cover.includes(v)&&v.position[1]<1.8);
    const count=Math.ceil(rate*2*(2*plan[3]+Math.PI*plan[2])/plan[5]);
    let minimum=Infinity,reach=0;
    for(let j=0;j<count;j++){
      crowd.pose(j/rate);
      const {path:[ox,oz]}=crowd.route(i),[x,,z]=crowd.world(crown),edge=rim.map(crowd.world);
      const radius=Math.max(...edge.map(p=>Math.hypot(p[0]-x,p[2]-z))),bottom=Math.min(...edge.map(p=>p[1])),top=crowd.world(finial)[1];
      if(j%30===0) reach=Math.max(reach,...body.map(v=>{ const p=crowd.world(v); return Math.hypot(p[0]-ox,p[2]-oz)/scale; }));
      for(const {min,max} of spans){
        const dx=Math.max(min.x-x,x-max.x,0),dz=Math.max(min.z-z,z-max.z,0);
        const shade=Math.max(Math.sqrt(dx*dx+dz*dz)-radius,min.y-top,bottom-max.y);
        const bx=Math.max(min.x-ox,ox-max.x,0),bz=Math.max(min.z-oz,oz-max.z,0);
        const figure=Math.max(Math.sqrt(bx*bx+bz*bz)-scale*widest,min.y-1.8*scale);
        minimum=Math.min(minimum,shade,figure);
      }
    }
    t.diagnostic(JSON.stringify({walker:i,count,minimum,reach}));
    assert.ok(reach<widest,String(reach));
    assert.ok(minimum>0,String(minimum));
  }
});

test('light and wind share the street clock and freeze with reduced motion',t=>{
  const {get,garden,ground,frame}=street(t);
  const crowd=get('Evening promenade'),rain=get('Rain across Gion');
  const lamps=ground.material.uniforms;
  assert.ok(garden,'No noren or garden leaves in the rain');
  for(const mesh of [garden,crowd,rain,get('Fallen and drifting momiji')]){
    const uniforms=mesh.material.uniforms;
    assert.equal(uniforms.clock,lamps.clock);
    assert.equal(uniforms.lights.value,lamps.lights.value);
    assert.equal(uniforms.court,lamps.court);
  }
  const vertex=garden.material.vertexShader;
  assert.ok(vertex.includes('sin(.86*clock+.06*p.x+.08*p.z)'));
  assert.ok(vertex.includes('float drop=finish.z*q.y'));
  assert.ok(crowd.material.vertexShader.includes('lamplit=streetLight(p,n)'));
  assert.ok(crowd.material.fragmentShader.includes('color=base*fill*hollow*lamplit'));
  const [opening,seat]=seats[0];
  const pose=(time,effects)=>{
    frame(seat,0,opening,6.2,seat,time,effects);
    return [lamps.clock.value,...lamps.lights.value.flatMap(l=>l.toArray()),...crowd.material.uniforms.trail.value.flatMap(v=>v.toArray())];
  };
  const rest=pose(0,true),breeze=pose(6.2,true);
  assert.notDeepEqual(rest,breeze);
  assert.deepEqual(pose(6.2,true),breeze);
  assert.deepEqual(pose(6.2,false),rest);
  assert.deepEqual(pose(19,false),rest);
  assert.equal(garden.geometry.attributes.position.version,0);
});

test('flat and folded chart ink stays in frame and both lines tap the supplied item during entry, turn and spread',t=>{
  const {stage,scene,chart,display,size,selected}=street(t);
  const lamps=[],v=new Vector3();
  scene.traverse(n=>{if(n.name==='Silk lantern')lamps.push(n);});
  assert.equal(lamps.length,5);
  let picked=0,corners=0;
  for(const [opening,eye] of [...seats,[180,new Vector3(0,260,350)]]){
    const flat=opening===180;
    const config=flat?{...defaults,mode:'flat'}:mounted(opening,eye);
    for(const yaw of [0,28])for(const [progress,spread,inspect] of [[.23,0,false],[.46,0,false],[.72,0,false],[1,0,false],[1,1,false],[1,0,true]]){
      stage.frame(config,eye,progress,6.2,true,500,{angle:yaw*Math.PI/180,inspect,spread});
      scene.updateMatrixWorld(true);
      for(const [j,lamp] of lamps.entries()){
        const labels=lamp.children.slice(1);
        assert.deepEqual(labels.map(m=>m.userData.text),[chart.items[j].label,chart.items[j].text]);
        if(flat&&inspect&&j!==selected) continue;
        for(const line of labels){
          const center=display(line.getWorldPosition(v));
          if(inspect)assert.equal(stage.point(...center),null);
          else{
            assert.equal(stage.point(...center)?.item.id,chart.items[j].id);
            picked++;
          }
          const vertices=line.geometry.attributes.position;
          for(let k=0;k<vertices.count;k++){
            const [u,w]=display(line.localToWorld(v.fromBufferAttribute(vertices,k)));
            assert.ok(u>0&&u<1&&w*size.height>size.top&&w*size.height<size.bottom);
            corners++;
          }
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({picked,corners}));
});

test('in inspection, the eaves clear the ink plane as the display turns past either shop',t=>{
  let labels=0;
  const tri=new Triangle(),map=new Matrix4(),box=new Box3();
  for(const [count,focus] of [[1,0],[2,1],[3,0],[4,2],[5,4]]){
    const {get,garden,stage,scene,vista}=street(t,'cinematic',count,focus);
    const {attributes:{position},index:{array:indices}}=raw(garden).geometry;
    const points=Array.from({length:position.count},()=>new Vector3());
    const lacquer=get('Braided hemp').parent;
    const text=[];
    lacquer.traverse(node=>{if(node.userData.text)text.push(node);});
    assert.equal(text.length,count*2);
    const v=new Vector3(),normal=new Vector3(),origin=new Vector3();
    for(const [opening,seat] of seats){
      const config=mounted(opening,seat);
      for(let degrees=0;degrees<360;degrees+=10){
        stage.frame(config,seat,1,6.2,true,500,{angle:degrees*Math.PI/180,inspect:true});
        scene.updateMatrixWorld(true);
        let highest=-Infinity;
        for(let i=0;i<points.length;i++){
          const p=streetPoint(points[i].fromBufferAttribute(position,i),vista);
          highest=Math.max(highest,p.y);
        }
        for(const label of text){
          labels++;
          map.copy(garden.matrixWorld).invert().multiply(label.matrixWorld);
          box.setFromBufferAttribute(label.geometry.attributes.position);
          let lowest=Infinity;
          for(let i=0;i<label.geometry.attributes.position.count;i++){
            v.fromBufferAttribute(label.geometry.attributes.position,i).applyMatrix4(map);
            lowest=Math.min(lowest,v.y);
          }
          if(lowest>highest) continue;
          origin.setFromMatrixPosition(map);
          normal.set(0,0,1).transformDirection(map);
          map.invert();
          for(let i=0;i<indices.length;i+=3){
            const a=points[indices[i]],b=points[indices[i+1]],c=points[indices[i+2]];
            if(Math.max(a.y,b.y,c.y)<lowest)continue;
            const at=normal.dot(origin),x=normal.dot(a),y=normal.dot(b),z=normal.dot(c);
            if(Math.min(x,y,z)>at||Math.max(x,y,z)<at)continue;
            tri.set(a,b,c);
            for(const point of [tri.a,tri.b,tri.c])point.applyMatrix4(map);
            assert.ok(!box.intersectsTriangle(tri),JSON.stringify({opening,count,focus,degrees,text:label.userData.text}));
          }
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({inspectedLabels:labels}));
});

test('the full spinning maple blades clear the new stone and planting over every gust phase',t=>{
  const view=street(t);
  const {index,attributes:{position,finish}}=raw(view.garden).geometry;
  const leaves=view.get('Fallen and drifting momiji').geometry.attributes.position;
  const v=new Vector3(),near=new Vector3(),point=new Vector3();
  let radius=0;
  for(let i=0;i<leaves.count;i++)radius=Math.max(radius,v.fromBufferAttribute(leaves,i).length());
  const surfaces=[];
  for(let i=0;i<index.count;i+=3){
    const a=index.getX(i),b=index.getX(i+1),c=index.getX(i+2);
    const triangle=new Triangle().setFromAttributeAndIndices(position,a,b,c);
    const kind=finish.getX(a);
    const sway=kind===6?.61:kind===7?.43:0;
    surfaces.push({triangle,sway});
  }
  const gaps=[];
  for(const [x,y,z,end,h,land,,,,spin,scale] of HERO_LEAVES){
    const center=s=>new Vector3(x+(end-x)*s**.72,h+(y-h)*(1-s)**1.55,z+(land-z)*s**1.85);
    let gap=Infinity;
    const slices=320;
    for(let j=0;j<slices;j++){
      const a=center(j/slices),b=center((j+1)/slices);
      point.lerpVectors(a,b,.5);
      const flutter=(1-j/slices)**2*Math.hypot(1.8*spin,.6,1.25);
      const reach=radius*scale+flutter+.5*a.distanceTo(b);
      for(const {triangle,sway} of surfaces){
        triangle.closestPointToPoint(point,near);
        gap=Math.min(gap,point.distanceTo(near)-reach-sway);
      }
    }
    gaps.push(gap);
  }
  t.diagnostic(JSON.stringify({bladeClearance:gaps}));
  assert.ok(gaps.every(distance=>distance>0),JSON.stringify(gaps));
});

test('five independently wrapped captions and amounts retain the complete text below the scene budgets',t=>{
  const chart=exhibit('deck');
  const captions=['Balance','Estimated cost','Time until reset','Account status','Total tokens'];
  const values=['13.2%','$12,745.95 USD','41 h 59 min','Unavailable','2,508,900,010 tokens'];
  for(const [i,item] of chart.items.entries())Object.assign(item,{label:captions[i],text:values[i]});
  const {scene}=foldedWorld(t,chart,2);
  const root=scene.getObjectByName('Rain polished flagstones').parent;
  let draws=0,triangles=0,words='';
  root.traverse(node=>{
    if(!node.isMesh)return;
    draws++;
    triangles+=node.geometry.index.count/3*(node.geometry.instanceCount??node.count??1);
    if(node.userData.text) words+=node.userData.text;
  });
  assert.equal(words.replaceAll(/\s/gu,''),chart.items.map(item=>item.label+item.text).join('').replaceAll(' ',''));
  t.diagnostic(JSON.stringify({wrappedDraws:draws,wrappedTriangles:triangles}));
  assert.ok(draws<40&&triangles<121500,JSON.stringify({draws,triangles}));
});

test('the street stays behind both lines of ink on direct flat and folded rays before any depth transfer',t=>{
  const {garden,ground,root,stage,scene,vista}=street(t);
  const mesh=raw(garden);
  mesh.geometry=mesh.geometry.clone();
  const source=garden.geometry.attributes.position,projected=mesh.geometry.attributes.position;
  const eye=new Vector3(),p=new Vector3(),ray=new Raycaster(),direction=new Vector3();
  const labels=[];
  scene.traverse(node=>{if(node.userData.text)labels.push(node);});
  assert.equal(labels.length,10);
  const turns=[28,...Array.from({length:36},(_,i)=>i*10)];
  for(const [opening,seat] of [...seats,[180,new Vector3(0,260,350)]]){
    const config=opening===180?{...defaults,mode:'flat'}:mounted(opening,seat);
    let rays=0,hits=0,minimum=Infinity;
    for(const [inspect,spread] of [[false,0],[false,1],[true,0]])for(const yaw of turns){
      stage.frame(config,seat,1,6.2,true,500,{angle:yaw*Math.PI/180,inspect,spread});
      scene.updateMatrixWorld(true);
      eye.copy(ground.material.uniforms.viewer.value).applyMatrix4(root.matrixWorld);
      for(let i=0;i<source.count;i++){
        streetPoint(p.fromBufferAttribute(source,i),vista).applyMatrix4(garden.matrixWorld);
        projected.setXYZ(i,p.x,p.y,p.z);
      }
      mesh.geometry.computeBoundingSphere();
      for(const label of labels){
        const points=label.geometry.attributes.position;
        for(let i=-1;i<points.count;i++){
          if(i===-1)p.set(0,0,0);
          else p.fromBufferAttribute(points,i);
          p.applyMatrix4(label.matrixWorld);
          rays++;
          ray.set(eye,direction.subVectors(p,eye).normalize());
          const hit=ray.intersectObject(mesh)[0];
          if(!hit)continue;
          hits++;
          minimum=Math.min(minimum,hit.distance-p.distanceTo(eye));
        }
      }
    }
    t.diagnostic(JSON.stringify({view:opening,rays,hits,minimum}));
    assert.ok(hits>0&&minimum>0);
  }
  mesh.geometry.dispose();
});
