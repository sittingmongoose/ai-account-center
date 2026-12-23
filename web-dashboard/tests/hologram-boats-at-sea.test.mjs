import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { afloat } from './fixtures/hologram-cutters.mjs';
import { solidScenery } from './fixtures/hologram-clearance.mjs';
import { functionSource, program } from './glsl-float.mjs';
import { foam } from '../hologram/worlds/cutters.js';
import { routes } from '../hologram/worlds/coast-clock.js';
import { controlsHidden, keepCalm, laptop } from './fixtures/hologram-flights.mjs';
import { exhibit } from './browser/optics/samples.js';
import { windowOpening } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';

const screens={'13 inch':[290.53,188.84],'16 inch':[345.6,223.4],'27 inch':[596.7,335.7],ultrawide:[800,335]};
const windows={'controls hidden':controlsHidden,'controls shown':{...controlsHidden,top:102,bottom:834}};
const straight=[[0,0],[.25,0],[.5,0],[.75,0],[1,0]],turned=[[0,40],[0,-75],[0,75],[0,120],[0,180],[0,-135],[.5,120],[1,-40],[1,45],[1,90],[1,135],[1,180]];
const boats=[0,1,2,3],lap=112,every=4,horizon=-600,deck=.8,wet=.12;
const least={sea:2,rock:2,boat:12};

function hulls({geometry:{attributes:{position,voyage}}}) {
  const directions=Array.from({length:24},(_,i)=>[Math.cos(i*Math.PI/12),Math.sin(i*Math.PI/12)]);
  return boats.map(berth=>{
    const low=Array.from({length:position.count},(_,i)=>i).filter(i=>voyage.getY(i)===berth && position.getY(i)<deck);
    const reach=([u,v])=>i=>u*position.getX(i)+v*position.getZ(i);
    return directions.map(way=>{
      const far=reach(way),tip=low.reduce((most,i)=>far(i)>far(most) ? i : most);
      return new THREE.Vector3(position.getX(tip),0,position.getZ(tip)).multiplyScalar(voyage.getZ(tip));
    });
  });
}

function inside(outline,x,z) {
  let least=Infinity,within=false;
  outline.forEach(([a,b],i)=>{
    const [c,d]=outline.at(i-1),u=c-a,v=d-b,along=THREE.MathUtils.clamp(((x-a)*u+(z-b)*v)/(u*u+v*v),0,1);
    least=Math.min(least,Math.hypot(x-a-along*u,z-b-along*v));
    if (b>z!==d>z && x<a+(z-b)/v*u) within=!within;
  });
  return within ? least : -least;
}

function lighthouse(t,config,pane) {
  const {scene,stage,passes,rig,size}=foldedWorld(t,exhibit('heat'));
  Object.assign(size,pane);
  stage.resize();
  return {scene,passes,rig,show(clock,progress,turn) {
    stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}};
    assert.ok(stage.frame(config,config.seat,1,clock,true,0,{inspect:progress>0,angle:THREE.MathUtils.degToRad(turn)}));
    scene.updateMatrixWorld(true);
  }};
}

function seaOnTheGlass(t,config,pane) {
  const {scene,passes,rig,show}=lighthouse(t,config,pane),glass=tabletop(),{uniforms:{crest,glass:frame}}=glass.overlays.find(({name})=>name==='Glass shoreline').material;
  t.after(()=>{ for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays,...glass.foreground]) { geometry.dispose(); material.dispose(); } });
  const {halfWidth}=windowOpening(config),behind=halfWidth*(config.seat.z-horizon)/config.seat.z;
  return (progress,turn)=>{
    for (let i=0;i<3;i++) show(0,progress,turn);
    glass.update(scene,passes(),config,pane,rig(),progress,0);
    const line=[[-behind,horizon]];
    for (let i=0;i<crest.value.length;i+=3) {
      const [x,,z]=crest.value.slice(i,i+3);
      if (Math.hypot(x-line.at(-1)[0],z-line.at(-1)[1])>.01) line.push([x,z]);
    }
    return {outline:[...line,[behind,horizon]],toGlass:frame.value.clone().invert()};
  };
}

