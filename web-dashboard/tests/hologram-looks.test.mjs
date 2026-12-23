import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setFlagsFromString } from 'node:v8';
import { runInNewContext } from 'node:vm';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { recess } from '../hologram/recess.js';
import { depthGrid } from '../hologram/depth-grid.js';
import * as looks from '../hologram/looks.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const worlds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
const lands={columns:['Prairie and wagon road','Prairie shelterbelts'],ribbon:['Outer range','Snowfields'],ring:['Distant volcanic ridges'],
  stack:['Painted cliffs','Painted dunes','Painted ledge']};
const firm=new Set(['chart','land','frame']);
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
      assert.equal(firm.has(role),!was.transparent || was.blending===THREE.NoBlending,node.name);
    });
    assert.deepEqual([...roles].filter(([,role])=>role==='land').map(([{name}])=>name).sort(),lands[kind] ?? []);
    assert.ok(seen.has('sign') && seen.has('none') && seen.size>2,[...seen].join());
    wardrobe.putBack();
    for (const [material,state] of skins(model)) assert.deepEqual(state,before.get(material),material.name);
  });
}

setFlagsFromString('--expose_gc');
const collect=runInNewContext('gc');

function pageWorld(t,chart,style) {
  const clothes=looks.wardrobe();
  const {stage,frame,presented}=foldedWorld(t,chart,0,style,{},undefined,label,
    {surround:undefined,dress:clothes.dress,undress:clothes.putBack});
  return {stage,model:()=>presented()[5].model,frame(spread=0,grid='off') {
    if (presented()) presented()[6].grid=grid;
    frame(eye,0,134.06,0,eye,10,true,spread);
  }};
}

for (const kind of worlds) {
  test('On the page in '+kind+' a look and the grid go on and come off in any order',t=>{
    const chart=exhibit(kind), {stage,frame,model}=pageWorld(t,chart,'cinematic'), found={};
    frame();
    const steps=[['cinematic','off'],['sculpted','off'],['sculpted','lines'],['cinematic','lines'],['mechanical','lines'],['mechanical','off'],
      ['holographic','dots'],['holographic','lines'],['cinematic','off'],['cinematic','dots'],['sculpted','off'],['cinematic','off']];
    for (const [style,grid] of steps) {
      stage.set(chart,chart.items[0].id,style,true,'style');
      do frame(0,grid); while (stage.changing);
      const worn=style!=='cinematic', states=[...skins(model()).values()].map(({version,...state})=>state);
      assert.deepEqual(states,found[worn+(grid==='off' ? '' : ' grid')]??=states,`${style}, grid ${grid}`);
    }
    const marked=states=>states.filter((_,at)=>found.true[at].blending===THREE.CustomBlending).map(({transparent,...mark})=>mark);
    assert.deepEqual(marked(found['true grid']),marked(found.true));
    for (const other of ['true','false grid','false']) assert.notDeepEqual(found['true grid'],found[other],other);
  });
}

function partsOf({root,expanded}) {
  const parts=new Set();
  for (const top of [root,expanded]) top.traverse(node=>{
    if (node!==root && node!==expanded) parts.add(node);
    if (node.material) parts.add(node.material);
    for (const {array,data} of [node.geometry?.index,...Object.values(node.geometry?.attributes ?? {}),node.instanceMatrix].filter(Boolean))
      parts.add(array ?? data.array);
  });
  return parts;
}

function leftBehind() {
  const old=[];
  return {
    during(model,change) {
      const before=partsOf(model());
      change();
      const after=partsOf(model());
      for (const part of before) if (!after.has(part)) old.push(new WeakRef(part));
    },
    async check() {
      await new Promise(setImmediate);
      collect();
      const kept=old.map(ref=>ref.deref()).filter(Boolean), held={nodes:0,materials:0,megabytes:0};
      for (const part of kept) {
        if (part.isObject3D) held.nodes++;
        else if (part.isMaterial) held.materials++;
        else held.megabytes+=part.byteLength/2**20;
      }
      assert.ok(old.length>500,`${old.length} parts replaced`);
      assert.deepEqual(held,{nodes:0,materials:0,megabytes:0});
    },
  };
}

