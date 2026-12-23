import assert from 'node:assert/strict';
import test from 'node:test';
import { AdditiveBlending, Group, NormalBlending } from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';

const root = new Group();
const { uniforms } = boulevard({ root, phase:{time:{value:0}}, tick(){}, animate(){} });
const batches = root.children.filter(mesh => mesh.geometry.attributes.part);
const mist = batches.find(mesh => mesh.material.blending === AdditiveBlending);
const shadows = batches.find(mesh => mesh.material.transparent && mesh !== mist);

test('Only additive mist carries billboard and spray vertices in either street model', () => {
  assert.equal(batches.length,4);
  assert.ok(mist && shadows);
  for (const mesh of batches) {
    const { part } = mesh.geometry.attributes;
    const kinds = new Set();
    for (let i=0; i<part.count; i++) {
      kinds.add(part.getY(i));
      assert.ok(uniforms.traffic.value[part.getX(i)]);
    }
    for (const kind of [5,7]) assert.equal(kinds.has(kind),mesh===mist);
    if (mesh===shadows) assert.deepEqual([...kinds],[4]);
    const { material } = mesh;
    assert.equal(material.transparent,mesh===mist || mesh===shadows);
    assert.equal(material.depthWrite,!material.transparent);
    assert.ok(material.depthTest && material.forceSinglePass);
    assert.equal(material.blending,mesh===mist ? AdditiveBlending : NormalBlending);
    assert.doesNotMatch(material.fragmentShader,/discard|gl_FragDepth/);
  }
});

test('Street and contact vertices need traffic positions without wheel water samples', () => {
  assert.match(mist.material.vertexShader,/p = ejectWater\(/);
  for (const mesh of batches) {
    const shader = mesh.material.vertexShader;
    assert.match(shader,/traffic\[int\(part\.x\)\]/);
    assert.match(shader,/fade = route\.z/);
    if (mesh!==mist) assert.ok(!/ejectWater|sampler2D grain|velocity/.test(shader),mesh.name+' still binds wheel water');
  }
});

test('Only lamp billboards offset the projected view by texture coordinates', () => {
  assert.match(mist.material.vertexShader,/if \(kind == 5\.\) view\.xy \+= uv/);
  for (const mesh of batches) {
    assert.equal(/view\.xy \+= uv/.test(mesh.material.vertexShader),mesh===mist,mesh.name+' billboard offset');
  }
});

test('Contact coverage keeps radial opacity and route fade without the spray veil', () => {
  assert.match(mist.material.fragmentShader,/if \(kind == 7\.\) \{[^}]*float breakup = sin/);
  const shader = shadows.material.fragmentShader;
  assert.match(shader,/float a = max\(0\.,1\.-dot\(coord,coord\)\)/);
  assert.match(shader,/float alpha = a\*a\*a/);
  assert.match(shader,/vec4\(tint,alpha\*fade\)/);
  assert.ok(!/kind == 7\.|breakup/.test(shader),'shadows still compile the spray branch');
});