function fleetAtSea(t,config,pane) {
  const ends=seaOnTheGlass(t,config,pane),{scene,passes,rig,show}=lighthouse(t,config,pane),{halfHeight}=windowOpening(config);
  show(0,0,0);
  const {root}=rig(),boat=scene.getObjectByName('Island cutters'),shapes=hulls(boat),rocks=solidScenery(root,[],wet),flat=new THREE.Vector3();
  return (progress,turn)=>{
    const {outline,toGlass}=ends(progress,turn),worst={sea:{gap:Infinity},rock:{gap:Infinity},boat:{gap:Infinity},foot:-Infinity};
    function note(kind,gap,clock,berth,from) {
      assert.ok(Number.isFinite(gap),`boat ${berth} has no place at ${clock} s, zoom ${progress}, turn ${turn}`);
      if (gap<worst[kind].gap) worst[kind]={gap,clock,berth,from};
    }
    show(0,progress,turn);
    const scale=root.getWorldScale(new THREE.Vector3()).x/passes()[0].unitsPerMm;
    for (let clock=0;clock<lap;clock+=every) {
      show(clock,progress,turn);
      const lines=shapes.map((shape,berth)=>shape.map(point=>afloat(boat,berth)(point))),local=lines.map(line=>line.map(point=>root.worldToLocal(point.clone())));
      lines.forEach((line,berth)=>{
        let foot=Infinity;
        for (const point of line) {
          flat.copy(point).applyMatrix4(toGlass);
          note('sea',inside(outline,flat.x,flat.z),clock,berth);
          foot=Math.min(foot,flat.y*config.seat.z/(config.seat.z-flat.z)-halfHeight);
        }
        worst.foot=Math.max(worst.foot,foot);
        const {distance,from}=rocks.distance(local[berth].flatMap(point=>point.toArray()));
        note('rock',distance*scale,clock,berth,from);
        for (const other of local.slice(berth+1)) for (const a of local[berth]) for (const b of other) note('boat',a.distanceTo(b)*scale,clock,berth);
      });
    }
    return worst;
  };
}

for (const [screen,[widthMm,heightMm]] of Object.entries(screens)) for (const [bars,pane] of Object.entries(windows)) {
  test(`On a ${screen} screen, ${bars}, every hull stays on the sea, off the rocks and away from the other boats`,t=>{
    const look=fleetAtSea(t,{...laptop,widthMm,heightMm},pane),seen=[...straight,...turned].map(([progress,turn])=>({view:`zoom ${progress}, turn ${turn}`,turn,...look(progress,turn)}));
    t.diagnostic(seen.map(({view,sea,rock,boat,foot})=>`${view}: ${[sea,rock,boat].map(({gap})=>gap.toFixed(1)).join(' / ')}, upper frame ${foot.toFixed(1)}`).join('; '));
    for (const {view,turn,foot,...gaps} of seen) {
      for (const [kind,wanted] of Object.entries(least)) {
        const {gap,clock,berth,from=kind}=gaps[kind];
        assert.ok(gap>=wanted,`boat ${berth} is ${gap.toFixed(1)} mm from the ${kind==='sea' ? 'end of the sea' : from} at ${clock} s, ${view}`);
      }
      if (!turn) assert.ok(foot<-3,`a whole hull goes behind the upper frame, ${view}`);
    }
  });
}

test('The red boat is heard from as far away as it sails',t=>{
  const {scene,rig,show}=lighthouse(t,laptop,controlsHidden);
  show(0,0,0);
  const {root,phase}=rig(),red=afloat(scene.getObjectByName('Island cutters'),2),earshot=51,origin=new THREE.Vector3();
  for (const [progress,turn] of [[0,0],[1,0],[0,40],[1,-120]]) for (let clock=0;clock<lap;clock+=14) {
    show(clock,progress,turn);
    const {z}=red(new THREE.Vector3()).sub(origin.setFromMatrixPosition(root.matrixWorld)).divideScalar(root.getWorldScale(new THREE.Vector3()).x*earshot);
    assert.ok(Math.abs(phase.soundLevels[2]-Math.max(-1,z))<1e-6 && z<-.3,`${phase.soundLevels[2]} and ${z} at ${clock} s, zoom ${progress}, turn ${turn}`);
  }
});

function canvas({geometry:{index:{array},attributes:{position,paint,voyage}},material:{uniforms:{balance:{value:sway},seconds}}}) {
  const cloth=[2,3,10],flat=boats.map(()=>[]),heading=[],scale=[];
  for (let at=0;at<array.length;at+=3) {
    const corners=[...array.slice(at,at+3)],berth=voyage.getY(corners[0]);
    if (!corners.every(i=>cloth.includes(paint.getX(i)))) continue;
    heading[berth]=voyage.getX(corners[0]);
    scale[berth]=voyage.getZ(corners[0]);
    flat[berth].push(...corners.map(i=>new THREE.Vector3().fromBufferAttribute(position,i)));
  }
  return berth=>{
    const phase=heading[berth]*9+seconds.value*1.36,first=Math.sin(phase),second=Math.sin(phase*1.77+heading[berth]),flagship=scale[berth]>1.5;
    const heel=flagship ? .095+.041*first+.54*sway.z : .104+.063*first+.022*second,pitch=flagship ? .013*second+sway.y : .045*second-.031*first;
    const lean=new THREE.Euler(heel,0,pitch,'ZXY');
    return flat[berth].map(point=>point.clone().applyEuler(lean).multiplyScalar(scale[berth]));
  };
}

