import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { pickHistory } from '../../ios-app/Renderer/picking.js';
import { windowOpening } from '../hologram/projection.js';
import { instanceRange, layers, ownMaterial, separate, sharedRange } from '../hologram/worlds/crossing.js';
import { kinds } from '../hologram/worlds/figure-forms.js';
import { functionSource, program } from './glsl-float.mjs';

const margin={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),
  grid:'dots',reference:'margin'};
const seats=[{x:0,y:260,z:350},{x:-55,y:290,z:320},{x:55,y:200,z:360},{x:0,y:190,z:255}];
const worlds={
  skyline:{over:['West Hall platforms','Last train commuters'],
    inside:['Boulevard','Distant neighborhood','Rain garden','Arcade light pools','Boulevard mist','Boulevard shadows','Tyre spray','Raindrop splashes'],air:['Cloudburst','Large raindrops']},
  beams:{over:['Harbor tug','Harbor landing','Harbor gulls'],inside:['Singapore Strait','Pasir Panjang terminal','Strait feeder','Drifting sea mist'],air:[]},
  heat:{over:['Lighthouse','Weathered headland','Sea grass','Keeper trail','Basalt seawall','Hour vents','Puffin ledges','Sounding rocks','Island cutters','Gulls around the frame'],
    inside:['Atlantic swell','Reef'],air:['Reef spray','Spindrift','Fresnel beam']},
  ring:{over:['Volcano sea stacks','Volcano coconut grove','Cove limestone and sand','Cove rainforest','Sunset tide pools','Caldera'],
    inside:['Stratovolcano and lava deltas','Cove surface','Cove shallows','Volcano shore break'],
    billows:['Eruption column','Eastern steam','Western steam','Volcanic lightning','Ionized air'],
    wades:['Volcano sea stacks','Cove limestone and sand','Sunset tide pools','Caldera'],air:['Airborne cinders','Spinning lava clots']},
  deck:{over:['Festival bridge garden','Evening promenade','Braided hemp','Ribbed silk','Momiji on the wind'],
    inside:['Rain polished flagstones','Machiya and shoji','Higashiyama terraces','Chochin haloes','Splashes across Gion','Raindrop splashes'],air:['Rain across Gion','Large raindrops']},
  columns:{over:['Galvanized bin','Enamel nameplate','Farm windpump','Wind damage'],covers:['Prairie and wagon road','Winter wheat'],pierces:['Supercell'],
    inside:['Prairie and wagon road','Winter wheat','Prairie shelterbelts','Harvest and twin ruts','Windpump shadow','Supercell'],lying:['Dust along the furrows'],air:['Chaff on the inflow']},
  stack:{over:['Navajo sandstone','Sunrise balloon','Red-tailed hawk','Soaring swifts','Painted ledge'],covers:['Painted dunes'],
    inside:['Painted dunes','Painted cliffs','Yucca and scree','Far balloon','Crosswind','Swift shadows'],air:[]},
  ribbon:{over:['Spruce grove','Chalet','Glacier lift','Chalet terrace'],covers:['Snowfields'],
    inside:['Snowfields','Outer range','Valley spruces','Ground drift','Alpine ridge','Summit trace'],air:['Spindrift','Bough powder','Rotor powder','Rescue helicopter']},
};

const upright={
  skyline:['Rain garden','Arcade light pools','Boulevard shadows','Sunburst court','Boulevard mist','Distant boulevard'],
  beams:['Singapore Strait'],
  heat:['Atlantic swell'],
  ring:['Cove shallows','Cove surface','Cove coral gardens','Cove reef fish','Spotted eagle ray','Stratovolcano and lava deltas'],
  deck:['Rain polished flagstones'],
  columns:['Harvest and twin ruts'],
  stack:['Yucca and scree','Alluvial talus'],
  ribbon:['Spruce grove','Valley spruces'],
};

function border(t) {
  const glass=tabletop();
  t.after(()=>{
    for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays]) {
      geometry.dispose();
      material.dispose();
    }
  });
  return glass;
}

function drawn(root) {
  const nodes=[];
  root.traverse(node=>{ if (node.material) nodes.push(node); });
  return nodes;
}

