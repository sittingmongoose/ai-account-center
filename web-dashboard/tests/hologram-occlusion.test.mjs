import assert from 'node:assert/strict';
import test from 'node:test';
import {Matrix4,Vector3,Vector4} from 'three';
import {optics,worldLookup} from '../hologram/optics.js';
import {createProjection} from '../hologram/projection.js';

function projections(){
  const list=[];
  for(const mode of ['flat','duo']){
    for(const [width,height] of [[626,890],[890,626]]){
      for(const [angle,hinge,stripMm,bendRadius] of [[90,.41,0,0],[125.83,.5,0,6.56],[147,.55,3,0],[180,.59,0,0]]){
        for(const [x,y,z] of [[-70,180,240],[-4.915,228.352,142.099],[80,320,480]]){
          const size={width,height,bufferWidth:width*2+1,bufferHeight:height*2+1};
          const passes=createProjection().update({...size,config:{mode,angle,hinge,stripMm,bendRadius},eye:{x,y,z}});
          assert.equal(passes.length,mode==='duo'?2:1);
          list.push({...size,passes});
        }
      }
    }
  }
  return list;
}

function lensProbe(t){
  const frames=[];
  const lens=optics({
    extensions:{has:()=>true},setRenderTarget(){},setScissorTest(){},setViewport(){},
    render(scene){
      const {uniforms,fragmentShader}=scene.children[0].material;
      if(uniforms.depths) frames.push({uniforms,fragmentShader});
    },
  });
  t.after(()=>lens.dispose());
  return (size,level)=>{
    const {passes,bufferWidth,bufferHeight,width,height}=size;
    lens.begin(bufferWidth,bufferHeight,bufferWidth/width,width,height);
    lens.present(passes,.93,.63,level,2.2,true);
    const frame=frames.shift();
    assert.ok(frame&&!frames.length);
    return frame;
  };
}

test('Both projection modes recover position from a depth-only denominator through every pane',()=>{
  const screen=new Vector3();
  for(const {passes,bufferHeight} of projections()){
    for(const pass of passes){
      const m=worldLookup(new Matrix4(),pass,bufferHeight);
      const e=m.elements;
      assert.ok(e[3]===0&&e[7]===0);
      for(const [u,v] of [[0,0],[1,1],[.04,.82],[.5,.5],[.7,.2]]) for(const d of [0,.4,.95,.995,.99999,1]){
        const y=(v*pass.height+pass.y)/bufferHeight;
        const q=new Vector4(u,y,d,1).applyMatrix4(m);
        const w=e[11]*d+e[15];
        assert.ok(w>0&&w===q.w);
        screen.set(q.x/w,q.y/w,q.z/w).project(pass.camera);
        assert.ok(Math.hypot(screen.x-(2*u-1),screen.y-(2*v-1),screen.z-(2*d-1))<2e-9);
      }
    }
  }
});

test('Disabled contact shading has no unconditional depth read or derivative and leaves bloom active',t=>{
  const render=lensProbe(t);
  const size=projections().at(-2);
  for(const level of [.879999,.88,.6,1]){
    const {uniforms,fragmentShader}=render(size,level);
    assert.equal(uniforms.softness.value>0,level>=.88);
    const block=fragmentShader.slice(fragmentShader.indexOf('void main'));
    const guard=block.indexOf('if (softness > 0.');
    const depth=block.indexOf('positionAt(point)');
    const normal=block.indexOf('dFdx(world)');
    assert.ok(guard>=0&&depth>guard&&normal>depth,'Unconditional depth reconstruction while contact shading is disabled');
    assert.ok(block.indexOf('hdr.a > 2.99')>normal);
    assert.equal(block.match(/horizon\(world,/g).length,6);
    assert.ok(block.indexOf('vec3 bloom')>block.lastIndexOf('horizon(world,'));
  }
});

test('A tap crossing the crease uses its own frustum and reconstructs one position',t=>{
  const render=lensProbe(t);
  const cases=projections().filter(x=>x.passes.length===2);
  for(const size of cases){
    const {uniforms,fragmentShader}=render(size,1);
    assert.equal(uniforms.divide.value.x,size.passes[1].height/size.bufferHeight);
    const [top,bottom]=[uniforms.topWorld.value,uniforms.bottomWorld.value];
    assert.ok(!top.equals(bottom));
    for(const i of [0,1]) assert.ok([top,bottom][i].equals(worldLookup(new Matrix4(),size.passes[i],size.bufferHeight)));
    const source=fragmentShader.slice(fragmentShader.indexOf('vec3 positionAt'),fragmentShader.indexOf('float horizon'));
    assert.ok(source.includes('p.y < divide.x ? bottomWorld : topWorld'),'Both world products are expressed before selection');
    assert.ok(source.includes('frame[2].w')&&source.includes('frame[3].w'));
    assert.equal(source.match(/texture2D\(depths,/g)?.length,1);
  }
});
