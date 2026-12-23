import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix3, Vector2, Vector3 } from 'three';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';
import { defaults } from '../hologram/projection.js';
import { farthest, lastScenery } from './browser/optics/landmarks.js';
import { exhibit, reel } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { functionSource, program } from './glsl-float.mjs';

const screen={widthMm:290.53,heightMm:188.84};
const settings={...defaults,...screen,mode:'flat',window:true,tabletop:true,auto:true,gentle:true,eyeY:0,eyeZ:550,angle:180};
const rest=[0,0,550];
const moves={left:[-60,0,550],right:[60,0,550],up:[0,60,550],down:[0,-60,550],closer:[0,0,400],back:[0,0,650]};

const onGlass=(point,camera)=>{
  const {x,y}=point.clone().project(camera);
  return new Vector2(x*screen.widthMm/2,y*screen.heightMm/2);
};

function stand(t,{kind,clock}) {
  const world=foldedWorld(t,exhibit(kind),kind==='heat' ? 144 : 0), motion=skyMotion();
  Object.assign(world.size,{width:1470,height:956,bufferWidth:2940,bufferHeight:1912,top:95,bottom:861});
  world.stage.resize();
  return (eye,inspect,delta)=>{
    assert.ok(world.stage.frame(settings,new Vector3(...eye),1,clock,true,delta,{angle:0,inspect}));
    world.scene.updateMatrixWorld(true);
    const {camera}=world.passes()[0];
    const {uniforms}=world.scene.children.find(node=>node.renderOrder===1000 && node.geometry?.type==='SphereGeometry').material;
    const data=motion(kind,camera.position,uniforms);
    return {camera,uniforms,scene:world.scene,rays:new Matrix3().fromArray(data),aim:new Vector2(data[9],data[10])};
  };
}

for (const scene of reel.scenes) test(scene.kind+' moves its sky together with its last scenery, wide and close',t=>{
  const look=stand(t,scene);
  for (const inspect of [false,true]) {
    look(rest,inspect,500);
    const seat=look(rest,inspect,16);
    const edge=farthest(seat.scene.getObjectByName(lastScenery[scene.kind]),seat.camera);
    const home=onGlass(edge,seat.camera);
    const cloud=edge.clone().sub(seat.camera.position).applyMatrix3(seat.rays);
    for (const [move,eye] of Object.entries(moves)) {
      const {camera,rays,aim}=look(eye,inspect,16);
      const scenery=onGlass(edge,camera).sub(home);
      const sky=onGlass(cloud.clone().applyMatrix3(rays.clone().invert()).normalize().add(camera.position),camera).sub(home);
      const ratio=sky.dot(scenery)/scenery.lengthSq(), name=`${inspect ? 'close' : 'wide'} ${move}: sky ${sky.length().toFixed(2)} mm, ${lastScenery[scene.kind]} ${scenery.length().toFixed(2)} mm, ${ratio.toFixed(3)}`;
      assert.ok(aim.distanceTo(seat.aim)<1e-6,name);
      assert.ok(ratio>.99 && ratio<1.2,name);
      assert.ok(Math.abs(sky.cross(scenery))<.05*scenery.lengthSq(),name);
    }
  }
});

const named=kind=>reel.scenes.find(scene=>scene.kind===kind);

test('The wet street mirrors the sky from the same wall as the sky above it',t=>{
  const look=stand(t,named('skyline'));
  for (const inspect of [false,true]) for (const eye of [rest,...Object.values(moves)]) {
    const {scene,uniforms}=look(eye,inspect,500);
    const street=scene.getObjectByName('Rain garden').material.uniforms;
    for (const key of ['skyOffset','skyAxis','metropolis','heading','outlook']) assert.deepEqual(street[key].value,uniforms[key].value,key);
    assert.ok(uniforms.skyAxis.value.y>0);
  }
});

test('The cove water mirrors every cloud where the seated viewer would see it',t=>{
  const look=stand(t,named('ring'));
  for (const inspect of [false,true]) {
    look(rest,inspect,500);
    const seat=look(rest,inspect,16).camera.position.clone();
    for (const eye of Object.values(moves)) {
      const {camera:{position},scene,uniforms:{skyOffset,skyAxis}}=look(eye,inspect,16);
      const water=scene.getObjectByName('Cove surface'), level=new Vector3().setFromMatrixPosition(water.matrixWorld).y;
      assert.equal(water.material.uniforms.skyOffset,skyOffset);
      assert.equal(water.material.uniforms.skyAxis,skyAxis);
      const mirror=program([functionSource(water.material.fragmentShader,'skyEcho')],{skyOffset:skyOffset.value.toArray(),skyAxis:skyAxis.value.toArray()});
      const mirrored=point=>point.clone().setY(2*level-point.y);
      for (const x of [-90,0,70]) for (const y of [25,160]) {
        const cloud=new Vector3(x,y,position.z-1/skyAxis.value.y);
        const seen=new Vector3(...mirror.call('skyEcho',[cloud.clone().sub(mirrored(position)).toArray()])).normalize();
        assert.ok(seen.distanceTo(cloud.clone().sub(mirrored(seat)).normalize())<1e-5,`${eye} ${x} ${y}`);
      }
    }
  }
});