function after(a,b) {
  for (const node of [a,b]) for (let up=node.parent;up;up=up.parent) assert.ok(!up.isGroup || up.renderOrder===0,up.name);
  return Number(a.material.transparent)-Number(b.material.transparent) || a.renderOrder-b.renderOrder;
}

const copyOf=node=>node.children.find(({name})=>name===node.name+' over the border');
const sortedOf=node=>node.children.find(({name,material})=>name===node.name && material===node.material);
const state=node=>[node,node.renderOrder,node.children.length,node.material.transparent,node.material.blending,node.material.forceSinglePass];

function ownsMaterialOf(copy,ground) {
  assert.equal(copy.geometry,ground.geometry);
  assert.deepEqual(copy.matrixWorld.elements,ground.matrixWorld.elements);
  assert.equal(copy.material.uniforms,ground.material.uniforms);
  for (const key of ['vertexShader','fragmentShader','onBeforeCompile']) assert.equal(copy.material[key],ground.material[key]);
  assert.equal(copy.material.depthFunc,THREE.LessDepth);
}

function triangles({index,attributes:{position,arc}}) {
  const corner=i=>[position.getX(i),position.getY(i),position.getZ(i),arc.getX(i),arc.getY(i)].map(v=>v.toFixed(4)).join();
  const all=new Set();
  for (let i=0;i<index.count;i+=3) all.add([0,1,2].map(k=>corner(index.getX(i+k))).sort().join('|'));
  return all;
}

function standsWhereTheWallStands(sheet,wall) {
  for (const key of ['panel','swell','lean','depthShift']) assert.equal(sheet.material.uniforms[key],wall.material.uniforms[key],key);
  assert.equal(sheet.material.depthFunc,wall.material.depthFunc);
}

function archesOverTheWall({geometry},wall) {
  const shown=triangles(geometry), hidden=triangles(wall.geometry);
  assert.ok(hidden.size>200 && [...hidden].every(face=>shown.has(face)) && shown.size>hidden.size,`${hidden.size} of ${shown.size}`);
}

function coversWhatStandsBehind(cloud,nodes,passing) {
  const scenery=nodes.filter(({name,material,renderOrder})=>material.depthWrite && !name.endsWith(' over the border') && !passing.includes(name) && !(material.transparent && renderOrder>=layers.airspace));
  assert.ok(scenery.length>2);
  for (const node of scenery) assert.ok(after(node,cloud)<0,`${node.name || node.parent.name} is drawn over the ${cloud.name}`);
}

