import assert from 'node:assert/strict';
import test from 'node:test';
import { MathUtils, Triangle, Vector2, Vector3, Vector4 } from 'three';
import { defaults } from '../hologram/projection.js';
import * as site from '../hologram/worlds/kyoto-site.js';
import { HERO_LEAVES, sampleHeroLeaf } from '../hologram/worlds/kyoto-maples.js';
import { mirrorCamera, reflections } from '../hologram/worlds/mirror.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const seat=new Vector3(0,247,182);
const opening=126.02;
const turns=[0,-15,15,-35,35,90,180,270];
const angle=MathUtils.degToRad(opening-90);
const normal=new Vector3(0,Math.sin(angle),Math.cos(angle));
const upright=new Vector3(0,normal.z,-normal.y);
const bend=MathUtils.degToRad(180-opening)/2;
const extension=3.1*(Math.tan(bend)/bend-1);
const eyes=[[0,0,0],[-45,0,0],[45,0,0],[0,40,0],[0,-40,0],[0,0,32],[0,0,-32],[-45,40,-32],[45,-40,32],[0,0,0]];
const up=new Vector3(0,1,0);
const fmt=n=>+n.toFixed(6);

function streetMap(mesh){
  const {vertexShader,uniforms:{vista}}=mesh.material;
  const body=vertexShader.match(/vec4 street\(vec3 p\)\{([^}]+)\}/)[1];
  const height=body.match(/p.y\*=vista.z>0. \? ([\d.]+) : 1.;/);
  if(height){
    assert.ok(body.includes('p.xz+=vista.xy*(vista.w*distanceBack);'));
    assert.ok(body.includes('return vec4(p,1.+vista.z*distanceBack);'));
    assert.ok(body.includes('float distanceBack=dot(p.xz,vista.xy);'));
  }else{
    assert.ok(body.includes('vista.z*max(0.,dot(p.xz,vista.xy)-vista.w)'));
    assert.ok(body.includes('p.xz+=vista.xy*(vista.w*recession);'));
  }
  return p=>{
    const {x,y,z,w}=vista.value;
    const d=x*p.x+y*p.z;
    const q=height ? d : z*Math.max(0,d-w);
    const h=height&&z>0 ? Number(height[1]) : 1;
    return new Vector4(p.x+x*w*q,p.y*h,p.z+y*w*q,1+(height?z*d:q)).applyMatrix4(mesh.matrixWorld);
  };
}

function shopLines(mesh){
  const {position,surface}=mesh.geometry.attributes;
  const lines=[];
  for(const side of [-1,1]) for(let index=0;index<7;index++){
    const x=side*site.shopRows[+(side>0)][index],z=site.shopDepth(side,index);
    const ridge=new Map(),wall=[];
    for(let i=0;i<position.count;i++){
      const dx=position.getX(i)-x,dz=position.getZ(i)-z;
      if(surface.getX(i)===1&&position.getY(i)>20&&Math.abs(dx-side*8)<.001&&Math.abs(dz)<13.21)
        ridge.set(Math.round(dz*10),new Vector3().fromBufferAttribute(position,i));
      if(surface.getX(i)===0&&Math.abs(dx)<.001&&Math.abs(Math.abs(dz)-12)<.001)
        wall.push(new Vector3().fromBufferAttribute(position,i));
    }
    assert.equal(wall.length,4);
    assert.equal(ridge.size,7,JSON.stringify([x,z,...ridge.values()]));
    const roof=[...ridge.values()].sort((a,b)=>a.z-b.z);
    assert.ok(roof.every(p=>p.y===roof[0].y));
    lines.push(['roof',roof]);
    for(const [name,i,j] of [['base',0,1],['wall',2,3],['vertical',1,2]]){
      const samples=Array.from({length:9},(_,k)=>wall[i].clone().lerp(wall[j],k/8));
      lines.push([name,samples]);
    }
  }
  return lines;
}

function point(p){
  assert.ok(p.w>0);
  return new Vector3(p.x,p.y,p.z).divideScalar(p.w);
}

function interpolatePaving(mesh,map){
  const {geometry,material}=mesh;
  const {position}=geometry.attributes;
  const {x,y,w}=material.uniforms.vista.value;
  const split=material.vertexShader.includes('road=mat2');
  const lanes=Array.from({length:position.count},(_,i)=>{
    const p=new Vector3().fromBufferAttribute(position,i).setY(0);
    if(!split) return p;
    if(i===2||i===3) p.z=-w;
    return new Vector3(-y*p.x-x*p.z,0,x*p.x-y*p.z);
  });
  const projected=lanes.map(map),index=geometry.index.array;
  const weights=new Vector3();
  return p=>{
    for(let i=0;i<index.length;i+=3){
      const a=index[i],b=index[i+1],c=index[i+2];
      Triangle.getBarycoord(p,lanes[a],lanes[b],lanes[c],weights);
      if(Math.min(weights.x,weights.y,weights.z)<-1e-9) continue;
      return point(projected[a].clone().multiplyScalar(weights.x)
        .addScaledVector(projected[b],weights.y).addScaledVector(projected[c],weights.z));
    }
    assert.fail('Paving stops short of '+p.toArray());
  };
}

