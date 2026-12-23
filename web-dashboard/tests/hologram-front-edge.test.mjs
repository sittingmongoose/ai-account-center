import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld, until } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults, windowOpening } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { hold, spans } from '../../ios-app/Renderer/front-edge.js';
import { layers } from '../hologram/worlds/crossing.js';
import { barsOf, devices } from './browser/optics/devices.js';
import { vertexProgram } from './fixtures/hologram-vertex.mjs';
import { functionSource, program } from './glsl-float.mjs';

const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin'};
const seat={x:0,y:0,z:550},half=[laptop.widthMm/2,laptop.heightMm/2],opening=windowOpening(laptop);
const size={width:1280,height:832,bufferWidth:2560,bufferHeight:1664};
const hilly=['columns','stack','ribbon'],level=['skyline','beams','heat','ring','deck'];

const [,rows]=devices.Mac.css;
const frames=Object.fromEntries([['controls hidden',false],['controls shown',true]].map(([name,controls])=>{
  const [top,bottom]=barsOf('Mac',controls);
  return [name,{...size,top:top/rows*size.height,bottom:bottom/rows*size.height}];
}));

const openings=new WeakMap(),glassOf=edge=>openings.get(edge);
function shelf(t,kind,inspect,frame='controls hidden',turn=0) {
  const {scene,stage,passes,rig,size:layout}=foldedWorld(t,exhibit(kind)),glass=tabletop();
  Object.assign(layout,frames[frame]);
  stage.resize();
  until(t,glass,({mesh,reference,overlays,foreground})=>{ for (const {geometry,material} of [mesh,reference,...overlays,...foreground]) { geometry.dispose(); material.dispose(); } });
  const [edge,lip]=['Glass shoreline','Glass shoreline lip'].map(sheet=>glass.overlays.find(({name})=>name===sheet)),{uniforms}=edge.material,[mirror]=glass.foreground;
  openings.set(edge,glass.overlays.find(({name})=>name==='Glass opening'));
  return (eye=seat,turned=turn)=>{
    for (let i=0;i<3;i++) assert.ok(stage.frame({...laptop,seat},eye,1,20,true,500,{inspect,angle:turned*Math.PI/180}));
    glass.update(scene,passes(),laptop,size,rig(),Number(inspect),0);
    const [pass]=passes(),camera=pass.camera.clone(),crest=[...uniforms.crest.value],matrix=uniforms.glass.value.clone();
    const spots=Array.from({length:crest.length/3},(_,i)=>new THREE.Vector3().fromArray(crest,3*i));
    const seen=spot=>{ const {x,y}=spot.clone().applyMatrix4(matrix).project(camera); return [x*half[0],y*half[1]]; };
    const first=spans.side+spans.corner,front=spots.slice(first,first+spans.front+1);
    const down=new THREE.Vector3(0,uniforms.slope.value.x,uniforms.slope.value.y),base=uniforms.slope.value.z;
    const foot=spot=>spot.clone().addScaledVector(down,base-spot.dot(down));
    return {edge,lip,mirror,crest,spots,front,seen,foot,rig:rig(),grain:uniforms.grain.value,scene,camera,glass:matrix,down};
  };
}
function intoTheOpening(x,y) {
  const corner=6,a=Math.abs(x)-opening.halfWidth+corner,b=Math.abs(y)-opening.halfHeight+corner;
  return corner-Math.hypot(Math.max(a,0),Math.max(b,0))-Math.min(Math.max(a,b),0);
}
const reachesOut=36;
const mean=values=>values.reduce((sum,v)=>sum+v,0)/values.length;

for (const kind of [...level,...hilly]) for (const inspect of [false,true]) {
  const view=inspect ? 'close' : 'wide';
  test(`In ${kind}, ${view}, the land ends in one cut edge that stands out over the lower frame`,t=>{
    const {edge,spots,front,seen,foot}=shelf(t,kind,inspect)();
    assert.ok(edge.visible && front.length>20);
    const leads=front.map(({z})=>z);
    assert.ok(Math.min(...leads)>60 && Math.max(...leads)<.45*seat.z,`${Math.min(...leads)} to ${Math.max(...leads)} mm`);
    const heights=front.map(spot=>seen(spot)[1]),middle=mean(heights);
    const inView=heights.filter(y=>y>-half[1]).length/heights.length,tallest=Math.max(...heights)+half[1];
    assert.ok(middle<-opening.halfHeight && inView>=.5 && tallest<31,`${middle} mm, ${inView} of it in view, ${tallest} mm tall`);
    if (level.includes(kind)) {
      assert.ok(Math.max(...heights)-Math.min(...heights)<.1 && middle<-opening.halfHeight-3 && middle>-half[1]+5);
      assert.ok(front.every(spot=>seen(foot(spot))[1]>-half[1]+1 && seen(foot(spot))[1]<middle-3));
    }
    const bulge=level.includes(kind) ? 0 : 3;
    spots.forEach((spot,i)=>{
      const faced=i>spans.side && i<spots.length-1-spans.side,[x,y]=seen(faced ? foot(spot) : spot);
      assert.ok(Math.abs(x)<half[0]+bulge && intoTheOpening(x,y)<1.5,`${i}: ${x}, ${y}`);
    });
    spots.forEach((spot,i)=>{ if (i) assert.ok(spot.distanceTo(spots[i-1])<40,`step ${i}`); });
  });

  test(`In ${kind}, ${view}, the cut stands over its base all along the front and round both corners`,t=>{
    const {spots,down,edge}=shelf(t,kind,inspect)(),{form,slope}=edge.material.uniforms;
    const walls=spots.slice(spans.side,-spans.side).map(spot=>spot.dot(down)-slope.value.z),lowest=Math.min(...walls);
    assert.ok(lowest>.4*form.value.x-1e-4,`${lowest.toFixed(2)} mm of wall at place ${spans.side+walls.indexOf(lowest)}, ${form.value.x.toFixed(2)} mm in the middle`);
  });

  test(`In ${kind}, ${view}, both sides run in one smooth line towards the viewer`,t=>{
    const {spots,foot}=shelf(t,kind,inspect)(),{side}=spans;
    for (const line of [spots.slice(0,side+1),spots.slice(-side-1).reverse()]) {
      const outside=line.filter(({z})=>z>0).map(spot=>({across:Math.abs(spot.x),along:foot(spot).z}));
      assert.ok(outside.length>5);
      outside.forEach(({across,along},i)=>{
        if (!i) return;
        const before=outside[i-1];
        assert.ok(along>before.along-.5,`${i}: ${before.along} then ${along}`);
        assert.ok(across<before.across+3.5 && across>before.across-.42*(along-before.along)-1.5,`${i}: ${before.across} then ${across} over ${along-before.along}`);
      });
    }
  });

  test(`In ${kind}, ${view}, the edge stays on its land and slides over the frame when the head moves`,t=>{
    const look=shelf(t,kind,inspect),still=look(),at=({front,seen},axis)=>mean(front.map(spot=>seen(spot)[axis]));
    for (const [eye,axis,direction] of [[{x:0,y:-42,z:550},1,1],[{x:0,y:42,z:550},1,-1],[{x:42,y:0,z:550},0,-1],[{x:-42,y:0,z:550},0,1]]) {
      const moved=look(eye);
      assert.deepEqual(moved.crest,still.crest);
      const slide=direction*(at(moved,axis)-at(still,axis));
      assert.ok(slide>5 && slide<30,`${JSON.stringify(eye)} ${slide} mm`);
    }
  });
}

for (const kind of hilly) test(`In ${kind} the cut follows every rise of the land, and level land ends in a level edge`,t=>{
  const {front,rig,grain}=shelf(t,kind,false)(),{relief}=rig.phase;
  const rises=front.map(spot=>{
    const {x,y,z}=spot.clone().applyMatrix4(grain);
    assert.ok(Math.abs(relief(x,z)-y)<.02,`${relief(x,z)} and ${y}`);
    return y;
  });
  assert.ok(Math.max(...rises)-Math.min(...rises)>.4);
  const flat=shelf(t,'heat',false)();
  const levels=flat.front.map(spot=>spot.clone().applyMatrix4(flat.grain).y);
  assert.ok(levels.every(y=>Math.abs(y)<1e-5),`${levels[0]}`);
});