for (const [kind,{over,inside,air,covers=[],pierces=[],wades=[],lying=[],billows=[]}] of Object.entries(worlds)) {
  const covered=covers.length>0;
  test('In '+kind+' the same solids come over the border and the same ground ends at the opening, wide, close and all through the zoom',t=>{
    const {scene,stage,passes,rig}=foldedWorld(t,exhibit(kind));
    const glass=border(t), [gate,wall,dusk,shoreline,lip,airspace,softening]=glass.overlays;
    const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
    let whole;
    const zoom=new Set();
    for (const seat of seats) for (let i=0;i<=38;i++) {
      const inspect=i>0 && i<23;
      assert.ok(stage.frame({...margin,seat},seat,1,12+i*.09,true,i?90:500,{inspect}));
      zoom.add(stage.inspected);
      glass.update(scene,passes(),margin,size,rig(),stage.inspected,0);
      const nodes=drawn(rig().root), raised=nodes.filter(node=>node.userData.crosses);
      assert.deepEqual([...new Set(raised.map(node=>node.name))].sort(),[...over].sort());
      whole??=nodes.map(state);
      assert.deepEqual(nodes.map(state),whole);
      assert.deepEqual(glass.overlays.map(({visible})=>visible),[true,covered,covered,false,false,true,true]);
      for (const node of raised) {
        const wading=wades.includes(node.name), shown=wading ? copyOf(node) : node;
        assert.ok([gate,wall,dusk,shoreline].every(sheet=>after(shown,sheet)>0) && after(shown,airspace)<0,node.name);
        assert.ok(shown.material.depthTest && shown.material.depthWrite,node.name);
        if (wading) assert.ok(!node.material.transparent && after(node,gate)<0,node.name);
      }
      for (const name of inside) {
        const held=nodes.filter(node=>node.name===name && node.parent.name!==name);
        assert.ok(held.length>0 && held.every(node=>!node.userData.crosses && after(node,gate)<0),name);
      }
      for (const name of billows) {
        const smoke=nodes.filter(node=>node.name===name);
        assert.ok(smoke.length>0,name);
        for (const node of smoke) {
          assert.ok(node.material.transparent && node.material.depthTest && !node.material.depthWrite && after(node,gate)>0,name+' rises out of the opening');
          for (const front of [wall,dusk,airspace,...raised.map(owner=>wades.includes(owner.name) ? copyOf(owner) : owner)]) assert.ok(after(node,front)<0,name+' stays behind '+front.name);
        }
      }
      for (const name of lying) {
        const dust=nodes.filter(node=>node.name===name);
        assert.ok(dust.length>0,name);
        assert.ok(dust.every(node=>!node.material.depthWrite && after(node,gate)>0 && after(node,wall)<0 && after(node,dusk)<0),name);
      }
      for (const name of air) {
        const loose=nodes.filter(node=>node.name===name);
        assert.ok(loose.length>0 && loose.every(node=>node.material.depthTest && after(node,airspace)>0 && after(node,softening)<0),name);
      }
      const [upper,lower]=passes();
      for (const {layers:where,name} of [glass.reference,...glass.overlays]) {
        assert.equal(upper.camera.layers.test(where),true,name);
        assert.equal(lower.camera.layers.test(where),!covered,name);
      }
      assert.equal(typeof upper.frameDepth,'function');
      assert.equal(typeof lower.frameDepth,covered ? 'object' : 'function');
      for (const name of covers) for (const land of nodes.filter(node=>node.name===name)) {
        assert.equal(copyOf(land),undefined,name);
        for (const {camera} of [upper,lower]) assert.ok(camera.layers.test(land.layers),name);
      }
      for (const name of pierces) for (const cloud of nodes.filter(node=>node.name===name && node.parent.name!==name)) {
        const body=copyOf(cloud), sorted=sortedOf(cloud);
        coversWhatStandsBehind(cloud,nodes,over);
        for (const {layers:where} of [cloud,body]) assert.ok(upper.camera.layers.test(where) && !lower.camera.layers.test(where),name);
        assert.ok(!upper.camera.layers.test(sorted.layers) && lower.camera.layers.test(sorted.layers),name);
        assert.ok([gate,wall,dusk].every(sheet=>after(body,sheet)>0) && after(body,airspace)<0,name);
        assert.ok(body.material.depthTest && !body.material.depthWrite && body.material.depthFunc===THREE.LessDepth,name);
        assert.ok(sorted.material.depthTest && !sorted.material.depthWrite && raised.every(node=>after(sorted,node)>0),name);
        for (const other of nodes.filter(node=>air.includes(node.name))) assert.ok(after(sorted,other)<0,other.name);
      }
    }
    assert.ok(zoom.has(0) && zoom.has(1) && zoom.size>6,[...zoom].join());
  });

  test('In '+kind+' another look or another world puts every order and material back and takes the copies away',t=>{
    const {scene,stage,passes,rig}=foldedWorld(t,exhibit(kind));
    const glass=border(t), [gate,wall]=glass.overlays;
    const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
    assert.ok(stage.frame({...margin,seat:seats[0]},seats[0],1,12,true,500,{}));
    const {root}=rig(), placed=node=>[...state(node),node.layers.mask], original=drawn(root).map(placed);
    const show=(reference,world=rig())=>glass.update(scene,passes(),{...margin,reference},size,world,0,0);
    for (const reference of ['rim','lattice',undefined]) {
      show('margin');
      const copies=drawn(root).filter(node=>node.name.endsWith(' over the border'));
      assert.deepEqual(copies.map(node=>node.parent.name).sort(),[...pierces,...wades].sort());
      let released=0, lost=0;
      for (const {parent} of copies.filter(({parent})=>pierces.includes(parent.name))) {
        const sorted=sortedOf(parent);
        assert.equal(sorted.geometry,parent.geometry);
        assert.equal(sorted.onBeforeRender,parent.onBeforeRender);
        assert.deepEqual(sorted.matrixWorld.elements,parent.matrixWorld.elements);
        parent.material.addEventListener('dispose',()=>lost++);
      }
      for (const copy of copies) {
        const ground=copy.parent;
        if (wades.includes(ground.name)) ownsMaterialOf(copy,ground);
        else {
          standsWhereTheWallStands(copy,wall);
          archesOverTheWall(copy,wall);
          assert.deepEqual(copy.matrixWorld.elements,ground.matrixWorld.elements);
          assert.equal(copy.material.fragmentShader,ground.userData.pierces);
          for (const [key,uniform] of Object.entries(ground.material.uniforms)) assert.equal(copy.material.uniforms[key],uniform,key);
        }
        assert.ok(after(copy,gate)>0);
        copy.material.addEventListener('dispose',()=>released++);
      }
      show(reference);
      assert.deepEqual(drawn(root).map(placed),original);
      assert.deepEqual([released,lost],[copies.length,0]);
      assert.ok(glass.overlays.every(node=>!node.visible));
      for (const {camera,frameDepth} of passes()) assert.ok(typeof frameDepth==='function' && camera.layers.test(glass.reference.layers));
    }
    show('margin');
    show('margin',{kind:'ring',root:new THREE.Group()});
    assert.deepEqual(drawn(root).map(placed),original);
  });

  test('In '+kind+' one upright pane lets every solid in front of it over the border, above land and water that run out under them',t=>{
    const {scene,stage,passes,rig}=foldedWorld(t,exhibit(kind));
    const glass=border(t), [gate,wall,dusk,shoreline,lip,airspace,softening]=glass.overlays;
    const floods=upright[kind], runs=[...covers,...floods], passing=over.filter(name=>!floods.includes(name));
    assert.ok(stage.frame({...margin,seat:seats[0]},seats[0],1,12,true,500,{}));
    const config={...defaults,mode:'flat',window:true,tabletop:true,widthMm:290,heightMm:188,reference:'margin'};
    const camera=new THREE.PerspectiveCamera(20,290/188,1,3000);
    camera.position.set(0,0,550);
    camera.updateMatrixWorld();
    const pane={camera,y:0,height:1880,halfWidthMm:145,nearMm:-94,farMm:94,shore:40,glassDistance:550,unitsPerMm:1};
    const fold=()=>{
      glass.update(scene,passes(),margin,{width:626,height:890,bufferWidth:1878,bufferHeight:2670},rig(),0,0);
      return drawn(rig().root).map(node=>[node.name,...state(node).slice(1)]);
    };
    const orders=new Map(drawn(rig().root).map(node=>[node,node.renderOrder])), folded=fold();
    const hiding=({material,renderOrder})=>material.depthWrite && !(material.transparent && renderOrder>=layers.opening);
    const standing=drawn(rig().root).filter(node=>hiding(node) && ![...over,...runs].includes(node.name));
    assert.equal(softening.material.uniforms.softness.value,.36);
    assert.ok(!shoreline.visible && !lip.visible);
    glass.update(scene,[pane],config,{width:1450,height:940,bufferWidth:2900,bufferHeight:1880},rig(),0,0);
    const nodes=drawn(rig().root), named=names=>nodes.filter(node=>names.includes(node.name));
    assert.deepEqual([...new Set(named(over).map(node=>node.name))].sort(),[...over].sort());
    for (const node of named(passing)) {
      const shown=wades.includes(node.name) ? copyOf(node) : node;
      assert.ok(after(shown,gate)>0 && after(shown,shoreline)>0 && after(shown,airspace)<0,node.name);
      assert.ok(shown.material.depthTest,node.name);
    }
    assert.deepEqual([...new Set(named(runs).map(node=>node.name))].sort(),[...runs].sort());
    const films=named(floods).filter(node=>node.material.transparent), lowest=Math.min(...films.map(node=>orders.get(node)));
    const resting=[...orders].filter(([node,order])=>node.material.transparent && order>=lowest && order<layers.opening && !over.includes(node.name));
    for (const [node,order] of resting) {
      assert.ok(!copyOf(node),node.name+' is drawn once');
      assert.ok(after(node,gate)>0 && after(node,shoreline)<0,node.name+' lies on the ground that runs out');
      for (const [other,above] of resting) if (order<above) assert.ok(node.renderOrder<other.renderOrder,node.name+' lies under '+other.name);
    }
    const land=named(runs).filter(node=>!films.includes(node)), lifted=new Set(resting.map(([node])=>node.name));
    for (const node of films) assert.ok(lifted.has(node.name),node.name+' runs out with the ground');
    for (const ground of land) {
      const copy=copyOf(ground);
      ownsMaterialOf(copy,ground);
      assert.ok(after(ground,gate)<0 && after(copy,gate)>0 && after(copy,shoreline)<0,ground.name+' runs out with the ground');
      for (const node of named(lying)) assert.ok(after(node,copy)>0 && after(node,shoreline)<0,node.name);
    }
    assert.ok(standing.length>0);
    for (const node of standing) {
      const copy=copyOf(node), {count,layers:shown}=node, {mask}=shown;
      assert.ok(copy,(node.name || node.parent.name)+' stops at the border');
      ownsMaterialOf(copy,node);
      assert.ok(after(node,gate)<0 && after(copy,gate)>0 && after(copy,shoreline)>0 && after(copy,airspace)<0,node.name);
      assert.equal(copy.layers.test(camera.layers),shown.test(camera.layers),node.name);
      shown.set(2);
      assert.ok(!copy.layers.test(camera.layers) && !copy.layers.test(shown),node.name+' hides its copy');
      shown.mask=mask;
      if (node.isInstancedMesh) node.count=count-1;
      assert.deepEqual([copy.isInstancedMesh,copy.count],[node.isInstancedMesh,node.count],node.name);
      assert.ok(copy.instanceMatrix===node.instanceMatrix && copy.instanceColor===node.instanceColor,node.name);
      if (node.isInstancedMesh) node.count=count;
    }
    const repeated=standing.filter(node=>node.isInstancedMesh), matrices=repeated.map(({instanceMatrix})=>instanceMatrix.array);
    const picks=pickHistory();
    picks.remember(1,{root:rig().root,targets:new Map(repeated.map(node=>[node,node.name])),expanded:new THREE.Group()},[pane],1880);
    assert.equal(picks.point(()=>'held',0,0,1),'held');
    assert.ok(repeated.every(({instanceMatrix},i)=>instanceMatrix.array===matrices[i]));
    for (const cloud of named(pierces)) {
      const body=copyOf(cloud);
      standsWhereTheWallStands(body,wall);
      assert.equal(sortedOf(cloud),undefined);
      assert.ok(body.material.fragmentShader.startsWith(cloud.userData.pierces.replace('void main()','void body()')),cloud.name);
      assert.ok(standing.every(node=>after(copyOf(node),body)<0),cloud.name+' is drawn after all that stands on the land');
      assert.ok(body.geometry===gate.geometry && !body.material.depthWrite && camera.layers.test(body.layers),cloud.name);
      assert.ok([gate,shoreline,...land.map(copyOf)].every(node=>after(body,node)>0) && named(passing).every(node=>after(body,node)<0),cloud.name);
      body.onBeforeRender(null,scene,camera);
      gate.onBeforeRender(null,scene,camera);
      const ahead=body.material.uniforms.panel.value.w-gate.material.uniforms.panel.value.w;
      assert.ok(ahead>.5 && ahead<2 && body.material.uniforms.lean.value===0 && body.material.uniforms.swell.value.length()===0,String(ahead));
      const eye=new THREE.Vector3(0,0,0).applyMatrix4(body.material.uniforms.sight.value);
      assert.ok(cloud.localToWorld(eye).distanceTo(camera.position)<1e-6);
      coversWhatStandsBehind(cloud,nodes,over);
    }
    assert.equal(nodes.filter(node=>node.name.endsWith(' over the border')).length,land.length+named(wades).length+standing.length+named(pierces).length);
    for (const node of named(inside.filter(name=>!lifted.has(name)))) assert.ok(after(node,gate)<0,node.name);
    assert.deepEqual([gate,wall,dusk,shoreline,airspace,softening].map(({visible})=>visible),[true,false,false,land.length+films.length>0,true,true]);
    shoreline.onBeforeRender(null,scene,camera);
    assert.ok(camera.layers.test(shoreline.layers) && !shoreline.frustumCulled);
    for (const sheet of [glass.reference,gate,airspace]) {
      sheet.onBeforeRender(null,scene,camera);
      assert.ok(camera.layers.test(sheet.layers) && sheet.geometry===glass.mesh.geometry && sheet.material.uniforms.foot.value<-94,sheet.name);
    }
    const {halfWidth,halfHeight}=windowOpening(config);
    assert.ok(Math.abs((145-halfWidth)-(94-halfHeight))<1e-9);
    assert.deepEqual(pane.rim.toArray().slice(0,3),[halfWidth,0,halfHeight]);
    assert.equal(softening.material.uniforms.softness.value,.62);
    for (const [x,y] of [[-.99,0],[.99,0],[0,-.99],[0,.99],[.97,.97]]) assert.ok(Math.abs(pane.frameDepth(pane,x,y)-550)<1e-6);
    assert.equal(pane.frameDepth(pane,0,0),Infinity);
    assert.deepEqual(fold(),folded);
  });
}

