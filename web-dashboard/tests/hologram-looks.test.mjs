import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { recess } from '../hologram/recess.js';
import { depthGrid } from '../hologram/depth-grid.js';
import * as looks from '../hologram/looks.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const worlds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
const weights={cinematic:[0,0,0],sculpted:[1,0,0],mechanical:[0,1,0],holographic:[0,0,1]};
const eye={x:0,y:314,z:223};
const label=(text,width,height)=>{
  const plate=new THREE.Mesh(new THREE.PlaneGeometry(width,height),new THREE.MeshBasicMaterial({transparent:true,depthWrite:false}));
  plate.userData.text=text;
  return plate;
};

function staged(t,kind) {
  const chart=exhibit(kind), model=assembly(chart,chart.items[0].id,'cinematic',true,label);
  t.after(()=>model.dispose());
  return model;
}

function skins({root,expanded}) {
  const found=new Map();
  for (const top of [root,expanded]) top.traverse(({material})=>{
    if (!material) return;
    const {blending,blendSrc,blendDst,blendSrcAlpha,blendDstAlpha,blendAlpha,transparent,depthWrite,opacity,version}=material;
    found.set(material,{blending,blendSrc,blendDst,blendSrcAlpha,blendDstAlpha,blendAlpha,transparent,depthWrite,opacity,version});
  });
  return found;
}

for (const kind of ['skyline','deck']) {
  test('A new style in '+kind+' keeps the scene that stands there and glides in without a jump',t=>{
    const chart=exhibit(kind), {stage,frame,rig,presented}=foldedWorld(t,chart);
    for (let i=0;i<3;i++) frame(eye);
    const scene=rig().root, worn=()=>presented()[5].look.toArray();
    let last=worn();
    assert.deepEqual(last,weights.cinematic);
    for (const style of ['sculpted','mechanical','holographic','cinematic']) {
      stage.set(chart,chart.items[0].id,style,true,'style');
      let frames=0;
      do {
        frame(eye);
        assert.equal(rig().root,scene,style+' built the scene again');
        const now=worn();
        assert.ok(now.every((weight,i)=>weight>=0 && weight<=1 && Math.abs(weight-last[i])<.08),`${style}: ${last} then ${now}`);
        last=now;
      } while (++frames<90 && stage.changing);
      assert.deepEqual(last,weights[style]);
      assert.ok(frames>20 && frames<30,`${style} took ${frames} pictures`);
    }
  });
}

test('A style chosen while another one glides in goes on from the look on the glass',t=>{
  const chart=exhibit('stack'), {stage,frame,rig,presented}=foldedWorld(t,chart);
  frame(eye);
  const scene=rig().root, worn=()=>presented()[5].look.toArray();
  stage.set(chart,chart.items[0].id,'holographic',true,'style');
  for (let i=0;i<12;i++) frame(eye);
  const middle=worn();
  assert.ok(middle[2]>.2 && middle[2]<.8,`${middle}`);
  stage.set(chart,chart.items[0].id,'sculpted',true,'style');
  frame(eye);
  assert.ok(worn().every((weight,i)=>Math.abs(weight-middle[i])<.08),`${middle} then ${worn()}`);
  while (stage.changing) frame(eye);
  assert.deepEqual(worn(),weights.sculpted);
  assert.equal(rig().root,scene);
});

test('A style that also changes the brightness still brings its own scene',t=>{
  const chart=exhibit('stack'), {stage,frame,rig}=foldedWorld(t,chart);
  frame(eye);
  const scene=rig().root;
  stage.set(chart,chart.items[0].id,'mechanical',false,'style');
  for (let i=0;i<3;i++) frame(eye);
  assert.notEqual(rig().root,scene);
  assert.equal(rig().dark,false);
});