const aloft={beams:['Harbor gulls'],heat:['Gulls around the frame'],stack:['Sunrise balloon','Far balloon','Red-tailed hawk','Soaring swifts'],ribbon:['Glacier lift']};
const afoot={skyline:['Grand touring cars','Distant traffic','Last train commuters'],beams:['Harbor tug','Strait feeder'],heat:['Island cutters'],deck:['Evening promenade']};
const heads=[[0,0,550],[42,0,550],[-42,0,550],[0,42,550],[0,-42,550],[0,0,400],[84,0,550],[-84,0,550],[0,-84,445],[0,84,550]];
const standsOver=' over the border';
function drawnOver(scene) {
  const nodes=new Map();
  scene.traverse(node=>{
    if (!node.isMesh || !node.visible || node.material.depthWrite===false) return;
    const {name}=node.name===standsOver.trim() ? node.parent : node,plain=name.replace(standsOver,'');
    if (!nodes.has(plain) || name.endsWith(standsOver)) nodes.set(plain,node);
  });
  return nodes;
}

for (const kind of [...level,...hilly]) for (const inspect of [false,true]) for (const frame of Object.keys(frames)) {
  const view=`${inspect ? 'close' : 'wide'}, ${frame}`;
  test(`In ${kind}, ${view}, the edge never stands between the eye and something that flies over the land`,t=>{
    const look=shelf(t,kind,inspect,frame),{edge,scene}=look(),[released,held]=edge.children,nodes=drawnOver(scene);
    assert.ok(edge.renderOrder<layers.crossing && layers.crossing<released.renderOrder && released.renderOrder<layers.roaming && layers.roaming<held.renderOrder);
    assert.deepEqual([released,held].map(({material:{uniforms:{grip}}})=>grip.value),[0,hold]);
    for (const name of aloft[kind] ?? []) assert.equal(nodes.get(name)?.renderOrder,layers.roaming,name);
    for (const [name,{renderOrder}] of nodes) if (renderOrder>=released.renderOrder && renderOrder<=held.renderOrder && renderOrder!==layers.roaming) assert.ok([released,held].some(gate=>gate.name===name),name);
    let covered=0,shown=0;
    for (const [x,y,z] of heads) {
      const {front,seen,down}=look({x,y,z}),ahead=new THREE.Vector3(0,-down.z,down.y);
      const inFront=(spot,reach,grip)=>z-spot.z<(z-reach)*(1-grip);
      for (const brink of front.filter((_,i)=>i%7===3)) for (const past of [1.5,6,15]) for (const height of [.2,5]) {
        const spot=brink.clone().addScaledVector(ahead,past).addScaledVector(down,height);
        if (seen(spot)[1]>seen(brink)[1]) continue;
        shown++;
        assert.ok(inFront(spot,brink.z,released.material.uniforms.grip.value),`${past} mm past, ${height} mm up, head ${[x,y,z]}`);
        if (!inFront(spot,brink.z,hold)) covered++;
        const keel=brink.clone().addScaledVector(ahead,-past).addScaledVector(down,-6);
        assert.ok(!inFront(keel,brink.z,released.material.uniforms.grip.value),`${past} mm inside the land`);
      }
    }
    assert.ok(shown>100 && covered===shown,`${covered} of ${shown} were covered before`);
  });

  test(`In ${kind}, ${view}, what drives, walks or sails past the end of the land never hangs in the dark before it`,t=>{
    const look=shelf(t,kind,inspect,frame),{edge,scene}=look(),[released]=edge.children,nodes=drawnOver(scene),hanging=[];
    for (const name of afoot[kind] ?? []) {
      const {renderOrder}=nodes.get(name);
      assert.ok(renderOrder>layers.crossing && renderOrder<released.renderOrder,name);
    }
    let below=0;
    for (const [x,y,z] of [...heads,[0,-60,550],[0,-60,400],[0,-84,630]]) {
      const {front,seen,down}=look({x,y,z}),ahead=new THREE.Vector3(0,-down.z,down.y);
      for (const brink of front.filter((_,i)=>i%7===3)) for (let past=1;past<400;past*=1.25) for (const height of [0,1,3,6,10]) {
        const spot=brink.clone().addScaledVector(ahead,past).addScaledVector(down,height),[,up]=seen(spot);
        if (up>seen(brink)[1] || up<-half[1]) continue;
        below++;
        if (z-spot.z<(z-brink.z)*(1-hold)) hanging.push(`${past.toFixed(0)} mm past, ${height} mm up, head ${[x,y,z]}`);
      }
    }
    assert.ok(below>100 && !hanging.length,`${hanging.length} of ${below}: ${hanging[0]}`);
  });
}

for (const kind of [...level,...hilly]) for (const inspect of [false,true]) test(`In ${kind}, ${inspect ? 'close' : 'wide'}, what hangs in front of the glass beside the land passes in front of the edge`,t=>{
  const {edge,spots,glass,camera,rig}=shelf(t,kind,inspect)(),worldShift=rig.phase.depthShift ?? 0,edgeShift=edge.material.uniforms.depthShift?.value ?? 0;
  const depth=(spot,out,shift)=>{ const {z}=spot.clone().setZ(spot.z+out).applyMatrix4(glass).project(camera); return z+(1-z)*shift; };
  for (const spot of [...spots.slice(1,spans.side),...spots.slice(1-spans.side)]) {
    assert.ok(depth(spot,12,worldShift)<depth(spot,0,edgeShift),`${spot.x}, ${spot.y}: hidden though 12 mm nearer`);
    assert.ok(depth(spot,-12,worldShift)>depth(spot,0,edgeShift),`${spot.x}, ${spot.y}: shown though 12 mm behind`);
  }
});

test('Every draw of the edge shifts its depth by the same amount, after the depth is settled',t=>{
  const {edge}=shelf(t,'deck',false)();
  assert.equal(edge.children.length,4);
  for (const {material:{uniforms,vertexShader}} of [edge,...edge.children]) {
    assert.equal(uniforms.depthShift,edge.material.uniforms.depthShift);
    assert.equal(vertexShader.match(/gl_Position\.z=[^;]*;/g).at(-1),'gl_Position.z=mix(gl_Position.z,gl_Position.w,depthShift);');
  }
});

test('The corner holds back what lies before the land as firmly as the front does, from its first place on',t=>{
  for (const {geometry:{attributes:{position,spot}}} of (edge=>[edge,...edge.children])(shelf(t,'beams',false)().edge)) {
    const crests=2*(spans.side+spans.corner)+spans.front,weak=new Set();
    for (let i=0;i<position.count;i++) {
      const at=spot.getX(i),from=Math.min(at,crests-at);
      if (position.getX(i)>1 && from>spans.side && position.getY(i)<1) weak.add(from);
    }
    assert.deepEqual([...weak],[]);
  }
});

test('The edge lets go only along the front and the corners, never along the sides',t=>{
  const {edge}=shelf(t,'beams',false)(),crests=2*(spans.side+spans.corner)+spans.front,[released,held]=edge.children;
  const reached=({geometry:{index,attributes:{spot}}})=>[...new Set([...index.array].map(i=>spot.getX(i)))].sort((a,b)=>a-b);
  assert.deepEqual([reached(edge)[0],reached(edge).at(-1)],[0,crests]);
  for (const gate of [released,held]) {
    const at=reached(gate);
    assert.ok(at[0]>=spans.side-3.5 && at.at(-1)<=crests-spans.side+3.5 && at[0]<spans.side,`${at[0]} to ${at.at(-1)}`);
  }
});