test('Ripples and lamplight under the walkers end with the wet street, and the walkers come over the border',t=>{
  const {stage,scene,passes,rig}=foldedWorld(t,exhibit('deck')),glass=border(t),size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
  let outside=0;
  for (const seat of seats) for (const inspect of [false,true]) for (let clock=0;clock<90;clock+=4.5) {
    assert.ok(stage.frame({...margin,seat},seat,1,clock,true,500,{inspect}));
    glass.update(scene,passes(),margin,size,rig(),stage.inspected,0);
    const {geometry:{attributes:{position,rig:part,make}},material:{vertexShader,uniforms}}=rig().root.getObjectByName('Evening promenade');
    const {ground}=rig().phase,{call}=program([functionSource(vertexShader,'street')],{vista:uniforms.vista.value.toArray()});
    const on=(i,walker)=>{
      const path=uniforms.trail.value[walker],height=uniforms.gait.value[walker].y,x=position.getX(i)*height,z=position.getZ(i)*height;
      const [a,b,c,w]=call('street',[[path.x+path.w*x+path.z*z,position.getY(i)*height,path.y-path.z*x+path.w*z]]);
      return new THREE.Vector3(a/w,b/w,c/w);
    };
    let lying=0,body=0,above=0;
    for (let i=0;i<position.count;i++) {
      const spot=on(i,Math.round(part.getX(i)));
      if (make.getX(i)%16===kinds.ground) {
        lying++;
        assert.ok(spot.y>0 && spot.y<ground,`${spot.y} over a street that ends at ${ground}`);
        const [x,y]=spot.applyMatrix4(rig().root.matrixWorld).project(passes()[1].camera).toArray();
        if (Math.abs(x)>1 || y<-1) outside++;
      } else if (i%7===0) {
        body++;
        above+=spot.y>ground;
      }
    }
    assert.ok(lying>=16 && above>.97*body,`${lying} on the ground, ${above} of ${body} above it`);
  }
  assert.ok(outside>50,`${outside}`);
});

