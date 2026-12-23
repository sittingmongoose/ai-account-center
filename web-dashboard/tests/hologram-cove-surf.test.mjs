import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { volcanoPalms } from '../hologram/worlds/volcano-palms.js';
import { program } from './glsl-float.mjs';

const rate = 60, speed = .29;

function shoreBreak(t, grain) {
  const root = new THREE.Group();
  const light = { eye: { value: new THREE.Vector3(0, 22, 75) } };
  for (const key of ['seconds', 'reveal', 'flare', 'flash']) light[key] = { value: 0 };
  volcanoPalms({ root }, light);
  const mesh = root.getObjectByName('Volcano shore break');
  t.after(() => root.traverse(node => { node.geometry?.dispose(); node.material?.dispose(); }));
  const part = (source, start, end) => {
    const from = source.indexOf(start), to = source.indexOf(end, from);
    assert.ok(from >= 0 && to > from, `the shore break shader still has ${start}`);
    return source.slice(from, to);
  };
  const motion = part(mesh.material.vertexShader, 'mark=traits;', 'gl_Position');
  const shade = part(mesh.material.fragmentShader, 'vec3 fire=', '#include');
  const surf = program([
    'vec4 texture2D(float image,vec2 uv){ return vec4(.5+grain.x*sin(7.*uv.x+3.*uv.y),.5+grain.x*cos(5.*uv.y-2.*uv.x),.5,1.); }',
    `vec3 place(vec3 position,vec4 traits,float seconds){ p=position; ${motion} return p; }`,
    `vec4 carried(vec3 position,vec4 traits,float seconds){ p=position; ${motion} return mark; }`,
    `vec4 shaded(vec3 at,vec4 varied,float seconds){ p=at; mark=varied; ${shade} return gl_FragColor; }`,
  ], { grain, flare: 0, flash: 0, reveal: 1, foam: 0, p: [0, 0, 0], mark: [0, 0, 0, 0], gl_FragColor: [0, 0, 0, 0] });
  const { position, traits } = mesh.geometry.attributes;
  const chosen = new Map();
  for (let i = 0; i < position.count; i++) {
    const x = traits.getX(i), spray = traits.getW(i) > 0;
    const role = spray ? x === 0 && 'spray' : [.25, .5, .75].includes(x) && Math.abs(traits.getY(i) - .5) < .08 && 'band ' + x;
    const key = role && `${role} at phase ${traits.getZ(i).toFixed(4)}`;
    if (key && !chosen.has(key)) chosen.set(key, {
      key, spray, rock: x === .25 && !spray,
      position: [position.getX(i), position.getY(i), position.getZ(i)],
      traits: [x, traits.getY(i), traits.getZ(i), traits.getW(i)],
    });
  }
  return { surf, samples: [...chosen.values()] };
}

function cycle(surf, { position, traits }, contrast = false) {
  const away = [traits[0], traits[1], traits[2] + .5, traits[3]];
  const first = (Math.ceil(traits[2] + 1) - traits[2]) / speed - 2.5 / rate;
  const look = (cell, seconds) => {
    const at = surf.call('place', [position, cell, seconds]);
    const [r, g, b, alpha] = surf.call('shaded', [at, surf.call('carried', [position, cell, seconds]), seconds]);
    return { lift: at[1] - position[1], alpha, foam: alpha * (.2126 * r + .7152 * g + .0722 * b) };
  };
  const track = Array.from({ length: Math.ceil(rate / speed) + 6 }, (_, n) => {
    const seconds = first + n / rate, here = look(traits, seconds), there = contrast ? look(away, seconds) : here;
    return { ...here, crest: here.lift - there.lift, lace: here.alpha - there.alpha };
  });
  const step = key => Math.max(...track.slice(1).map((v, i) => Math.abs(v[key] - track[i][key])));
  const peak = key => Math.max(...track.map(v => v[key]));
  return { lift: step('lift'), foam: step('foam'), alpha: step('alpha'), crest: peak('crest'), lace: peak('lace'), rise: peak('lift'), shown: peak('alpha') };
}

test('the shore break restarts each crash without a frame-to-frame jump in height or foam', t => {
  const { surf, samples } = shoreBreak(t, [.3]);
  assert.ok(samples.filter(s => s.rock).length === 16 && samples.filter(s => s.spray).length >= 16, `${samples.length} surf samples`);
  for (const sample of samples) {
    const { lift, foam, alpha } = cycle(surf, sample);
    assert.ok(lift <= .15, `${sample.key}: height jumps ${lift.toFixed(3)} between frames`);
    assert.ok(foam <= .25 && alpha <= .25, `${sample.key}: foam jumps ${foam.toFixed(3)} (alpha ${alpha.toFixed(3)}) between frames`);
  }
});

test('the shore break still lifts its crest at the rocks, runs a foam band out and throws spray', t => {
  const { surf, samples } = shoreBreak(t, [0]);
  const crests = samples.filter(s => s.rock).map(s => cycle(surf, s, true).crest);
  assert.ok(Math.min(...crests) >= .15 && crests.reduce((a, b) => a + b) / crests.length >= .3, `crest lift ${crests.map(v => v.toFixed(3))}`);
  const bands = new Map();
  for (const sample of samples.filter(s => !s.spray)) bands.set(sample.traits[2], Math.max(bands.get(sample.traits[2]) ?? 0, cycle(surf, sample, true).lace));
  assert.ok(bands.size === 16 && Math.min(...bands.values()) >= .5, `foam band over the open phase ${[...bands.values()].map(v => v.toFixed(3))}`);
  for (const sample of samples.filter(s => s.spray)) {
    const { rise, shown } = cycle(surf, sample);
    assert.ok(rise >= .12 + .9 * sample.traits[3] && shown >= .7, `${sample.key}: spray rises ${rise.toFixed(3)} at alpha ${shown.toFixed(3)}`);
  }
});