for (const kind of worlds) {
  test('In '+kind+' a look knows the readings from the scenery, and every material comes back as it was',t=>{
    const model=staged(t,kind), before=skins(model), wardrobe=looks.wardrobe(), seen=new Set();
    model.expanded.visible=true;
    const roles=new Map();
    for (const top of [model.root,model.expanded]) top.traverse(node=>{ if (node.material) roles.set(node,looks.roleOf(node)); });
    for (const target of model.targets.keys()) target.traverse(node=>{
      if (!node.material) return;
      const {transparent,blending,depthWrite}=before.get(node.material);
      if (!transparent || blending===THREE.NoBlending) assert.equal(roles.get(node),'chart',node.name);
      else if (blending===THREE.NormalBlending && !depthWrite) assert.equal(roles.get(node),'sign',node.name);
    });
    wardrobe.dress(model);
    const worn=skins(model);
    for (const top of [model.root,model.expanded]) top.traverseVisible(node=>{
      if (!node.material) return;
      const role=roles.get(node), was=before.get(node.material), is=worn.get(node.material);
      seen.add(role);
      if (role==='none') return;
      assert.equal(is.blending,THREE.CustomBlending,node.name);
      assert.deepEqual([is.transparent,is.depthWrite,is.opacity],[was.transparent,was.depthWrite,was.opacity],node.name);
      assert.equal(role==='chart',!was.transparent || was.blending===THREE.NoBlending,node.name);
    });
    assert.ok(seen.has('sign') && seen.has('none') && seen.size>2,[...seen].join());
    wardrobe.putBack();
    for (const [material,state] of skins(model)) assert.deepEqual(state,before.get(material),material.name);
  });
}

test('Frame, floor and grid around the scene take no part in a look',()=>{
  for (const {mesh,dispose} of [recess(),depthGrid()]) {
    looks.castRoles(mesh);
    assert.equal(looks.roleOf(mesh),'none');
    dispose();
  }
  const loose=new THREE.Mesh(new THREE.PlaneGeometry(),new THREE.MeshBasicMaterial({transparent:true,depthWrite:false}));
  assert.equal(looks.roleOf(loose),'none');
});

test('A pixel and its depth lead back to the place in the scene, on both renderers',()=>{
  const root=new THREE.Group(), camera=new THREE.PerspectiveCamera(31,.7,20,3000);
  root.position.set(-4,12,-30);
  root.rotation.set(.3,-.2,.1);
  root.scale.setScalar(1.7);
  root.updateMatrixWorld(true);
  camera.position.set(14,230,410);
  camera.lookAt(0,0,-20);
  camera.updateMatrixWorld(true);
  const model={root,targets:new Map(),phase:{ground:-3,depthShift:.2}}, pane=looks.pattern(), look=looks.lookOf('mechanical');
  const pass={camera,width:900,height:640,y:320}, rows=1280;
  for (const fromTop of [false,true]) {
    looks.measure(pane,{look,model},pass,rows,fromTop);
    assert.deepEqual(pane.look.toArray(),weights.mechanical);
    assert.equal(pane.ground,-3);
    assert.ok(pane.eye.clone().applyMatrix4(root.matrixWorld).distanceTo(camera.position)<1e-6);
    for (const place of [[0,0,0],[31,22,-14],[-40,3,18],[12,-3,-61]]) {
      const spot=new THREE.Vector3(...place), shown=spot.clone().applyMatrix4(root.matrixWorld).project(camera);
      const x=(shown.x+1)/2*pass.width, up=pass.y+(shown.y+1)/2*pass.height;
      const back=new THREE.Vector4(x,fromTop ? rows-up : up,(shown.z+1)/2,1).applyMatrix4(pane.frame);
      assert.ok(new THREE.Vector3(back.x,back.y,back.z).divideScalar(back.w).distanceTo(spot)<1e-4,`${place} from ${fromTop ? 'top' : 'bottom'}`);
    }
  }
});

const metalOf=glsl=>glsl
  .replace(/\b(out|inout) (\w+) (\w+)/g,'thread $2 &$3')
  .replace(/sampler2D depths/g,'Depths depths')
  .replace(/Pane pane/g,'constant FinishPane &pane')
  .replace(/\bvec([234])\b/g,'float$1').replace(/\bivec([234])\b/g,'int$1').replace(/\bbvec([234])\b/g,'bool$1')
  .replace(/\binversesqrt\b/g,'rsqrt')
  .replace(/(?<![\w.])(\d+)?\.(\d+)?(e-?\d+)?(?![\w.])/g,(_,whole='0',part='0',power='')=>`${whole}.${part}${power}f`)
  .replace(/(?<![\w.])(\d+e-?\d+)(?![\w.])/g,'$1f')
  .replace(/^  (?=\w[^;]*\) \{)/gm,'  static ')
  .replace(/^  /gm,'')
  .replace(/^((?:  )+)/gm,'$1$1')
  .trim();

test('The browser and the app dress a picture with the same words',()=>{
  const metal=readFileSync(new URL('../../ios-app/AAC/Metal/MetalFinish.metal',import.meta.url),'utf8').replaceAll('\r\n','\n');
  const start=metal.indexOf('static float greatest('), end=metal.indexOf('\n\nconstant int2 dressTile');
  assert.ok(start>0 && end>start);
  assert.equal(metal.slice(start,end),metalOf(looks.dressing));
});
