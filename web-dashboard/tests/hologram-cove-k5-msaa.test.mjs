import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { nativeLayouts } from '../../scripts/hologram/metal/fields.mjs';
import { createProjection, defaults } from '../hologram/projection.js';
import { lagoonWater } from '../hologram/worlds/cove-water.js';
import { withK5Settings } from '../hologram/k5.js';

test('Cove seabed shader receives the pixel width and height of each native pane', () => {
  const archived = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
  withK5Settings({COVEBED:true,COVESEA:false}, () => {
    const records = new Map();
    const bind = (kind,id,description) => {
      if(kind===3) records.set(id,JSON.parse(description));
    };
    const render = scenePacket(Function('return '+nativeLayouts(archived.layouts))(),'Cove',bind);
    const scene = new THREE.Scene();
    const texture = new THREE.DataTexture(new Uint8Array([128,128,128,255]),1,1);
    const v = (x=0,y=0,z=0) => ({value:new THREE.Vector3(x,y,z)});
    const eye = v(0,75,575);
    const light = {
      eye, horizon:{value:.565}, seconds:{value:2.3}, flash:{value:0}, flare:{value:.9},
      sweep:{value:6.3}, turn:{value:0}, circle:v(0,1,0), molten:v(14,0,30), rise:v(0,0,1),
      sunset:{value:texture}, skyOffset:v(), skyAxis:{value:new THREE.Vector2()}, shore:{value:texture}, planar:{value:null}, projector:{value:new THREE.Matrix4()},
    };
    lagoonWater({root:scene,vertexMotion:true,textures:{acquire:() => texture}},light);
    scene.updateMatrixWorld(true);
    const bedKey = programFor(scene.getObjectByName('Cove shallows')).key;
    const layout = archived.layouts[bedKey];
    const field = layout.uniforms.find(({name}) => name === 'aacPaneSize');
    assert.equal(field?.type,'vec2','the selected bed program must bind a dedicated pane size');
    assert.equal(layout.readableDepth,true);
    const size = {width:402,height:874,bufferWidth:1878,bufferHeight:2622};
    const rows = [];
    for(const mode of ['duo','flat']) {
      light.horizon.value=mode==='duo'?.565:.003;
      const config = {...defaults,mode,hinge:.43,angle:115,widthMm:71.5,heightMm:146.6,stripMm:2.2};
      const passes = createProjection().update({...size,config,eye:eye.value});
      render.size(size,0,0);
      render.begin(size,passes);
      if(passes.length===2) render.pair(scene,...passes);
      else render.draw(scene,passes[0]);
      const words = render.result(false);
      const floats = new Float32Array(words.buffer,words.byteOffset,words.length);
      let passStart = words[3]&2 ? 20 : 4;
      assert.equal(words[0],passes.length);
      for(const pass of passes) {
        const width=words[passStart+1], height=words[passStart+2];
        assert.deepEqual([width,height],[pass.width,pass.height]);
        let start=passStart+24, matched=0;
        for(let draw=0; draw<words[passStart+4]; draw++) {
          const record=records.get(words[start]);
          const uniforms=(start+6+record.slots.length+3)&~3;
          if(record.style.key===bedKey) {
            const at=uniforms+field.offset/4;
            assert.deepEqual([...floats.subarray(at,at+2)],[width,height],mode+' seabed shader pane size');
            matched++;
            rows.push(height);
          }
          start=uniforms+record.bytes/4;
        }
        assert.equal(matched,1);
        assert.equal(start,words[passStart+7]);
        passStart=start;
      }
    }
    assert.deepEqual(rows,[1108,1475,2622]);
    render.dispose();
  });
});
