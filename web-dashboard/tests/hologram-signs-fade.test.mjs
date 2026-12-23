import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { laptop, phone, shown } from './fixtures/hologram-flights.mjs';
import { phonePositions } from './fixtures/hologram-letters.mjs';

const second=60,beat=1000/second,steepest=.25,furthest=12,pointMm=.165;
const own=new THREE.Matrix4(),slot=new THREE.Matrix4(),spot=new THREE.Vector3();
const strides=(from,to,count)=>Array.from({length:Math.round(count)+1},(_,i)=>from+(to-from)*i/Math.round(count));

function signsOf({rig,passes}) {
  const nodes=[],{root,phase}=rig();
  root.traverse(node=>{
    if (node.material && (node.userData.overlay || node.userData.text!==undefined || node.isLine)) nodes.push(node);
  });
  return ()=>nodes.map(node=>{
    const [{camera,width,seatDepth,unitsPerMm}]=passes(),{opacity,uniforms}=node.material;
    let drawn=node.layers.test(camera.layers);
    for (let part=node;part;part=part.parent) drawn&&=part.visible;
    own.copy(node.matrixWorld);
    if (node.isInstancedMesh) {
      node.getMatrixAt(0,slot);
      own.multiply(slot);
    }
    const {x,y,z}=spot.setFromMatrixPosition(node.matrixWorld).applyMatrix4(camera.matrixWorldInverse),near=(seatDepth ? seatDepth/unitsPerMm : camera.projectionMatrix.elements[0]*width*phase.pointsPerPixel*pointMm/2)/-z;
    return {name:node.userData.text ?? (node.name || node.type),weight:drawn ? (uniforms?.opacity?.value ?? opacity)*Math.cbrt(Math.abs(own.determinant()/root.matrixWorld.determinant())) : 0,x:x*near,y:y*near};
  });
}

function watch(view,look,course) {
  const pictures=course.map(moment=>{
    view.follow(...moment,beat);
    return look();
  });
  const full=pictures[0].map((_,i)=>Math.max(...pictures.map(picture=>picture[i].weight),Number.MIN_VALUE));
  let step={by:0},hop={by:0};
  pictures.slice(1).forEach((picture,n)=>picture.forEach((sign,i)=>{
    const before=pictures[n][i],told={name:sign.name,at:course[n+1].map(value=>+value.toFixed(2)).join(' / ')};
    const by=Math.abs(sign.weight-before.weight)/full[i],moved=sign.weight && before.weight ? Math.hypot(sign.x-before.x,sign.y-before.y) : 0;
    if (by>step.by) step={by,...told};
    if (moved>hop.by) hop={by:moved,...told};
  }));
  assert.ok(step.by<=steepest,`"${step.name}" changes by ${step.by.toFixed(2)} of itself in one picture at ${step.at}`);
  assert.ok(hop.by<=furthest,`"${hop.name}" hops by ${hop.by.toFixed(0)} mm in one picture at ${hop.at}`);
  return pictures.map(picture=>picture.map(({weight},i)=>weight/full[i]));
}

const zoomed=['ribbon','heat','beams','stack','skyline'];
for (const [device,config,kinds] of [['Mac',laptop,zoomed],['Duo',phone,[...zoomed,'ring']]]) test(`Every sign leaves and returns softly while the ${device} zooms`,t=>{
  for (const kind of kinds) {
    const view=shown(t,{kind,config});
    view.show(46,0,0);
    const look=signsOf(view);
    for (const [from,to,seconds] of [[0,1,1.36],[1,0,.94]]) {
      const pictures=watch(view,look,strides(from,to,seconds*second).map((zoom,i)=>[46+i/second,zoom,0])),[wide,close]=from ? [pictures.at(-1),pictures[0]] : [pictures[0],pictures.at(-1)];
      assert.ok(wide.some(weight=>weight===1) && close.every(weight=>weight===0),`${kind} keeps its signs close up or has none from afar`);
    }
  }
});

const [narrow,pane]=phonePositions.iPhone;
const upright={config:{...narrow,seat:{x:0,y:260,z:350}},pane,data:chart=>({...chart,items:chart.items.map(item=>({...item,label:'claude-sonnet-5-6-20261104'}))})};
for (const {kind,place=kind,world={},away,seconds} of [{kind:'skyline',away:46.5,seconds:.15},{kind:'ring',away:9,seconds:.3},{kind:'ring',place:'ring, between the edges of a phone,',world:upright,away:99,seconds:.3}]) {
  test(`In ${place} a turned sign fades at its place and appears nowhere at once`,t=>{
    const view=shown(t,{kind,...world});
    view.show(46,0,-180);
    const pictures=watch(view,signsOf(view),strides(-180,180,4*second).map((turn,i)=>[46+i/second,0,turn]));
    assert.ok(pictures[0].some((_,i)=>pictures.some(picture=>picture[i]===0) && pictures.some(picture=>picture[i]===1)),'no sign ever fades');
  });

  test(`In ${place} a sign finishes its fade while the clock stands still, then the picture rests as if drawn anew`,t=>{
    const view=shown(t,{kind,...world});
    view.show(46,0,0);
    const look=signsOf(view),byHand=strides(0,away,away/1.5).map(turn=>[46,0,turn]),patience=Math.round(seconds*second)+3;
    watch(view,look,byHand);
    assert.ok(view.restless(),'nothing is left to fade when the hand stops');
    watch(view,look,Array.from({length:patience},()=>byHand.at(-1)));
    assert.ok(!view.restless(),`the fade lasts longer than ${patience} pictures`);
    const rested=look();
    view.show(80,0,away);
    look().forEach(({name,weight},i)=>assert.ok(Math.abs(weight-rested[i].weight)<1e-6,`"${name}" rests at ${rested[i].weight.toFixed(3)} instead of ${weight.toFixed(3)}`));
  });
}