function deepestOver(corners,above) {
  let deepest=Infinity;
  for (let at=0;at<corners.length;at+=3) for (let side=0;side<3;side++) {
    const from=corners[at+side],to=corners[at+(side+1)%3],start=above(from),end=above(to);
    if (start>0) deepest=Math.min(deepest,from.z);
    if (start*end<0) deepest=Math.min(deepest,from.z+(to.z-from.z)*start/(start-end));
  }
  return deepest;
}

function sailsOverTheFrame(t,config,seen) {
  const ends=seaOnTheGlass(t,config,controlsHidden),{scene,show}=lighthouse(t,config,controlsHidden),{halfHeight}=windowOpening(config);
  const boat=scene.getObjectByName('Island cutters'),mast=Array.from({length:35},(_,i)=>i/4),cloths=canvas(boat),before=[1,1,1,1];
  for (const [progress,turn] of [[0,0],[.5,0],[0,40],[0,-40],[1,120]]) {
    const {toGlass}=ends(progress,turn);
    show(0,progress,turn);
    for (let clock=0;clock<lap;clock+=.25) {
      show(clock,progress,turn);
      for (const [berth,[,,size]] of routes.entries()) {
        const place=afloat(boat,berth),line=mast.map(height=>place(new THREE.Vector3(.86*size,height*size,0)).applyMatrix4(toGlass));
        const rise=({y,z})=>y*config.seat.z/(config.seat.z-z)-halfHeight,over=line.some(point=>point.z>0 && rise(point)>1),first=line.findIndex(({z})=>z>0);
        const shown=boat.material.uniforms.overFrame?.value.getComponent(berth) ?? 1,moment=`boat ${berth} at ${clock} s on ${config.widthMm} mm, zoom ${progress}, turn ${turn}`;
        if (over && first>0) {
          const {y,z}=line[first-1],crossing=y+(line[first].y-y)*z/(z-line[first].z)-halfHeight;
          if (crossing>0) {
            seen.loose[berth]++;
            assert.ok(shown<.004,`${moment}: a piece of sail shows ${crossing.toFixed(1)} mm above the frame's edge without its boat, brightness ${shown.toFixed(2)}`);
          }
          const deepest=deepestOver(cloths(berth).map(point=>place(point).applyMatrix4(toGlass)),({y,z})=>y*config.seat.z-halfHeight*(config.seat.z-z));
          if (deepest<0) {
            seen.torn[berth]++;
            assert.ok(shown<.1,`${moment}: the sail over the frame has a notch ${-deepest.toFixed(1)} mm behind the glass, brightness ${shown.toFixed(2)}`);
          }
          if (deepest>10 && deepest<Infinity) {
            seen.held[berth]++;
            assert.ok(shown>.99,`${moment}: the sail is dimmed to ${shown.toFixed(2)} although all of it over the frame stands ${deepest.toFixed(1)} mm in front of the glass`);
          }
          if (clock) assert.ok(Math.abs(shown-before[berth])<.6,`${moment}: the sail over the frame jumps from ${before[berth].toFixed(2)} to ${shown.toFixed(2)}`);
        }
        before[berth]=shown;
      }
    }
  }
}

test('A sail shows over the frame only while it hangs on its boat',t=>{
  const seen={loose:[0,0,0,0],torn:[0,0,0,0],held:[0,0,0,0]};
  for (const [widthMm,heightMm] of Object.values(screens)) sailsOverTheFrame(t,{...laptop,widthMm,heightMm},seen);
  t.diagnostic(`quarter seconds with the sail over the frame, boat by boat: come loose ${seen.loose.join('/')}, partly behind the glass ${seen.torn.join('/')}, whole ${seen.held.join('/')}`);
  assert.ok(seen.loose[2]>40 && seen.torn[2]>40 && seen.held[2]>15,'the red boat passes behind the frame and in front of it');
});

