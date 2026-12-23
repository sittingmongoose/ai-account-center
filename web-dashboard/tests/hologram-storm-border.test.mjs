import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { controlsHidden, laptop } from './fixtures/hologram-flights.mjs';
import { exhibit } from './browser/optics/samples.js';
import { windowOpening } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { smallStorm } from '../../ios-app/Renderer/volume.js';
import { functionSource, program } from './glsl-float.mjs';

const {halfWidth,halfHeight}=windowOpening(laptop),half=[laptop.widthMm/2,laptop.heightMm/2];
const turns=[-150,-120,-90,-60,-30,0,30,60,90,120,150,180],close=4,grazing=.5;

function border(across,up) {
  const pixels=[];
  for (let i=0;i<across;i++) for (let j=0;j<up;j++) {
    const x=2*(i+.5)/across-1,y=2*(j+.5)/up-1;
    if (Math.abs(x)*half[0]>halfWidth || Math.abs(y)*half[1]>halfHeight) pixels.push([x,y]);
  }
  return pixels;
}

function drawnDepth({material:{fragmentShader,uniforms}},{projectionMatrix:{elements:p},matrixWorldInverse:{elements:v}}) {
  const main=fragmentShader.slice(fragmentShader.lastIndexOf('void main()'));
  const shader=program([functionSource(fragmentShader,'entersAt'),main.replace('void main()','float depthAt(vec3 entry,vec4 gl_FragCoord)').replace('body();','').replace('gl_FragDepth=','return ')],
    {viewer:uniforms.viewer.value.toArray(),projectionMatrix:{mat:[...p]},viewMatrix:{mat:[...v]}});
  const extent=-v[14],lift=uniforms.panel.value.w,away=extent-extent*lift/(extent+lift),sheet=.5+.5*(p[14]/away-p[10]);
  return (x,y)=>{
    const {x:a,y:b,z:c}=new THREE.Vector4((x+p[8])/p[0]*extent,(y+p[9])/p[5]*extent,-extent,1).applyMatrix4(uniforms.sight.value);
    return shader.call('depthAt',[[a,b,c],[0,0,sheet,1]]);
  };
}

function prairie(t) {
  const {scene,stage,passes,rig,size}=foldedWorld(t,exhibit('columns')),glass=tabletop(),small=smallStorm.drawn;
  Object.assign(size,controlsHidden);
  stage.resize();
  t.after(()=>{ smallStorm.drawn=small; });
  return (turn,inspect,drawn)=>{
    smallStorm.drawn=drawn;
    assert.ok(stage.frame(laptop,laptop.seat,1,8,true,500,{inspect,angle:THREE.MathUtils.degToRad(turn)}));
    glass.update(scene,passes(),laptop,size,rig(),0,0);
    scene.updateMatrixWorld(true);
    const [{camera,glassDistance}]=passes(),{root}=rig(),storm=root.getObjectByName('Supercell'),body=root.getObjectByName('Supercell over the border'),solids=[];
    root.traverse(node=>{ if (node.userData.twin && node.material.depthWrite) solids.push(node); });
    body.onBeforeRender({getCurrentViewport:to=>to.set(0,0,size.bufferWidth,size.bufferHeight)},scene,camera);
    const ray=new THREE.Raycaster(),depthAt=drawnDepth(body,camera);
    const first=nodes=>{
      const hits=[];
      for (const node of nodes) (node.isInstancedMesh ? THREE.InstancedMesh : THREE.Mesh).prototype.raycast.call(node,ray,hits);
      return hits.reduce((nearest,hit)=>hit.distance<(nearest?.distance ?? Infinity) ? hit : nearest,null);
    };
    const spot=new THREE.Vector3(),depthOf=distance=>.5+.5*ray.ray.at(distance,spot).project(camera).z;
    return {solids,body,root,look(x,y) {
      ray.setFromCamera({x,y},camera);
      const hit=first([storm]);
      if (!hit || -hit.face.normal.clone().transformDirection(storm.matrixWorld).dot(ray.ray.direction)<grazing) return null;
      const glass=glassDistance/-ray.ray.direction.clone().transformDirection(camera.matrixWorldInverse).z,solid=first(solids),runsOut=solid?.distance<glass;
      const drawn=depthAt(x,y),covers=distance=>drawn<depthOf(distance);
      return {front:Math.min(hit.distance,glass),bare:covers(glass),solid:runsOut ? solid : null,covers};
    }};
  };
}

for (const [size,drawn] of [['small',true],['full',false]]) test(`Over the border the ${size} storm covers what stands behind it and nothing that stands before it, from every side`,t=>{
  const show=prairie(t),counted={bare:0,behind:0,before:0};
  for (const inspect of [false,true]) for (const turn of turns) {
    const {look}=show(turn,inspect,drawn);
    for (const [x,y] of border(61,41)) {
      const seen=look(x,y),from=`${inspect ? 'close' : 'wide'}, turned ${turn} degrees, at ${x.toFixed(2)}, ${y.toFixed(2)}`;
      if (!seen) continue;
      const {front,bare,solid,covers}=seen;
      assert.ok(bare,`the bare border hides the storm, ${from}`);
      assert.ok(!covers(front-close) && covers(front+close),`the storm does not begin where its smoke does, ${from}`);
      counted.bare+=!solid;
      if (!solid || Math.abs(solid.distance-front)<close) continue;
      const behind=solid.distance>front;
      counted[behind ? 'behind' : 'before']++;
      assert.equal(covers(solid.distance),behind,`${solid.object.name} ${behind ? 'cuts off a storm that stands before it' : 'is hidden by a storm behind it'}, ${from}`);
    }
  }
  t.diagnostic(`${counted.bare} places on the bare border, ${counted.behind} with land behind the storm, ${counted.before} with land before it`);
  assert.ok(counted.bare>400 && counted.behind>400 && counted.before>4,JSON.stringify(counted));
});

test('The storm over the border is drawn after every solid that runs out and before the chart',t=>{
  const {solids,body,root}=prairie(t)(-90,false,true),chart=[];
  root.traverse(node=>{ if (node.material && node.userData.crosses && !node.userData.roams) chart.push(node); });
  assert.ok(solids.length>5 && chart.length>5);
  for (const {name,renderOrder} of solids) assert.ok(renderOrder<body.renderOrder,name);
  for (const {name,renderOrder} of chart) assert.ok(renderOrder>body.renderOrder,name);
});
