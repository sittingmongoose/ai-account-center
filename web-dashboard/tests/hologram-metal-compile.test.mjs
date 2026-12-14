import assert from 'node:assert/strict';
import test from 'node:test';
import { Group } from 'three';
import { compileProgram } from '../../scripts/hologram/metal/compile.mjs';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { programLayout, stageSource } from '../../scripts/hologram/metal/shaders-metal.mjs';
import { atlantic } from '../hologram/worlds/atlantic.js';
import * as horizon from '../hologram/worlds/farm-horizon-light.js';
import { finishMaterial } from '../hologram/worlds/sculpture.js';
import { volcanoEruption } from '../hologram/worlds/volcano-eruption.js';

test('the same names get the same slots even when stage declarations are reordered', () => {
  const { vert, frag } = shaderPair({
    vertexShader: 'varying vec2 a, b; flat varying float k; uniform sampler2D x, y;',
    fragmentShader: 'flat varying float k; varying vec2 b, a; uniform highp sampler3D z; uniform sampler2D y;',
  });
  assert.ok(vert.includes('layout(location=1) out vec2 b;'));
  assert.ok(frag.includes('layout(location=1) in vec2 b;'));
  assert.doesNotMatch(frag, /centroid/);
  assert.ok(frag.includes('layout(location=2) flat in float k;'));
  for (const stage of [vert, frag]) assert.ok(stage.includes('layout(set=1,binding=1) uniform sampler2D y;'));
  assert.ok(frag.includes('layout(set=1,binding=2) uniform sampler3D z;'));
});

test('street and snow materials keep distinct Three defines and instancing inputs', () => {
  const street = shaderPair({ ...finishMaterial({}, 'STREET'), instanced: true, instanceColor: true });
  const snow = shaderPair(finishMaterial({}, 'SNOW'));
  assert.match(street.vert, /#define USE_INSTANCING\n/);
  assert.match(street.vert, /in mat4 instanceMatrix;/);
  assert.match(street.vert, /in vec3 instanceColor;/);
  assert.match(street.vert, /uniform vec3 cameraPosition;/);
  assert.match(street.frag, /#define STREET 1/);
  assert.match(street.frag, /aacViewportHeight - gl_FragCoord.y/);
  assert.match(snow.vert, /#define SNOW 1/);
  assert.doesNotMatch(snow.vert, /#define STREET|in mat4 instanceMatrix;/);
  assert.doesNotMatch(street.frag, /#include/);
});

test('water and storm targets are consumed after the auxiliary fragment stage, never by overlapping vertices', () => {
  const planar = { name: 'planar', binding: 2, type: 'sampler2D' };
  const grain = { name: 'grain', binding: 1, type: 'sampler2D' };
  const fragment = { textures: [planar, grain] };
  const layout = programLayout({ textures: [grain] }, fragment);
  assert.deepEqual(layout.textures.map(texture => texture.name), ['grain', 'planar']);
  assert.throws(() => programLayout({ textures: [grain, planar] }, fragment), /fragment sampling only/);
});

test('the Atlantic mirror flips only the render target, preserving offsets on its three taps', () => {
  const root = new Group();
  atlantic({ root, exhibit: {} }, {});
  const { frag } = shaderPair(root.children[0].material);
  assert.equal(frag.match(/aacMirror\(planar,/g).length, 3);
  assert.match(frag, /1\.0 - uv\.y/);
  assert.match(frag, /texture2D\(northsea,q\)/);
  assert.doesNotMatch(frag,/textureLod\((trade|polar|sky),/);
  assert.match(frag,/dFdx\(skyUV\).*dFdy\(skyUV\)/);
  for (const channels of ['xz','yz']) {
    assert.ok(frag.includes(`textureGrad(sky,uv.${channels},dx.${channels},dy.${channels})`));
  }
});

test('native points, vertical derivatives and explicit fragment depth survive conversion', () => {
  const root = new Group();
  volcanoEruption({ root }, {});
  const sparks = shaderPair(root.children.find(node => node.isPoints).material);
  assert.match(sparks.vert, /gl_PointSize/);
  assert.match(sparks.frag, /gl_PointCoord/);
  assert.match(sparks.frag, /#define AUREOLE 1/);
  const { frag } = shaderPair(horizon);
  assert.match(frag, /#define dFdy\(x\) \(-dFdy\(x\)\)/);
  assert.match(frag, /gl_FragDepth=gl_FragCoord.z/);
  assert.equal(frag.match(/uniform mat4 projectionMatrix;/g).length, 1);
});

test('Metal layout retains reflected offsets, fixed arrays, sparse slots and matrix columns', () => {
  const block = {
    ubos: [{ type: '_1', name: 'AACUniforms', binding: 0, block_size: 116 }],
    types: { _1: { members: [
      { name: 'sun', type: 'vec3', offset: 0 },
      { name: 'power', type: 'float', offset: 12 },
      { name: 'normalMatrix', type: 'mat3', offset: 16 },
      { name: 'trail', type: 'vec2', array: [3], offset: 64 },
      { name: 'count', type: 'int', offset: 112 },
    ] } },
  };
  const waves = { name: 'waves', binding: 2, type: 'sampler2D' };
  const result = programLayout({
    ...block,
    inputs: [{ name: 'instanceMatrix', location: 3, type: 'mat4' }, { name: 'uv', location: 2, type: 'vec2' }],
    textures: [waves],
  }, { ...block, textures: [waves, { name: 'field', binding: 0, type: 'sampler3D' }] });
  assert.equal(result.bytes, 128);
  assert.deepEqual(result.uniforms.map(u => [u.name, u.offset, u.count]), [
    ['sun', 0, 1], ['power', 12, 1], ['normalMatrix', 16, 1], ['trail', 64, 3], ['count', 112, 1],
  ]);
  assert.deepEqual(result.attributes, [
    { name: 'uv', location: 2, size: 2 }, { name: 'instanceMatrix', location: 3, size: 16 },
  ]);
  assert.deepEqual(result.textures, [
    { name: 'field', slot: 0, depth: true }, { name: 'waves', slot: 2, depth: false },
  ]);
  assert.throws(() => programLayout(block, { ...block, types: { _1: { members: [] } } }), /layouts differ/);
  assert.throws(() => programLayout({}, { inputs: [{ name: 'v', location: 0 }] }), /Unmatched fragment/);
});

test('stage symbols stay private and only the requested host names are exported', () => {
  for (const [stage, entry, name] of [['vert', 'vertex', 'p4_v'], ['frag', 'fragment', 'p4_f']]) {
    const code = stageSource(`#include <metal_stdlib>\nusing namespace metal;\nstruct U {};\n${entry} Out ${name}() {}\n`, stage, name);
    assert.ok(code.startsWith(`#include <metal_stdlib>\nnamespace aac_${name} {`));
    assert.ok(code.includes(`[[host_name("${name}")]] ${entry} Out ${name}(`));
  }
  assert.throws(() => compileProgram({ key: 'p-4' }), /Invalid Metal program key/);
});

test('empty constants emitted by shader conversion survive only when referenced', () => {
  const msl = ['using namespace metal;', 'constant float3 _14 = {};', 'constant float3 _141 = {};',
    'fragment float3 source() { return _141; }'].join('\n');
  const result = stageSource(msl, 'frag', 'source');
  assert.doesNotMatch(result, /_14 =/);
  assert.match(result, /constant float3 _141 =/);
});
