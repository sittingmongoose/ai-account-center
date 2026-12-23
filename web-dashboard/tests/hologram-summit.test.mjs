import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix4, Vector3 } from 'three';
import { caption } from '../hologram/inscription.js';
import { alpineLabel } from '../hologram/worlds/alpine-trace.js';
import { captionKey } from '../../ios-app/Renderer/labels.js';
import { defaults } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { functionSource, program } from './glsl-float.mjs';

const items = [14,23,85,18,65,22,100,5,45,77,7,15].map((value,at)=>({
  id:'v'+at,at,end:at+1,value,text:value+'M',label:'An interval of several hours',series:'A',state:'measured',
}));
const trend = {id:'trend',kind:'ribbon',unit:'tokens',items,max:100};

function resize({stage,size},width,height,top,bottom) {
  Object.assign(size,{width,height,bufferWidth:2*width,bufferHeight:2*height,top,bottom});
  stage.resize();
}

function draw(world,config,eye,angle=0,inspect=false,delta=16) {
  assert.ok(world.stage.frame(config,eye,1,2,true,delta,{angle,inspect}));
  world.scene.updateMatrixWorld(true);
  return world.passes()[0].camera;
}

function check(world,chosen) {
  const {scene,size,stage,display} = world;
  const camera = world.passes()[0].camera;
  const label = scene.getObjectByName('Summit enamel').parent;
  const p = new Vector3();
  const {width,height} = label.geometry.parameters;
  const inverse = new Matrix4().copy(label.matrixWorld).invert();
  const origin = camera.position.clone().applyMatrix4(inverse);
  const ahead = Boolean(world.passes()[0].opening);
  let covered=0,crest=-Infinity,foot=Infinity;
  for (const name of ['Alpine ridge','Summit trace']) for (const mesh of scene.getObjectsByProperty('name',name)) {
    const {position} = mesh.geometry.attributes;
    const local = new Matrix4().multiplyMatrices(inverse,mesh.matrixWorld);
    const eye = new Matrix4().multiplyMatrices(camera.matrixWorldInverse,mesh.matrixWorld).premultiply(camera.projectionMatrix);
    for (let i=0;i<position.count;i++) {
      const {y:edge}=p.fromBufferAttribute(position,i).applyMatrix4(eye);
      crest=Math.max(crest,edge);
      p.fromBufferAttribute(position,i).applyMatrix4(local);
      p.lerp(origin,p.z/(p.z-origin.z));
      if (Math.abs(p.x)<width/2) foot=Math.min(foot,edge);
      if (Math.abs(p.x)<width/2 && Math.abs(p.y)<height/2) covered++;
    }
  }
  assert.equal(covered,0,covered+' ice and trace vertices behind the caption');
  assert.ok(label.visible && label.layers.test(camera.layers) && label.material.opacity>0);
  assert.ok(label.userData.text.includes(chosen.text));
  assert.ok(label.scale.x>=1);
  assert.equal(label.renderOrder<scene.getObjectByName('Rescue helicopter').renderOrder,ahead,'the helicopter flies over a caption that stands on the snow');
  const plate=label.getObjectByName('Summit enamel');
  for (let i=0;i<4;i++) {
    p.fromBufferAttribute(plate.geometry.attributes.position,i).applyMatrix4(plate.matrixWorld);
    assert.ok(p.z>=0,'The backing crosses the base at z='+p.z);
    p.fromBufferAttribute(label.geometry.attributes.position,i).applyMatrix4(label.matrixWorld);
    const [x,y]=display(p);
    const {y:side}=p.project(camera);
    assert.ok(ahead ? side<foot : side>crest,JSON.stringify({ahead,side,foot,crest}));
    assert.ok(x>0 && x<1 && y*size.height>size.top && y*size.height<size.bottom,JSON.stringify({x,y,size}));
  }
  if (!stage.inspected) assert.equal(stage.point(...display(label.getWorldPosition(p)))?.item.id,chosen.id);
  return label;
}

