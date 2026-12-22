import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { centre, outline } from './fixtures/hologram-outline.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults, windowOpening } from '../hologram/projection.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { drawStyle } from '../../ios-app/Renderer/programs.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { surfaceVertex, washCrest } from '../hologram/worlds/wash-surface.js';
import { funnelAxisAt, funnelFadeAt, funnelPath, funnelWidthAt } from '../hologram/worlds/squall-field.js';
import { functionSource, program } from './glsl-float.mjs';

const guests={
  skyline:['Night airship'],
  stack:['Balloon over the rim'],
  ring:['Lava bombs'],
  beams:['Hoisted container'],
  heat:['Breaching whale'],
  deck:['Umbrella in the gust'],
  columns:['Tractor in the storm'],
};
const hovering={deck:'Umbrella in the gust',columns:'Tractor in the storm',ribbon:'Rescue helicopter'};
const waterline={ring:0,beams:0,heat:0};
const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin'};
const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin'};
const seat={x:0,y:0,z:550},half=[laptop.widthMm/2,laptop.heightMm/2],opening=windowOpening(laptop);
const {smoothstep}=THREE.MathUtils,ragged=[-.3,-.15,0,.15,.3];
const farthestLead=230,nearestLead=40,mostTriangles=12000,mostDraws=4,calmest=60,step=.25,mostAskew=20,mostPast=3;
const hurled={ring:{fastest:260,overFrame:.08}},gliding={fastest:calmest,overFrame:.1};

function clearThrough(eye,point,clock,closeup) {
  const spot=new THREE.Vector3(),steps=600,thick=eye.distanceTo(point)/steps;
  let depth=0;
  for (let i=0;i<steps;i++) {
    spot.lerpVectors(point,eye,(i+.5)/steps);
    const h=spot.y/funnelPath.height;
    if (h<0 || h>1) continue;
    const [x,z]=funnelAxisAt(spot.y,clock),width=funnelWidthAt(spot.y),out=Math.hypot(spot.x-x,spot.z-z)/width,flare=smoothstep(h,.35,.84);
    const smoke=billow=>(1.12-.3*flare)*(1-smoothstep(out-billow,.35,1.03))+(.25+.28*flare)*smoothstep(billow,0,.36)*(1-smoothstep(out-1.3*billow,.8,1.62));
    depth+=funnelFadeAt(spot.y,closeup)*3.76/width*ragged.reduce((sum,billow)=>sum+smoke(billow),0)/ragged.length*thick;
  }
  return Math.exp(-depth);
}

function throughSmoke({material:{vertexShader,uniforms}}) {
  const first=vertexShader.indexOf('vec3 from=viewer-stem'),last=vertexShader.indexOf('vec4 view=',first),values=['smoke','viewer','stem','rising','zenith'].map(name=>[name,uniforms[name].value.toArray()]);
  assert.ok(first>0 && last>first);
  const shader=program([`float shownAt(vec3 p){ vec2 film=vec2(1.); ${vertexShader.slice(first,last)} return film.y; }`],Object.fromEntries(values));
  return point=>shader.call('shownAt',[point.toArray()]);
}