for (const [kind,name] of [['beams','Strait feeder'],['deck','Festival bridge garden']]) for (const frame of Object.keys(frames)) test(`In ${kind}, ${frame}, ${name} stands whole on the land`,t=>{
  const {front,down,glass,scene,camera}=shelf(t,kind,false,frame)(),ahead=new THREE.Vector3(0,-down.z,down.y),onGlass=glass.clone().invert(),point=new THREE.Vector3();
  scene.updateMatrixWorld(true);
  const solid=drawnOver(scene).get(name),{position}=solid.geometry.attributes,[across,upright]=half,seenAt=new THREE.Vector3(),brink=Math.min(...front.map(spot=>spot.dot(ahead))),place=new THREE.Matrix4();
  let past=-Infinity;
  for (let piece=0;piece<(solid.isInstancedMesh ? solid.count : 1);piece++) {
    if (solid.isInstancedMesh) solid.getMatrixAt(piece,place);
    const toGlass=place.premultiply(solid.matrixWorld).premultiply(onGlass);
    for (let i=0;i<position.count;i++) {
      const reach=point.fromBufferAttribute(position,i).applyMatrix4(toGlass).dot(ahead)-brink,{x,y}=seenAt.copy(point).applyMatrix4(glass).project(camera);
      if (Math.abs(x*across)<across && Math.abs(y*upright)<upright) past=Math.max(past,reach);
    }
    place.identity();
  }
  assert.ok(past<0 && past>-6,`${past} mm past the land`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the land ends at the same place whether the controls show or hide`,t=>{
  const [hidden,shown]=Object.keys(frames).map(frame=>{
    const {front,grain}=shelf(t,kind,false,frame)();
    return mean(front.map(spot=>spot.clone().applyMatrix4(grain).z));
  });
  assert.ok(Math.abs(hidden-shown)<1.2,`${hidden} and ${shown}`);
});

function edgeVertices({edge,camera,scene},geometry=edge.geometry) {
  const {uniforms,vertexShader}=edge.material,{position,spot}=geometry.attributes,stage=vertexProgram(vertexShader,['viewMatrix','projectionMatrix']);
  edge.onBeforeRender(null,scene,camera);
  const crest=[...uniforms.crest.value];
  stage.share({viewMatrix:camera.matrixWorldInverse.elements,projectionMatrix:camera.projectionMatrix.elements,glass:uniforms.glass.value.elements,grain:uniforms.grain.value.elements,
    crest:Array.from({length:crest.length/3},(_,i)=>crest.slice(3*i,3*i+3)),depthShift:[0],
    ...Object.fromEntries(['form','slope','rim','panel'].map(name=>[name,uniforms[name].value.toArray()])),...uniforms.grip && {grip:[uniforms.grip.value]}});
  return Array.from({length:position.count},(_,i)=>{
    const [at,front,aside]=[spot.getX(i),spot.getY(i),spot.getZ(i)],row=position.getX(i);
    const {gl_Position:[x,y,z,w],...given}=stage.vertex({position:[row,position.getY(i),position.getZ(i)],spot:[at,front,aside],normal:[0,0,1],uv:[0,0]});
    return {at,front,side:Math.sign(aside),row,x:x/w*half[0],y:y/w*half[1],depth:z/w,w,given};
  });
}

function landSides(world,within) {
  const columns=new Map();
  for (const {at,front,side,row,x,y} of edgeVertices(world)) {
    if (front) continue;
    if (!columns.has(at)) columns.set(at,[]);
    columns.get(at)[row]={out:x*side,y};
  }
  return [...columns.values()].filter(([,{y}])=>within(y));
}

const across=(a,b,c)=>(b.x-a.x)*(c.y-a.y)-(b.y-a.y)*(c.x-a.x);
function drawing({index},vertices) {
  const pieces=[];
  for (let i=index.count-3;i>=0;i-=3) {
    const corners=[0,1,2].map(k=>vertices[index.getX(i+k)]),[xs,ys]=['x','y'].map(axis=>corners.map(corner=>corner[axis])),area=across(...corners);
    if (area) pieces.push({corners,area,left:Math.min(...xs),right:Math.max(...xs),low:Math.min(...ys),high:Math.max(...ys)});
  }
  return p=>{
    for (const {corners,area,left,right,low,high} of pieces) {
      if (p.x<left || p.x>right || p.y<low || p.y>high) continue;
      const [a,b,c]=corners,shares=[across(p,b,c),across(a,p,c),across(a,b,p)].map(part=>part/area);
      if (shares.every(share=>share>=0)) return {corners,shares};
    }
  };
}
function everyDraw(world) {
  const [strip,lip]=[world.edge,world.lip].map(edge=>edge && drawing(edge.geometry,edgeVertices({...world,edge}))),depthAt=({corners,shares})=>corners.reduce((sum,{depth},k)=>sum+shares[k]*depth,0);
  return p=>{
    const [below,above]=[strip,lip].map(drawnAt=>drawnAt?.(p));
    return above && !(below && depthAt(above)>depthAt(below)) ? above : below;
  };
}
function besideTheLand(world,fwidth=()=>.05) {
  const {uniforms,fragmentShader}=world.edge.material,vertices=edgeVertices(world),drawnAt=drawing(world.edge.geometry,vertices);
  const given=Object.entries(vertices[0].given).map(([name,value])=>[name,Array.isArray(value) ? value.length : 1]);
  const parts=['hash','waver','mottle','ground','masonry','water','frameInk','main'].map(name=>functionSource(fragmentShader,name).replace(/lampLight\([^;]*;/,''));
  const ink=program([...parts,...given.map(([name,size])=>`void ${name}From(${size===1 ? 'float' : 'vec'+size} value) { ${name}=value; }`),'vec4 ink() { return gl_FragColor; }'],{
    ...Object.fromEntries(['form','bed','rim','panel'].map(name=>[name,uniforms[name].value.toArray()])),...Object.fromEntries(given.map(([name])=>[name,0])),
    colors:uniforms.colors.value.map(color=>color.toArray()),bounce:[.4,.4,.4,0],time:20,gl_FragColor:[0,0,0,0]},{fwidth});
  const lines=[-1,1].map(side=>vertices.filter(vertex=>!vertex.front && vertex.side===side && vertex.row===1));
  const front=vertices.filter(vertex=>vertex.front===1 && vertex.row===2);
  const reach=(line,along,out)=>line.flatMap((b,i)=>{
    const a=line[i-1];
    return a && (a[along.of]-along.at)*(b[along.of]-along.at)<=0 && a[along.of]!==b[along.of] ? [a[out]+(b[out]-a[out])*(along.at-a[along.of])/(b[along.of]-a[along.of])] : [];
  });
  const edgeAt=(side,y)=>Math.max(...reach(lines[(side+1)/2],{of:'y',at:y},'x').map(x=>side*x));
  const footAt=x=>Math.min(...reach(front,{of:'x',at:x},'y'));
  function inked({corners,shares}) {
    const near=shares.map((share,k)=>share/corners[k].w),whole=near.reduce((sum,v)=>sum+v,0);
    for (const [name,size] of given) {
      const value=Array.from({length:size},(_,j)=>corners.reduce((sum,corner,k)=>sum+near[k]/whole*[corner.given[name]].flat()[j],0));
      ink.call(name+'From',[size===1 ? value[0] : value]);
    }
    ink.call('main',[]);
    return ink.call('ink',[]);
  }
  const colour=(x,y)=>inked(drawnAt({x,y})),columns=new Map();
  for (const vertex of vertices) {
    const key=vertex.at;
    if (!columns.has(key)) columns.set(key,[]);
    columns.get(key)[vertex.row]=vertex;
  }
  const as=(corner,row)=>row ? {...corner,given:{...corner.given,cut:corner.given.cut.with(2,row)}} : corner;
  const between=(at,upper,lower,share,row)=>inked({corners:[upper,lower,lower].map(k=>as(columns.get(at)[k],row)),shares:[1-share,share,0]});
  return {edgeAt,footAt,colour,between,columns};
}
const inwards=[.6,1.2,2,3.2,4.8,7,10,14,19,25],heights=Array.from({length:29},(_,i)=>-opening.halfHeight+5+5.3*i),widths=Array.from({length:12},(_,i)=>19*(i-5.5));
function gap(world) {
  const {edgeAt,footAt,colour}=besideTheLand(world),found=new Map(),note=(x,y)=>found.set(`${x.toFixed(1)} mm across, ${y.toFixed(1)} mm up`,colour(x,y));
  for (const inward of inwards) {
    const out=opening.halfWidth-inward,low=inward-opening.halfHeight;
    for (const y of heights) for (const side of [-1,1]) if (Number.isFinite(edgeAt(side,y)) && out>edgeAt(side,y)+.8) note(side*out,y);
    for (const x of widths) if (Number.isFinite(footAt(x)) && low<footAt(x)-.8) note(x,low);
  }
  return found;
}

const turned=[[84,0,550],[65,0,550],[46,-28,550],[46,28,550],[60,0,480]].flatMap(([x,y,z])=>[[x,y,z],[-x,y,z]]),lowered=[[0,-84,550],[0,-65,550],[40,-70,550],[-40,-70,500]];
for (const kind of [...level,...hilly]) test(`In ${kind} the land's inside, which shows past its edge when the head moves, stands still like the frame around it`,t=>{
  let compared=0;
  for (const inspect of [false,true]) {
    const at=shelf(t,kind,inspect),first=new Map();
    for (const [x,y,z] of [...turned,...lowered]) for (const [spot,colour] of gap(at({x,y,z}))) {
      if (!first.has(spot)) { first.set(spot,colour); continue; }
      compared++;
      const change=Math.max(...colour.map((v,k)=>Math.abs(v-first.get(spot)[k])));
      assert.ok(change<.002,`${inspect ? 'close' : 'wide'}, ${spot}: ${first.get(spot).map(v=>v.toFixed(3))} turned into ${colour.map(v=>v.toFixed(3))} with the head at ${x},${y},${z}`);
    }
  }
  assert.ok(compared>120,`${compared} spots`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} every point the edge draws keeps its place in the world when the head moves`,t=>{
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=edgeVertices(look());
    for (const [x,y,z] of [...turned,...lowered,[0,40,550]]) {
      const world=look({x,y,z}),view=`${inspect ? 'close' : 'wide'} from ${x},${y},${z}`;
      for (const [i,vertex] of edgeVertices(world).entries()) {
        const {place}=vertex.given,moved=Math.hypot(...place.map((v,k)=>v-still[i].given.place[k])),seen=world.seen(new THREE.Vector3(...place));
        assert.ok(moved<1e-4,`${view}: ${moved.toFixed(1)} mm`);
        assert.ok(Math.hypot(vertex.x-seen[0],vertex.y-seen[1])<.01,`${view}: drawn ${Math.hypot(vertex.x-seen[0],vertex.y-seen[1]).toFixed(1)} mm beside its place`);
      }
    }
  }
});

for (const kind of [...level,...hilly]) test(`In ${kind} the dark line under the cut fills a pixel however low the land stands, and leaves the rest of the wall to the stone`,t=>{
  const pixel=laptop.widthMm/size.bufferWidth,bright=([r,g,b])=>r+g+b;
  let walls=0;
  for (const inspect of [false,true]) {
    let perPixel=.05;
    const {columns,between}=besideTheLand(shelf(t,kind,inspect)(),()=>perPixel);
    for (const [at,[,crest,base]] of columns) {
      if (!crest.given.facing) continue;
      const wall=Math.hypot(crest.x-base.x,crest.y-base.y)/pixel;
      perPixel=1/wall;
      const wallAt=(up,row)=>bright(between(at,1,2,1-up,row));
      const line=up=>(wallAt(up,1.001)-wallAt(up))/(wallAt(up,1.001)-wallAt(up,2)),view=`${inspect ? 'close' : 'wide'}, place ${at}, ${wall.toFixed(0)} pixels of wall`;
      walls++;
      const last=Math.min(.5/wall,1/3);
      assert.ok(line(last)>.7,`${view}: ${(100*line(last)).toFixed(0)} % of the line in its last pixel`);
      const free=Math.min(1,Math.max(2/wall,.03));
      assert.ok(Math.abs(line(free))<.01,`${view}: ${(100*line(free)).toFixed(0)} % of the line ${(free*wall).toFixed(1)} pixels up`);
    }
  }
  assert.ok(walls>70,`${walls} places`);
});

const above=(world,{foot,tall,side},out)=>foot.clone().addScaledVector(world.down,tall).setX(side*out);
function onScreen(world,place,out) {
  const [x,y]=world.seen(above(world,place,out));
  return Math.abs(x)<half[0] && Math.abs(y)<half[1];
}
function sideWall(world) {
  const vertices=edgeVertices(world),drawnAt=drawing(world.edge.geometry,vertices);
  const at=(place,out)=>{
    const point=above(world,place,out),[x,y]=world.seen(point),drawn=drawnAt({x,y});
    if (!drawn) return;
    const mix=of=>drawn.shares.reduce((sum,share,k)=>sum+share*of(drawn.corners[k]),0),away=-point.applyMatrix4(world.glass).clone().applyMatrix4(world.camera.matrixWorldInverse).z;
    return {by:drawn.corners[0].at,hill:drawn.corners.every(({row})=>row<=2) && 1/mix(({w})=>1/w)<.999*away,hides:point.project(world.camera).z>mix(({depth})=>depth)};
  };
  const cut=place=>{
    let [stays,goes]=[Math.abs(place.foot.x)-16,Math.abs(place.foot.x)+16];
    if (at(place,stays)?.hides || !at(place,goes)?.hides) return;
    while (goes-stays>.01) { const middle=(stays+goes)/2; if (at(place,middle)?.hides) goes=middle; else stays=middle; }
    return {...at(place,goes),out:goes};
  };
  return {at,cut};
}
const placesAtTheSide=({spots},columns,heights)=>Array.from({length:columns-3},(_,i)=>i+3).flatMap(i=>[[-1,spots[i]],[1,spots.at(-1-i)]])
  .filter(([,foot])=>foot.z>20).flatMap(([side,foot])=>heights.map(tall=>({side,foot,tall})));
function mirroredAhead({mirror:{geometry,material:{uniforms,vertexShader}}},eye) {
  const {attributes:{seed,place},instanceCount}=geometry,stage=vertexProgram(vertexShader),four=(attribute,i)=>[0,1,2,3].map(k=>attribute.getComponent(i,k)),{value}=uniforms.species;
  stage.share({species:Array.from({length:value.length/4},(_,i)=>[...value.slice(4*i,4*i+4)]),...Object.fromEntries(['habit','frame','opening'].map(name=>[name,uniforms[name].value.toArray()])),eye,time:[10],sill:[uniforms.sill.value]});
  const motes=Array.from({length:instanceCount},(_,i)=>stage.vertex({position:[0,0,0],normal:[0,0,1],uv:[0,0],seed:four(seed,i),place:four(place,i)}).gl_Position);
  return Math.max(...motes.filter(([x,y])=>x!==2 || y!==2).map(([,,ahead])=>ahead));
}
const nods=[[0,40,550],[0,-40,550],[46,-28,550],[-46,28,550],[0,-65,550],[65,0,550],[-65,0,550]];
for (const kind of [...level,...hilly]) test(`In ${kind} what stands at the side of the land is cut at one place, from every seat`,t=>{
  let cuts=0,nearer=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=look(),atRest=sideWall(still),places=placesAtTheSide(still,spans.side,[4,8,12,20,30,45]).map(place=>({place,rest:atRest.cut(place)}));
    for (const [x,y,z] of nods) {
      const world=look({x,y,z}),{at,cut}=sideWall(world);
      for (const {place,rest} of places.filter(({place,rest})=>rest && onScreen(world,place,rest.out))) {
        const [inside,outside]=[-.1,.1].map(off=>at(place,rest.out+off));
        cuts++;
        if (inside?.hides && Math.abs(inside.by-rest.by)>=.5) { nearer++; continue; }
        assert.ok(!inside?.hides && outside?.hides,`${inspect ? 'close' : 'wide'}, ${place.tall} mm above the ${place.side<0 ? 'left' : 'right'} edge: cut ${((cut(place)?.out ?? Infinity)-rest.out).toFixed(1)} mm further out with the head at ${x},${y},${z}`);
      }
    }
  }
  assert.ok(cuts>40 && nearer<.05*cuts,`${cuts} cuts, ${nearer} behind a nearer part of the wall`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} what stands in the rounded corner is cut along one line without a step, which hardly moves with the head`,t=>{
  let cuts=0,rises=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=look(),{spots,down}=still,ahead=new THREE.Vector3(0,-down.z,down.y),atRest=sideWall(still),view=inspect ? 'close' : 'wide';
    const standing=(past,heights)=>[[-1,spots[spans.side]],[1,spots.at(-1-spans.side)]].map(([side,corner])=>heights.map(tall=>({side,past,tall,foot:corner.clone().addScaledVector(ahead,past)}))
      .map(place=>({place,cut:atRest.cut(place)})).filter(({place,cut})=>cut && !cut.hill && onScreen(still,place,cut.out)).map(({place,cut})=>({place,rest:cut.out})));
    const where=({side,past,tall})=>`${view}, ${tall} mm tall, ${past} mm past the ${side<0 ? 'left' : 'right'} side`;
    for (const line of standing(6,Array.from({length:14},(_,i)=>3+i))) line.slice(1).forEach(({place,rest},i)=>{
      rises++;
      assert.ok(Math.abs(rest-line[i].rest)<.75,`${where(place)}: cut ${(rest-line[i].rest).toFixed(1)} mm further out than 1 mm below`);
    });
    const places=[0,6,12].flatMap(past=>standing(past,[3,6,9,12,16,20,25,30]).flat());
    for (const [x,y,z] of nods) {
      const world=look({x,y,z}),{cut}=sideWall(world);
      for (const {place,rest} of places.filter(({place,rest})=>onScreen(world,place,rest))) {
        const now=cut(place),moved=(now?.out ?? Infinity)-rest;
        if (now?.hill) continue;
        cuts++;
        assert.ok(Math.abs(moved)<.35*place.past+.15,`${where(place)}: cut ${moved.toFixed(1)} mm further out with the head at ${[x,y,z]}`);
      }
    }
  }
  assert.ok(cuts>90 && rises>15,`${cuts} cuts, ${rises} rises`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the wall that lies behind the edge of the land is never drawn over it, from every seat`,t=>{
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect);
    for (const [x,y,z] of [[0,0,550],...nods]) {
      const world=look({x,y,z}),vertices=edgeVertices(world),drawnAt=everyDraw(world),brink=vertices.filter(({row})=>row===1),soft=vertices.filter(({row})=>row===0),bitten=[];
      let seen=0;
      for (let i=1;i<brink.length;i++) {
        const [a,b]=[brink[i-1],brink[i]],inland={x:soft[i].x-b.x,y:soft[i].y-b.y},wide=Math.hypot(inland.x,inland.y),p={x:(a.x+b.x)/2+.03*inland.x/wide,y:(a.y+b.y)/2+.03*inland.y/wide};
        if (wide<.05 || Math.abs(p.x)>half[0] || Math.abs(p.y)>half[1]) continue;
        const {corners,shares}=drawnAt(p),near=corners.reduce((sum,{w},k)=>sum+shares[k]/w,0);
        seen++;
        if (corners.some(({row})=>row>2) && near<(.5-3e-4)*(1/a.w+1/b.w)) bitten.push(b.at);
      }
      assert.ok(seen>60 && !bitten.length,`${inspect ? 'close' : 'wide'}, head ${[x,y,z]}: ${bitten.length} of ${seen} places covered from behind, at ${bitten}`);
    }
  }
});

for (const kind of [...level,...hilly]) test(`In ${kind} the wall beside the land hides whatever stands behind it, however tall, from every seat`,t=>{
  let behind=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=look(),upright=36;
    for (const [x,y,z] of nods) {
      const world=look({x,y,z}),{at}=sideWall(world);
      for (const place of placesAtTheSide(still,spans.side,[4,12,30,45,60,75])) for (const further of [2,6,12,20,35]) {
        const out=Math.abs(place.foot.x)+further,wall=onScreen(world,place,out) && at(place,out);
        if (!wall) continue;
        const edge=[Math.floor(wall.by),Math.ceil(wall.by)].map(i=>still.spots[i]);
        if (edge.some(spot=>spot.z<upright || out<Math.abs(spot.x)+1)) continue;
        behind++;
        assert.ok(wall.hides,`${inspect ? 'close' : 'wide'}: ${place.tall} mm above the ${place.side<0 ? 'left' : 'right'} edge and ${further} mm outside it, in sight with the head at ${x},${y},${z}`);
      }
    }
  }
  assert.ok(behind>40,`${behind} points`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} what sails past the front edge is seen whole up to the side's wall and not beyond it, from every seat`,t=>{
  let whole=0,cut=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=look(),{down}=still,ahead=new THREE.Vector3(0,-down.z,down.y),{side,corner}=spans;
    const corners=[[-1,still.spots.slice(side,side+corner+1)],[1,still.spots.slice(-side-corner-1,-side).reverse()]];
    for (const [x,y,z] of [[0,0,550],...nods]) {
      const world=look({x,y,z}),layers=[world.edge.children[0],world.edge].map(edge=>drawing(edge.geometry,edgeVertices({...world,edge})));
      for (const [side,line] of corners) for (const past of [4,8,14,20]) for (const height of [0,5,10]) {
        const [wall,brink]=[Math.abs(line[0].x),line.at(-1)],point=brink.clone().addScaledVector(ahead,past).addScaledVector(down,height);
        if (point.z<Math.max(...line.map(spot=>spot.z))+1) continue;
        for (const out of [-14,-9,-4,-1,6]) {
          const spot=point.clone().setX(side*(wall+out)),[px,py]=world.seen(spot);
          if (Math.abs(px)>half[0] || Math.abs(py)>half[1]) continue;
          const drawn=layers.map(drawnAt=>drawnAt({x:px,y:py})).find(Boolean);
          const hidden=!!drawn && spot.applyMatrix4(world.glass).project(world.camera).z>drawn.shares.reduce((sum,share,k)=>sum+share*drawn.corners[k].depth,0);
          if (out<0) whole++; else cut++;
          assert.equal(hidden,out>0,`${inspect ? 'close' : 'wide'}, ${side<0 ? 'left' : 'right'}, ${past} mm past the edge, ${height} mm up, ${Math.abs(out)} mm ${out<0 ? 'inside' : 'outside'} the side's wall, head ${x},${y},${z}: ${hidden ? 'cut off' : 'in sight'}`);
        }
      }
    }
  }
  assert.ok(whole>200 && cut>10,`${whole} seen, ${cut} hidden`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} a roof over the rounded corner juts out beyond the land's edge without a step, from every seat`,t=>{
  let rows=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),{side}=spans;
    for (const [x,y,z] of [[0,0,550],...nods]) {
      const world=look({x,y,z}),{spots,down,camera,glass,seen}=world,vertices=edgeVertices(world),drawnAt=drawing(world.edge.geometry,vertices),eye=new THREE.Vector3(x,y,z);
      for (const [sign,places] of [[-1,spots.slice(side-4,side+1)],[1,spots.slice(-1-side).slice(0,5).reverse()]]) {
        const corner=places.at(-1),[cx,cy]=seen(corner),climbs=places.slice(1).every((spot,i)=>seen(places[i])[1]-seen(spot)[1]>3);
        if (!climbs) continue;
        const brink=vertices.filter(vertex=>vertex.row===1 && sign*vertex.x>0),lines=[];
        const edgeAt=at=>Math.max(...brink.slice(1).flatMap((b,i)=>{ const a=brink[i]; return (a.y-at)*(b.y-at)<=0 && a.y!==b.y ? [sign*(a.x+(b.x-a.x)*(at-a.y)/(b.y-a.y))] : []; }));
        for (let py=cy+9;py>cy-2.5;py--) {
          const line=[];
          for (let out=Math.abs(cx)-4;out<half[0] && Math.abs(py)<half[1];out+=.1) line.push({at:new THREE.Vector3(sign*out,py,0),out,drawn:drawnAt({x:sign*out,y:py})});
          lines.push({line,edge:Math.min(half[0],edgeAt(py))});
        }
        for (const tall of [16,24,34,45]) {
          const juts=lines.map(({line,edge})=>{
            const end=line.find(({at,drawn})=>{
              const sight=at.clone().sub(eye),roof=eye.clone().addScaledVector(sight,(corner.dot(down)+tall-eye.dot(down))/sight.dot(down));
              return drawn && roof.applyMatrix4(glass).project(camera).z>drawn.shares.reduce((sum,share,k)=>sum+share*drawn.corners[k].depth,0);
            });
            return line.length && !end?.drawn.corners.every(({row})=>row<=2) ? {edge,jut:(end?.out ?? half[0])-edge} : undefined;
          });
          for (let i=1;i<juts.length;i++) {
            const [above,here]=[juts[i-1],juts[i]];
            if (!above || !here || !(Math.abs(here.edge-above.edge)<1)) continue;
            rows++;
            assert.ok(Math.abs(here.jut-above.jut)<1.25,`${inspect ? 'close' : 'wide'}, head ${[x,y,z]}: a roof ${tall} mm up juts out ${above.jut.toFixed(1)} mm at the ${sign<0 ? 'left' : 'right'} corner and ${here.jut.toFixed(1)} mm just below`);
          }
        }
      }
    }
  }
  assert.ok(rows>300,`${rows} rows`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} flakes drift on over the frame beside the last piece of the land's side`,t=>{
  let adrift=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),{side}=spans;
    for (const [x,y,z] of [[0,0,550],...nods]) {
      const world=look({x,y,z}),{spots,camera,edge}=world,layers=[edge.children[1],edge].map(sheet=>drawing(sheet.geometry,edgeVertices({...world,edge:sheet}))),lens=camera.projectionMatrix.elements;
      for (const [sign,places] of [[-1,spots.slice(side-3,side)],[1,spots.slice(-side).slice(0,3)]]) for (const spot of places) for (const beside of [3,6,9]) {
        const [px,py]=world.seen(spot),p={x:px+sign*beside,y:py},drawn=Math.abs(p.x)<half[0] && Math.abs(p.y)<half[1] && layers.map(drawnAt=>drawnAt(p)).find(Boolean);
        if (!drawn || drawn.corners.some(({front})=>front)) continue;
        const mix=of=>drawn.shares.reduce((sum,share,k)=>sum+share*of(drawn.corners[k]),0),away=.85/mix(({w})=>1/w);
        adrift++;
        assert.ok(lens[14]/away-lens[10]<mix(({depth})=>depth),`${inspect ? 'close' : 'wide'}, head ${[x,y,z]}: a flake well before the frame, ${beside} mm beside the ${sign<0 ? 'left' : 'right'} side, is cut off`);
      }
    }
  }
  assert.ok(adrift>60,`${adrift} flakes`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} what the frame mirrors below the land is never cut by the edge, from every seat`,t=>{
  let mirrored=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect);
    for (const [x,y,z] of [[0,0,550],...nods]) {
      const world=look({x,y,z}),drawnAt=drawing(world.edge.geometry,edgeVertices(world)),ahead=mirroredAhead(world,[x,y,z]),eye=new THREE.Vector3(x,y,z);
      for (let px=-144;px<=144;px+=6) for (const py of [-93,-90,-87,-84]) {
        const drawn=drawnAt({x:px,y:py});
        if (!drawn || drawn.corners.some(({row})=>row<2)) continue;
        const mote=new THREE.Vector3(px,py,0).lerp(eye,ahead/z).applyMatrix4(world.glass).project(world.camera);
        mirrored++;
        assert.ok(mote.z>-1 && mote.z<drawn.shares.reduce((sum,share,k)=>sum+share*drawn.corners[k].depth,0),`${inspect ? 'close' : 'wide'}, head ${[x,y,z]}: a mote mirrored at ${px}, ${py} ${mote.z>-1 ? 'hides behind the edge' : 'comes too near to be seen'}`);
      }
    }
  }
  assert.ok(mirrored>200,`${mirrored} places`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the land is a solid block: beside its edge a wall of earth fills the opening up to the frame, from every seat`,t=>{
  let filled=0;
  for (const inspect of [false,true]) {
    const at=shelf(t,kind,inspect);
    for (const [x,y,z] of heads.slice(0,9)) for (const [spot,[r,g,b,cover]] of gap(at({x,y,z}))) {
      filled++;
      assert.ok(cover===1 && Math.max(r,g,b)>.006,`${inspect ? 'close' : 'wide'} from ${x},${y},${z}: black beside the land, ${spot}`);
    }
  }
  assert.ok(filled>40,`${filled} spots`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the side of the land climbs all the way to the top of the screen, however far the scene is turned`,t=>{
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),{side}=spans;
    for (let turn=-180;turn<180;turn+=5) {
      const {spots,seen}=look(seat,turn),view=`${inspect ? 'close' : 'wide'}, turned by ${turn}`;
      for (const [name,line] of [['left',spots.slice(0,side+1)],['right',spots.slice(-side-1).reverse()]]) {
        const heights=line.map(spot=>seen(spot)[1]),falls=heights.map((y,i)=>i ? y-heights[i-1] : 0);
        assert.ok(heights[0]>=half[1],`${view}, ${name}: ends at ${heights[0].toFixed(1)} mm of ${half[1]}`);
        assert.ok(Math.max(...falls)<.05,`${view}, ${name}: ${Math.max(...falls).toFixed(1)} mm down again behind what stands nearer`);
      }
    }
  }
});

for (const kind of [...level,...hilly]) test(`In ${kind} no sliver of the wall of earth shows on the frame beside the opening`,t=>{
  for (const inspect of [false,true]) {
    const beside=landSides(shelf(t,kind,inspect)(),y=>Math.abs(y)<half[1]);
    assert.ok(beside.length>40);
    const sliver=opening.halfWidth-Math.min(...beside.map(([,edge])=>edge.out));
    assert.ok(sliver<.05,`${inspect ? 'close' : 'wide'}: ${sliver.toFixed(2)} mm of wall`);
  }
});

for (const kind of [...level,...hilly]) test(`In ${kind} no line of the ground's own color runs beside the land where it has no cut face`,t=>{
  let looked=0;
  for (const inspect of [false,true]) for (const [x,y,z] of [[0,0,550],[-65,0,550],[65,0,550]]) {
    const {between,columns}=besideTheLand(shelf(t,kind,inspect)({x,y,z}));
    for (const [at,rows] of columns) {
      if (rows[1].front || Math.abs(rows[2].x)>half[0] || Math.abs(rows[2].y)>half[1]) continue;
      const hair=.004,wide=(upper,lower)=>Math.hypot(rows[upper].x-rows[lower].x,rows[upper].y-rows[lower].y),across=wide(2,3);
      if (across<.1 || wide(0,1)<.1) continue;
      for (const [name,spot] of [['past the crest',[at,0,1,1+hair/wide(0,1)]],['short of the wall',[at,2,3,-hair/across]]]) {
        looked++;
        const color=between(...spot),wall=between(...spot,2.5),off=Math.max(...color.map((v,k)=>Math.abs(v-wall[k])));
        assert.ok(off<.002,`${inspect ? 'close' : 'wide'} from ${x}, ${name} at place ${at}: ${color.map(v=>v.toFixed(2))} where the wall is ${wall.map(v=>v.toFixed(2))}`);
      }
    }
  }
  assert.ok(looked>100,`${looked} places`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the rim at the side lets through what lies there, and the front keeps its own`,t=>{
  let [aside,ahead]=[0,0];
  for (const inspect of [false,true]) for (const x of [-65,65]) {
    const world=shelf(t,kind,inspect)({x,y:0,z:550}),{between,columns}=besideTheLand(world),ground=world.edge.material.uniforms.colors.value[0].toArray();
    for (const [at,rows] of columns) {
      const [r,g,b,cover]=between(at,0,1,.99);
      if (rows[1].front===1) { ahead++; assert.ok(cover>.75 && [r,g,b].every((v,k)=>v>=ground[k]),`front ${at}: ${[r,g,b,cover].map(v=>v.toFixed(2))}`); continue; }
      if (rows[1].front || intoTheOpening(rows[1].x,rows[1].y)<1) continue;
      aside++;
      assert.ok(cover<.35 && Math.max(r,g,b)-Math.min(r,g,b)<.12,`${inspect ? 'close' : 'wide'} from ${x}, side ${at}: ${[r,g,b,cover].map(v=>v.toFixed(2))} over what lies there`);
    }
  }
  assert.ok(aside>20 && ahead>100,`${aside} beside, ${ahead} in front`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the land keeps its own depth under the thin rim at the side, and the front goes on holding`,t=>{
  const covered={side:0,front:0},taken=[],rimAt=piece=>piece?.corners.some(({row})=>row<1) && ['side','front'].find((_,front)=>piece.corners.every(corner=>corner.front===front));
  for (const inspect of [false,true]) for (const [x,y,z] of [[0,0,550],...nods]) {
    const world=shelf(t,kind,inspect)({x,y,z}),vertices=edgeVertices(world),drawn=everyDraw(world),written=drawing(world.edge.geometry,vertices);
    const [soft,brink]=[0,1].map(row=>vertices.filter(vertex=>vertex.row===row)),wide=k=>Math.hypot(soft[k].x-brink[k].x,soft[k].y-brink[k].y)>.1;
    for (let i=1;i<brink.length;i++) for (const inland of wide(i-1) && wide(i) ? [.1,.5,.9] : []) {
      const [a,b]=[i-1,i].map(k=>({x:brink[k].x+inland*(soft[k].x-brink[k].x),y:brink[k].y+inland*(soft[k].y-brink[k].y)})),p={x:(a.x+b.x)/2,y:(a.y+b.y)/2};
      const where=Math.abs(p.x)<half[0] && Math.abs(p.y)<half[1] && rimAt(drawn(p));
      if (!where) continue;
      covered[where]++;
      if ((rimAt(written(p))===where)!==(where==='front')) taken.push(`${where} ${brink[i].at}, ${inland} of the rim, ${inspect ? 'close' : 'wide'} from ${[x,y,z]}`);
    }
  }
  assert.ok(covered.side>300 && covered.front>300,JSON.stringify(covered));
  assert.deepEqual(taken.slice(0,3),[],`${taken.length} places`);
});

for (const kind of [...level,...hilly]) test(`In ${kind} the side of the land stands upright in the picture until it turns into the corner`,t=>{
  for (const inspect of [false,true]) {
    const {spots,seen}=shelf(t,kind,inspect)(),{side}=spans;
    for (const line of [spots.slice(0,side+1),spots.slice(-side-1).reverse()]) {
      const upright=line.filter(({z})=>z>reachesOut).map(spot=>Math.abs(seen(spot)[0]));
      assert.ok(upright.length>1 && Math.max(...upright)-Math.min(...upright)<.6,`${inspect ? 'close' : 'wide'}: a step of ${(Math.max(...upright)-Math.min(...upright)).toFixed(1)} mm`);
    }
  }
});

for (const kind of [...level,...hilly]) test(`In ${kind} the side of the land never draws back below the place where it stood furthest out`,t=>{
  for (const inspect of [false,true]) {
    const {spots,seen}=shelf(t,kind,inspect)(),{side}=spans;
    for (const line of [spots.slice(0,side+1),spots.slice(-side-1).reverse()]) {
      let furthest=0;
      for (const [x,y] of line.map(seen)) {
        if (Math.abs(y)>half[1]) continue;
        furthest=Math.max(furthest,Math.abs(x));
        assert.ok(Math.abs(x)>furthest-3,`${inspect ? 'close' : 'wide'}: ${(furthest-Math.abs(x)).toFixed(1)} mm of black beside the land at ${y.toFixed(0)} mm`);
      }
    }
  }
});

function pieces(node) {
  const {geometry:{index,drawRange,attributes:{position}}}=node,joined=new Uint32Array(position.count).map((_,i)=>i),same=new Map(),found=new Map();
  const root=i=>{ while (joined[i]!==i) i=joined[i]=joined[joined[i]]; return i; };
  for (let i=0;i<position.count;i++) {
    const key=[position.getX(i),position.getY(i),position.getZ(i)].map(v=>v.toFixed(3)).join();
    if (same.has(key)) joined[root(i)]=root(same.get(key)); else same.set(key,i);
  }
  const end=Math.min(index.count,drawRange.start+drawRange.count);
  for (let i=drawRange.start;i<end;i+=3) for (const k of [1,2]) joined[root(index.getX(i+k))]=root(index.getX(i));
  for (let i=drawRange.start;i<end;i++) {
    const v=index.getX(i),key=root(v);
    if (!found.has(key)) found.set(key,new Set());
    found.get(key).add(v);
  }
  return [...found.values()].map(set=>[...set].map(i=>new THREE.Vector3().fromBufferAttribute(position,i)));
}

for (const frame of Object.keys(frames)) test(`In skyline, ${frame}, every hall in the wide view stands on the land, and the close view keeps them all`,t=>{
  const wide=shelf(t,'skyline',false,frame)(),near=shelf(t,'skyline',true,frame)(),halls=({scene})=>scene.getObjectByName('West Hall platforms');
  const ahead=new THREE.Vector3(0,-wide.down.z,wide.down.y),brink=Math.min(...wide.front.map(spot=>spot.dot(ahead)));
  wide.scene.updateMatrixWorld(true);
  const toGlass=wide.glass.clone().invert().multiply(halls(wide).matrixWorld),beyond=[];
  for (const piece of pieces(halls(wide))) {
    const reach=piece.map(point=>point.applyMatrix4(toGlass).dot(ahead)-brink),shown=piece.some(point=>{ const [x,y]=wide.seen(point); return Math.abs(x)<half[0] && Math.abs(y)<half[1]; });
    if (shown && Math.min(...reach)>8) beyond.push(Math.min(...reach));
  }
  assert.equal(beyond.length,0,`${beyond.length} pieces stand up to ${Math.max(0,...beyond).toFixed(0)} mm past the land`);
  assert.equal(halls(near).geometry.drawRange.start,0);
  assert.ok(halls(wide).geometry.drawRange.start>0);
});

test('In ribbon no spruce hangs in the black over the window while the slope it stands on is behind the glass',t=>{
  const {scene,glass,seen}=shelf(t,'ribbon',false)(),onGlass=glass.clone().invert(),trees=[];
  scene.updateMatrixWorld(true);
  const wood=scene.getObjectByName('Valley spruces'),toGlass=onGlass.clone().multiply(wood.matrixWorld);
  for (const piece of pieces(wood)) {
    const middle=piece.reduce((sum,point)=>sum.add(point),new THREE.Vector3()).divideScalar(piece.length),last=trees.at(-1);
    if (last && Math.hypot(last.middle.x-middle.x,last.middle.z-middle.z)<2.2) last.points.push(...piece); else trees.push({middle,points:piece});
  }
  let rooted=0;
  const hanging=trees.filter(({points})=>{
    const foot=points.reduce((low,point)=>point.y<low.y ? point : low).clone().applyMatrix4(toGlass),stands=seen(foot);
    const over=points.map(point=>point.clone().applyMatrix4(toGlass)).filter(point=>{ const [x,y]=seen(point); return point.z>.3 && y>opening.halfHeight && y<half[1] && Math.abs(x)<half[0]; });
    if (over.length && stands[1]<opening.halfHeight) rooted++;
    return over.length && stands[1]>opening.halfHeight && foot.z<0;
  });
  assert.equal(hanging.length,0,`${hanging.length} spruces hang there`);
  assert.ok(rooted>0);
});

for (const kind of [...level,...hilly]) for (const inspect of [false,true]) test(`In ${kind}, ${inspect ? 'close' : 'wide'}, the cut edge is drawn with the solids inside the glass, before all that is see-through`,t=>{
  const {edge,scene}=shelf(t,kind,inspect)(),inside=edge.children.find(({renderOrder})=>renderOrder===layers.foreland),clear=[];
  scene.traverse(node=>{ if (node.material?.transparent && node!==inside) clear.push(node); });
  assert.ok(clear.length>5);
  for (const {name,renderOrder,isGroup} of clear) assert.ok(renderOrder>inside.renderOrder && !isGroup,name);
  for (let group=inside.parent;group;group=group.parent) assert.ok(!group.isGroup);
  for (const part of ['vertexShader','fragmentShader','uniforms']) assert.equal(inside.material[part],edge.material[part],part);
  assert.equal(inside.geometry,edge.geometry);
});

const passes={[THREE.AlwaysDepth]:()=>true,[THREE.LessDepth]:(near,kept)=>near<kept,[THREE.NotEqualDepth]:(near,kept)=>near!==kept};
function sheetOf(wide,tall) {
  const kept=new Float64Array(wide*tall).fill(1),drawn=Array.from({length:wide*tall},()=>[]);
  return {kept,drawn,draw({geometry:{index},material:{depthFunc,depthWrite},name},vertices,written=(_,near)=>near) {
    assert.ok(depthWrite,name);
    for (let i=0;i<index.count;i+=3) {
      const corners=[0,1,2].map(k=>vertices[index.getX(i+k)]),area=across(...corners),[a,b,c]=corners;
      if (!area) continue;
      const span=(axis,many,sign)=>{
        const at=corners.map(corner=>(sign*corner[axis]/half[axis==='y' ? 1 : 0]+1)*many/2-.5);
        return [Math.max(0,Math.ceil(Math.min(...at))),Math.min(many-1,Math.floor(Math.max(...at)))];
      };
      const [left,right]=span('x',wide,1),[top,low]=span('y',tall,-1);
      for (let v=top;v<=low;v++) for (let u=left;u<=right;u++) {
        const p={x:((u+.5)/wide*2-1)*half[0],y:(1-(v+.5)/tall*2)*half[1]},shares=[across(p,b,c),across(a,p,c),across(a,b,p)].map(part=>part/area);
        if (shares.some(share=>share<0)) continue;
        const at=v*wide+u,near=written(p,shares.reduce((sum,share,k)=>sum+share*corners[k].depth,0));
        if (near===undefined || !passes[depthFunc](near,kept[at])) continue;
        kept[at]=near;
        drawn[at].push(name);
      }
    }
  }};
}
function solidPart({index,attributes:{position}}) {
  const corners=Array.from({length:index.count/3},(_,i)=>[0,1,2].map(k=>index.getX(3*i+k))).filter(piece=>piece.every(k=>position.getX(k)>=1));
  return {index:new THREE.Uint16BufferAttribute(corners.flat(),1)};
}
function openingVertices(gate,{scene,camera}) {
  gate.onBeforeRender(null,scene,camera);
  const {position,arc}=gate.geometry.attributes,{uniforms,vertexShader}=gate.material,{mitre}=uniforms,matrix=({elements})=>({mat:[...elements]});
  const at=program([functionSource(vertexShader,'main'),'void take(vec3 a,vec2 b) { position=a; arc=b; }','vec4 placed() { return gl_Position; }'],{
    ...Object.fromEntries(['panel','rim','look','ground','swell'].map(name=>[name,uniforms[name].value.toArray()])),...Object.fromEntries(['depthShift','foot','lean'].map(name=>[name,uniforms[name].value])),
    mitre:Array.from({length:mitre.value.length/4},(_,i)=>[...mitre.value.slice(4*i,4*i+4)]),viewMatrix:matrix(camera.matrixWorldInverse),projectionMatrix:matrix(camera.projectionMatrix),aacProjectionOffset:[0,0],
    position:[0,0,0],arc:[0,0],point:[0,0],rimDistance:0,incidence:0,gl_Position:[0,0,0,1]});
  return Array.from({length:position.count},(_,i)=>{
    at.call('take',[[position.getX(i),position.getY(i),position.getZ(i)],[arc.getX(i),arc.getY(i)]]);
    at.call('main',[]);
    const [x,y,z,w]=at.call('placed',[]);
    return {x:x/w*half[0],y:y/w*half[1],depth:z/w};
  });
}
function writtenAt({scene,camera},sheet,pitch=0) {
  const {uniforms,fragmentShader}=sheet.material;
  if (!fragmentShader.includes('gl_FragDepth')) return;
  sheet.onBeforeRender(null,scene,camera);
  const main=`varying float stays,gl_FragDepth; varying vec4 gl_FragColor; float fwidth(float v) { return ${pitch}; } void main() { stays=1.;`;
  const stage=vertexProgram(fragmentShader.replace('uniform mat4 projectionMatrix;','').replaceAll('varying','attribute').replace('void main() {',main).replace('discard','stays=0.'),['projectionMatrix']);
  stage.share({projectionMatrix:camera.projectionMatrix.elements,...Object.fromEntries(['rim','panel'].map(name=>[name,uniforms[name].value.toArray()]))});
  return ({x,y})=>{
    const {stays,gl_FragDepth}=stage.vertex({over:[x/half[0],y/half[1],1],position:[0,0,0],normal:[0,0,0],uv:[0,0]});
    return stays ? gl_FragDepth : undefined;
  };
}
const besides=[[0,0],[-84,0],[84,0],[0,-84],[0,84]].map(([x,y])=>({x,y,z:550})),lookedAt=[...besides.map(eye=>[eye,0]),...[-150,-120,-40,40].map(turn=>[seat,turn])];
for (const kind of [...level,...hilly]) for (const inspect of [false,true]) test(`In ${kind}, ${inspect ? 'close' : 'wide'}, the cut edge covers all that stands on the frame and is drawn no second time inside the glass`,t=>{
  const look=shelf(t,kind,inspect),{edge}=look(),inside=edge.children.find(({renderOrder})=>renderOrder===layers.foreland),opened=glassOf(edge);
  const over=[edge,...edge.children].filter(({renderOrder})=>renderOrder>opened.renderOrder && renderOrder<=layers.shoreline).sort((a,b)=>a.renderOrder-b.renderOrder);
  assert.ok(inside.renderOrder<opened.renderOrder && over[0].renderOrder>layers.dust && over.at(-1)===edge);
  let within=0;
  for (const [eye,turn] of lookedAt) {
    const world=look(eye,turn),vertices=edgeVertices(world),{kept,drawn,draw}=sheetOf(640,416),land=sheetOf(640,416),from=`${eye.x}, ${eye.y}, turned by ${turn}`;
    land.draw({...inside,geometry:solidPart(inside.geometry)},vertices);
    draw(inside,vertices);
    draw(opened,openingVertices(opened,world));
    const framed=drawn.map(names=>names.includes(opened.name)),edged=land.drawn.map(names=>names.length>0);
    framed.forEach((frame,at)=>{
      const near=[1,land.kept[at],-1][at%3];
      if (!frame || !edged[at] || !passes[THREE.LessDepth](near,kept[at])) return;
      kept[at]=near;
      drawn[at].push('land');
    });
    for (const sheet of over) draw(sheet,edgeVertices(world,sheet.geometry),writtenAt(world,sheet));
    const onFrame=drawn.filter((_,at)=>framed[at] && edged[at]),inGlass=drawn.filter((_,at)=>!framed[at] && edged[at]),shown=onFrame.filter(names=>names.at(-1)!==edge.name),again=inGlass.filter(names=>over.some(({name})=>names.includes(name)));
    within+=inGlass.length;
    assert.ok(onFrame.length>4000,`${onFrame.length} places on the frame from ${from}`);
    assert.ok(shown.length<=onFrame.length/5000,`in ${shown.length} of ${onFrame.length} places something on the frame shows in front of the edge from ${from}`);
    assert.ok(again.length<=inGlass.length/50,`${again.length} of ${inGlass.length} places inside the glass are drawn again over what is see-through there from ${from}`);
  }
  assert.ok(within>250,`${within} places inside the glass`);
});

test('The edge is cleared only in pixels that lie on the frame as a whole',t=>{
  const look=shelf(t,'beams',false),{edge}=look(),cleared=edge.children.find(({renderOrder})=>renderOrder===layers.cleared),pitch=.5,straight=(at,reach)=>Math.abs(at)<reach-8;
  for (const eye of besides) {
    const world=look(eye),[whole,exact]=[pitch,0].map(size=>writtenAt(world,cleared,size)),counts={cleared:0,partly:0};
    for (let x=-half[0];x<half[0];x+=pitch) for (let y=-half[1];y<half[1];y+=pitch) {
      if (!straight(x,opening.halfWidth) && !straight(y,opening.halfHeight)) continue;
      const corners=[[0,0],[1,0],[0,1],[1,1]].filter(([u,v])=>exact({x:x+u*pitch,y:y+v*pitch})!==undefined).length;
      if (corners && corners<4) counts.partly++;
      if (whole({x:x+pitch/2,y:y+pitch/2})===undefined) continue;
      counts.cleared++;
      assert.equal(corners,4,`${x}, ${y} from ${eye.x}, ${eye.y}`);
    }
    assert.ok(counts.cleared>1e4 && counts.partly>500,JSON.stringify(counts));
  }
});
