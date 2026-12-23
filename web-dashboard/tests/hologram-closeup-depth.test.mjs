import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { createWorld } from '../hologram/stage.js';
import { glassLanding } from '../hologram/subject.js';
import { exhibit } from './browser/optics/samples.js';

const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:0,bottom:890};

function glassMm(passes,point) {
  let best=null;
  for(const [i,pass] of passes.entries()) {
    const local=point.clone().applyMatrix4(pass.camera.matrixWorldInverse);
    if(local.z>= -5) continue;
    const n=local.applyMatrix4(pass.camera.projectionMatrix);
    const span=i===0 ? [pass.nearMm,pass.farMm] : [-pass.farMm,-pass.nearMm];
    const miss=Math.max(Math.abs(n.x),Math.abs(n.y));
    if(!best || miss<best.miss) best={pass:i,miss,at:new THREE.Vector2(n.x*pass.halfWidthMm,span[0]+(n.y+1)/2*(span[1]-span[0]))};
  }
  return best;
}

function closeup(t,kind,name,focus) {
  let scene,passes;
  const stage=createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(root){scene=root;},measure:()=>size,begin(_,panels){passes=panels;},
    reflect(){},draw(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  stage.resize();
  const chart=exhibit(kind);
  stage.set(chart,chart.items[Math.min(3,chart.items.length-1)].id,'cinematic',true,'entry');
  const bodies=[];
  scene.traverse(node=>{ if(node.name===name) bodies.push(node); });
  const body=bodies[0];
  let root=body;
  while(root.parent.parent!==scene) root=root.parent;
  function frame(config,eye,turn,on=true,dt=500) {
    assert.ok(stage.frame(config,eye,1,12,true,dt,{angle:turn,inspect:on}));
    scene.updateMatrixWorld(true);
    for(const pass of passes) pass.camera.updateMatrixWorld(true);
    return passes;
  }
  function points() {
    if(focus) return inView();
    const inverse=body.matrixWorld.clone().invert();
    const local=new THREE.Box3();
    body.traverse(child=>{
      if(!child.geometry || child.isLine || child.userData.overlay || child.userData.text!==undefined) return;
      child.geometry.computeBoundingBox();
      local.union(child.geometry.boundingBox.clone().applyMatrix4(inverse.clone().multiply(child.matrixWorld)));
    });
    const c=local.getCenter(new THREE.Vector3());
    const box=local.clone().applyMatrix4(body.matrixWorld);
    return [new THREE.Vector3(c.x,local.min.y,c.z),c.clone(),new THREE.Vector3(c.x,local.max.y,c.z)].map(p=>p.applyMatrix4(body.matrixWorld)).concat([box]);
  }
  let held=null;
  function inViewBox() {
    const reach=(defaults.widthMm??110.93)/2/root.scale.x;
    const toRoot=root.matrixWorld.clone().invert(), local=new THREE.Box3(), p=new THREE.Vector3();
    for(const solid of bodies) solid.traverse(child=>{
      if(!child.geometry || child.isLine || child.userData.overlay || child.userData.text!==undefined) return;
      const m=toRoot.clone().multiply(child.matrixWorld), position=child.geometry.attributes.position;
      for(let i=0;i<position.count;i++) {
        p.fromBufferAttribute(position,i).applyMatrix4(m);
        if(Math.abs(p.x-focus[0])<=reach && Math.abs(p.z-focus[1])<=reach) local.expandByPoint(p);
      }
    });
    return local;
  }
  function hold() {
    held=inViewBox();
  }
  function inView() {
    const local=held ?? inViewBox();
    const c=local.getCenter(new THREE.Vector3());
    const box=local.clone().applyMatrix4(root.matrixWorld);
    return [new THREE.Vector3(c.x,local.min.y,c.z),c.clone(),new THREE.Vector3(c.x,local.max.y,c.z)].map(p=>p.applyMatrix4(root.matrixWorld)).concat([box]);
  }
  return {frame,points,body,hold};
}

function seats() {
  const list=[];
  for(const angle of [125,132.292]) for(const distance of [550,602,700]) for(const x of [0,-60]) {
    if(x && distance!==550) continue;
    const seat={x,y:distance*400/602.08,z:distance*450/602.08};
    list.push({...defaults,mode:'duo',tabletop:true,auto:true,seat,angle,bendRadius:3.1/THREE.MathUtils.degToRad((180-angle)/2)});
  }
  return list;
}

function motions(seat) {
  const dir=new THREE.Vector3(0,seat.y,seat.z).normalize();
  return [
    [-30,30].map(s=>({...seat,x:seat.x+s})),
    [-30,30].map(s=>({x:seat.x,y:seat.y+dir.y*s,z:seat.z+dir.z*s})),
    Array.from({length:8},(_,i)=>({x:seat.x+30*Math.cos(i*Math.PI/4),y:seat.y+30*Math.sin(i*Math.PI/4),z:seat.z})),
  ];
}

for(const [kind,name,focus] of [['beams','Harbor tug'],['ribbon','Chalet'],['heat','Lighthouse'],
  ['skyline','West Hall platforms',[28,11]],['stack','Navajo sandstone',[-8,6]],['columns','Galvanized bin',[-1.1,.6]]]) {
  test(`${name} close-up holds its relief middle on the glass while its top and base keep their parallax`,t=>{
    const {frame,points,body}=closeup(t,kind,name,focus);
    for(const config of seats()) for(const turn of [-28,0,28].map(d=>d*Math.PI/180)) {
      frame(config,config.seat,turn,false);
      frame(config,config.seat,turn);
      frame(config,config.seat,turn,true,16);
      const [base,middle,top,box]=points();
      const unit=box.getSize(new THREE.Vector3()).y;
      const placed=body.matrixWorld.clone();
      for(const eyes of motions(config.seat)) {
        const seen=eyes.map(eye=>{
          const passes=frame(config,eye,turn);
          assert.ok(body.matrixWorld.equals(placed),'The subject must not follow the tracked eye');
          for(const pass of passes) for(const corner of [box.min,box.max]) {
            assert.ok(corner.clone().applyMatrix4(pass.camera.matrixWorldInverse).z<0 || pass===passes[0]);
          }
          return [base,middle,top].map(p=>glassMm(passes,p));
        });
        let slide=0,relief=0;
        for(const a of seen) for(const b of seen) {
          assert.equal(a[1].pass,b[1].pass);
          assert.ok(a[1].miss<=1);
          slide=Math.max(slide,a[1].at.distanceTo(b[1].at));
          if(a[0].pass===b[0].pass && a[2].pass===b[2].pass) relief=Math.max(relief,a[2].at.clone().sub(b[2].at).sub(a[0].at.clone().sub(b[0].at)).length());
        }
        assert.ok(slide<.05,`${name} middle slid ${slide} mm at ${JSON.stringify(config.seat)} hinge ${config.angle} turn ${turn}`);
        if(eyes.length!==2 || eyes[0].x!==eyes[1].x) assert.ok(relief>1.2,`${name} relief ${relief} mm`);
      }
      assert.ok(unit>0);
      frame(config,config.seat,turn);
    }
  });

  test(`${name} glides onto the glass during the close-up and returns to the overview exactly`,t=>{
    const {frame,points,hold}=closeup(t,kind,name,focus);
    const config=seats()[1];
    if(focus) {
      frame(config,config.seat,0,true);
      hold();
    }
    frame(config,config.seat,0,false);
    const [,start]=points();
    const overview=start.clone();
    let last=glassMm(frame(config,config.seat,0,false),start);
    for(let i=0;i<120;i++) {
      const passes=frame(config,config.seat,0,true,16);
      const now=glassMm(passes,points()[1]);
      if(now.pass===last.pass) assert.ok(now.at.distanceTo(last.at)<3,`jump ${now.at.distanceTo(last.at)}`);
      last=now;
    }
    for(let i=0;i<120;i++) frame(config,config.seat,0,false,16);
    const [,back]=points();
    assert.ok(back.distanceTo(overview)<1e-6);
  });
}

test('A subject point lands where the seated eye sees it on the floor or the upright glass',()=>{
  const eye=new THREE.Vector3(0,400,450);
  const shift=new THREE.Vector3();
  const above=new THREE.Vector3(5,12,40);
  glassLanding(above,eye,132.292,shift);
  const landed=above.clone().add(shift);
  assert.ok(Math.abs(landed.y)<1e-9);
  assert.ok(landed.clone().sub(eye).normalize().distanceTo(above.clone().sub(eye).normalize())<1e-9);
  const below=new THREE.Vector3(-3,-9,30);
  glassLanding(below,eye,132.292,shift);
  assert.ok(Math.abs(below.clone().add(shift).y)<1e-9 && shift.y>0);
  const wall=(90-132.292)*Math.PI/180;
  const normal=new THREE.Vector3(0,-Math.sin(wall),Math.cos(wall));
  const front=new THREE.Vector3(0,60,-20);
  glassLanding(front,eye,132.292,shift);
  const onWall=front.clone().add(shift);
  assert.ok(Math.abs(onWall.dot(normal))<1e-9 && onWall.y>0);
  const behind=new THREE.Vector3(0,0,500);
  glassLanding(behind,eye,132.292,shift);
  assert.ok(behind.clone().add(shift).distanceTo(new THREE.Vector3(0,0,500))<1e-9);
});