for (const index of [0,6]) test('The glacier caption clears the ice for '+(index?'a high reading':'a low reading'),t=>{
  const world=foldedWorld(t,trend,index);
  resize(world,720,960,140,720);
  draw(world,defaults,new Vector3(0,260,350));
  check(world,items[index]);
});

test('A tracked caption stays planted through a lean, follows its summit on replay and retains its pick and leader buffers',t=>{
  const world=foldedWorld(t,trend);
  const {stage,scene,display}=world;
  const ridge=scene.getObjectByName('Alpine ridge');
  const leader=scene.getObjectByName('Summit leader');
  const {position}=leader.geometry.attributes;
  const p=new Vector3();
  for (const size of [[393,852,96,643],[1280,620,90,475]]) {
    resize(world,...size);
    const config={...defaults,window:true,eyeY:0,eyeZ:350,widthMm:size[0]/5,heightMm:size[1]/5};
    const xs=[];
    let fixed,version;
    for (const eye of [[0,0,350],[-55,42,180],[55,-42,180],[55,42,530],[-55,-42,530],[0,0,350]]) {
      draw(world,config,new Vector3(...eye),.4);
      const label=check(world,items[0]);
      const center=label.getWorldPosition(new Vector3());
      fixed??=center;
      assert.ok(center.distanceTo(fixed)<1e-8);
      xs.push(display(center)[0]);
      assert.ok(leader.visible);
      version??=position.version;
      assert.equal(position.version,version);
      const anchor = new Vector3(70*(.5/items.length-.5),.6+.314*items[0].value,-16+.33*22).applyMatrix4(ridge.matrixWorld);
      assert.ok(p.fromBufferAttribute(position,0).applyMatrix4(leader.matrixWorld).distanceTo(anchor)<.00001);
      assert.ok(p.fromBufferAttribute(position,1).applyMatrix4(leader.matrixWorld).distanceTo(center)<.00001);
      assert.equal(stage.point(...display(anchor))?.item.id,items[0].id);
    }
    assert.ok(Math.max(...xs)-Math.min(...xs)>.001);
  }
  const sphere=leader.geometry.boundingSphere;
  const trace=scene.getObjectByName('Summit trace');
  const {mark,position:points}=trace.geometry.attributes;
  const selected=mark.array.findIndex((value,i)=>i%3===0 && value===2)/3;
  assert.ok(selected>=0);
  const previous=position.version;
  for (const progress of [.32,.67,1]) {
    stage.frame(defaults,new Vector3(0,260,350),progress,2,true,16,{angle:.15});
    scene.updateMatrixWorld(true);
    const marker=new Vector3().fromBufferAttribute(points,selected)
      .lerp(p.fromBufferAttribute(points,selected+3),.5).applyMatrix4(trace.matrixWorld);
    assert.ok(p.fromBufferAttribute(position,0).applyMatrix4(leader.matrixWorld).distanceTo(marker)<.00001);
    assert.equal(leader.geometry.boundingSphere,sphere);
    assert.equal(leader.geometry.attributes.position,position);
    for (let i=0;i<2;i++) assert.ok(sphere.distanceToPoint(p.fromBufferAttribute(position,i))<1e-6);
  }
  assert.ok(position.version>previous);
});

test('The selected caption clears every lane after reselection on a folded display',t=>{
  const chart=exhibit('ribbon');
  const chosen=chart.items.at(-1);
  chosen.label='A long interval on the calendar';
  const world=foldedWorld(t,chart);
  const {stage,scene}=world;
  const ridges=scene.getObjectsByProperty('name','Alpine ridge');
  assert.ok(stage.set(chart,chosen.id,'cinematic',true,'selection'));
  const plate=scene.getObjectByName('Summit enamel');
  const label=plate.parent;
  assert.equal(label.userData.text,chosen.series+' · '+chosen.text);
  for (const eye of [{x:-70,y:210,z:180},{x:70,y:255,z:260}]) {
    world.frame(eye,30,125,3,{x:0,y:240,z:220});
    check(world,chosen);
  }
  const after=scene.getObjectsByProperty('name','Alpine ridge');
  assert.equal(after.length,ridges.length);
  ridges.forEach((ridge,i)=>assert.equal(after[i],ridge));
});

