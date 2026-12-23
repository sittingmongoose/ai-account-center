import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { createWorld } from '../hologram/stage.js';
import { defaults } from '../hologram/projection.js';
import { fadeBand } from '../hologram/worlds/volcano-plume.js';
import { exhibit } from './browser/optics/samples.js';

function cove(t,setup={},screen={}) {
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:748,...screen};
  let scene,passes;
  const stage=createWorld({
    init(root){scene=root;},
    textures:{acquire:()=>null,dispose(){}},
    measure:()=>size,
    label:(text,w,h)=>{
      const mesh=new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()}));
      mesh.userData.text=text;
      return mesh;
    },
    begin(_,views){passes=views;},draw(){},reflect(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  stage.resize();
  const chart=exhibit('ring');
  stage.set(chart,chart.items[0].id,'cinematic',true,'entry');
  const config={...defaults,mode:'duo',auto:true,tabletop:true,...setup};
  let clock=10;
  function frame(seat,opening,eye,inspect,delta,turn=0) {
    const half=(180-opening)*Math.PI/360;
    Object.assign(config,{seat,stripMm:0,angle:opening,bendRadius:3.1/half});
    stage.frame(config,eye,1,clock+=delta/1000,true,delta,{angle:turn,inspect});
    scene.updateMatrixWorld(true);
  }
  function display(point) {
    for (const pane of passes) {
      const v=point.clone().project(pane.camera);
      if(Math.abs(v.y)<=1) return new THREE.Vector2(v.x*config.widthMm/2,(pane.y+(.5+.5*v.y)*pane.height)/size.bufferHeight*config.heightMm);
    }
    throw new Error('Outside both panels');
  }
  return {stage,scene,frame,display};
}

const seats=[[400,450,125],[400,450,133],[330,440,133],[420,560,125],[254,221,133]];

test('close-up keeps the seated crater deep and grows it in place on its support',t=>{
  const {stage,scene,frame,display}=cove(t);
  const mount=scene.getObjectByName('Volcanic island');
  const cone=scene.getObjectByName('Erupting summit');
  const column=scene.getObjectByName('Eruption column');
  const vent=()=>cone.localToWorld(new THREE.Vector3(-20,42,-88));
  for(const [y,z,opening] of seats) {
    const seat={x:0,y,z};
    stage.inspected=false;
    frame(seat,opening,seat,false,16);
    const width=display(cone.localToWorld(new THREE.Vector3(12,40,-88))).distanceTo(display(cone.localToWorld(new THREE.Vector3(-52,40,-88))));
    const landfall=display(cone.localToWorld(new THREE.Vector3(8,0,-27)));
    let previous=landfall,glide=0;
    for(let step=0;step<24;step++) {
      frame(seat,opening,seat,true,70);
      assert.ok(mount.scale.z/mount.scale.x>.6,'the crater keeps its depth at '+[y,z,opening]+' after '+step);
      assert.ok(column.getWorldPosition(new THREE.Vector3()).distanceTo(vent())<1e-6,'the plume stays on the vent');
      const shore=display(cone.localToWorld(new THREE.Vector3(8,0,-27)));
      glide=Math.max(glide,shore.distanceTo(previous));
      previous=shore;
    }
    assert.equal(stage.inspected,1);
    const grown=display(cone.localToWorld(new THREE.Vector3(12,40,-88))).distanceTo(display(cone.localToWorld(new THREE.Vector3(-52,40,-88))));
    assert.ok(grown>1.25*width,'close-up still magnifies the crater at '+[y,z,opening]);
    assert.ok(previous.distanceTo(landfall)<grown-width,'the shore moves less than the crater grows at '+[y,z,opening]);
    assert.ok(glide<(grown-width)/8,'the shore glides at '+[y,z,opening]);
  }
});

test('glowing smoke keeps its whole height on the Duo and thins out before the edge of a wide window',t=>{
  const seat={x:0,y:260,z:350};
  for(const [width,height,kept] of [[626,890,true],[626,804,true],[412,932,true],[678,466,false],[720,408,false],[1280,720,false]]) {
    const {scene,frame}=cove(t,{reference:'margin'},{width,height,bufferWidth:3*width,bufferHeight:3*height,top:.117*height,bottom:.84*height});
    for(const opening of [107,125,145]) for(const inspect of [false,true]) {
      frame(seat,opening,seat,inspect,16);
      const gone=scene.getObjectByName('Eruption column').material.uniforms.ceiling.value,thins=gone-Number(fadeBand);
      assert.ok(kept ? thins>1-1e-9 : gone<1+1e-9,`${width} x ${height}, opened to ${opening} degrees: the smoke thins out from ${thins} to ${gone} of the way up`);
    }
  }
});

