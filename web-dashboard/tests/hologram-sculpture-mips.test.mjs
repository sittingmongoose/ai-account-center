import test from 'node:test';
import assert from 'node:assert/strict';
import { RepeatWrapping } from 'three';
import { surfaceMap } from '../hologram/worlds/textures.js';
import { finishMaterial } from '../hologram/worlds/sculpture.js';

function footprint(phase, step, repeats, width, periodic) {
  const bearing = t => Math.atan2(Math.sin(t * 2 * Math.PI), Math.cos(t * 2 * Math.PI)) / 6.283185 + .5;
  const delta = bearing(phase + step) - bearing(phase);
  const local = periodic ? delta - Math.round(delta) : delta;
  return Math.abs(local * repeats * width);
}

for (const [mode, plate, repeats, width] of [['SNOW','sunrise',1,2048],['STREET','metropolitan',2,1983]]) {
  test(mode + ' reflections keep the same footprint on both sides of the sky seam', () => {
    const mat = finishMaterial({ textures:{acquire:surfaceMap} },mode);
    const map = mat.uniforms.sky.value;
    assert.equal(map.name,plate);
    assert.equal(map.wrapS,RepeatWrapping);
    const source = mat.fragmentShader.replace(/\s/g,'');
    const corrected = source.includes('du-=round(du);');
    for (const direction of [-1,1]) for (const px of [1,2.7,15,90]) {
      const step = direction * px / (width * repeats);
      const crossing = footprint(.5-step/2,step,repeats,width,corrected);
      const adjacent = footprint(.5+step/2,step,repeats,width,corrected);
      assert.ok(Math.abs(crossing - px)<.001, 'a ' + px + ' texel step covers ' + crossing + ' texels at the seam');
      assert.equal(adjacent,footprint(.5+step/2,step,repeats,width,false));
    }
    assert.ok(source.includes('vec2du=vec2(dFdx(u),dFdy(u));'));
    assert.ok(source.includes('vec2dx=vec2(du.x,dFdx(h)),dy=vec2(du.y,dFdy(h));'));
    assert.ok(source.includes('textureGrad(sky,uv,dx,dy)'));
    assert.doesNotMatch(source,/texture2D\(sky,/);
    assert.ok(source.indexOf('du-=round(du);') < source.indexOf('if(polish>.1)'));
    assert.ok(source.includes('du*=2.;'));
    mat.dispose();
    map.dispose();
    mat.uniforms.grain.value.dispose();
  });
}

