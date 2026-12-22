import assert from 'node:assert/strict';
import test from 'node:test';
import { MathUtils, Vector3 } from 'three';
import { defaults } from '../hologram/projection.js';
import { exhibit, reel } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const seats=[new Vector3(-18,400,382),new Vector3(6.5,246,195)];
const sweeps=[[0,0,0],[-24,0,0],[24,0,0],[-6,0,0],[6,0,0],[0,30,0],[0,0,-25],[75,-40,-32],[-75,40,32],[0,0,0]];
const landmarks={
  skyline:['West Hall platforms','Distant neighborhood','Outer boroughs'],
  columns:['Galvanized bin','Farm windpump','Prairie and wagon road'],
  ribbon:['Alpine ridge','Chalet','Chalet terrace'],
  ring:['Stratovolcano and lava deltas','Volcano coconut grove','Cove coral gardens'],
  stack:['Navajo sandstone','Painted dunes','Alluvial talus'],
  deck:['Machiya and shoji','Five storeys of Yasaka','Rain polished flagstones'],
  beams:['Pasir Panjang terminal','Harbor landing','Lattice crane','Harbor tug'],
  heat:['Lighthouse','Weathered headland','Basalt seawall'],
};

function folded(seat,sideways=false,angle=125) {
  const widthMm=sideways?157.72:110.93, heightMm=sideways?110.93:157.72;
  return {...defaults,mode:'duo',tabletop:true,auto:true,seat,widthMm,heightMm,angle,bendRadius:3.1*360/((180-angle)*Math.PI)};
}

function pose(world,config,eye,clock,angle,inspect,delta=0) {
  assert.ok(world.stage.frame(config,eye,1,clock,true,delta,{angle,inspect}));
  world.scene.updateMatrixWorld(true);
}

for(const {kind,clock,turn} of reel.scenes) {
  test(kind+' keeps the same ground transforms and instance footprints during a lean and reversal',t=>{
    const world=foldedWorld(t,exhibit(kind));
    const meshes=landmarks[kind].flatMap(name=>{
      const nodes=world.scene.getObjectsByProperty('name',name);
      assert.ok(nodes.length,name);
      return nodes;
    });
    for(const sideways of [false,true]) {
      if(sideways) {
        Object.assign(world.size,{width:890,height:626,bufferWidth:2670,bufferHeight:1878,top:64,bottom:540});
        world.stage.resize();
      }
      for(const seat of seats) for(const inspect of [false,true]) {
        const config=folded(seat,sideways);
        pose(world,config,seat,clock,turn,inspect,500);
        assert.equal(world.stage.inspected,Number(inspect));
        const samples=meshes.map(node=>[node,node.matrixWorld.clone(),node.instanceMatrix?.array.slice()]);
        const projection=world.passes()[0].camera.projectionMatrix.clone();
        for(const offset of sweeps) {
          const eye=seat.clone().add(new Vector3(...offset));
          pose(world,config,eye,clock,turn,inspect);
          assert.equal(world.passes()[0].camera.projectionMatrix.equals(projection),eye.equals(seat));
          for(const [node,matrix,instances] of samples) {
            assert.ok(node.matrixWorld.equals(matrix),node.name+' moved at '+offset);
            if(instances) assert.deepEqual(node.instanceMatrix.array,instances,node.name+' instances at '+offset);
          }
        }
      }
    }
  });
}

test('Canyon stakes, cairns and their contact shadows stay planted while the dates remain selectable',t=>{
  const world=foldedWorld(t,exhibit('stack'));
  const stakes=world.scene.getObjectByName('Survey stakes');
  const stones=world.scene.getObjectByName('Survey cairns');
  const labels=world.scene.getObjectsByProperty('name','Survey label');
  const survey=world.scene.getObjectByName('Painted dunes').material.uniforms.survey;
  assert.equal(stakes.count,5*labels.length);
  assert.equal(stones.count,labels.length);
  for(const seat of seats) for(const angle of [0,.51,Math.PI/2,Math.PI]) {
    const config=folded(seat);
    pose(world,config,seat,7.61,angle,false,500);
    const bases=[stakes,stones].map(node=>node.instanceMatrix.array.slice());
    const shadow=survey.value.slice();
    assert.equal(shadow[3],labels.length);
    for(const offset of sweeps) {
      pose(world,config,seat.clone().add(new Vector3(...offset)),7.61,angle,false);
      for(const [i,node] of [stakes,stones].entries()) {
        assert.deepEqual(node.instanceMatrix.array,bases[i],node.name+' slid at '+offset);
      }
      assert.deepEqual(survey.value,shadow);
      for(const [i,label] of labels.entries()) {
        const xy=world.display(label.getWorldPosition(new Vector3()));
        assert.equal(world.stage.point(...xy)?.item.col,i);
      }
    }
  }
});