test('No tree that ends at the edge of the glass hides a walker who comes over the border',t=>{
  const {stage,passes,rig}=foldedWorld(t,exhibit('skyline')),{halfWidth,halfHeight}=windowOpening(margin),reach=.7;
  const inside=({x,y})=>Math.abs(x)<halfWidth && Math.abs(y)<halfHeight,shown=({x,y})=>Math.abs(x)<margin.widthMm/2 && Math.abs(y)<margin.heightMm/2;
  let crossings=0;
  for (const seat of [{x:-5,y:395,z:406},...seats]) for (const inspect of [false,true]) {
    const frame=clock=>assert.ok(stage.frame({...margin,seat},seat,1,clock,true,500,{inspect}));
    frame(0);
    const {root}=rig(),{camera}=passes()[1],spot=new THREE.Vector3();
    const seen=(x,y,z)=>{
      const depth=-spot.set(x,y,z).applyMatrix4(root.matrixWorld).applyMatrix4(camera.matrixWorldInverse).z;
      spot.applyMatrix4(camera.projectionMatrix);
      return {x:spot.x*margin.widthMm/2,y:(spot.y-1)*margin.heightMm/4,depth};
    };
    const {basePoint}=root.getObjectByName('Rain soaked crowns').geometry.attributes;
    const leaves=Array.from({length:basePoint.count},(_,i)=>seen(basePoint.getX(i),basePoint.getY(i),basePoint.getZ(i))).filter(leaf=>inside(leaf) && halfWidth-Math.abs(leaf.x)<12);
    const {geometry:{attributes:{position,rig:part}},material:{uniforms:{trail,gait}}}=root.getObjectByName('Last train commuters');
    for (let clock=0;clock<68;clock+=.5) {
      frame(clock);
      const crowd=trail.value.map(()=>[]);
      for (let i=0;i<position.count;i+=23) {
        const walker=Math.round(part.getX(i)),path=trail.value[walker],height=gait.value[walker].y,x=position.getX(i)*height,z=position.getZ(i)*height;
        crowd[walker].push(seen(path.x+path.w*x+path.z*z,position.getY(i)*height,path.y-path.z*x+path.w*z));
      }
      crowd.forEach((body,walker)=>{
        const over=body.filter(point=>shown(point) && !inside(point)).length/body.length,within=body.filter(inside);
        if (over<.05 || within.length<.05*body.length) return;
        crossings++;
        const hidden=within.filter(({x,y,depth})=>leaves.some(leaf=>leaf.depth<depth && Math.hypot(leaf.x-x,leaf.y-y)<reach)).length/body.length;
        assert.ok(hidden<.05,`${Math.round(100*hidden)} % of walker ${walker} is behind a tree with ${Math.round(100*over)} % over the border, ${clock} s, ${inspect ? 'close' : 'wide'}, seat ${Object.values(seat)}`);
      });
    }
  }
  t.diagnostic(`${crossings} moments with a walker across the edge of the glass`);
  assert.ok(crossings>20);
});

