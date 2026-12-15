import * as THREE from 'three';
import { tramway } from '../hologram/worlds/alpine-tram.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import { forest, planting } from '../hologram/worlds/forest.js';
import { cabinX, cabinZ, snowfield } from '../hologram/worlds/snow-valley.js';
import { boughClearance, stationX, stationZ, spanX, spanZ } from '../hologram/worlds/lift-clock.js';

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

test('The cable car passes all loaded and windblown spruce tips in both directions',()=>{
  const {trees,random,ground} = valley();
  const {mesh,tram,update}=tramway(THREE,{});
  const {component}=mesh.geometry.attributes;
  let width=0, base=0, reach=0;
  for(let i=0;i<component.count;i++){
    if(![2,3].includes(component.getW(i)))continue;
    width=Math.max(width,Math.abs(component.getZ(i)));
    base=Math.min(base,component.getY(i)-.045*Math.abs(component.getX(i)));
    reach=Math.max(reach,Math.abs(component.getX(i))+.045*Math.abs(component.getY(i)));
  }
  update(10);
  const low=tram.value.clone();
  update(25);
  const high=tram.value.clone();
  const tangent=high.clone().sub(low);
  const span=Math.hypot(tangent.x,tangent.z);
  const ux=tangent.x/span, uz=tangent.z/span;
  const tips=[],crowns=[];
  forest({
    vertex(x,y,z,rgb,snow,depth,shade,flex){
      const sway=1.35*(flex?.[2]??0);
      const top=y+depth+.38*(flex?.[1]??0);
      const along=(x-low.x)*ux+(z-low.z)*uz;
      const side=(z-low.z)*ux-(x-low.x)*uz;
      return tips.push({along,side,sway,top})-1;
    },
    triangle(i,j,k){
      const tri=[tips[i],tips[j],tips[k]];
      if([1,-1].some(sign=>tri.every(p=>sign*p.side-.5*p.sway>width+.05)))return;
      crowns.push({
        start:Math.min(...tri.map(p=>p.along-1.1*p.sway))-reach-.1,
        end:Math.max(...tri.map(p=>p.along+1.1*p.sway))+reach+.1,
        top:Math.max(...tri.map(p=>p.top))
      });
    }
  },trees,ground,random);
  let gap=Infinity;
  for(let frame=0;frame<=32*64;frame++){
    update(frame/64);
    const {x,y,z}=tram.value;
    const at=(x-low.x)*ux+(z-low.z)*uz;
    for(const crown of crowns){
      if(at>=crown.start && at<=crown.end)gap=Math.min(gap,y+base-crown.top);
    }
  }
  assert.ok(Number.isFinite(gap) && gap>.3,`Cable car clearance: ${gap}`);
});

test('Only the stretch between the lift stations and the cabin overhang can trim a spruce', () => {
  for(const t of [-.28,-.12,1.12,1.28]){
    assert.equal(boughClearance(stationX-spanX*t,stationZ+spanZ*t,8),Infinity);
  }
  for(const t of [-.03,0,.5,1,1.03]){
    assert.ok(Number.isFinite(boughClearance(stationX-spanX*t,stationZ+spanZ*t,8)));
  }
  const {trees}=valley();
  for(const {h} of trees) assert.ok(h>=1.5);
  const offTrack=trees.find(({x,z})=>Math.hypot(x-42.69,z-22.31)<.02);
  assert.ok(Math.abs(offTrack.h-2.96)<.01);
});
