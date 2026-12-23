import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { defaults } from '../hologram/projection.js';
import { exhibit, reel } from './browser/optics/samples.js';
import { landmark, landmarkVertex } from './browser/optics/landmarks.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const config = { ...defaults, mode:'flat', window:true, auto:true, gentle:true, eyeY:0, eyeZ:550, widthMm:290.53, heightMm:188.8445 };
const neutral = new Vector3(0,0,550);
const seats = [neutral,new Vector3(-44,34,550),new Vector3(-44,-34,550),new Vector3(45,32,411),new Vector3(0,0,380),new Vector3(0,0,724),neutral];

function extent(subject,kind,camera) {
  let count=0, left=Infinity,right=-Infinity,top=-Infinity,bottom=Infinity;
  const point=new Vector3();
  for(const mesh of subject) mesh.traverse(node=>{
    if(!node.isMesh || node.userData.overlay || node.userData.text!==undefined) return;
    const pos=node.geometry.attributes.position;
    for(let i=0;i<pos.count;i++) {
      point.fromBufferAttribute(pos,i);
      if(!landmarkVertex(node,i)) continue;
      point.applyMatrix4(node.matrixWorld).project(camera);
      assert.ok(point.z>=-1 && point.z<=1,kind+' depth '+point.z);
      left=Math.min(left,point.x);
      right=Math.max(right,point.x);
      bottom=Math.min(bottom,point.y);
      top=Math.max(top,point.y);
      count++;
    }
  });
  assert.ok(count>40,kind+' vertices '+count);
  return {left,right,top,bottom};
}

const dial=scene=>[scene.getObjectByName('Caldera')];

for(const layout of [config,{...config,tabletop:true}]) for(const {kind,clock} of reel.scenes) {
  const raised=layout.tabletop && kind==='ring';
  test(kind+' frames its landmark without chasing the viewer or clipping controls'+(layout.tabletop ? ' on a tabletop' : ''),t=>{
    const world=foldedWorld(t,exhibit(kind),kind==='heat'?144:0);
    const {stage,scene,size}=world;
    const frame=(eye,inspect,delta)=>{
      assert.ok(stage.frame(layout,eye,1,clock,true,delta,{angle:0,inspect}));
      scene.updateMatrixWorld(true);
      return world.passes()[0];
    };
    for(const [top,bottom] of [[0,624],[45,548]]) {
      Object.assign(size,{width:960,height:624,bufferWidth:1440,bufferHeight:936,top,bottom});
      stage.resize();
      frame(neutral,false,500);
      const before=frame(neutral,false,16).camera.matrixWorld.clone();
      frame(neutral,true,500);
      const first=frame(neutral,true,16);
      const hero=raised ? dial(scene) : landmark(scene,kind);
      const fixed=first.camera.position.clone();
      const pose=first.camera.quaternion.clone();
      const span=extent(hero,kind,first.camera);
      assert.ok(Math.max(span.right-span.left,span.top-span.bottom)>.36,JSON.stringify(span));
      for(const eye of seats) {
        const pass=frame(eye,true,16);
        const range=extent(hero,kind,pass.camera);
        assert.ok(range.left>-.94 && range.right<.94 && range.top<.94-top*2/size.height
          && range.bottom>1.06-bottom*2/size.height,JSON.stringify({eye,top,bottom,range}));
        if(raised) {
          const signs=[];
          scene.traverse(node=>{if(node.isMesh && node.userData.text!==undefined) signs.push(node);});
          assert.ok(signs.length>2 && signs.every(node=>node.layers.test(pass.camera.layers)),'the close-up keeps the signs of its shares');
        }
        assert.ok(pass.seat?.distanceTo(fixed)<1e-8,'a fixed neutral camera is required for the scenery');
        assert.ok(pass.camera.quaternion.equals(pose),'lean changed the viewing axes');
      }
      frame(neutral,false,500);
      assert.ok(frame(neutral,false,16).camera.matrixWorld.equals(before),'overview must be restored exactly');
    }
  });
}
