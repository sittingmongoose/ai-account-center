import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './hologram-fold.mjs';
import { craftSurface, frameFlockSurface, hawkSurface, movingThings, solidScenery } from './hologram-clearance.mjs';
import { outline } from './hologram-outline.mjs';
import { exhibit } from '../browser/optics/samples.js';
import { defaults, windowOpening } from '../../hologram/projection.js';

export const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin',seat:{x:0,y:0,z:550}};
export const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin',seat:{x:0,y:260,z:350}};
export const views=[[0,0],[.25,0],[.5,0],[.75,0],[1,0]],turned=[[0,-90],[0,40],[0,180],[1,-60],[1,40],[1,120]];

export const controlsHidden={width:1470,height:956,top:32,bottom:948,bufferWidth:2940,bufferHeight:1912},controlsShown={...controlsHidden,top:102,bottom:834};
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
export function shown(t,{kind,config=laptop,data=asShown,chosen=0,pane}) {
  const {stage,passes,rig,size}=foldedWorld(t,data(exhibit(kind)),chosen);
  function resize(pane) {
    Object.assign(size,pane);
    stage.resize();
  }
  if (pane) resize(pane);
  function draw(clock,progress,turn,watched=0) {
    stage.frame(config,config.seat,1,clock,true,watched,{inspect:progress>0,angle:THREE.MathUtils.degToRad(turn)});
    rig().root.updateMatrixWorld(true);
  }
  function follow(clock,progress,turn,watched) {
    stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}};
    draw(clock,progress,turn,watched);
  }
  return {passes,rig,resize,follow,restless:()=>stage.changing,show(...view) {
    draw(...view);
    follow(...view);
  }};
}

export function nearest({rig,passes},[points,radii],things,closest={millimetres:Infinity}) {
  const {unitsPerMm}=passes()[0],scale=rig().root.getWorldScale(new THREE.Vector3()).x;
  for (const thing of things) {
    const {distance,from}=thing.distance(points,radii,closest.millimetres*unitsPerMm/scale),millimetres=distance*scale/unitsPerMm;
    if (from && millimetres<closest.millimetres) closest={millimetres,from};
  }
  return closest;
}

const glass=new THREE.Vector3(),back=new THREE.Quaternion();
export function fromGlass({passes},place) {
  const [{seat,seatDepth,camera,unitsPerMm}]=passes();
  back.copy(camera.quaternion).invert();
  glass.set(0,0,-seatDepth).applyQuaternion(camera.quaternion).add(seat);
  return place.clone().sub(glass).applyQuaternion(back).divideScalar(unitsPerMm);
}

export function flyersIn(t,kind) {
  const {rig,show}=shown(t,{kind});
  show(46,0,0);
  return (rig().phase.movers ?? []).filter(({node})=>node.userData.roams==='air').map(({node})=>node.name);
}

const longestStep=.2;
function above(level,body) {
  if (level===-Infinity) return body;
  const [points]=body,dry=points.filter((_,i)=>points[i-i%3+1]>level);
  return dry.length>0 && [dry];
}

function sky(t,{name,others,meets=[],level=-Infinity,surface=hull,begin=40,lap,every,...world}) {
  const view=shown(t,world),{passes,rig,show,follow}=view;
  function flow(clock,...view) {
    const steps=Math.ceil(every/longestStep);
    for (let i=steps-1;i>=0;i--) follow(clock-i*every/steps,...view);
  }
  const advance=others ? flow : show;
  return (progress,turn)=>{
    show(begin-1,progress,turn);
    const {root}=rig(),things=[solidScenery(root,[name,...meets],level),...others ? [movingThings(root,others)] : []];
    let closest={millimetres:Infinity},shown=0;
    for (let clock=begin;clock<begin+lap;clock+=every) {
      advance(clock,progress,turn);
      const whole=surface(root,root.getObjectByName(name),passes()[0]),body=whole && above(level,whole);
      if (!body) continue;
      shown++;
      const now=nearest(view,body,things,closest);
      if (now!==closest) closest={...now,clock};
    }
    return {...closest,shown};
  };
}