test('Kyoto street lines, stone contacts and mirror images agree with rigid rays on both panels',t=>{
  const {stage,frame,display,scene}=foldedWorld(t,exhibit('deck'),2);
  const house=scene.getObjectByName('Machiya and shoji'),root=house.parent;
  const ground=scene.getObjectByName('Rain polished flagstones');
  const tower=scene.getObjectByName('Five storeys of Yasaka');
  const terrace=scene.getObjectByName('Higashiyama terraces');
  const mirror=ground.material.uniforms,reflect=mirrorCamera();
  const temple=scene.getObjectByName('Hillside temple'),grove=streetMap(temple);
  const ridge=scene.getObjectByName('Mist over Higashiyama');
  assert.equal(ridge.material.uniforms.horizon,mirror.horizon);
  const leaves=scene.getObjectByName('Fallen and drifting momiji');
  const leafMap=streetMap(leaves);
  assert.ok(leaves.layers.isEnabled(reflections));
  assert.ok(ground.material.vertexShader.includes('projected=projector*p;'));
  const chain=new Vector3(...site.rainChain(-1,1));
  const lines=shopLines(house);
  const project=streetMap(house),paving=streetMap(ground),pagoda=streetMap(tower);
  const vista=mirror.vista.value;
  const {position,finish,lotCenter}=terrace.geometry.attributes;
  const beams=[],indices=terrace.geometry.index.array;
  for(let j=0;j<indices.length;j+=3){
    const i=indices[j],k=indices[j+1];
    if(finish.getX(i)!==0) continue;
    const a=new Vector3().fromBufferAttribute(position,i),b=new Vector3().fromBufferAttribute(position,k);
    if(a.y>6&&a.y===b.y&&a.distanceTo(b)>6) beams.push([i,a,b]);
  }
  assert.ok(beams.length>50);
  const terraceMap=streetMap(terrace);
  const errors={},counts={},panels=new Set(),depths=[42,53,80,120,165,210];
  function keep(name,value){
    assert.ok(Number.isFinite(value),name);
    errors[name]=Math.max(errors[name]??0,value);
    counts[name]=(counts[name]??0)+1;
  }
  function plate(p){
    try{
      const [u,v]=display(p);
      return new Vector2((u-.5)*defaults.widthMm,(.5-v)*defaults.heightMm);
    }catch(error){
      if(!error.message.startsWith('Outside both panels')) throw error;
      return new Vector2(Infinity,Infinity);
    }
  }
  function visible(p){
    return Math.abs(p.x)<defaults.widthMm/2&&Math.abs(p.y)>3.11&&Math.abs(p.y)<defaults.heightMm/2;
  }
  function checkLine(name,points){
    if(!points.every(visible)||!points.every(p=>p.y*points[0].y>0)) return;
    const a=points[0],b=points.at(-1),span=b.clone().sub(a);
    if(span.length()<.1) return;
    panels.add(Math.sign(a.y));
    for(const p of points.slice(1,-1)) keep(name,Math.abs(span.cross(p.clone().sub(a)))/span.length());
  }
  let home,first,reference;
  for(const turn of turns){
    const axis=p=>p.applyAxisAngle(up,-MathUtils.degToRad(turn));
    const stones=[-20,20].map(x=>[38,45,50,53,56,65,80,100,125,165].map(d=>axis(new Vector3(x,0,-d))));
    const floor=[-31,-22,-15,-9,-5,0,6,12,16].map(d=>axis(new Vector3(-22,0,-d)));
    const records=[];
    for(const [dx,dy,dz] of eyes){
      const eye=seat.clone().add(new Vector3(dx,dy,dz));
      frame(eye,turn,opening,0,seat,6.2);
      assert.equal(mirror.clock.value,6.2);
      const camera=reflect({root,mirror},eye,null);
      const surface=interpolatePaving(ground,paving);
      const profile=mirror.horizon?.value??vista;
      const direction=axis(new Vector3(0,0,-1));
      function roadAt(position){
        const depth=position.dot(direction);
        const d=mirror.horizon ? depth/(1+vista.w-depth*vista.z) : depth;
        const authored=mirror.horizon ? position.clone().multiplyScalar(1+vista.z*d).addScaledVector(direction,-vista.w*d) : position.clone();
        return surface(authored);
      }
      for(const x of [-.5,.5]) for(const z of [3.2,defaults.heightMm/2]){
        const corner=new Vector3(x*defaults.widthMm,0,z+extension);
        keep('coverage',roadAt(ground.worldToLocal(corner.clone())).distanceTo(corner));
      }
      for(const range of [440,650,860]){
        const q=(range-profile.w)*profile.z;
        const mapped=direction.clone().multiplyScalar((range+q*profile.w)/(1+q));
        const sample=mirror.horizon ? roadAt(mapped) : surface(direction.clone().multiplyScalar(range));
        const local=ground.worldToLocal(sample);
        const r=profile.z*Math.max(0,local.dot(direction)-profile.w);
        keep('reach',Math.abs(local.addScaledVector(direction,-profile.w*r).length()/(1-r)-range));
      }
      const bell=temple.geometry.boundingBox.getCenter(new Vector3());
      if(!temple.visible) bell.multiplyScalar(-32/(vista.x*bell.x*temple.scale.x+vista.y*bell.z));
      const shrine=plate(point(grove(bell)));
      if(visible(shrine)) keep('bell',Math.abs(stage.soundPan[0]-shrine.x*2/defaults.widthMm));
      const lip=plate(point(project(chain)));
      if(visible(lip)) keep('chain',Math.abs(stage.soundPan[1]-lip.x*2/defaults.widthMm));
      for(let i=0;i<HERO_LEAVES.length;i++){
        const leaf=sampleHeroLeaf(i,6.2);
        if(!leaf.ripple) continue;
        const center=new Vector3(leaf.x,0,leaf.z);
        keep('ripple',surface(center).distanceTo(point(leafMap(center))));
      }
      assert.ok(house.layers.isEnabled(reflections));
      const origin=new Vector3().setFromMatrixPosition(root.matrixWorld);
      const row=[];
      for(const d of depths){
        const authored=axis(new Vector3(12,8,-d));
        const world=point(project(authored));
        const screen=plate(world);
        assert.ok(visible(screen)&&screen.y>0);
        if(site.streetPoint) keep('sound',world.distanceTo(house.localToWorld(site.streetPoint(authored.clone(),vista))));
        const ray=eye.clone().lerp(world,normal.dot(eye)/(normal.dot(eye)-normal.dot(world)));
        keep('upper',screen.distanceTo(new Vector2(ray.x,upright.dot(ray)-extension)));
        row.push({world,screen});
      }
      if(records.length===0) first=row;
      for(let i=0;i<depths.length;i++) keep('drift',first[i].world.distanceTo(row[i].world));
      records.push(row);
      if(!dx&&!dy&&!dz){
        if(!reference) reference=row;
        for(let i=0;i<depths.length;i++) keep('yaw',row[i].screen.distanceTo(reference[i].screen));
      }
      if(!turn&&!dx&&!dy&&!dz){
        const box=tower.geometry.boundingBox;
        const tip=box.getCenter(new Vector3()).setY(box.max.y);
        home=plate(point(pagoda(tip))).toArray().map(fmt);
      }
      for(const p of [floor,...stones]) checkLine(p===floor?'floor':'paving',p.map(q=>plate(surface(q))));
      for(const p of floor){
        const q=surface(p);
        keep('lower',plate(q).distanceTo(new Vector2(q.x,extension-q.z)));
      }
      for(const [name,source] of lines){
        const vertices=source.map(project);
        if(vertices.some(p=>p.w<=0)) continue;
        const world=vertices.map(point);
        const images=world.map(p=>p.clone().setY(2*origin.y-p.y));
        const inside=images.every(p=>{
          const q=p.clone().setY(2*origin.y-p.y).project(camera);
          return Math.max(Math.abs(q.x),Math.abs(q.y),Math.abs(q.z))<1;
        });
        const direct=world.map(p=>plate(p));
        checkLine(name,direct);
        if(name==='base'&&direct.every(visible)&&direct.every(p=>p.y*direct[0].y>0)){
          for(let i=1;i<vertices.length-1;i++){
            const edge=point(vertices[0].clone().lerp(vertices.at(-1),i/(vertices.length-1)));
            keep('join',plate(edge).distanceTo(plate(surface(source[i]))));
          }
        }
        if(name==='base'||!inside) continue;
        const reflected=images.map(p=>plate(p));
        checkLine('mirror'+name,reflected);
        for(let i=0;i<images.length;i++){
          if(!visible(reflected[i])) continue;
          const hit=eye.clone().lerp(images[i],(eye.y-origin.y)/(eye.y-images[i].y));
          const uv=hit.clone().applyMatrix4(mirror.projector.value);
          const expected=world[i].clone().project(camera);
          keep('mirrorUV',Math.hypot(uv.x-expected.x,uv.y-expected.y)/2);
          keep('mirrorRay',plate(hit).distanceTo(reflected[i]));
        }
      }
      for(const [i,a,b] of beams){
        const depth=p=>vista.x*p.x+vista.y*p.z;
        if(Math.min(depth(a),depth(b))<4||Math.max(depth(a),depth(b))>=48) continue;
        const block=lotCenter?vista.x*lotCenter.getX(i)+vista.y*lotCenter.getY(i):null;
        const edge=[a,a.clone().lerp(b,.5),b].map(p=>{
          const q=p.clone();
          q.y=MathUtils.lerp(-1,q.y,MathUtils.smoothstep(block??depth(p),0,48));
          return point(terraceMap(q));
        });
        if(edge.every(p=>p.y>0)) checkLine('terrace',edge.map(plate));
      }
    }
    const travel=depths.map((d,i)=>{
      const [center,left,right]=records.map(row=>row[i]);
      const delta=right.screen.x-left.screen.x;
      const inferred=delta*normal.dot(seat)/(delta-90);
      keep('depth',Math.abs(inferred-normal.dot(center.world)));
      keep('return',center.screen.distanceTo(records.at(-1)[i].screen));
      return delta;
    });
    assert.ok(travel.every((v,i)=>i===0||v>travel[i-1]));
    const change=(a,b)=>records[a].map((p,i)=>fmt(p.screen.y-records[b][i].screen.y));
    for(const offsets of [change(3,4),change(6,5)]) assert.ok(offsets.every((v,i)=>v>0&&(!i||v>offsets[i-1])));
    if(!turn){
      const apparent=records[0].map(p=>fmt(normal.dot(p.world)));
      t.diagnostic(JSON.stringify({depths,travel:travel.map(fmt),apparent,height:change(3,4),distance:change(6,5),tip:home}));
    }
  }
  t.diagnostic(JSON.stringify({counts,errors}));
  assert.equal(panels.size,2);
  for(const key of ['floor','paving','wall','base','roof','vertical','mirrorwall','mirrorroof','mirrorvertical','join','terrace','mirrorUV','mirrorRay','drift','depth','return','yaw','chain','bell','ripple','upper','lower','coverage','reach']){
    assert.ok(counts[key]>10,key);
    assert.ok(errors[key]<1e-5,key+' '+errors[key]);
  }
  assert.ok(counts.sound>100&&errors.sound<1e-5);
  assert.ok(ground.material.fragmentShader.includes('smoothstep(440.,860.,reach)'));
  assert.ok(Math.abs(home[0]-.248763)<.001&&Math.abs(home[1]-54.386801)<.001);
  assert.ok(terrace.material.vertexShader.includes('vista.z>0.?lotCenter:p.xz'));
});