for (const kind of Object.keys(worlds).filter(kind=>worlds[kind].covers)) test('In '+kind+' the border ends where the land rises beside the fold, and its uneven end stays on the same land when the head or the world moves',t=>{
  const {scene,stage,passes,rig}=foldedWorld(t,exhibit(kind));
  const glass=border(t), [gate,wall,dusk]=glass.overlays;
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
  const lines=[];
  for (const seat of [{x:0,y:395,z:406},...seats]) for (const turn of [0,70,200,290]) for (const inspect of [false,true]) {
    const head={x:seat.x+18,y:seat.y+9,z:seat.z-12};
    for (const delta of [500,0]) assert.ok(stage.frame({...margin,seat},head,1,12,true,delta,{inspect,angle:turn*Math.PI/180}));
    glass.update(scene,passes(),{...margin,seat},size,rig(),stage.inspected,0);
    const [{camera}]=passes(), {root}=rig();
    for (const sheet of [glass.reference,gate,wall,dusk]) sheet.onBeforeRender(null,scene,camera);
    const foot=gate.material.uniforms.foot.value;
    assert.equal(glass.reference.material.uniforms.foot.value,foot);
    assert.ok(foot>13 && foot<30);
    const {x:rising,y:dark,z:beside}=dusk.material.uniforms.dusk.value;
    assert.equal(dark,foot);
    assert.ok(rising>0 && dark-rising>=20 && beside>rising && beside<dark);
    const {panel,swell}=wall.material.uniforms, extent=-camera.matrixWorldInverse.elements[14];
    assert.equal(dusk.material.uniforms.panel.value,panel.value);
    assert.equal(dusk.material.uniforms.swell.value,swell.value);
    const depth=panel.value.w*extent/(extent+panel.value.w);
    const [across,upward,outward]=[0,1,2].map(i=>new THREE.Vector3().setFromMatrixColumn(camera.matrixWorld,i));
    const up=new THREE.Vector3().setFromMatrixColumn(root.matrixWorld,1).normalize(), level=up.dot(new THREE.Vector3().setFromMatrixPosition(root.matrixWorld));
    const meets=eye=>{
      const base=upward.clone().multiplyScalar((level-up.dot(outward)*depth)/up.dot(upward)).addScaledVector(outward,depth);
      return new THREE.Ray(eye,base.sub(eye).normalize()).intersectPlane(new THREE.Plane(outward,0),new THREE.Vector3()).dot(upward);
    };
    const [x,y,z]=new THREE.Vector3(seat.x,seat.y,seat.z).applyAxisAngle(new THREE.Vector3(1,0,0),(margin.angle-90)*Math.PI/180);
    const line=meets(across.clone().multiplyScalar(x).addScaledVector(upward,y).addScaledVector(outward,z));
    lines.push(line);
    assert.ok(line>0 && (depth>-4.001 || line<=11.001),JSON.stringify({seat,turn,inspect,line,depth}));
    if (depth<-4.001 && depth>-39.999) assert.ok(Math.abs(line-11)<1e-3,String(line));
    for (const x of [-52,-46,46,52]) {
      const eye=camera.position, side=eye.dot(across), widened=side+(x-side)*(1-depth/extent);
      const land=root.worldToLocal(across.clone().multiplyScalar(widened).addScaledVector(upward,(level-up.dot(outward)*depth)/up.dot(upward)).addScaledVector(outward,depth));
      assert.ok(Math.abs(swell.value.x*x+swell.value.y-.29*land.x-.155*land.z)<1e-6);
      assert.ok(Math.abs(swell.value.z*x+swell.value.w-.53*land.x+.51*land.z)<1e-6);
    }
  }
  assert.ok(lines.filter(line=>Math.abs(line-11)<1e-3).length>=lines.length/2,lines.join());
});