for (const style of ['cinematic','sculpted','mechanical','holographic']) {
  test('On the page '+style+' lets go of every scene that new readings replace',async t=>{
    const chart=exhibit('ring'), {stage,frame,model}=pageWorld(t,chart,style), old=leftBehind();
    frame();
    for (let round=1;round<=6;round++) old.during(model,()=>{
      const items=chart.items.map(item=>({...item,value:item.value+round}));
      stage.set({...chart,items},items[0].id,style,true,'refresh');
      frame();
    });
    await old.check();
  });

  test('On the page '+style+' lets go of every part that a selection replaces, and comes off without a trace',async t=>{
    const chart=exhibit('stack'), worn=pageWorld(t,chart,style), plain=pageWorld(t,chart,'cinematic'), old=leftBehind();
    for (const {frame} of [worn,plain]) frame(1);
    const {root}=worn.model();
    const select=({stage,frame},item,look)=>{
      stage.set(chart,item.id,look,true,'selection');
      frame(1);
    };
    for (let round=1;round<=30;round++) {
      const item=chart.items[round%chart.items.length];
      old.during(worn.model,()=>select(worn,item,style));
      select(plain,item,'cinematic');
    }
    assert.equal(worn.model().root,root);
    await old.check();
    worn.stage.set(chart,chart.items[30%chart.items.length].id,'cinematic',true,'style');
    do for (const {frame} of [worn,plain]) frame(1); while (worn.stage.changing);
    const states=({model})=>[...skins(model()).values()].map(({version,...state})=>state);
    assert.deepEqual(states(worn),states(plain));
  });
}

test('A material thrown away while a look is on gets its own state back and can be worn again',t=>{
  const model=staged(t,'deck'), before=skins(model), wardrobe=looks.wardrobe();
  wardrobe.dress(model);
  const worn=[...before].filter(([skin,{blending}])=>skin.blending!==blending);
  assert.ok(worn.length>4,`${worn.length}`);
  const own=()=>{ for (const [skin,state] of skins(model)) assert.deepEqual(state,before.get(skin),skin.name); };
  for (const [skin] of worn) skin.dispose();
  own();
  wardrobe.dress(model);
  for (const [skin,{blending}] of worn) assert.notEqual(skin.blending,blending,skin.name);
  wardrobe.putBack();
  own();
});

function surface(bend,size,steps,smooth=true) {
  const geometry=new THREE.PlaneGeometry(size,size,steps,steps), {position}=geometry.attributes;
  for (let i=0;i<position.count;i++) position.setZ(i,bend(position.getX(i),position.getY(i)));
  const cut=smooth ? geometry : geometry.toNonIndexed();
  cut.computeVertexNormals();
  return new THREE.Mesh(cut,new THREE.MeshStandardMaterial());
}

test('Land is what is meant to be rounder than its triangles; fine, flat and sharply cut bodies keep their edges',()=>{
  const hills=(x,y)=>9*Math.sin(x/14)*Math.cos(y/17);
  assert.equal(looks.roleOf(surface(hills,200,20)),'land');
  assert.equal(looks.roleOf(surface(hills,200,20,false)),'none','cut facets');
  assert.equal(looks.roleOf(surface(hills,200,200)),'none','fine triangles');
  assert.equal(looks.roleOf(surface(()=>0,200,4)),'none','a flat floor');
  assert.equal(looks.roleOf(new THREE.Mesh(new THREE.BoxGeometry(40,40,40),new THREE.MeshStandardMaterial())),'none','a box');
  const reading=surface(hills,200,20);
  reading.userData.reads=true;
  assert.equal(looks.roleOf(reading),'chart');
});

test('Glass and its frame are told from the scene by the group they hang in, and no light or air on them is',()=>{
  const sheet=new THREE.Group(), plate=(changes={})=>new THREE.Mesh(new THREE.PlaneGeometry(9,9),new THREE.MeshBasicMaterial(changes));
  const clear={transparent:true,depthWrite:false};
  const parts=[plate(),plate(clear),plate({...clear,blending:THREE.AdditiveBlending})];
  sheet.userData.frames=true;
  sheet.add(...parts);
  assert.deepEqual(parts.map(looks.roleOf),['frame','glass','light']);
  assert.deepEqual([plate(),plate(clear),plate({...clear,blending:THREE.AdditiveBlending})].map(looks.roleOf),['none','air','light']);
});