function setting(t,kind) {
  const {stage,passes,rig}=foldedWorld(t,exhibit(kind));
  const show=(clock,{config=laptop,eye=seat,spread=0,effects=true,inspect=false,angle}={})=>
    assert.ok(stage.frame({...config,seat:config===phone ? eye : seat},eye,1,clock,effects,500,{spread,inspect,...angle!==undefined && {angle}}));
  const drawn=node=>{
    const parts=[];
    node.traverse(part=>part.isMesh && parts.push(part));
    return parts;
  };
  const shape=part=>outline(part,passes()[0],rig().root,half);
  const seen=node=>{
    node.updateWorldMatrix(true,true);
    const parts=drawn(node),points=shape(node);
    const beside=({x,y})=>Math.abs(x)>opening.halfWidth || Math.abs(y)>opening.halfHeight,sunk=({above})=>above<waterline[kind],onScreen=({x,y})=>Math.abs(x)<half[0] && Math.abs(y)<half[1],beyond=points.filter(point=>onScreen(point) && beside(point) && !sunk(point));
    const hidden=point=>Math.abs(point.x)>half[0] || Math.abs(point.y)>half[1] || sunk(point) || point.lead<0 && beside(point);
    return {visible:node.visible,...centre(node,passes()[0],rig().root,half),
      front:points.filter(({lead})=>lead>0),before:beyond.filter(({lead})=>lead>=0),behind:beyond.filter(({lead})=>lead<0),covers:beyond.filter(({lead})=>lead>=0).length/points.length,
      away:parts.every(part=>part.material.transparent && !part.material.depthWrite && part.material.uniforms.glow?.value<.02 || shape(part).every(hidden))};
  };
  const askew=part=>{
    const model=new THREE.Matrix4().multiplyMatrices(passes()[0].camera.matrixWorldInverse,part.matrixWorld),eye=new THREE.Vector3().setFromMatrixPosition(model).negate();
    const columns=[0,1,2].map(k=>new THREE.Vector3().setFromMatrixColumn(model,k));
    const shaded=new THREE.Vector3(...columns.map(column=>column.dot(eye))),real=new THREE.Vector3(...columns.map(column=>column.normalize().dot(eye)));
    return THREE.MathUtils.radToDeg(shaded.angleTo(real));
  };
  const shadow=({geometry:{attributes:{tint,veil}}})=>tint && veil && Array.from({length:tint.count},(_,i)=>i).some(i=>veil.getX(i)>0 && [0,1,2].every(k=>tint.getComponent(i,k)===0));
  return {show,seen,drawn,askew,shadow,camera:()=>passes()[0].camera,phase:()=>rig().phase,world:()=>rig().root,guest:name=>rig().root.getObjectByName(name)};
}

for (const [kind,names] of Object.entries(guests)) for (const name of names) {
  test(name+' passes over the frame in front of it and never appears or leaves in plain sight',t=>{
    const {show,seen,guest}=setting(t,kind),{fastest,overFrame}=hurled[kind] ?? gliding;
    for (const inspect of [false,true]) {
      const lap=[];
      for (let i=0;i<360;i++) {
        show(40+i*step,{inspect});
        lap.push(seen(guest(name)));
      }
      const shown=lap.filter(({visible})=>visible),over=shown.filter(({covers})=>covers>.05);
      assert.ok(shown.length>.4*lap.length,`${shown.length} of ${lap.length} moments`);
      assert.ok(over.length>overFrame*lap.length,`${over.length} moments over the frame`);
      assert.ok(shown.every(({lead})=>lead<farthestLead),`${Math.max(...shown.map(({lead})=>lead))} mm`);
      shown.forEach(({before,behind},i)=>{
        assert.ok(before.every(({lead})=>lead>nearestLead),`${name} touches the frame at ${i}: ${Math.min(...before.map(({lead})=>lead))} mm`);
        assert.ok(!before.length || !behind.length,`${name} is cut by the frame at ${i}`);
      });
      lap.forEach((now,i)=>{
        const was=lap[i-1] ?? now;
        if (now.visible!==was.visible) return assert.ok((now.visible ? now : was).away,`${name} pops at ${i}`);
        const speed=Math.hypot(now.x-was.x,now.y-was.y)/step;
        if (now.visible) assert.ok(speed<fastest || now.away || was.away,`${name} rushes at ${i}: ${speed} mm/s`);
      });
    }
  });

  test(name+' and all it brings are shaded from where the viewer sits, and shadows only take light away',t=>{
    const {show,drawn,askew,shadow,guest}=setting(t,kind);
    show(40);
    const parts=drawn(guest(name)),shadows=parts.filter(shadow);
    for (let clock=40;clock<80;clock+=.5) {
      show(clock);
      if (!guest(name).visible) continue;
      guest(name).updateWorldMatrix(true,true);
      for (const part of parts) assert.ok(askew(part)<mostAskew,`${part.name} is shaded ${askew(part)} degrees off at ${clock}`);
      for (const {name,material:{uniforms:{key,sky}}} of shadows) assert.ok(key.value.length()+sky.value.length()===0,`${name} shines in its shadow at ${clock}`);
    }
  });

  test(name+' keeps its place while the head moves, and flies only before the upright window',t=>{
    const {show,drawn,guest,phase}=setting(t,kind),where=()=>[...guest(name).matrixWorld.elements],above={x:0,y:260,z:350};
    show(40,{config:phone,eye:above});
    assert.ok(phase().guests.length>0 && !guest(name));
    let clock=40;
    for (show(clock);!guest(name).visible;show(clock)) clock+=1;
    const still=where();
    for (const eye of [{x:42,y:0,z:550},{x:-42,y:30,z:470},seat]) {
      show(clock,{eye});
      assert.ok(where().every((v,i)=>Math.abs(v-still[i])<1e-6),JSON.stringify(eye));
    }
    const parts=drawn(guest(name)),triangles=parts.reduce((sum,{geometry:{index,attributes:{position}}})=>sum+(index??position).count/3,0);
    assert.ok(triangles<=mostTriangles && parts.length<=mostDraws,`${triangles} triangles in ${parts.length} draws`);
    for (const hidden of [{effects:false},{spread:1},{config:phone,eye:above}]) {
      show(clock,hidden);
      assert.equal(guest(name).visible,false,Object.keys(hidden)[0]);
    }
  });
}

