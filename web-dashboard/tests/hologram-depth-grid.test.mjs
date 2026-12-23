import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { devices } from './browser/optics/devices.js';
import { defaults } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';

const kinds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];
const eye={x:0,y:260,z:350};
const view=name=>({...defaults,auto:true,tabletop:true,gentle:true,reference:'margin',seat:devices[name].seat,...devices[name].config});
const views={folded:view('Duo'),window:view('Mac'),flat:view('Unfolded')};
const keys=['transparent','blending','forceSinglePass'];

function open(t,kind) {
  const glass=tabletop();
  t.after(()=>{ for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays]) { geometry.dispose(); material.dispose(); } });
  const {scene,stage,rig}=foldedWorld(t,exhibit(kind),0,'cinematic',{},glass.update);
  let clock=10;
  return {scene,rig,sheets:[glass.mesh,glass.reference,...glass.overlays],
    show(name,grid) {
      const config={...views[name],grid};
      assert.ok(stage.frame(config,config.seat ?? eye,1,clock+=.02,true,20,{}));
    },
    grid:()=>scene.getObjectByName('Depth grid'),
    solids() {
      const found=[];
      for (const top of [rig().root,rig().expanded]) top.traverseVisible(node=>{ if (node.material) found.push(node); });
      return found;
    },
  };
}

const drawnAfter=(a,b)=>Number(a.material.transparent)-Number(b.material.transparent) || a.renderOrder-b.renderOrder;
const lawful=node=>[node.name,node.renderOrder,node.layers.mask,...keys.map(key=>node.material[key])];

for (const kind of kinds) {
  test('In '+kind+' the grid lies on the ground, beneath everything that stands on it, in every position',t=>{
    const {show,grid,solids}=open(t,kind);
    for (const name of Object.keys(views)) for (const chosen of ['lines','dots']) {
      show(name,chosen);
      const mesh=grid(), ground=solids().filter(node=>node.userData.beneath), standing=solids().filter(node=>!node.userData.beneath);
      assert.ok(mesh.visible && ground.length>0 && standing.length>10,name);
      assert.equal(mesh.material.uniforms.dots.value,Number(chosen==='dots'));
      for (const node of ground) assert.ok(drawnAfter(node,mesh)<0,`${node.name} comes after the grid, ${name}`);
      for (const node of standing) assert.ok(drawnAfter(node,mesh)>0,`${node.name || node.parent.name} comes before the grid, ${name}`);
      const own=new Set(ground.map(({material})=>material));
      for (const node of standing) assert.ok(!own.has(node.material),`${node.name} wears the ground`);
    }
  });

  test('In '+kind+' the grid leaves everything on its side of the border and of all that one sees through',t=>{
    const {show,solids,sheets}=open(t,kind);
    const pairs=()=>{
      const standing=solids().filter(({parent,userData})=>!userData.beneath && !parent.userData.beneath);
      const clear=[...sheets,...standing.filter(({material})=>material.transparent && material.blending!==THREE.NoBlending)];
      return standing.flatMap((node,i)=>clear.map((sheet,k)=>[i,node.name || node.parent.name,k,sheet.name,Math.sign(drawnAfter(node,sheet))].join(' ')));
    };
    for (const name of Object.keys(views)) {
      show(name,'off');
      const before=pairs();
      assert.ok(before.length>100,name);
      show(name,'lines');
      const now=new Set(pairs());
      assert.equal(now.size,before.length,name);
      assert.deepEqual(before.filter(pair=>!now.has(pair)),[],name);
    }
  });

  test('In '+kind+' the grid costs nothing until it is asked for and leaves every order and material as it found them',t=>{
    const {show,grid,solids}=open(t,kind), plain={};
    for (const name of Object.keys(views)) {
      show(name,'off');
      assert.ok(!grid()?.visible,name);
      plain[name]=solids().map(lawful);
    }
    for (const [from,to] of [['folded','folded'],['folded','flat'],['flat','window'],['window','folded'],['flat','flat']]) {
      show(from,'lines');
      show(to,'dots');
      show(to,'off');
      assert.ok(!grid().visible);
      assert.deepEqual(solids().map(lawful),plain[to],`${from} to ${to}`);
    }
  });

  test('In '+kind+' the grid moves things in the order once and then leaves them alone',t=>{
    const {show,solids}=open(t,kind);
    for (const name of Object.keys(views)) {
      show(name,'lines');
      show(name,'lines');
      let moves=0;
      const watched=solids();
      for (const node of watched) {
        let value=node.renderOrder;
        Object.defineProperty(node,'renderOrder',{configurable:true,enumerable:true,get:()=>value,set(next){ moves+=next!==value; value=next; }});
      }
      for (let i=0;i<4;i++) show(name,'lines');
      for (const node of watched) Object.defineProperty(node,'renderOrder',{configurable:true,enumerable:true,writable:true,value:node.renderOrder});
      assert.equal(moves,0,name);
    }
  });
}