test('The enamel follows the text through off-axis chalet entry, hold and return',t=>{
  const world=foldedWorld(t,trend,6);
  const {stage,scene}=world;
  const plate=scene.getObjectByName('Summit enamel');
  const label=plate.parent;
  resize(world,1280,620,90,475);
  const window={...defaults,window:true,tabletop:true,eyeY:0,eyeZ:550,widthMm:256,heightMm:124};
  for (const [config,eye] of [[defaults,new Vector3(46,199,433)],[window,new Vector3(-55,42,550)]]) {
    draw(world,config,eye);
    check(world,items[6]);
    for (let step=0;step<5;step++) {
      const camera=draw(world,config,eye,0,true,64);
      const shown=stage.inspected<.08;
      assert.equal(label.layers.test(camera.layers),shown);
      assert.equal(plate.layers.test(camera.layers),shown);
      assert.equal(label.material.opacity>0,shown);
      if (shown) check(world,items[6]);
    }
    assert.ok(stage.inspected>=.08);
    for (const x of [-50,50]) {
      eye.x=x;
      draw(world,config,eye,0,true,500);
      assert.equal(stage.inspected,1);
      assert.equal(label.material.opacity,0);
      assert.equal(plate.material.opacity,0);
    }
    draw(world,config,eye,0,false,500);
    assert.equal(stage.inspected,0);
    check(world,items[6]);
  }
});

test('The folded caption stays in place and above the ice through a low retreat and a left reversal',t=>{
  const world=foldedWorld(t,trend);
  for (const [y,z,opening] of [[314,223,134.06],[246,190,130.78],[260,350,126.5]]) {
    const seat={x:0,y,z};
    for (const yaw of [0,45,180,300]) {
      let fixed;
      for (const [x,dy,dz] of [[0,0,0],[-115,-60,130],[-115,-36,0],[-115,36,0],[115,60,-70],[0,0,0]]) {
        world.frame({x,y:y+dy,z:z+dz},yaw,opening,0,seat);
        const label=check(world,items[0]);
        fixed??=label.matrixWorld.clone();
        assert.ok(fixed.equals(label.matrixWorld),'Head travel moved the folded caption');
      }
    }
  }
});

test('When the eye moves beyond the seated range the caption still clears the ice and the frame',t=>{
  const world=foldedWorld(t,trend);
  const seat={x:0,y:170,z:290};
  for (const y of [170,150,110,150,170]) {
    world.frame({x:-70,y,z:420},0,108.356,0,seat);
    check(world,items[0]);
  }
});

test('The summit backing stays above the base during a low orbit on a narrow display',t=>{
  const world=foldedWorld(t,trend);
  resize(world,393,852,96,643);
  for (const eye of [[0,260,350],[-70,180,240],[-70,290,240],[70,180,240]]) {
    draw(world,defaults,new Vector3(...eye));
    check(world,items[0]);
  }
});

test('The backing clears the pedestal at both limits of a tight manual orbit',t=>{
  const world=foldedWorld(t,trend);
  resize(world,393,852,96,643);
  for (const x of [-88,-70,0,70,88]) {
    draw(world,defaults,new Vector3(x,125,180));
    check(world,items[0]);
  }
});

test('A flat orbit keeps the summit caption over the same ground point',t=>{
  const world=foldedWorld(t,trend);
  resize(world,720,960,140,720);
  let fixed;
  for (const eye of [[0,260,350],[-70,230,490],[-70,290,240],[0,260,240],[70,230,240],[0,260,350]]) {
    draw(world,defaults,new Vector3(...eye));
    const center=check(world,items[0]).getWorldPosition(new Vector3());
    fixed??=center;
    assert.ok(fixed.distanceTo(center)<1e-8,'The caption moved with the orbit');
  }
});

