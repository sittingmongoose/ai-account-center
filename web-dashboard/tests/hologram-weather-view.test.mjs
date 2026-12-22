import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const duo={mode:'duo',angle:125.7,bendRadius:3.1/((180-125.7)*Math.PI/360),tabletop:true,reference:'margin',auto:true};
const mac={mode:'flat',window:true,auto:true,eyeY:0,eyeZ:550,widthMm:290.53,heightMm:188.93,tabletop:true,reference:'margin'};
const views=[['Duo',duo,{x:-5,y:395,z:406}],['Mac',mac,{x:0,y:0,z:550}]];
const rows=4, columns=4, moments=24;
const number=(source,pattern)=>Number(source.match(pattern)[1]);

const showers={
  skyline:rain, deck:rain,
  ribbon({geometry:{attributes:{origin,motion}},material}) {
    const [,rise,spread]=material.vertexShader.match(/fall\*\(([\d.]+)\+([\d.]+)\*seed\)\+flutter/).map(Number);
    const [,back,rate]=material.vertexShader.match(/fall = max\(0\.,(1\.)\+([\d.]+)\*\(storey-age\)\)/).map(Number);
    return (turn,see)=>{
      for(let i=0;i<motion.count;i++) {
        if(motion.getX(i)>=.5) continue;
        const seed=motion.getW(i), fall=Math.max(0,back+rate*(-motion.getX(i)-(turn+seed)%1)), up=fall*(rise+spread*seed);
        see(origin.getX(i)-.22*up,origin.getY(i)+up,origin.getZ(i)+.0462*up);
      }
    };
  },
};

function rain({geometry:{attributes:{site}},material}) {
  const reach=number(material.vertexShader,/\*pace\*([\d.]+)\)/), scale=number(material.vertexShader,/vec2 dropTarget[^}]*\/([\d.]+); \}/);
  return (turn,see)=>{
    for(let i=0;i<site.count;i++) {
      const storey=-site.getZ(i), rank=site.getW(i);
      if(storey<0) continue;
      see((site.getX(i)+.5)/scale,(storey+1-(turn+rank*7.3)%1)*reach,(site.getY(i)+.5)/scale,rank);
    }
  };
}

function airAhead({camera},inner,land,groundAt) {
  const eye=camera.position, ray=new THREE.Raycaster(), at=new THREE.Vector2(), look=new THREE.Vector3();
  const plane=new THREE.Plane().setFromNormalAndCoplanarPoint(groundAt.up,groundAt.foot);
  return Array.from({length:rows*columns},(_,cell)=>{
    let air=0;
    for(const u of [.2,.5,.8]) for(const v of [.2,.5,.8]) {
      ray.setFromCamera(at.set((cell%columns+u)/columns*1.8-.9,(Math.floor(cell/columns)+v)/rows*1.8-.9),camera);
      const ground=land ? ray.intersectObject(land,false)[0]?.point : ray.ray.intersectPlane(plane,look);
      air+=Math.max(0,Math.min(ground ? ground.distanceTo(eye) : Infinity,3*inner)**3-inner**3)/9;
    }
    return air;
  });
}

for(const [kind,name,ground] of [['skyline','Large raindrops'],['deck','Large raindrops'],['ribbon','Spindrift','Snowfields']]) {
  test(`${kind} fills the whole view with its weather on both screens, wide and close`,t=>{
    const {stage,scene,passes}=foldedWorld(t,exhibit(kind));
    const land=ground && new THREE.Mesh(scene.getObjectByName(ground).geometry,new THREE.MeshBasicMaterial({side:THREE.DoubleSide}));
    for(const [screen,config,seat] of views) for(const inspect of [false,true]) {
      for(let i=0;i<40;i++) stage.frame({...config,seat},seat,1,12+i*.09,true,inspect ? 90 : 500,{inspect});
      scene.updateMatrixWorld(true);
      const drops=scene.getObjectByName(name), fall=showers[kind](drops), pose=drops.matrixWorld;
      const at=new THREE.Vector3(), centre=new THREE.Vector3();
      const level={up:new THREE.Vector3().setFromMatrixColumn(pose,1).normalize(),foot:new THREE.Vector3().setFromMatrixPosition(pose)};
      land?.matrixWorld.copy(scene.getObjectByName(ground).matrixWorld);
      const counts=[], air=[];
      for(const pass of passes()) {
        const {camera}=pass, inner=.45*camera.position.length(), first=counts.length;
        for(const volume of airAhead(pass,inner,land,level)) { air.push(volume); counts.push(0); }
        for(let k=0;k<moments;k++) fall(k/moments,(x,y,z)=>{
          at.set(x,y,z).applyMatrix4(pose);
          if(at.distanceTo(camera.position)<inner) return;
          centre.copy(at).project(camera);
          if(Math.abs(centre.x)>=.9 || Math.abs(centre.y)>=.9 || Math.abs(centre.z)>=1) return;
          counts[first+Math.floor((centre.y+.9)/1.8*rows)*columns+Math.floor((centre.x+.9)/1.8*columns)]++;
        });
      }
      const sum=list=>list.reduce((a,b)=>a+b,0), even=sum(counts)/sum(air);
      const shares=counts.map((count,i)=>air[i]>.05*sum(air)/air.length ? count/(even*air[i]) : NaN);
      t.diagnostic(`${screen} ${inspect ? 'close' : 'wide'}: ${Array.from({length:shares.length/columns},(_,row)=>shares.slice(row*columns,row*columns+columns).map(share=>share.toFixed(2)).join(' ')).join(' | ')}`);
      shares.forEach((share,i)=>assert.ok(!(share<=.2),`${screen} ${inspect ? 'close' : 'wide'} part ${i} holds ${share} of an even fall`));
    }
  });
}
