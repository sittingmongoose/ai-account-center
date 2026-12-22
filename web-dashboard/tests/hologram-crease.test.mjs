import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { captionKey } from '../../ios-app/Renderer/labels.js';
import { createProjection, defaults } from '../hologram/projection.js';
import { readingTitle } from '../hologram/readings.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';


test('A tap within a millimeter and a half reaches the nearest visible hour around the crease',t=>{
  const chart=exhibit('heat');
  const {scene,stage,frame,display,size}=foldedWorld(t,chart,44);
  const field=scene.getObjectByName('Day clock');
  const eye=new THREE.Vector3(15,247,182);
  for(const [turn,angle,strip] of [[0,126.02,0],[40,110,0],[-70,134.06,2]]) {
    frame(eye,turn,angle,strip);
    const touch=(x,y)=>stage.point(x,y,undefined,true);
    const {width,height}=size;
    let rescued=0, valid=0;
    const centers=field.userData.cells.map((item,i)=>{
      const m=new THREE.Matrix4();
      field.getMatrixAt(i,m);
      const [x,y]=display(field.localToWorld(new THREE.Vector3(0,.5,0).applyMatrix4(m)));
      return {item,x,y};
    });
    for(const {item,x,y} of centers){
      assert.equal(touch(x,y)?.item,item);
      for(let j=0;j<8;j++){
        const a=j*Math.PI/4;
        const u=x+Math.cos(a)*8/width, v=y+Math.sin(a)*8/height;
        const actual=touch(u,v);
        if(strip && Math.abs(v-.5)*height<5.5) {
          assert.equal(actual,null);
          continue;
        }
        const direct=stage.point(u,v);
        if (direct) {
          assert.equal(actual?.item,direct.item);
          valid++;
        } else {
          const distance=c=>((u-c.x)*width)**2+((v-c.y)*height)**2;
          const nearest=centers.slice().sort((a,b)=>distance(a)-distance(b));
          if (distance(nearest[1])-distance(nearest[0])>.1) {
            assert.equal(actual?.item?.id,nearest[0].item.id,[turn,item.col,j,nearest[0].item.col,u,v].join(' '));
            rescued++;
          }
        }
      }
    }
    if(strip) for(const {x} of centers) assert.equal(touch(x,.5),null);
    for(const [x,y] of [[0,0],[.99,.21],[.5,.8],[1,.5],[-.1,.5]]) assert.equal(touch(x,y),null);
    assert.ok(rescued>70 && valid>5);
  }
});