test('Only the part of a boat over the frame is dimmed, up to being left out',t=>{
  const {scene}=lighthouse(t,laptop,controlsHidden),{fragmentShader}=scene.getObjectByName('Island cutters').material;
  const first=fragmentShader.indexOf('float shown='),last=fragmentShader.indexOf('if(shown<.004) discard;',first);
  assert.ok(first>0 && last>first && fragmentShader.includes('gl_FragColor=vec4(light*shown,1.);'));
  const sail=program([`float shownAt(vec4 at){ pane=at; ${fragmentShader.slice(first,last)} return shown; }`],{pane:[0,0,0,0]});
  for (const depth of [.4,1,90]) for (const [x,y,over] of [[0,0,0],[.99,-.99,0],[-1.01,.2,1],[.3,1.01,1],[1.1,1.1,1]]) for (const share of [0,.3,1]) {
    assert.ok(Math.abs(sail.call('shownAt',[[x*depth,y*depth,depth,share]])-(over ? share : 1))<1e-6);
  }
});

function wakes(scene) {
  let found;
  scene.traverse(({material})=>{ found??=material?.uniforms?.cutters?.value; });
  return found;
}

test('A turning boat keeps a wake as wide as it is, and the wake follows the way it came',t=>{
  const {scene,show}=lighthouse(t,laptop,controlsHidden),boat=scene.getObjectByName('Island cutters'),{value:fleetNow}=boat.material.uniforms.fleet,bends=wakes(scene),every=.25,back=8;
  let followed=0;
  for (const [progress,turn] of [[0,0],[1,0],[.5,0],[0,40],[1,-40]]) {
    show(0,progress,turn);
    const ways=routes.map(()=>[]);
    for (let clock=0;clock<lap+20;clock+=every) {
      show(clock,progress,turn);
      for (const [berth,[,,size]] of routes.entries()) {
        const {x,y:z,z:course}=fleetNow[berth],{w:bend}=bends[2*berth],moment=`boat ${berth} at ${clock} s, zoom ${progress}, turn ${turn}`,way=ways[berth];
        const slope=2*Math.sqrt(11*Math.abs(bend)),share=1/Math.hypot(1,slope);
        assert.ok(share>.35,`${moment}: the wake is squeezed to ${(100*share).toFixed(0)} % of its width`);
        way.push({x,z,course,at:way.length ? way.at(-1).at+Math.hypot(x-way.at(-1).x,z-way.at(-1).z) : 0});
        const start=way.findLastIndex(({at})=>at<=way.at(-1).at-back*size);
        if (start<0 || way.slice(start).some(then=>Math.cos(then.course-course)<Math.cos(.6))) continue;
        const u=(way[start].x-x)/size,v=(way[start].z-z)/size,aft=-(u*Math.cos(course)+v*Math.sin(course)),aside=v*Math.cos(course)-u*Math.sin(course);
        followed++;
        assert.ok(Math.abs(aside-bend*aft*aft)<.18*(5.75+aft),`${moment}: the wake runs ${(aside-bend*aft*aft).toFixed(2)} boat sizes beside the way it came`);
      }
    }
  }
  t.diagnostic(`${followed} wakes compared with the way the boat came`);
  assert.ok(followed>4000);
});

test('A wake ends softly at the side of its strip',()=>{
  const sea=program([functionSource(foam,'trail')],{northsea:0,seconds:3,daylight:0,wakeEnd:22},{textureGrad:()=>[.5,.5,.5,1]}),water=[.01,.05,.08];
  const light=(aft,side,bend)=>Math.max(...sea.call('trail',[water,[-aft,side],[0,0],[0,0],bend,5.75+aft]).map((value,i)=>Math.abs(value-water[i])));
  let brightest=0;
  for (let aft=0;aft<16;aft+=.25) for (const bend of [.02,.06,.155]) for (const side of [-1,1]) {
    assert.ok(light(aft,10.95*side,bend*side)<.002,`the wake is cut off at the side, ${aft} behind, bend ${bend}`);
    for (let at=0;at<8;at+=.5) brightest=Math.max(brightest,light(aft,at*side,bend*side));
  }
  assert.ok(brightest>.2);
});

const fleet=(root,node)=>node.material.uniforms.fleet.value.map(({x,y:z})=>root.localToWorld(new THREE.Vector3(x,0,z)));
keepCalm([{kind:'heat',name:'Island cutters',guest:'fleet of the lighthouse',starts:[42,55,68,81],turns:[-195,-67,60],spots:fleet,jolt:3,pane:controlsHidden}]);
