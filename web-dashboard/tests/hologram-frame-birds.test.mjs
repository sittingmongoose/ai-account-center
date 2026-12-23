import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createWorld } from '../hologram/stage.js';
import { defaults, marginInset, windowOpening } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';

const flocks={beams:'Harbor gulls',heat:'Gulls around the frame',stack:'Red-tailed hawk'};
const duoInset=marginInset*110.93;
const devices={
  Duo:{size:{width:939,height:1335,bufferWidth:1878,bufferHeight:2670,top:60,bottom:1240},seat:{x:-5,y:395,z:406},
    config:{mode:'duo',widthMm:110.93,heightMm:157.72,angle:123.3,bendRadius:3.1*360/(Math.PI*56.7)},
    edges:({halfWidthMm,farMm})=>({side:halfWidthMm,top:farMm,bottom:0,innerSide:halfWidthMm-duoInset,innerTop:farMm-duoInset}),behind:40},
  Mac:{size:{width:1710,height:1112,bufferWidth:2560,bufferHeight:1664,top:92,bottom:1046},seat:{x:0,y:0,z:550},
    config:{mode:'flat',window:true,gentle:true,widthMm:290.53,heightMm:188.93,angle:180,eyeY:0,eyeZ:550},
    edges(pass){
      const {halfWidth,halfHeight}=windowOpening(this.config);
      return {side:pass.halfWidthMm,top:pass.farMm,bottom:pass.nearMm,innerSide:halfWidth,innerTop:halfHeight};
    },behind:0},
};

function theatre(t,kind,{size,config,seat}) {
  let scene,passes;
  const stage=createWorld({
    init(root){scene=root;},textures:{acquire:()=>null,dispose(){}},measure:()=>size,
    label:(text,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()})),
    begin(_,views){passes=views;},surround(){},draw(){},reflect(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  stage.resize();
  const chart=exhibit(kind);
  stage.set(chart,chart.items[0].id,'cinematic',true,'entry');
  const settings={...defaults,...config,seat,auto:true,tabletop:true,reference:'margin',stripMm:0};
  return (clock,inspect,delta=16)=>{
    stage.frame(settings,new THREE.Vector3(seat.x,seat.y,seat.z),1,clock,true,delta,{angle:0,inspect});
    scene.updateMatrixWorld(true);
    return {scene,pass:passes[0]};
  };
}

function wingspans(mesh) {
  const {passage,mate}=mesh.material.uniforms;
  if (mate) {
    assert.equal(mesh.geometry.instanceCount,2);
    const placed=mesh.matrixWorld.clone().multiply(mate.value);
    return [{at:new THREE.Vector3().setFromMatrixPosition(placed),span:10*placed.getMaxScaleOnAxis()}];
  }
  const scale=mesh.getWorldScale(new THREE.Vector3()).x;
  return passage.value.flatMap((spot,i)=>i%3===1 ? [{at:new THREE.Vector3(spot.x,spot.y,spot.z).applyMatrix4(mesh.matrixWorld),span:2*spot.w*scale}] : []);
}

function onGlass({camera,halfWidthMm,nearMm,farMm,glassDistance,unitsPerMm=1},point) {
  const seen=point.clone().applyMatrix4(camera.matrixWorldInverse);
  const depth=(seen.z+(glassDistance ?? -camera.matrixWorldInverse.elements[14]))/unitsPerMm;
  const {x,y}=seen.applyMatrix4(camera.projectionMatrix);
  return {x:x*halfWidthMm,y:nearMm+(farMm-nearMm)*(y+1)/2,depth};
}

for (const [device,setup] of Object.entries(devices)) for (const [kind,name] of Object.entries(flocks)) {
  test(`${kind}: the birds around the frame fly out over the border of the ${device}, wide and close`,t=>{
    const show=theatre(t,kind,setup);
    for (const close of [false,true]) {
      show(0,close,500);
      const birds=[], crossed={left:0,right:0,top:0};
      let edges;
      for (let clock=0;clock<240;clock+=.75) {
        const {scene,pass}=show(clock,close,500), mesh=scene.getObjectByName(name);
        edges=setup.edges(pass);
        assert.equal(mesh.userData.crosses,true);
        assert.equal(mesh.visible,true);
        for (const [i,{at,span}] of wingspans(mesh).entries()) {
          const {x,y,depth}=onGlass(pass,at), bird=birds[i]??={shown:0,over:0,steps:0,widest:0,last:null,jump:0};
          bird.steps++;
          assert.ok(y>edges.bottom,`${device} ${close ? 'close' : 'wide'} bird ${i} at ${clock}: ${y}`);
          bird.widest=Math.max(bird.widest,span/pass.unitsPerMm || span);
          if (bird.last) bird.jump=Math.max(bird.jump,Math.hypot(x-bird.last.x,y-bird.last.y)/pass.halfWidthMm);
          bird.last={x,y};
          if (Math.abs(x)>edges.side || y>edges.top) continue;
          bird.shown++;
          const beyond=Math.abs(x)>edges.innerSide || y>edges.innerTop;
          if (!beyond || depth<-setup.behind) continue;
          bird.over++;
          if (y>edges.innerTop) crossed.top++;
          else crossed[x<0 ? 'left' : 'right']++;
        }
      }
      for (const [i,{shown,over,steps,widest,jump}] of birds.entries()) {
        const view=`${device} ${close ? 'close' : 'wide'} bird ${i}`;
        assert.ok(shown/steps>.7,`${view} is on the screen ${(100*shown/steps).toFixed(0)}% of the time`);
        assert.ok(over/steps>.08 && over/steps<.6,`${view} is over the border ${(100*over/steps).toFixed(0)}% of the time`);
        assert.ok(widest>.06*edges.side && widest<.25*edges.side,`${view} spans ${widest.toFixed(1)} mm`);
        assert.ok(jump<.4,`${view} moves ${jump.toFixed(2)} of half the width in three quarters of a second`);
      }
      for (const side of ['left','right','top']) assert.ok(crossed[side]>0,`${device} ${close ? 'close' : 'wide'}: nobody crosses at the ${side}`);
      t.diagnostic(`${close ? 'close' : 'wide'} ${birds.map(({shown,over,steps,widest})=>`${(100*shown/steps).toFixed(0)}% shown ${(100*over/steps).toFixed(0)}% over ${widest.toFixed(1)}mm`).join(' | ')} ${JSON.stringify(crossed)}`);
    }
  });
}
