import assert from 'node:assert/strict';
import test from 'node:test';
import {Group,Vector3} from 'three';
import {alley} from '../hologram/worlds/alley.js';
import {ramp} from '../hologram/worlds/motion-phase.js';

const root=new Group(),lights=[new Vector3(0,1.4,1)];
alley({root,style:'cinematic',phase:{time:{value:0}},exhibit:{items:lights},prepareView(){}},lights);
const shader=root.getObjectByName('Rain polished flagstones').material.fragmentShader;
const channels=shader.match(/vec2 channels\(vec2 p\)\{([^]+?)\n  }/)[1];
const measure=Function('smoothstep','p','const abs=Math.abs,vec2=(x,y)=>({x,y});'+channels.replaceAll('float ','const ')).bind(null,ramp);
const material=shader.match(/float gutter=lanes.x\+lanes.y;([^]*?)float depression=/)[1];
const code=material.replaceAll('vec2 ','let ').replaceAll(/fleck\([^;]*?\)\.(rg|gr)/g,'sample.$1').replace('flow=flow.yx','flow=sample.gr-.5');
const scalar=Function('lanes','sample','const clock=0,chips={xy:0},vec2=()=>0,p={yx:0},mix=(a,b,t)=>a+(b-a)*t;'+code+'return flow;');
const motion=shader.match(/vec2 motion=([^;]+);/)[1];
const moving=Function('flow','gutter','water','return '+motion);
const sample=(x,y,field,water)=>{
  const lanes=measure({x,y});
  const gutter=lanes.x+lanes.y;
  const component=(rg,gr)=>moving(scalar(lanes,{rg,gr}),gutter,water);
  return [component(...field),component(field[1],field[0])];
};

test('A wet stone crossing either end or either side of the cross channel keeps its reflected coordinates',()=>{
  let peak=0;
  for(const dir of [-1,1]) for(const values of [[.125,.875],[.82,.29],[.72,.72]]) for(const water of [0,.4,1]){
    for(const at of [d=>sample(-1+dir*(14+d),19,values,water),d=>sample(-1,19+dir*(3.02+d),values,water)]){
      const [u,v]=at(-1e-5),[s,t]=at(1e-5);
      peak=Math.max(peak,Math.hypot((u-s)*.55*640,(v-t)*1.29*400));
    }
  }
  assert.ok(peak<.0001,'cross channel moves a stationary reflection by '+peak+' texels');
});

test('The two current directions keep their full strength inside the channels and on wet granite',()=>{
  const field=[.125,.875];
  for(const [x,y,sign,gutter] of [[-1,19,1,1],[38.1,9,-1,1],[0,10,-1,0]]){
    for(const water of [0,.5,1]){
      const [a,b]=sample(x,y,field,water);
      const expected=.375*sign*(.052*gutter+.004*water);
      assert.ok(Math.abs(a-expected)<1e-9&&Math.abs(b+expected)<1e-9);
    }
  }
});