test('Floor and grid around the scene leave the mark of what they lie on, and what covers it leaves its own',()=>{
  const wardrobe=looks.wardrobe(), root=new THREE.Group(), expanded=new THREE.Group();
  const lying=[recess(),depthGrid()], cloud=new THREE.Mesh(new THREE.PlaneGeometry(),new THREE.MeshBasicMaterial({transparent:true,depthWrite:false}));
  const alpha=({material:{blendSrcAlpha,blendDstAlpha}})=>[blendSrcAlpha,blendDstAlpha];
  root.add(cloud,...lying.map(({mesh})=>mesh));
  for (const {mesh} of lying) mesh.visible=true;
  wardrobe.dress({root,expanded});
  for (const {mesh} of lying) {
    assert.equal(looks.roleOf(mesh),'stain');
    assert.deepEqual(alpha(mesh),[THREE.ZeroFactor,THREE.OneFactor]);
  }
  assert.equal(looks.roleOf(cloud),'air');
  assert.deepEqual(alpha(cloud),[THREE.ZeroFactor,THREE.OneMinusSrcAlphaFactor]);
  wardrobe.putBack();
  for (const {dispose} of lying) dispose();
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

const metalOf=(glsl,number,mark)=>glsl
  .replace(/\b(out|inout) (\w+) (\w+)/g,'thread $2 &$3')
  .replace(/sampler2D depths/g,'Depths depths').replace(/sampler2D carved/g,'texture2d<half> carved')
  .replace(/Pane pane/g,'constant FinishPane &pane')
  .replace(/\bfloat\b(?!>)/g,number).replace(/\bvec([234])\b/g,number+'$1')
  .replace(/\bivec([234])\b/g,'int$1').replace(/\bbvec([234])\b/g,'bool$1')
  .replace(/\binversesqrt\b/g,'rsqrt').replace(/\bpow\b/g,'powr')
  .replace(/(?<![\w.])(\d+)?\.(\d+)?(e-?\d+)?(?![\w.])/g,(_,whole='0',part='0',power='')=>`${whole}.${part}${power}${mark}`)
  .replace(/(?<![\w.])(\d+e-?\d+)(?![\w.])/g,'$1'+mark)
  .replace(/^  (?=\w[^;]*\) \{)/gm,'  static ').replace(/^  (?=static [^\n]*\bDepths\b)/gm,'  template <typename Depths>\n  ')
  .replace(/^  /gm,'')
  .replace(/^((?:  )+)/gm,'$1$1')
  .trim();

const appText=name=>readFileSync(new URL('../../ios-app/AAC/Metal/'+name,import.meta.url),'utf8').replaceAll('\r\n','\n');

test('The browser and the app dress a picture with the same words',()=>{
  const metal=appText('MetalFinish.metal'), start=metal.indexOf('static half greatest('), end=metal.indexOf('\n\n[[max_total_threads_per_threadgroup(512)]]\nkernel void finishRelief(');
  assert.ok(start>0 && end>start);
  assert.equal(metal.slice(start,end),metalOf(looks.clothing,'half','h')+'\n\n'+metalOf(looks.tracing,'float','f'));
});

test('The browser and the app know the same roles and give each the same mark',()=>{
  const role=appText('LandscapePipelines.swift').split('enum LandscapeRole')[1].split('func fits')[0];
  const named=text=>text.split(', ').map(name=>name.replace('.',''));
  const [cases,mark]=role.split('var mark: Float? {');
  assert.deepEqual(named(cases.match(/case (.+)/)[1]).sort(),looks.roles.filter(name=>name!=='none').sort());
  const given=[...mark.matchAll(/case (.+): (.+)/g)].flatMap(([,names,value])=>named(names).map(name=>[name,value==='nil' ? undefined : Number(value)]));
  assert.deepEqual(Object.fromEntries(given.filter(([,value])=>value!==undefined)),looks.marks);
  assert.deepEqual(given.filter(([,value])=>value===undefined).map(([name])=>name).sort(),['light','stain']);
});