export function keepClear(flights) {
  for (const flight of flights) {
    const {name,guest=name,config=laptop,least,from,lap,every,among='everything solid',often=.4}=flight;
    test(`${guest} keeps a visible gap to ${among} on the ${config===phone ? 'phone' : 'laptop'}, over its whole way and from every view`,t=>{
      const closest=sky(t,flight),gaps=from.map(([progress,turn])=>({progress,turn,...closest(progress,turn)}));
      t.diagnostic(`${guest}: ${gaps.map(({progress,turn,millimetres,from})=>`${progress}/${turn} ${millimetres.toFixed(1)} ${from}`).join(', ')}`);
      for (const {progress,turn,millimetres,from,clock,shown} of gaps) {
        assert.ok(shown>=often*lap/every,`${guest} shows itself ${shown} times, zoom ${progress}, turn ${turn}`);
        assert.ok(millimetres>=least,`${guest} comes within ${millimetres.toFixed(1)} mm of ${from} at ${clock} s, zoom ${progress}, turn ${turn}`);
      }
    });
  }
}

export function keepOnScreen({name,guest=name,begin,lap,every,from,most=.5,...world}) {
  test(`${guest} stays whole on the screen while it is in front of the glass`,t=>{
    const {passes,rig,show}=shown(t,world);
    for (const [progress,turn] of from) {
      let past=-Infinity,moments=0;
      for (let clock=begin;clock<begin+lap;clock+=every) {
        show(clock,progress,turn);
        const {root}=rig(),before=outline(root.getObjectByName(name),passes()[0],root,half).filter(({lead})=>lead>0);
        if (!before.length) continue;
        moments++;
        past=Math.max(past,...before.map(({x,y})=>Math.max(Math.abs(x)-half[0],Math.abs(y)-half[1])));
      }
      t.diagnostic(`${guest}: ${progress}/${turn} ${past.toFixed(1)} mm past the edge`);
      assert.ok(moments>=.8*lap/every,`${guest} is in front of the glass ${moments} times`);
      assert.ok(past<=most,`${guest} is cut by ${past.toFixed(1)} mm at the edge of the screen, zoom ${progress}, turn ${turn}`);
    }
  });
}

export function keepOverFrame({name,guest=name,begin,lap,every,from,share,least,most,lead,...world}) {
  test(`${guest} comes out over the frame in front of it, once in every round`,t=>{
    const {passes,rig,show}=shown(t,world),beside=({x,y})=>Math.abs(x)>opening.halfWidth || Math.abs(y)>opening.halfHeight;
    for (const [progress,turn] of from) {
      let seconds=0,nearest=Infinity;
      for (let clock=begin;clock<begin+lap;clock+=every) {
        show(clock,progress,turn);
        const {root}=rig(),points=outline(root.getObjectByName(name),passes()[0],root,half),over=points.filter(beside);
        nearest=Math.min(nearest,...over.map(point=>point.lead));
        if (over.length>share*points.length) seconds+=every;
      }
      t.diagnostic(`${guest}: ${progress}/${turn} ${seconds} s over the frame, ${nearest.toFixed(1)} mm in front of it`);
      assert.ok(seconds>=least && seconds<=most,`${guest} is over the frame for ${seconds} s, zoom ${progress}`);
      assert.ok(nearest>lead,`${guest} is cut by the frame, ${nearest.toFixed(1)} mm in front of it, zoom ${progress}`);
    }
  });
}

const centre=(root,node)=>node?.visible ? [new THREE.Vector3().setFromMatrixPosition(node.matrixWorld)] : [];
export const emerged=(root,node)=>node?.position.y>-.5*node.scale.x ? centre(root,node) : [];
export const mateCentre=(root,node)=>[new THREE.Vector3().setFromMatrixPosition(new THREE.Matrix4().multiplyMatrices(node.matrixWorld,node.material.uniforms.mate.value))];
export const flockCentres=(root,node)=>node.material.uniforms.passage.value.filter((_,i)=>i%3===1).map(({x,y,z})=>new THREE.Vector3(x,y,z).applyMatrix4(root.matrixWorld));