for (const [kind,names] of Object.entries(guests)) for (const name of names) test(name+' throws its light on the frame at the moment shown, also right after a jump in time',t=>{
  const {show,phase,guest}=setting(t,kind);
  show(40);
  const visiting=guest(name),lamp=phase().lamps.find(({node})=>visiting.getObjectById(node.id)),first=[],again=[];
  for (let i=0;i<48;i++) {
    const clock=40+7.3*i%60;
    show(clock);
    first.push(lamp.level);
    show(clock);
    again.push(lamp.level);
  }
  assert.ok(Math.max(...again)>.2);
  assert.deepEqual(first,again);
});

for (const kind of [...Object.keys(guests),'ribbon']) test('Every shape that '+kind+' keeps for its visitors can be packed for the app',t=>{
  const shapes=on=>Object.keys(bakeScenery(()=>setting(t,kind).show(40,{config:on,eye:on===phone ? {x:0,y:260,z:350} : seat}),{packed:true}).directory);
  const folded=shapes(phone),upright=shapes(laptop);
  assert.ok(folded.length>0 && folded.every(key=>upright.includes(key)));
});

for (const kind of [...Object.keys(guests),'ribbon']) test('The app can draw every surface of '+kind+' and its visitors as they are',t=>{
  const {show,drawn,world}=setting(t,kind);
  show(40);
  const surfaces=drawn(world()).filter(({material})=>material.visible);
  assert.ok(surfaces.length>10);
  for (const surface of surfaces) assert.ok(drawStyle(surface,{attributes:[],readableDepth:true}).blend);
});

test('The highest water the tug can push up is the height its own shader can reach',()=>{
  const written=shape=>shape.exec(surfaceVertex).slice(1).map(Number);
  const [power]=written(/smoothstep\(\.0,\.8,hull\.y\),\.61,(\d*\.\d+)\)/),[echo]=written(/float chop = sin\(flow\)\+(\.\d+)\*sin/);
  const [still,ramp,chop,sunk]=written(/h = rise\*\((\.\d+)\+(\.\d+)\*ramp\+(\.\d+)\*chop\)\*power-(\.\d+);/);
  assert.ok(Math.abs(power*(still+ramp+chop*(1+echo))-sunk-washCrest)<1e-9);
});

test('The shadow and the foam under the hoisted container lie on the highest water the tug can push up, from every seat',t=>{
  const {show,drawn,guest,world,camera}=setting(t,'beams');
  for (const inspect of [false,true]) for (const eye of [seat,{x:0,y:-60,z:550},{x:45,y:60,z:450}]) for (const clock of [45,46,47]) {
    show(clock,{inspect,eye});
    const hoisted=guest('Hoisted container');
    hoisted.updateWorldMatrix(true,true);
    const water=world().matrixWorld,viewer=new THREE.Vector3().setFromMatrixPosition(camera().matrixWorld).applyMatrix4(water.clone().invert());
    const depth=(point,height)=>viewer.clone().lerp(point,(viewer.y-height)/(viewer.y-point.y)).applyMatrix4(water).project(camera()).z;
    const [,,,,,,,,,,far,,,,near]=camera().projectionMatrix.elements;
    const flat=drawn(hoisted).filter(({name})=>['Hoist shadow on the water','Hoist wash'].includes(name));
    assert.ok(hoisted.visible && flat.length===2);
    for (const {name,geometry:{attributes:{position}},material:{uniforms:{recede}},matrixWorld} of flat) for (let i=0;i<position.count;i++) {
      const point=new THREE.Vector3().fromBufferAttribute(position,i).applyMatrix4(matrixWorld).applyMatrix4(water.clone().invert());
      if (point.y<0) continue;
      const farPlane=washCrest*(1+far)/near*point.clone().applyMatrix4(water).distanceTo(camera().getWorldPosition(new THREE.Vector3()));
      const shown=THREE.MathUtils.lerp(depth(point,point.y),1,recede.value),where=`${name} at ${clock}, ${inspect ? 'close' : 'wide'}, ${JSON.stringify(eye)}`;
      assert.ok(shown<=depth(point,washCrest-farPlane),`${where} is cut by the foam of the tug`);
      assert.ok(shown>=depth(point,1.25*washCrest),`${where} is lifted too far`);
    }
  }
});

