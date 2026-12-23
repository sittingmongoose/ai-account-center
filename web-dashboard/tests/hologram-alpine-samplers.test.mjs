import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Texture } from 'three';
import { alpine } from '../hologram/worlds/alpine.js';

test('Every sampler the Alpine ridge shader declares is bound to the texture the kit provides',()=>{
  const root = new Group(), maps = new Map(), releases = [], names = new Map();
  const kit = {
    root, phase:{time:{value:0}}, style:'cinematic', color:()=>'#39b8ee',
    textures:{acquire:name=>{ if (!maps.has(name)) { maps.set(name,new Texture()); names.set(maps.get(name),name); } return maps.get(name); }},
    exhibit:{items:[{at:0,end:1,id:'ice',value:100}],max:100,unit:'%'},
    animate(){}, release:fn=>releases.push(fn), pick(){}, prepareView(){},
  };
  alpine(kit);
  const {vertexShader,fragmentShader,uniforms} = root.getObjectByName('Alpine ridge').material;
  const samplers = [...`${vertexShader}\n${fragmentShader}`.matchAll(/uniform\s+(?:\w+\s+)?sampler2D\s+([^;]+);/g)]
    .flatMap(([,names])=>names.split(',').map(name=>name.trim()));
  assert.deepEqual(samplers.toSorted(),['caustic','granite','graniteRelief'],samplers.join());
  const assets = {caustic:'caustic',granite:'strata',graniteRelief:'strata-relief'};
  for (const name of samplers) {
    assert.ok(uniforms[name]?.value instanceof Texture,name);
    assert.equal(names.get(uniforms[name].value),assets[name],name);
  }
  releases.forEach(fn=>fn());
});