test('in close-up a lean or circle moves the crater smoothly and little more than its magnification',t=>{
  const {stage,scene,frame,display}=cove(t);
  const cone=scene.getObjectByName('Erupting summit');
  const peak=()=>display(cone.localToWorld(new THREE.Vector3(-20,42,-88)));
  for(const [y,z,opening] of seats) {
    const seat={x:0,y,z};
    const sweep=close=>{
      stage.inspected=false;
      for(let i=0;i<30;i++) frame(seat,opening,seat,close,70);
      let span=0,jump=0,total=0,steps=0,first,last;
      for(let x=-300;x<=300;x+=5) {
        frame(seat,opening,{x,y,z},close,16);
        const p=peak();
        first??=p;
        if(last) {
          jump=Math.max(jump,p.distanceTo(last));
          total+=p.distanceTo(last);
          steps++;
        }
        span=Math.max(span,Math.abs(p.x-first.x));
        last=p;
      }
      last=undefined;
      for(let k=0;k<=72;k++) {
        const a=k*Math.PI/36;
        frame(seat,opening,{x:150*Math.sin(a),y,z},close,16,a);
        const p=peak();
        if(last) {
          jump=Math.max(jump,p.distanceTo(last));
          total+=p.distanceTo(last);
          steps++;
        }
        last=p;
      }
      return {span,jump:jump*steps/total};
    };
    const over=sweep(false),close=sweep(true);
    assert.ok(close.jump<3 && over.jump<3,'no step at '+[y,z,opening]+': '+close.jump+' '+over.jump);
    assert.ok(close.span<3.3*over.span,'close-up swim '+close.span+' against '+over.span+' at '+[y,z,opening]);
  }
});

test('the close-up pivots on the ground under the vent in the same frame a seat changes',t=>{
  const {stage,scene,frame}=cove(t);
  const bay=scene.getObjectByName('Crater Cove');
  const root=bay.parent;
  const cone=scene.getObjectByName('Erupting summit');
  stage.inspected=false;
  frame({x:0,y:400,z:450},125,{x:0,y:400,z:450},false,16);
  const width=root.scale.x,center=root.position.clone();
  const check=where=>{
    const vent=cone.localToWorld(new THREE.Vector3(-20,42,-88));
    const local=bay.worldToLocal(vent.clone());
    const placed=root.parent.worldToLocal(vent.clone());
    assert.ok(Math.abs(placed.x-center.x-width*local.x)<1e-6,'pivot x at '+where);
    assert.ok(Math.abs(placed.z-center.z-width*local.z)<1e-6,'pivot z at '+where);
  };
  let previous;
  for(const [y,z,opening] of seats) {
    const seat={x:0,y,z};
    for(let step=0;step<(previous?1:24);step++) {
      frame(seat,opening,seat,true,70);
      check([y,z,opening,step]);
    }
    previous=seat;
  }
  assert.ok(root.scale.x>1.25*width);
});

test('away from the seated tabletop the close-up still brings its framing point to the stage center',t=>{
  for(const [setup,point] of [[{mode:'flat',tabletop:false},[-2,42,-86]],[{tabletop:false},[-2,0,-30.6]]]) {
    const {stage,scene,frame}=cove(t,setup);
    const bay=scene.getObjectByName('Crater Cove');
    const root=bay.parent;
    const seat={x:0,y:400,z:450};
    stage.inspected=false;
    frame(seat,133,seat,false,16);
    const width=root.scale.x;
    for(let step=0;step<24;step++) frame(seat,133,seat,true,70);
    assert.equal(stage.inspected,1);
    const placed=root.parent.worldToLocal(bay.localToWorld(new THREE.Vector3(...point)));
    assert.ok(Math.abs(placed.x)<1e-6 && Math.abs(placed.z-26)<1e-6,setup.mode+' framing '+placed.toArray());
    assert.ok(root.scale.x>1.25*width);
  }
});