const second=60,rest=at=>({frames:second,view:()=>[at,0]}),turning=(at,from)=>({frames:1.5*second,view:i=>[at,1.5*i+from]});
const zooming=(seconds,way)=>({frames:Math.ceil(seconds*second),view:i=>[way(Math.min(1,i/(seconds*second))),0]});
const courses=turns=>({
  'at rest':[rest(0),rest(1)],
  turning:turns.flatMap(from=>[turning(0,from),turning(1,from)]),
  zooming:[zooming(1.36,part=>part),zooming(.94,part=>1-part)],
});
const watched=.5;
export function keepCalm(guests) {
  for (const {name,guest=name,starts,spots=centre,jolt,surface=hull,least=0,turns=[-67],...world} of guests) test(`${guest} never jumps${least ? ' and stays clear' : ''} while the world is turned or zoomed`,t=>{
    const now=shown(t,world),{passes,rig,show,follow}=now;
    function seen() {
      const {root}=rig(),places=spots(root,root.getObjectByName(name));
      return {scale:root.getWorldScale(new THREE.Vector3()).x/passes()[0].unitsPerMm,places:places.map(place=>[fromGlass(now,place),root.worldToLocal(place.clone())])};
    }
    let scenery;
    function gap() {
      const {root}=rig(),body=surface(root,root.getObjectByName(name),passes()[0]);
      scenery??=solidScenery(root,[name]);
      return body ? nearest(now,body,[scenery]).millimetres : Infinity;
    }
    const worst=Object.fromEntries(Object.entries(courses(turns)).map(([course,runs])=>{
      const most={step:0,jolt:0,gap:Infinity,seen:1};
      for (const start of starts) for (const {frames,view} of runs) {
        show(start-1,...view(0));
        const track=[];
        let steps=0,looks=0,gaps=0;
        for (let i=0;i<=frames;i++) {
          follow(start+i/second,...view(i));
          const {places,scale}=seen(),sizes=[1,scale];
          track.push(places);
          if (least && i%10===0) {
            const now=gap();
            looks++;
            if (now<Infinity) gaps++;
            most.gap=Math.min(most.gap,now);
          }
          const [first,middle,last]=track.slice(-3);
          if (!last?.length || first.length!==last.length || middle.length!==last.length) continue;
          steps++;
          last.forEach((now,k)=>{
            const step=Math.min(...now.map((at,space)=>sizes[space]*at.distanceTo(middle[k][space])));
            const change=Math.min(...now.map((at,space)=>sizes[space]*at.clone().add(first[k][space]).addScaledVector(middle[k][space],-2).length()));
            most.step=Math.max(most.step,step);
            if (change>most.jolt) Object.assign(most,{jolt:change,start,i,view:view(i)});
          });
        }
        const share=Math.min(steps/(frames-1),looks ? gaps/looks : 1);
        if (share<most.seen) Object.assign(most,{seen:share,missed:start});
      }
      return [course,most];
    }));
    t.diagnostic(`${guest}: ${Object.entries(worst).map(([course,most])=>`${course} ${most.step.toFixed(1)} mm a frame, jolt ${most.jolt.toFixed(2)} at ${most.start} s + ${most.i} ${most.view?.map(v=>v.toFixed(2))}${least ? `, gap ${most.gap.toFixed(1)}` : ''}`).join('; ')}`);
    for (const [course,most] of Object.entries(worst)) {
      assert.ok(most.seen>=watched,`${guest} is drawn in ${(100*most.seen).toFixed(0)} % of the pictures from ${most.missed} s while ${course}`);
      assert.ok(most.jolt<=jolt,`${guest} jolts by ${most.jolt.toFixed(2)} mm in one frame while ${course}, from ${most.start} s`);
      assert.ok(most.gap>=least,`${guest} comes within ${most.gap.toFixed(1)} mm of the scenery while ${course}`);
    }
  });
}

