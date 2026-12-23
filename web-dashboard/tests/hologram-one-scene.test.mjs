import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

const styles=['cinematic','sculpted','mechanical','holographic'];
const label=(text,width,height)=>{
  const plate=new THREE.Mesh(new THREE.PlaneGeometry(width,height),new THREE.MeshBasicMaterial({transparent:true,depthWrite:false}));
  plate.userData.text=text;
  return plate;
};

const digest=array=>createHash('sha1').update(new Uint8Array(array.buffer,array.byteOffset,array.byteLength)).digest('hex');

function plain(value) {
  if (value?.isTexture) return value.image?.data ? digest(value.image.data) : value.name;
  if (ArrayBuffer.isView(value)) return digest(value);
  if (Array.isArray(value)) return value.map(plain);
  if (value?.isColor || value?.elements || value?.isVector2 || value?.isVector3 || value?.isVector4) return value.toArray();
  return typeof value==='object' && value ? Object.keys(value) : value;
}

function described(kind,style) {
  const chart=exhibit(kind), model=assembly(chart,chart.items[0].id,style,true,label), parts=[];
  try {
    model.unfold(1,0,new THREE.Vector3(0,120,220));
    model.root.updateMatrixWorld(true);
    model.expanded.updateMatrixWorld(true);
    for (const top of [model.root,model.expanded]) top.traverse(node=>{
      const {geometry,material}=node;
      parts.push({
        name:node.name,order:node.renderOrder,layers:node.layers.mask,count:node.count,place:node.matrixWorld.toArray(),
        shape:geometry && [...Object.entries(geometry.attributes),['index',geometry.index]].map(([name,attribute])=>[name,attribute && digest(attribute.array)]),
        copies:node.instanceMatrix && digest(node.instanceMatrix.array),
        ink:material && [material.vertexShader,material.fragmentShader,material.defines,material.transparent,material.blending,plain(material.color)],
        uniforms:material?.uniforms && Object.entries(material.uniforms).map(([name,{value}])=>[name,plain(value)]),
      });
    });
    return parts;
  } finally {
    model.dispose();
  }
}

for (const kind of ['skyline','columns','ribbon','ring','stack','beams','heat','deck']) {
  test('In '+kind+' every style looks at the same scene',()=>{
    const [first,...others]=styles.map(style=>described(kind,style));
    assert.ok(first.length>20);
    for (const [i,scene] of others.entries()) {
      assert.equal(scene.length,first.length,styles[i+1]);
      for (const [k,part] of scene.entries()) assert.deepEqual(part,first[k],styles[i+1]+' '+part.name);
    }
  });
}
