import assert from 'node:assert/strict';
import test from 'node:test';
import {Group} from 'three';
import {boulevard} from '../hologram/worlds/boulevard.js';

const root=new Group();
const {cars}=boulevard({root,phase:{time:{value:0}},animate(){},tick(){}});
const mist=root.getObjectByName('Boulevard mist');
const {part,position,uv}=mist.geometry.attributes;
const shader=mist.material.fragmentShader;
const vec3=(x,y,z)=>({x,y,z});
const mix=(a,b,t)=>t?b:a;
const lamp=shader.match(/vec3 lamp = (mix\([^;]+);/)?.[1];
const side=shader.match(/float side = (i==0[^;]+);/)?.[1];
const profile=shader.match(/const float glintHeight = (.+);\s*float shift = (.+);/);
const expression=shader.match(/vec3 l = (vec3\([^;]+);/)[1];
const incident=Function('vec3','mix','c','i','rear','sight','const lamp='+lamp+',side='+side+',glintHeight='+profile?.[1]+',shift='+profile?.[2]+';return '+expression).bind(null,vec3,mix);

function sources(rear){
  const samples=[];
  for(const [index,{dx,dz}] of cars.entries()){
    const bulbs=[];
    let plane;
    for(let k=0;k<part.count;k+=4){
      if(part.getX(k)!==index+1) continue;
      const sign=rear?-1:1;
      const x=position.getX(k),z=position.getZ(k);
      const along=sign*(x*dx+z*dz),side=sign*(-x*dz+z*dx);
      if(part.getY(k)===5 && along>0) bulbs.push([along,position.getY(k),side]);
      if(part.getY(k)===(rear?10:8)) plane=[along-uv.getX(k),position.getY(k),side-uv.getY(k)];
    }
    assert.equal(bulbs.length,2);
    for(const [x,y,z] of bulbs) samples.push(vec3(x-plane[0],y+plane[1],z-plane[2]));
  }
  return samples;
}

for(const rear of [false,true]){
  test((rear?'Red tail':'White front')+' glints reach the reflected lamp center on every route',()=>{
    const lamps=sources(rear);
    assert.equal(lamps.length,24);
    let worst=0;
    for(const source of lamps){
      for(const along of [.9,1.4,2,3]) for(const side of [-.35,0,.35]){
        const c={x:source.x+source.y*along,y:source.z+source.y*side};
        const l=incident(c,source.z>0?0:1,+rear,{x:along,y:side});
        const miss=Math.hypot(l.x+l.y*along,l.z+l.y*side);
        worst=Math.max(worst,miss);
        assert.ok(l.y>0 && c.x>.42 && c.x<2.1);
      }
    }
    assert.ok(worst<1e-5,'glint misses the reflected source by '+worst);
  });
}

test('Left and right lights stay distinct, wetness, footprint and road limits still apply',()=>{
  for(const rear of [0,1]){
    const headOn={x:0,y:0};
    const left=incident({x:1,y:0},0,rear,headOn),right=incident({x:1,y:0},1,rear,headOn);
    assert.ok(left.z>.45 && left.z<.61 && right.z===-left.z);
    assert.ok(left.x<-.9);
    assert.equal(left.y,.56);
  }
  assert.match(shader,/glint\(l,v,span,rise,wet\)/);
  assert.match(shader,/headlamps\([^;]+\)\*roadLight/);
  assert.match(shader,/wet\*=standingWater\(depthAt\(paving,clock\)\)/);
  assert.match(shader,/gl_FragColor = vec4\(tint,alpha\*fade\)/);
});
