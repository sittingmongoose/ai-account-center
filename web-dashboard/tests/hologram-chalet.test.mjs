import assert from 'node:assert/strict';
import test from 'node:test';
import { Mesh, Raycaster, Vector3, Vector4 } from 'three';
import { applyMotion, defaults } from '../hologram/eye.js';
import { cabinX, cabinZ } from '../hologram/worlds/snow-clearing.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

function chalet(t, config, [width,height,top,bottom], angle) {
  const { stage, scene, size, passes } = foldedWorld(t, exhibit('ribbon'));
  Object.assign(size,{ width, height, top, bottom, bufferWidth:2*width, bufferHeight:2*height });
  stage.resize();
  const lodge = scene.getObjectByName('Chalet');
  const field = scene.getObjectByName('Snowfields');
  const ridges = scene.getObjectsByProperty('name','Alpine ridge');
  const snow = new Mesh(field.geometry.clone(), field.material);
  snow.name = field.name;
  t.after(() => snow.geometry.dispose());
  const { position, layerData } = field.geometry.attributes;
  const { buildup, valleyFrame, scenicPlane, scenicLift, valleyRoot } = field.material.uniforms;
  const p = new Vector4();
  const ray = new Raycaster();
  return (eye, inspect=true, delta=500, time=2.44) => {
    assert.ok(stage.frame(config,eye,1,time,true,delta,{angle,inspect}));
    scene.updateMatrixWorld(true);
    for(let i=0; i<position.count; i++) {
      p.set(position.getX(i),position.getY(i)+buildup.value*layerData.getX(i),position.getZ(i),1);
      p.applyMatrix4(valleyFrame.value);
      p.addScaledVector(scenicLift.value,Math.max(0,p.dot(scenicPlane.value))).applyMatrix4(valleyRoot.value);
      snow.geometry.attributes.position.setXYZ(i,p.x/p.w,p.y/p.w,p.z/p.w);
    }
    snow.geometry.computeBoundingSphere();
    const hearth = lodge.localToWorld(new Vector3(cabinX,3.2,cabinZ));
    const pane = passes().find(({camera}) => hearth.clone().project(camera).toArray().every(v => Math.abs(v)<=1));
    assert.ok(pane,'Hearth outside the viewing panes');
    assert.ok(lodge.visible && lodge.material.visible && lodge.layers.test(pane.camera.layers));
    const { camera } = pane;
    const ndc = hearth.clone().project(camera);
    ray.set(camera.position,hearth.clone().sub(camera.position).normalize());
    ray.near = ndc.clone().setZ(-1).unproject(camera).distanceTo(camera.position);
    ray.far = hearth.distanceTo(camera.position);
    const [hit] = ray.intersectObjects([snow,...ridges],false);
    if(hit) assert.fail('Hearth occluded by '+hit.object.name+' at '+JSON.stringify({eye,angle,detail:stage.inspected,time}));
    return stage.inspected;
  };
}

const manual = [720,960,140,720];
const thin = [1920,480,114,312];
const windowConfig = {...defaults,window:true,auto:true,eyeY:0,eyeZ:350,widthMm:384,heightMm:96,angle:180};

for(const z of [350,490]) {
  test('The manual Glacier close-up clears the left snowbank at depth '+z, t => {
    const frame = chalet(t,defaults,manual,0);
    for(const eye of [{x:0,y:260,z:240},{x:-70,y:230,z},{x:0,y:260,z},{x:70,y:290,z}]) {
      assert.equal(frame(eye),1);
      assert.equal(frame(eye,true,16,32),1);
    }
  });
}

test('The rear Glacier close-up clears the ice from a low manual seat', t => {
  const frame = chalet(t,defaults,manual,195*Math.PI/180);
  assert.equal(frame({x:0,y:180,z:490},true,500,32),1);
});

test('A calibrated Glacier close-up keeps both near corners above the loaded snowfield', t => {
  const frame = chalet(t,windowConfig,thin,-.25);
  for(const x of [55,-55]) {
    const eye = {x,y:-42,z:180};
    assert.equal(frame(eye),1);
    assert.equal(frame(eye,true,16,32),1);
  }
});

function travel(frame,eye) {
  assert.equal(frame(eye,false),0);
  for(let i=0;i<20;i++) frame(eye,true,68);
  assert.equal(frame(eye,true,16),1);
  for(let i=0;i<20;i++) frame(eye,false,47);
  assert.equal(frame(eye,false,16),0);
}

test('The manual Glacier approach and retreat clear the snow through intermediate poses', t => {
  travel(chalet(t,defaults,manual,0),{x:-70,y:230,z:490});
});

test('Glacier enters and leaves inspection across mirrored folded views', t => {
  const config = {...foldedSeat(246,190,130.78),gentle:true};
  const frame = chalet(t,config,[626,890,104,748],Math.PI/6);
  for(const mirror of [true,false]) {
    config.mirror = mirror;
    const eye = applyMotion(config,{x:70,y:0,z:0},true);
    assert.equal(eye.x,mirror ? -70 : 70);
    travel(frame,eye);
  }
});

function foldedSeat(y,z,angle) {
  const seat={x:0,y,z};
  return {...defaults,mode:'duo',tabletop:true,auto:true,seat,eyeY:y,eyeZ:z,angle,
    bendRadius:3.1/Math.PI*360/(180-angle)};
}

for (const [y,z,opening,turn] of [[314,223,134.06,0],[246,190,130.78,-10],[240,220,125,-5]]) {
  test('The chalet stays above the foreground bank through a folded retreat at '+opening+' degrees', t=>{
    const config=foldedSeat(y,z,opening);
    const frame=chalet(t,config,[626,890,104,748],turn*Math.PI/180);
    for (const lean of [0,65,130]) for (const side of [-1,0,1]) for (const drop of [0,30,60]) {
      const eye=applyMotion(config,{x:90*side,y:-drop,z:lean},true);
      assert.equal(frame(eye,true,500,32),1);
    }
  });
}

test('A cut and a gradual approach land the chalet in the same place before the next display tick', t=>{
  const { stage, scene, size, passes }=foldedWorld(t,exhibit('ribbon'));
  Object.assign(size,{width:626,height:890,top:104,bottom:748,bufferWidth:1878,bufferHeight:2670});
  stage.resize();
  const config=foldedSeat(180,490,150);
  const lodge=scene.getObjectByName('Chalet');
  function draw(inspect,delta) {
    assert.ok(stage.frame(config,config.seat,1,2.44,true,delta,{angle:Math.PI/2,inspect}));
    scene.updateMatrixWorld(true);
    assert.equal(passes().length,2);
    return lodge.matrixWorld.clone();
  }
  let settled;
  for (const delta of [500,1000/60,1000/120]) {
    draw(false,500);
    assert.equal(stage.inspected,0);
    assert.ok(lodge.parent.scale.y<1);
    let landed;
    for (let elapsed=0;elapsed<2000 && stage.inspected<1;elapsed+=delta) landed=draw(true,delta);
    assert.equal(stage.inspected,1);
    const repeated=draw(true,delta);
    assert.ok(landed.equals(repeated),'The first settled chalet transform moved without a change in eye or clock');
    if (settled) assert.ok(landed.equals(settled));
    settled=landed;
  }
});