test('Visitors that meet no water keep the depth their world gives them',t=>{
  const kept=Object.entries(guests).filter(([kind])=>kind!=='beams').flatMap(([kind,[name]])=>{
    const {show,drawn,guest,phase}=setting(t,kind);
    let clock=40;
    for (show(clock);!guest(name).visible;show(clock)) clock+=1;
    return drawn(guest(name)).flatMap(({material})=>material.uniforms?.recede ?? []).map(({value})=>value===(phase().depthShift ?? 0));
  });
  assert.ok(kept.length>5 && kept.every(Boolean));
});

test('The tractor is covered over the width and height the tornado is drawn with',t=>{
  const {show,guest}=setting(t,'columns');
  show(40);
  const {fragmentShader}=guest('Supercell').material,first=fragmentShader.indexOf('float growth = h*'),last=fragmentShader.indexOf('vec4 track',first);
  assert.ok(first>0 && last>first);
  const drawn=program([`float widthAt(float h){ ${fragmentShader.slice(first,last)} return width; }`]);
  const [from,fade]=['float thinsFrom','float topFade'].map(name=>fragmentShader.match(new RegExp(name+' = [^;]+;'))[0]);
  const top=program([functionSource(fragmentShader,'ramp'),`float fadeAt(float py,float closeup){ ${from} ${fade} return topFade; }`]);
  for (let y=0;y<=funnelPath.height;y+=2) {
    assert.ok(Math.abs(drawn.call('widthAt',[y/funnelPath.height])-funnelWidthAt(y))<1e-5,`as wide at height ${y}`);
    for (const closeup of [0,.5,1]) assert.ok(Math.abs(top.call('fadeAt',[y,closeup])-funnelFadeAt(y,closeup))<1e-5,`as thin at height ${y}`);
  }
});

test('The tornado covers the tractor as much as its smoke stands in front of it, from every seat',t=>{
  const {show,guest,world,camera,phase}=setting(t,'columns'),counted={gone:0,seen:0,between:0};
  const heads={'the seat':seat,'the right':{x:91,y:0,z:550},'the left':{x:-91,y:0,z:550},'close by':{x:0,y:0,z:325},'above':{x:0,y:60,z:500},'below':{x:0,y:-60,z:500}};
  let worst=0,sum=0,all=0;
  for (const turn of [0,140]) for (const inspect of [false,true]) for (const [from,eye] of Object.entries(heads)) for (let clock=39.5;clock<49;clock+=.95) {
    show(clock,{inspect,eye,angle:THREE.MathUtils.degToRad(turn)});
    assert.equal(phase().stormBank.length(),0,'the storm stands upright wherever the tractor drives');
    const machine=guest('Tractor in the storm'),thinned=throughSmoke(machine),{position}=machine.geometry.attributes;
    world().updateWorldMatrix(true,true);
    const home=world().matrixWorld.clone().invert(),viewer=new THREE.Vector3().setFromMatrixPosition(camera().matrixWorld).applyMatrix4(home);
    for (let i=0;i<position.count;i+=997) {
      const own=new THREE.Vector3().fromBufferAttribute(position,i),point=own.clone().applyMatrix4(machine.matrixWorld).applyMatrix4(home);
      const real=clearThrough(viewer,point,clock,Number(inspect)),shown=thinned(own),off=Math.abs(shown-real);
      counted[real<.05 ? 'gone' : real>.95 ? 'seen' : 'between']++;
      worst=Math.max(worst,off);
      sum+=off;
      all++;
      assert.ok(off<.25,`${shown.toFixed(2)} of the tractor shows where the smoke lets ${real.toFixed(2)} through, at ${clock.toFixed(2)} s from ${from}, ${inspect ? 'close' : 'wide'}, turned ${turn} degrees`);
    }
  }
  t.diagnostic(`${all} points, off by ${(sum/all).toFixed(3)} on average and ${worst.toFixed(2)} at most; behind the smoke ${counted.gone}, clear of it ${counted.seen}, at its edge ${counted.between}`);
  assert.ok(sum/all<.03 && counted.gone>200 && counted.seen>200 && counted.between>200);
});

