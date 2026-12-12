import test from 'node:test';
import assert from 'node:assert/strict';
import { forest, planting } from '../hologram/worlds/forest.js';
import { cabinX, cabinZ, snowfield } from '../hologram/worlds/snow-valley.js';

function valley() {
  let state = 37986;
  const random = () => (state = (Math.imul(state,1664525)+1013904223)>>>0)/4294967296;
  const points = [];
  const ground = snowfield({
    vertex(x,y,z,color,snow,depth,shade) { return points.push({x,y,z,depth,shade})-1; },
    triangle() {},
  });
  return {points,ground,random,trees:planting(random,ground)};
}

test('Spruce groups overlap in the foreground and leave the chalet and boot trail open',()=>{
  const {trees} = valley();
  const near = trees.filter(tree=>tree.z>13);
  let close = 0, isolated = 0;
  for (const tree of near) {
    const {x,z,h} = tree;
    assert.ok(Math.hypot(x-cabinX,z-cabinZ)>=6);
    for (let step=0;step<17;step+=.25) {
      const trail = cabinX-.91*step+1.43*Math.sin(.48*step);
      assert.ok(Math.hypot(x-trail,z-cabinZ-4.8-step)>.2*h+.3);
    }
    const spacing = Math.min(...near.filter(t=>t!==tree).map(t=>Math.hypot(t.x-x,t.z-z)/(h+t.h)));
    if (spacing<.22) close++;
    if (spacing>.39) isolated++;
  }
  assert.ok(close>30);
  assert.ok(isolated>3);
});

test('Snow lands on upward, loaded boughs with sheltered interiors and exposed forks',()=>{
  const {trees,random,ground} = valley();
  const vertices = [];
  let receivers = 0, exposed = 0, inner = 0;
  forest({
    vertex(x,y,z,rgb,snow,depth,shade) {
      if (rgb[1]>rgb[0] && !snow && shade>.7) exposed++;
      if (snow && shade<.45) inner++;
      return vertices.push({x,z,snow,depth})-1;
    },
    triangle(i,j,k,catchSnow) {
      if (!catchSnow) return;
      const a = vertices[i], b = vertices[j], c = vertices[k];
      assert.ok((b.z-a.z)*(c.x-a.x)>(b.x-a.x)*(c.z-a.z));
      for (const v of [a,b,c]) assert.ok(v.snow>=.24 && v.depth>0);
      receivers++;
    },
  },trees,ground,random);
  assert.ok(receivers>5000);
  assert.ok(inner>1000);
  assert.ok(exposed>1000);
});

test('Mountain cross sections avoid one-cell spikes while the foreground carries uneven snowdrifts',()=>{
  const {points} = valley();
  let ridge = 0, deep = 0, shallow = 0, hollows = 0;
  for (const [i,{x,y,z,depth,shade}] of points.entries()) {
    if (Math.abs(x)>=35) continue;
    if (z< -40 && y>14) {
      const bend = Math.abs(2*y-points[i-1].y-points[i+1].y);
      assert.ok(bend<2.3);
      if (shade<.8) hollows++;
      ridge++;
    }
    if (z>13 && z<38) {
      if (depth>.45) deep++;
      if (depth<.24) shallow++;
    }
  }
  assert.ok(ridge>500 && hollows>30);
  assert.ok(deep>70 && shallow>70);
});