test('manual and measured Kyoto freeze the fit for a moving eye, including turns, raised views and close-up',t=>{
  const {stage,scene}=foldedWorld(t,exhibit('deck'),2);
  const tower=scene.getObjectByName('Five storeys of Yasaka');
  const ground=scene.getObjectByName('Rain polished flagstones');
  const house=scene.getObjectByName('Machiya and shoji');
  const project=streetMap(house),pagoda=streetMap(tower);
  const wall=new Vector3(-42.7,22,-43);
  const box=tower.geometry.boundingBox,tip=box.getCenter(new Vector3()).setY(box.max.y);
  const measured={...defaults,mode:'duo',tabletop:true,auto:true,angle:opening,bendRadius:3.1/bend,seat};
  const manual=[[260,350],[320,290],[380,240]].map(([eyeY,eyeZ])=>({...defaults,mode:'duo',eyeY,eyeZ}));
  const motion={manual:0,measured:0};
  for(const config of [...manual,measured]){
    for(const [angle,lift,inspect] of [[0,0,false],[.27,.4,false],[-.27,0,true]]){
      let reference;
      const neutral=config.seat??new Vector3(0,config.eyeY,config.eyeZ);
      for(const [x,y,z] of eyes){
        const eye=neutral.clone().add(new Vector3(x,y,z));
        stage.frame(config,eye,1,6.2,true,500,{angle,lift,inspect});
        scene.updateMatrixWorld(true);
        const points=[point(project(wall)),point(pagoda(tip))];
        reference??=points;
        const mode=config.tabletop?'measured':'manual';
        for(let i=0;i<points.length;i++) motion[mode]=Math.max(motion[mode],reference[i].distanceTo(points[i]));
      }
    }
  }
  t.diagnostic(JSON.stringify({maxWorldMotion:motion}));
  assert.ok(motion.measured<1e-6&&motion.manual<1e-6);
  stage.frame({...defaults,mode:'flat'},seat,1,6.2,true,500,{angle:0});
  scene.updateMatrixWorld(true);
  assert.equal(ground.material.uniforms.vista.value.z,0);
  assert.ok(point(project(wall)).distanceTo(house.localToWorld(wall.clone()))<1e-6);
  assert.ok(point(pagoda(tip)).distanceTo(tower.localToWorld(tip.clone()))<1e-6);
});