test('Summit captions leave space inside the enamel in both renderers without truncating either row',t=>{
  const previous=Object.getOwnPropertyDescriptor(globalThis,'document');
  t.after(()=>{
    if (previous) Object.defineProperty(globalThis,'document',previous);
    else delete globalThis.document;
  });
  const lines=[];
  const ctx={
    beginPath(){},roundRect(){},fill(){},strokeText(){},
    measureText(text){return {width:text.length*parseInt(this.font.split(' ')[1],10)*.6};},
    fillText(text,x,y,width){lines.push({text,x,width});},
  };
  Object.defineProperty(globalThis,'document',{configurable:true,value:{
    createElement:()=>({getContext:()=>ctx}),
  }});
  for (const label of ['', 'An interval of several hours']) {
    const item={...items[0],label};
    const spec=alpineLabel(trend,item,'#ffd271');
    const key=JSON.parse(captionKey(...spec));
    const view=caption(...spec);
    const {width,height}=view.material.map.image;
    const words=label?[item.text,label]:[item.text];
    const printed=lines.splice(0);
    assert.deepEqual(printed.map(line=>line.text),words);
    for (const line of printed) {
      const margin=line.x-line.width/2;
      assert.ok(margin>=.2*height/words.length,'Only '+margin+' pixels of clearance inside the enamel');
      assert.equal(line.x,width/2);
    }
    assert.equal(key.background,0);
    assert.deepEqual(key.lines.concat(key.secondary??[]),words);
    assert.equal(key.width,width);
    assert.equal(key.height,height);
    view.geometry.dispose();
    view.material.map.dispose();
    view.material.dispose();
  }
});

test('A setup that names no screen size places the summit label like one that names the usual size',t=>{
  const {mode:_,widthMm,heightMm,hinge,...rest} = {...defaults,mode:'duo',auto:true,tabletop:true,angle:125.7,bendRadius:3.1*360/(54.3*Math.PI)};
  const [named,unnamed] = [{mode:'duo',...rest,widthMm,heightMm,hinge},{mode:'duo',...rest}].map(config=>{
    const world = foldedWorld(t,exhibit('ribbon'));
    world.stage.frame(config,new Vector3(-5,395,406),1,5,true,500,{angle:0});
    return [...world.scene.getObjectByName('Summit leader').geometry.attributes.position.array];
  });
  assert.ok(named.every(Number.isFinite));
  assert.deepEqual(unnamed,named);
});

test('The ring on the chosen summit stays whole where interpolation rounds its tag by one step',t=>{
  const {scene}=foldedWorld(t,trend);
  const {fragmentShader}=scene.getObjectByName('Summit trace').material;
  const st=[0,0], type=[0,0,1];
  const trace=program([
    functionSource(fragmentShader.replace(/^\s*#include.*$/gm,''),'main'),'vec4 shown() { return gl_FragColor; }',
  ],{st,type,excess:0,stepFace:0,seconds:2,overlook:1,dominant:1,density:.4,color:[.9,.5,.2],gl_FragColor:[0,0,0,0]},{fwidth:()=>.03});
  function shown(radius,bead,state=0) {
    st[0]=radius;
    type[0]=bead;
    type[1]=state;
    trace.call('main',[]);
    return trace.call('shown',[]);
  }
  const below=2-2**-23, above=2+2**-22;
  for (const radius of [0,.2,.45,.57,.7,.8]) for (const state of [0,1]) {
    for (const bead of [below,above]) assert.deepEqual(shown(radius,bead,state),shown(radius,2,state),`tag ${bead} at ${radius}`);
    for (const near of [1-2**-24,1+2**-23]) assert.deepEqual(shown(radius,2,near),shown(radius,2,1),`state ${near} at ${radius}`);
  }
  assert.ok(shown(.57,2)[3]>.9 && shown(.57,1)[3]<.7,`ring ${shown(.57,2)[3]}, dot ${shown(.57,1)[3]}`);
});
