import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';
import { BoxGeometry, Group, Mesh, MeshBasicMaterial } from 'three';
import { compileProgram } from '../../scripts/hologram/metal/compile.mjs';
import { depthEntry, shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { programLayout, stageSource } from '../../scripts/hologram/metal/shaders-metal.mjs';
import { atlantic } from '../hologram/worlds/atlantic.js';
import * as horizon from '../hologram/worlds/farm-horizon-light.js';
import { squallVolume } from '../hologram/worlds/squall-volume.js';
import { finishMaterial } from '../hologram/worlds/sculpture.js';
import { volcanoEruption } from '../hologram/worlds/volcano-eruption.js';
import { volcanoPlume } from '../hologram/worlds/volcano-plume.js';
import { drawStyle, writesDepth } from '../../ios-app/Renderer/programs.js';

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

test('Metal maps screen-space pixels from the upper left for every shifted cloud step', () => {
  const { geometry, material } = squallVolume({});
  const root = new Group(), releases = [];
  volcanoPlume({ root, release: fn => releases.push(fn) }, {});
  for (const [cloud, before, after] of [
    [material, /cell = mod\(floor\(gl_FragCoord\.xy\),2\.\)/, /cell = mod\(floor\(vec2\(gl_FragCoord\.x, aacViewportHeight - gl_FragCoord\.y\)\),2\.\)/],
    [root.children[0].material, /pixel=uvec2\(gl_FragCoord\.xy\)/, /pixel=uvec2\(vec2\(gl_FragCoord\.x, aacViewportHeight - gl_FragCoord\.y\)\)/],
  ]) {
    const { vert, frag } = shaderPair(cloud);
    assert.match(cloud.fragmentShader, before);
    assert.equal(frag.match(/uniform float aacViewportHeight;/g)?.length, 1);
    assert.match(frag, after);
    assert.doesNotMatch(frag, /gl_FragCoord\.xy/);
    assert.doesNotMatch(vert, /aacViewportHeight/);
  }
  for (const release of releases) release();
  geometry.dispose();
  material.dispose();
});

test('street and snow materials keep distinct Three defines and instancing inputs', () => {
  const street = shaderPair({ ...finishMaterial({}, 'STREET'), instanced: true, instanceColor: true });
  const snow = shaderPair(finishMaterial({}, 'SNOW'));
  assert.match(street.vert, /#define USE_INSTANCING\n/);
  assert.match(street.vert, /in mat4 instanceMatrix;/);
  assert.match(street.vert, /in vec3 instanceColor;/);
  assert.match(street.vert, /uniform vec3 cameraPosition;/);
  assert.match(street.frag, /#define STREET 1/);
  assert.match(street.vert, /opacity=1\.-smoothstep\([^;]*coverDistance\(p\.xz\)\.x\)/);
  assert.match(street.frag, /rgb=mix\([^;]*rgb,opacity\);/);
  assert.doesNotMatch(street.frag, /aacViewportHeight|gl_FragCoord\.xy|discard;/);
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
    assert.ok(frag.includes(`overhead(sky,uv.${channels},dx.${channels},dy.${channels})`));
  }
  assert.equal(frag.match(/textureGrad\(painting,at(?:\+vec2\(\.5,0\.\))?,dx,dy\)/g).length,2);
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

const surface = (fragmentShader, writesDepth, key = 'p5') => compileProgram({ key, vertexShader: 'void main() { gl_Position = vec4(position, 1.); }',
  fragmentShader, defines: {}, instanced: false, instanceColor: false, writesDepth });
const fragmentOut = source => source.slice(source.indexOf('struct p5_f_out'), source.indexOf('};', source.indexOf('struct p5_f_out')));

test('only depth-writing programs declare the readable depth, written after their own main even when a macro renames it', () => {
  const renamed = '#define main inner\nvoid main() { gl_FragColor = vec4(.25); }\n#undef main\nvoid main() { inner(); if (gl_FragCoord.x > 1e9) return; }';
  const writer = surface(renamed, true);
  assert.match(fragmentOut(writer.source), /float4 aacDepth \[\[color\(1\)\]\];/);
  assert.match(writer.source, /out\.aacDepth = float4\(gl_FragCoord\.z\);/);
  assert.match(writer.source, /out\.aacColor = float4\(0\.25\)/);
  assert.equal(writer.readableDepth, true, 'the layout records the compiled readable depth output');
  const plain = surface(renamed, false);
  assert.doesNotMatch(plain.source, /aacDepth|color\(1\)/);
  assert.equal(plain.readableDepth, false);
  const explicit = surface('void main() { gl_FragColor = vec4(1.); gl_FragDepth = .5; }', true);
  assert.match(explicit.source, /out\.aacDepth = float4\(out\.gl_FragDepth\);/);
  const farm = compileProgram({ key: 'p6', vertexShader: horizon.vertexShader, fragmentShader: horizon.fragmentShader, defines: {},
    instanced: false, instanceColor: false, writesDepth: true }).source;
  assert.match(farm, /out\.aacDepth = float4\(out\.gl_FragDepth\);/);
});

test('a draw writes the readable depth exactly when it writes the depth buffer', () => {
  for (const [depthTest, depthWrite, written] of [[true, true, true], [true, false, false], [false, true, false], [false, false, false]]) {
    assert.equal(writesDepth({ depthTest, depthWrite }), written, `depthTest ${depthTest} depthWrite ${depthWrite}`);
  }
});

test('a draw style carries the one depth-write decision and refuses a depth writer whose program has no readable depth output', () => {
  const layout = readableDepth => ({ attributes: [{ name: 'position', location: 0, size: 3 }], readableDepth });
  for (const [depthTest, depthWrite] of [[true, true], [true, false], [false, true], [false, false]]) {
    const mesh = new Mesh(new BoxGeometry(), new MeshBasicMaterial({ depthTest, depthWrite }));
    const style = drawStyle(mesh, layout(true)), written = writesDepth(mesh.material);
    assert.equal(style.writesDepth, written, `depthTest ${depthTest} depthWrite ${depthWrite}`);
    assert.equal(style.depthTest, depthTest);
    assert.equal('depthWrite' in style, false, 'the style holds no second depth-write input');
    if (written) assert.throws(() => drawStyle(mesh, layout(false)), /Depth writer without readable depth/);
    else assert.deepEqual(drawStyle(mesh, layout(false)), style);
  }
});

test('every baked depth-writing style draws with a fragment that outputs the readable depth, as each layout records', () => {
  const { layouts, styles, metal } = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
  const outputs = key => {
    const start = metal.indexOf(`struct ${key}_f_out`);
    return start < 0 ? '' : metal.slice(start, metal.indexOf('};', start));
  };
  for (const [key, { readableDepth }] of Object.entries(layouts)) {
    assert.equal(readableDepth, outputs(key).includes('[[color(1)]]'), `${key} layout matches its Metal output`);
  }
  const writers = styles.filter(style => style.writesDepth);
  assert.ok(writers.length > 0 && writers.length < styles.length, `${writers.length} of ${styles.length} styles write depth`);
  for (const style of writers) assert.ok(layouts[style.key].readableDepth, `${style.key} writes depth with a readable depth output`);
  assert.ok(styles.every(style => !('depthWrite' in style)));
});

test('the depth entry wraps exactly one preprocessed main and refuses anything else', () => {
  assert.equal(depthEntry('void main(void) { x(); }'), 'void aacMain() { x(); }\nvoid main() { aacMain(); aacDepth = vec4(gl_FragCoord.z); }\n');
  assert.match(depthEntry('void main() { gl_FragDepth = .5; }'), /aacDepth = vec4\(gl_FragDepth\);/);
  assert.throws(() => depthEntry('void inner() {}'), /one fragment entry point, found 0/);
  assert.throws(() => depthEntry('void main() {}\nvoid main() {}'), /one fragment entry point, found 2/);
});

test('the plume reads the readable depth as its framebuffer input and keeps no depth sampler', () => {
  const root = new Group();
  volcanoPlume({ root, release: () => {} }, {});
  for (const name of ['Eastern steam', 'Eruption column']) {
    const { material } = root.getObjectByName(name);
    const { frag } = shaderPair(material);
    assert.doesNotMatch(frag, /sampler2D sceneDepth|aacDepth/);
    assert.match(frag, /layout\(input_attachment_index=1,set=2,binding=0\) uniform subpassInput aacScene;/);
    assert.match(frag, /surfaceEnd\(entry,ray,subpassLoad\(aacScene\)\.r\)/);
    const { source } = compileProgram({ ...material, key: 'p7', defines: material.defines, instanced: false, instanceColor: false, writesDepth: false });
    assert.match(source, /float4 aacScene \[\[color\(1\)\]\]/);
    assert.doesNotMatch(source, /sceneDepth|aacDepth/);
  }
  assert.throws(() => shaderPair({ vertexShader: 'void main() {}', fragmentShader: 'uniform sampler2D sceneDepth;\nvoid main() { gl_FragColor = texture(sceneDepth, vec2(.5)); }' }),
    /sceneDepth is read only as texelFetch/);
});