test('A crossing part keeps the program, uniforms and buffers of the whole it was taken from',()=>{
  const material=new THREE.ShaderMaterial({uniforms:{glow:{value:1}},side:THREE.DoubleSide});
  material.onBeforeCompile=()=>{};
  material.customProgramCacheKey=()=>'own';
  const {uniforms}=material, copy=ownMaterial(material);
  assert.equal(copy.uniforms,uniforms);
  assert.equal(material.uniforms,uniforms);
  for (const key of ['vertexShader','fragmentShader','side','onBeforeCompile','customProgramCacheKey']) assert.equal(copy[key],material[key]);
  copy.transparent=true;
  assert.equal(material.transparent,false);
  const geometry=new THREE.BoxGeometry(), range=sharedRange(geometry,6,12);
  assert.equal(range.index,geometry.index);
  assert.equal(range.attributes.position,geometry.attributes.position);
  assert.deepEqual([range.drawRange.start,range.drawRange.count],[6,12]);
  const sites=new THREE.InstancedBufferAttribute(new Float32Array(12),3), tail=instanceRange(sites,1,4);
  assert.equal(tail.count,3);
  tail.array[0]=7;
  assert.equal(sites.array[3],7);
});

test('Rocks are parted whole, by where each one stands, without losing or repeating a face',()=>{
  const centres=[[-20,5],[0,10],[30,12],[0,-40]], blocks=centres.map(([x,z])=>new THREE.BoxGeometry(18,4,6).translate(x,0,z));
  const position=[],index=[];
  for (const block of blocks) {
    const first=position.length/3, seen=new Map();
    const at=block.attributes.position;
    for (let i=0;i<block.index.count;i++) {
      const v=block.index.getX(i), key=[at.getX(v),at.getY(v),at.getZ(v)].join();
      if (!seen.has(key)) {
        seen.set(key,first+seen.size);
        position.push(at.getX(v),at.getY(v),at.getZ(v));
      }
      index.push(seen.get(key));
    }
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  geometry.setIndex(index);
  const [near,rest]=separate(geometry,(x,z)=>Math.abs(x)<25 && z>0);
  assert.deepEqual([...geometry.index.array],index);
  assert.equal(near.index,rest.index);
  assert.deepEqual([near.drawRange.count,rest.drawRange.count],[72,72]);
  const faces=({index:{array},drawRange:{start,count}})=>Array.from({length:count/3},(_,i)=>[...array.slice(start+3*i,start+3*i+3)].join());
  const all=Array.from({length:index.length/3},(_,i)=>index.slice(3*i,3*i+3).join());
  assert.deepEqual([...faces(near),...faces(rest)].sort(),all.sort());
  const owners=part=>[...new Set(faces(part).flatMap(face=>face.split(',')).map(v=>Math.floor(v/8)))].sort();
  assert.deepEqual([owners(near),owners(rest)],[[0,1],[2,3]]);
});
