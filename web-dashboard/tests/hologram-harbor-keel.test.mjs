import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { createWorld } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

function harborRows(t,tabletop) {
  const config = {...defaults,mode:'duo',tabletop,angle:tabletop?134.06:defaults.angle};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,top:104,bottom:765};
  let scene;
  const stage = createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(root){scene=root;}, measure:()=>size, begin(){},
    draw(){}, present(){}, dispose(){},
  });
  t.after(()=>stage.dispose());
  const chart = exhibit('beams');
  stage.resize();
  stage.set(chart,chart.items[3].id,'cinematic',true,'entry');
  const berths = scene.getObjectsByProperty('name','Mooring berth');
  assert.equal(berths.length,9);
  const frame = progress=>assert.ok(stage.frame(config,{x:0,y:314,z:223},progress,10,true,16,{angle:0}));
  return {berths,frame};
}

function parts(berth) {
  const lift = berth.parent.position.y, m = new THREE.Matrix4(), out = [];
  for (let i=0;i<berth.count;i++) {
    berth.getMatrixAt(i,m);
    const e = m.elements, reach = .5*(Math.abs(e[1])+Math.abs(e[5])+Math.abs(e[9]));
    out.push({top:lift+e[13]+reach,bottom:lift+e[13]-reach});
  }
  return {lift,keel:out[0].bottom,parts:out};
}

function footed(parts) {
  return parts.flatMap((p,i)=>Math.abs(p.bottom+.23)<1e-5 ? [i] : []);
}

test('Berths resting on the water keep every under-deck part below the keel, past the deck end too',t=>{
  const {berths,frame} = harborRows(t,false);
  frame(1);
  for (const berth of berths) {
    const {lift,keel,parts:all} = parts(berth);
    assert.equal(lift,0);
    assert.ok(keel<0);
    assert.equal(footed(all).length,28);
    for (const {top} of all) assert.ok(top>=0 || top<=keel,`part top ${top} lies between the keel ${keel} and the waterline`);
  }
});

test('Raised berths still carry their supports from the foot to the deck, and the supports follow the hoist without a jump',t=>{
  const {berths,frame} = harborRows(t,true);
  const sweep = [0,.004,.008,.012,.016,.02,.024,.028,.032,.036,.04,.045,.05,.056,.062,.07,.08,.1,.15,.3,.6,1];
  const trace = berths.map(()=>[]);
  frame(0);
  const posts = berths.map(berth=>footed(parts(berth).parts));
  for (const ids of posts) assert.equal(ids.length,28);
  for (const progress of sweep) {
    frame(progress);
    berths.forEach((berth,i)=>{
      const {lift,keel,parts:all} = parts(berth);
      trace[i].push({lift,keel,tops:posts[i].map(j=>all[j].top)});
    });
  }
  for (const rows of trace) {
    const last = rows.at(-1);
    assert.ok(last.lift>16.8);
    assert.ok(Math.max(...last.tops)>=last.keel,'a raised pile reaches the deck keel');
    for (let k=1;k<rows.length;k++) {
      const step = Math.abs(rows[k].lift-rows[k-1].lift);
      rows[k].tops.forEach((top,j)=>{
        assert.ok(Math.abs(top-rows[k-1].tops[j])<=2*step+1e-5,`support ${j} jumps ${top-rows[k-1].tops[j]} for a hoist step of ${step}`);
      });
    }
  }
});
