import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './hologram-fold.mjs';
import { craftSurface, frameFlockSurface, hawkSurface, solidScenery } from './hologram-clearance.mjs';
import { outline } from './hologram-outline.mjs';
import { exhibit } from '../browser/optics/samples.js';
import { defaults, windowOpening } from '../../hologram/projection.js';

export const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin',seat:{x:0,y:0,z:550}};
export const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin',seat:{x:0,y:260,z:350}};
export const views=[[0,0],[.25,0],[.5,0],[.75,0],[1,0]],turned=[[0,-90],[0,40],[0,180],[1,-60],[1,40],[1,120]];

export const asShown=chart=>chart;
export const fullest=chart=>{
  const beside=({at})=>chart.id==='daily' ? chart.items.filter(item=>item.at===at).length : 1;
  return {...chart,items:chart.items.map(item=>({...item,value:chart.max/beside(item)}))};
};
export const first=count=>chart=>({...chart,items:chart.items.slice(0,count)});

export const hull=(root,node)=>node.visible && [craftSurface(root,node)];
export const aloft=(root,node)=>node.position.y>1.5*node.scale.y && hull(root,node);
export const mate=(root,node)=>node.geometry.instanceCount>1 && [hawkSurface(root,node,{mate:true})];
export const flock=(root,node)=>frameFlockSurface(node);
export const resident=(root,node)=>[hawkSurface(root,node)];
const half=[laptop.widthMm/2,laptop.heightMm/2],opening=windowOpening(laptop);
export const inSight=(root,node,pass)=>node.visible && outline(node,pass,root,half).some(({x,y,lead})=>
  Math.abs(x)<(lead<0 ? opening.halfWidth : half[0]) && Math.abs(y)<(lead<0 ? opening.halfHeight : half[1])) && [craftSurface(root,node)];
function sky(t,{kind,name,config=laptop,surface=hull,begin=40,lap,every,data=asShown,chosen=0}) {
  const {stage,passes,rig}=foldedWorld(t,data(exhibit(kind)),chosen);
  const show=(clock,progress,turn)=>{
    const draw=()=>stage.frame(config,config.seat,1,clock,true,0,{inspect:progress>0,angle:THREE.MathUtils.degToRad(turn)});
    draw();
    stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}};
    draw();
    rig().root.updateMatrixWorld(true);
  };
  return (progress,turn)=>{
    show(begin-1,progress,turn);
    const {root}=rig(),scenery=solidScenery(root,[name]),{unitsPerMm}=passes()[0],scale=root.getWorldScale(new THREE.Vector3()).x;
    let closest={millimetres:Infinity},shown=0;
    for (let clock=begin;clock<begin+lap;clock+=every) {
      show(clock,progress,turn);
      const body=surface(root,root.getObjectByName(name),passes()[0]);
      if (!body) continue;
      shown++;
      const {distance,from}=scenery.distance(...body),millimetres=distance*scale/unitsPerMm;
      if (millimetres<closest.millimetres) closest={millimetres,from,clock};
    }
    return {...closest,shown};
  };
}

export function keepClear(flights) {
  for (const flight of flights) {
    const {name,guest=name,config=laptop,least,from,lap,every,among='everything solid'}=flight;
    test(`${guest} keeps a visible gap to ${among} on the ${config===phone ? 'phone' : 'laptop'}, over its whole way and from every view`,t=>{
      const closest=sky(t,flight),gaps=from.map(([progress,turn])=>({progress,turn,...closest(progress,turn)}));
      t.diagnostic(`${guest}: ${gaps.map(({progress,turn,millimetres,from})=>`${progress}/${turn} ${millimetres.toFixed(1)} ${from}`).join(', ')}`);
      for (const {progress,turn,millimetres,from,clock,shown} of gaps) {
        assert.ok(shown>=.4*lap/every,`${guest} shows itself ${shown} times`);
        assert.ok(millimetres>=least,`${guest} comes within ${millimetres.toFixed(1)} mm of ${from} at ${clock} s, zoom ${progress}, turn ${turn}`);
      }
    });
  }
}
