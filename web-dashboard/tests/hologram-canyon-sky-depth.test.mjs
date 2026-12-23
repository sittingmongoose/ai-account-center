import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const seat = new Vector3(.279,226.632,144.13);
const folds = [100,110,124.8481,135,150];
const turns = [0,28,90,180,294];

function canyonSky(t,gentle) {
  const view = foldedWorld(t,exhibit('stack'),0,'cinematic',{gentle});
  view.size.top = 64;
  view.size.bottom = 810;
  view.stage.resize();
  return (eye,turn,fold) => {
    view.frame(eye,turn,fold,0,seat,7.61);
    let sky;
    view.scene.traverse(o=>{if(o.material?.uniforms?.skyAxis) sky ??= o.material.uniforms;});
    const angle = (fold-90)*Math.PI/180;
    const normal = new Vector3(0,Math.sin(angle),Math.cos(angle));
    const depth = 1/sky.skyAxis.value.length()-eye.dot(normal);
    const bearing = point => {
      const ray = point.clone().sub(eye);
      return ray.addScaledVector(sky.skyOffset.value,-(ray.y*sky.skyAxis.value.x+ray.z*sky.skyAxis.value.y)).normalize();
    };
    return {normal,depth,bearing};
  };
}

function glass(eye,point,normal) {
  const ray = point.clone().sub(eye);
  return ray.multiplyScalar(-eye.dot(normal)/ray.dot(normal)).add(eye);
}

test('gentle tabletop canyon sky holds its painted ranges to 1.2 mm of travel for a 16 mm lean on a fixed plane',t=>{
  const frame = canyonSky(t,true);
  for (const fold of folds) for (const turn of turns) {
    const {normal,depth} = frame(seat,turn,fold);
    const ranges = new Vector3(6,51*normal.z,-51*normal.y).addScaledVector(normal,-depth);
    const toRanges = ranges.clone().sub(seat.clone().setX(0)).normalize();
    for (const step of [new Vector3(1,0,0),normal.clone().negate()]) {
      const lean = [-8,8].map(s=>seat.clone().addScaledVector(step,s));
      for (const eye of lean) {
        const view = frame(eye,turn,fold);
        assert.ok(Math.abs(view.depth-depth)<1e-9,`${fold}/${turn} plane moved ${view.depth-depth}`);
        assert.ok(view.bearing(ranges).distanceTo(toRanges)<1e-9,`${fold}/${turn} ranges warped`);
      }
      if (step.x) {
        const travel = glass(lean[0],ranges,normal).distanceTo(glass(lean[1],ranges,normal));
        assert.ok(travel>1.19 && travel<=1.2+1e-9,`${fold}/${turn} travel ${travel}`);
      }
    }
    assert.ok(depth>0 && depth<32,`${fold}/${turn} depth ${depth}`);
  }
});

test('measured canyon sky keeps its 32 mm horizon plane at every opening and turn',t=>{
  const frame = canyonSky(t,false);
  for (const fold of folds) for (const turn of turns) for (const dx of [-8,0,8]) {
    const {depth} = frame(seat.clone().setX(seat.x+dx),turn,fold);
    assert.ok(Math.abs(depth-32)<1e-9,`${fold}/${turn} depth ${depth}`);
  }
});
