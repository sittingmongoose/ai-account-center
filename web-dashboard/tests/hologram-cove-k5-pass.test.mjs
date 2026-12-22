import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { lagoonWater } from '../hologram/worlds/cove-water.js';
import { withK5Settings } from '../hologram/k5.js';

function seaProgram() {
  return withK5Settings({COVEBED:false,COVESEA:true}, () => {
    const root = new THREE.Group();
    lagoonWater({root}, {});
    return programFor(root.getObjectByName('Cove surface'));
  });
}

test('Cove near atmosphere evaluates both gradients under a quad-wide vote before the sky return', () => {
  const program = seaProgram();
  const {vertexShader,fragmentShader} = program;
  assert.match(vertexShader,/flat varying float openSky;[\s\S]+openSky=float\(horizon>\.3 && p\.z< -66\.\);/);
  assert.match(fragmentShader,/smoothstep\(37\.,61\.,-p\.y\):smoothstep\(61\.,243\.,-p\.y\);/);
  assert.match(fragmentShader,/if\(subgroupAny\(horizonLine>0\. \|\| openSky>\.5\)\)[\s\S]+dFdx\(outside\.xy\),oY=dFdy\(outside\.xy\);[\s\S]+if\(openSky>\.5\) return vec4\(at,1\.\);/);
  assert.match(shaderPair(program).frag,/#extension GL_KHR_shader_subgroup_vote : require/);
  const {metal} = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
  const fragment = metal.split('namespace aac_' + program.key + '_f {')[1]?.split('namespace aac_')[0];
  assert.ok(fragment,'selected sea program missing from the archive');
  assert.match(fragment,/if \(quad_any\([^\n]+\)\)[\s\S]+dfdx\([^)]+\);\n[^\n]+dfdy\([^)]+\);/);
});

test('Cove reef gradients still run before the original positive-side fetch gate', () => {
  const {fragmentShader} = seaProgram();
  assert.doesNotMatch(fragmentShader,/aac(?:ViewportHeight|PaneSize)|k5margin/);
  assert.match(fragmentShader,/reefX=dFdx\(reefUV\),reefY=dFdy\(reefUV\);\s+if\(p\.y>24\.\)\{\s+vec4 rf=textureGrad\(shoals,reefUV,reefX,reefY\);/);
  const horizonGate = fragmentShader.indexOf('if(horizonLine<1.)');
  for(const term of ['swell(p*vec2(.013,.027)+drift.zw)', 'dFdx(vec3(bearings', 'vec3 rim=prism(p+g*1.48);']) {
    const index = fragmentShader.indexOf(term);
    assert.ok(index >= 0 && index < horizonGate, term);
  }
});