test('The tractor sinks into the tornado and comes out of it without a jump',t=>{
  const {show,guest}=setting(t,'columns'),every=.05;
  for (const inspect of [false,true]) {
    let before=null,lowest=1;
    for (let clock=36;clock<72;clock+=every) {
      show(clock,{inspect});
      const machine=guest('Tractor in the storm'),thinned=throughSmoke(machine),{position}=machine.geometry.attributes;
      const now=Array.from({length:12},(_,k)=>thinned(new THREE.Vector3().fromBufferAttribute(position,k*1409)));
      now.forEach((shown,k)=>assert.ok(Math.abs(shown-(before ?? now)[k])<.2,`from ${before?.[k].toFixed(2)} to ${shown.toFixed(2)} at ${clock.toFixed(2)} s, ${inspect ? 'close' : 'wide'}`));
      before=now;
      lowest=Math.min(lowest,...now);
    }
    assert.ok(lowest<.05,`the ${inspect ? 'close' : 'wide'} route passes behind the smoke`);
  }
});

for (const [kind,name] of Object.entries(hovering)) test(name+' is whole on the screen from every seat while it is in front of the glass',t=>{
  const {show,seen,guest}=setting(t,kind),heads={'the seat':seat,'the right':{x:91,y:0,z:550},'the left':{x:-91,y:0,z:550},'close by':{x:0,y:0,z:325}};
  let out=0;
  for (const inspect of [false,true]) for (let clock=40;clock<130;clock+=.5) {
    show(clock,{inspect});
    if (!guest(name).visible) continue;
    const {front}=seen(guest(name));
    out+=front.length>0;
    for (const {x,y,lead} of front) for (const [from,eye] of Object.entries(heads)) {
      const across=x*(1-lead/seat.z),up=y*(1-lead/seat.z),grown=eye.z/(eye.z-lead);
      const past=Math.max(Math.abs(eye.x+(across-eye.x)*grown)-half[0],Math.abs(up*grown)-half[1]);
      assert.ok(past<mostPast,`${past} mm past the edge at ${clock} from ${from}`);
    }
  }
  assert.ok(out>100,`${out} moments in front of the glass`);
});

test('Rescue helicopter hovers over the frame in front of it and leaves the frame again',t=>{
  const {show,seen,phase,guest}=setting(t,'ribbon'),round=42;
  for (const inspect of [false,true]) {
    const lap=[];
    for (let i=0;i<round/step;i++) {
      show(2+i*step,{inspect});
      lap.push(seen(guest('Rescue helicopter')));
    }
    const over=lap.filter(({covers})=>covers>.04);
    assert.ok(over.length*step>5 && over.length*step<20,`${over.length*step} s over the frame`);
    lap.forEach(({before,behind,x,y},i)=>{
      const was=lap[i-1] ?? lap[i];
      assert.ok(before.every(({lead})=>lead>15),`touches the frame at ${2+i*step}: ${Math.min(...before.map(({lead})=>lead))} mm`);
      assert.ok(!before.length || !behind.length,`cut by the frame at ${2+i*step}`);
      assert.ok(Math.hypot(x-was.x,y-was.y)/step<calmest,`rushes at ${2+i*step}`);
    });
  }
  assert.ok(phase().lamps.length>0);
  const away={x:0,y:260,z:350};
  show(10,{config:phone,eye:away});
  assert.equal(guest('Rotor flurry').visible,false);
});