const byHand=1.5,patience=5*second,strides=(from,to,count)=>Array.from({length:Math.round(count)},(_,i)=>from+(to-from)*(i+1)/Math.round(count));
export function keepClearWhenStopped(guests) {
  for (const {name,guest=name,others=[],meets=[],level=-Infinity,surface=hull,spots=centre,stops,turns=[70,170,260,360],least=3.5,hop,...world} of guests) test(`${guest} glides to a free place when the clock stands still and a hand turns the world`,t=>{
    const view=shown(t,world),{passes,rig,show,follow,restless}=view;
    let furthest=0,longest=0,closest={millimetres:Infinity};
    for (const stop of stops) {
      let rests=0,drawn=0;
      show(stop-1,0,0);
      for (const clock of strides(stop-1,stop,10)) follow(clock,0,0);
      const {root}=rig(),node=()=>root.getObjectByName(name),things=[solidScenery(root,[name,...meets],level),movingThings(root,others)];
      let before=[],pose=[0,0];
      function draw(...next) {
        pose=next;
        follow(stop,...pose,1000/second);
        const now=spots(root,node()).map(place=>fromGlass(view,place));
        assert.ok(now.every(place=>place.toArray().every(Number.isFinite)),`${guest} has no place at ${stop} s, zoom ${pose[0]}, turn ${pose[1]}`);
        if (now.length===before.length) now.forEach((place,k)=>{ furthest=Math.max(furthest,place.distanceTo(before[k])); });
        before=now;
      }
      function letGo() {
        let pictures=0;
        do draw(...pose); while (restless() && ++pictures<patience);
        longest=Math.max(longest,pictures);
        const whole=surface(root,node(),passes()[0]),body=whole && above(level,whole),now=body ? nearest(view,body,things,closest) : closest;
        rests++;
        if (body) drawn++;
        if (now!==closest) closest={...now,stop,pose};
      }
      function turn(progress) {
        turns.forEach((to,k)=>{
          const from=turns[k-1] ?? 0;
          for (const angle of strides(from,to,(to-from)/byHand)) draw(progress,angle);
          letGo();
        });
      }
      for (const progress of strides(0,1,1.36*second)) draw(progress,0);
      letGo();
      turn(1);
      for (const progress of strides(1,0,.94*second)) draw(progress,360);
      letGo();
      turn(0);
      assert.ok(drawn>=watched*rests,`${guest} is drawn in ${drawn} of ${rests} views at ${stop} s`);
    }
    const {millimetres,from,stop,pose}=closest;
    t.diagnostic(`${guest}: ${millimetres.toFixed(1)} mm to ${from} at ${stop} s, ${pose}; at most ${furthest.toFixed(1)} mm in one picture; still after ${longest} pictures`);
    assert.ok(longest<patience,`${guest} is not still after ${patience} pictures`);
    assert.ok(millimetres>=least,`${guest} rests ${millimetres.toFixed(1)} mm from ${from} at ${stop} s, zoom ${pose?.[0]}, turn ${pose?.[1]}`);
    assert.ok(furthest<=hop,`${guest} hops by ${furthest.toFixed(1)} mm in one picture`);
  });
}

const turnedSlowly=clock=>37*Math.sin(2*Math.PI*(clock-47.5)/50);
export function keepPlanningLight(distancesMeasuredIn,guests) {
  for (const {name,from,to,most,...world} of guests) for (const progress of [0,1]) test(`${name} is planned in small pieces while the world turns slowly, zoom ${progress}`,t=>{
    const {show,follow}=shown(t,world),work=[];
    show(from-1,progress,turnedSlowly(from-1));
    for (let clock=from;clock<to;clock+=1/second) work.push(distancesMeasuredIn(()=>follow(clock,progress,turnedSlowly(clock))));
    const busiest=Math.max(...work),at=(from+work.indexOf(busiest)/second).toFixed(2);
    t.diagnostic(`${name}: ${busiest} distances measured in the busiest picture, at ${at} s, zoom ${progress}`);
    assert.ok(busiest>0,'no distance was counted');
    assert.ok(busiest<=most,`${name} measures ${busiest} distances in one picture, at ${at} s, zoom ${progress}`);
  });
}

const round=[
  [6,part=>[0,360*part]],[1.4,part=>[part,0]],[16,()=>[1,0]],[6,part=>[1,360*part]],[1,part=>[1-part,0]],
];
export function keepMapsReady(surfacesBuiltIn,kinds) {
  const pause=.1;
  for (const kind of kinds) test(`${kind} measures all its roofs while it loads, none in the first turn or zoom`,t=>{
    const {show,follow}=shown(t,{kind}),late=[];
    const loading=surfacesBuiltIn(()=>show(41,0,0));
    let clock=41;
    for (const [seconds,view] of round) for (let gone=0;gone<=seconds;gone+=pause) {
      clock+=pause;
      const [progress,turn]=view(gone/seconds);
      if (surfacesBuiltIn(()=>follow(clock,progress,turn))) late.push(`zoom ${progress.toFixed(2)} turn ${turn.toFixed(0)}`);
    }
    t.diagnostic(`${kind}: ${loading} surfaces built while loading, later ${late.length}`);
    assert.ok(loading>0,'no surface was counted');
    assert.deepEqual(late,[],`${kind} builds a map in the middle of the show`);
  });
}