test('Prairie measures the current bin height even on the first frame of a new inspection pose',t=>{
  const world=foldedWorld(t,exhibit('columns'));
  const bin=world.scene.getObjectByName('Galvanized bin');
  for(const seat of seats) for(const delta of [1000/120,1000/60,500]) {
    const config=folded(seat);
    pose(world,config,seat,7,-.19,false,500);
    const height=bin.scale.y;
    for(const inspect of [true,false]) {
      pose(world,config,seat,7,-.19,inspect,delta);
      const landing=bin.matrixWorld.clone();
      pose(world,config,seat,7,-.19,inspect);
      assert.ok(bin.matrixWorld.equals(landing),'bin drift after '+delta+' ms at '+seat.toArray());
      if(inspect) assert.ok(bin.scale.y<height);
      else assert.equal(bin.scale.y,height);
    }
  }
});

function boroughRoofs(mesh) {
  const {lotSite,position}=mesh.geometry.attributes;
  const lots=new Map();
  for(let i=0;i<lotSite.count;i++) {
    const x=lotSite.getX(i),z=lotSite.getY(i),y=position.getY(i);
    const site=x+','+z;
    if(!lots.has(site)||lots.get(site).y<y) lots.set(site,{x,y,z});
  }
  const roofs=[...lots.values()];
  return ()=>{
    const viewer=mesh.material.uniforms.viewer.value;
    const range=Math.max(.01,Math.hypot(viewer.x,viewer.z));
    return roofs.map(({x,y,z})=>-1+(y+1)*MathUtils.smoothstep(-(viewer.x*x+viewer.z*z)/range,-12,68));
  };
}

test('Skyline keeps outer building heights fixed at each stage of inspection',t=>{
  const world=foldedWorld(t,exhibit('skyline'));
  const mesh=world.scene.getObjectByName('Outer boroughs');
  const heights=boroughRoofs(mesh);
  for(const seat of seats) for(const tilt of [105,125,145]) for(const angle of [0,2*Math.PI/3]) {
    const config=folded(seat,false,tilt);
    pose(world,config,seat,7.61,angle,false,500);
    const overview=heights();
    for(const inspect of [true,false]) for(const delta of [68,68,68,68,68,500]) {
      pose(world,config,seat,7.61,angle,inspect,delta);
      const before=heights();
      if(world.stage.inspected===1) {
        assert.notDeepEqual(before,overview);
        assert.ok(mesh.material.uniforms.viewer.value.distanceTo(mesh.worldToLocal(seat.clone()))<1e-8);
      }
      for(const offset of sweeps) {
        pose(world,config,seat.clone().add(new Vector3(...offset)),7.61,angle,inspect);
        const after=heights();
        const changed=after.findIndex((y,i)=>y!==before[i]);
        assert.equal(changed,-1,'roof height at lot '+changed+' changed from '+before[changed]+' to '+after[changed]);
      }
    }
  }
});

test('Flat and uncalibrated views keep the live eye for survey layout and skyline height',t=>{
  const canyon=foldedWorld(t,exhibit('stack'));
  const city=foldedWorld(t,exhibit('skyline'));
  const stakes=canyon.scene.getObjectByName('Survey stakes');
  const mesh=city.scene.getObjectByName('Outer boroughs');
  const seat=seats[0];
  for(const config of [{...folded(seat),mode:'flat'},folded(undefined),{...folded(seat),tabletop:false}]) {
    const layouts=[];
    for(const x of [-24,24]) {
      const eye=seat.clone().setX(x);
      pose(canyon,config,eye,7.61,0,false,500);
      layouts.push(stakes.instanceMatrix.array.slice());
      pose(city,config,eye,7.61,0,true,500);
      const local=mesh.worldToLocal(city.passes()[0].camera.position.clone());
      assert.ok(mesh.material.uniforms.viewer.value.distanceTo(local)<1e-8);
    }
    assert.notDeepEqual(...layouts);
  }
});
