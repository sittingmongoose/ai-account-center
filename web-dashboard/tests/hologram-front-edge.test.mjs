import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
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

function shelf(t,kind,inspect,frame='controls hidden') {
  const {scene,stage,passes,rig,size:layout}=foldedWorld(t,exhibit(kind)),glass=tabletop();
  Object.assign(layout,frames[frame]);
  stage.resize();
  t.after(()=>{ for (const {geometry,material} of [glass.mesh,glass.reference,...glass.overlays]) { geometry.dispose(); material.dispose(); } });
  const edge=glass.overlays.find(({name})=>name==='Glass shoreline'),{uniforms}=edge.material;
  return (eye=seat)=>{
    for (let i=0;i<3;i++) assert.ok(stage.frame({...laptop,seat},eye,1,20,true,500,{inspect}));
    glass.update(scene,passes(),laptop,size,rig(),Number(inspect),0);
    const [pass]=passes(),camera=pass.camera.clone(),crest=[...uniforms.crest.value],matrix=uniforms.glass.value.clone();
    const spots=Array.from({length:crest.length/3},(_,i)=>new THREE.Vector3().fromArray(crest,3*i));
    const seen=spot=>{ const {x,y}=spot.clone().applyMatrix4(matrix).project(camera); return [x*half[0],y*half[1]]; };
    const first=spans.side+spans.corner,front=spots.slice(first,first+spans.front+1);
    const down=new THREE.Vector3(0,uniforms.slope.value.x,uniforms.slope.value.y),base=uniforms.slope.value.z;
    const foot=spot=>spot.clone().addScaledVector(down,base-spot.dot(down));
    return {edge,crest,spots,front,seen,foot,rig:rig(),grain:uniforms.grain.value,scene,camera,glass:matrix,down};
  };
}
function intoTheOpening(x,y) {
  const corner=6,a=Math.abs(x)-opening.halfWidth+corner,b=Math.abs(y)-opening.halfHeight+corner;
  return corner-Math.hypot(Math.max(a,0),Math.max(b,0))-Math.min(Math.max(a,b),0);
}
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

const travellers={skyline:['Grand touring cars','Distant traffic','Last train commuters'],beams:['Harbor tug','Strait feeder','Harbor gulls'],
  heat:['Island cutters','Gulls around the frame'],deck:['Evening promenade'],stack:['Sunrise balloon','Far balloon','Red-tailed hawk','Soaring swifts'],ribbon:['Glacier lift']};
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
  test(`In ${kind}, ${view}, the edge never stands between the eye and something that moves over the land`,t=>{
    const look=shelf(t,kind,inspect,frame),{edge,scene}=look(),[released,held]=edge.children,nodes=drawnOver(scene);
    assert.ok(edge.renderOrder<layers.crossing && layers.crossing<released.renderOrder && released.renderOrder<layers.roaming && layers.roaming<held.renderOrder);
    assert.deepEqual([released,held].map(({material:{uniforms:{grip}}})=>grip.value),[0,hold]);
    for (const name of travellers[kind] ?? []) assert.equal(nodes.get(name)?.renderOrder,layers.roaming,name);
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
  assert.equal(edge.children.length,2);
  for (const {material:{uniforms,vertexShader}} of [edge,...edge.children]) {
    assert.equal(uniforms.depthShift,edge.material.uniforms.depthShift);
    assert.equal(vertexShader.match(/gl_Position\.z=[^;]*;/g).at(-1),'gl_Position.z=mix(gl_Position.z,gl_Position.w,depthShift);');
  }
});

test('The edge lets go only along the front and the corners, never along the sides',t=>{
  const {edge}=shelf(t,'beams',false)(),crests=2*(spans.side+spans.corner)+spans.front;
  const reached=({geometry:{index,attributes:{spot}}})=>[...new Set([...index.array].map(i=>spot.getX(i)))].sort((a,b)=>a-b);
  assert.deepEqual([reached(edge)[0],reached(edge).at(-1)],[0,crests]);
  for (const gate of edge.children) {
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

function edgeVertices({edge,camera,scene}) {
  const {uniforms,vertexShader}=edge.material,{position,spot}=edge.geometry.attributes,stage=vertexProgram(vertexShader,['viewMatrix','projectionMatrix']);
  edge.onBeforeRender(null,scene,camera);
  const crest=[...uniforms.crest.value];
  stage.share({viewMatrix:camera.matrixWorldInverse.elements,projectionMatrix:camera.projectionMatrix.elements,glass:uniforms.glass.value.elements,grain:uniforms.grain.value.elements,
    crest:Array.from({length:crest.length/3},(_,i)=>crest.slice(3*i,3*i+3)),depthShift:[0],
    ...Object.fromEntries(['form','slope','rim','panel'].map(name=>[name,uniforms[name].value.toArray()]))});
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
function drawnAt({index},vertices,p) {
  for (let i=index.count-3;i>=0;i-=3) {
    const corners=[0,1,2].map(k=>vertices[index.getX(i+k)]),[a,b,c]=corners,area=across(a,b,c);
    const shares=[across(p,b,c),across(a,p,c),across(a,b,p)].map(part=>part/area);
    if (area && shares.every(share=>share>=0)) return {corners,shares};
  }
}
function besideTheLand(world) {
  const {uniforms,fragmentShader}=world.edge.material,vertices=edgeVertices(world);
  const given=Object.entries(vertices[0].given).map(([name,value])=>[name,Array.isArray(value) ? value.length : 1]);
  const parts=['hash','waver','mottle','ground','masonry','water','frameInk','main'].map(name=>functionSource(fragmentShader,name).replace(/lampLight\([^;]*;/,''));
  const ink=program([...parts,...given.map(([name,size])=>`void ${name}From(${size===1 ? 'float' : 'vec'+size} value) { ${name}=value; }`),'vec4 ink() { return gl_FragColor; }'],{
    ...Object.fromEntries(['form','bed','rim','panel'].map(name=>[name,uniforms[name].value.toArray()])),...Object.fromEntries(given.map(([name])=>[name,0])),
    colors:uniforms.colors.value.map(color=>color.toArray()),bounce:[.4,.4,.4,0],time:20,gl_FragColor:[0,0,0,0]},{fwidth:()=>.05});
  const lines=[-1,1].map(side=>vertices.filter(vertex=>!vertex.front && vertex.side===side && vertex.row===1));
  const front=vertices.filter(vertex=>vertex.front===1 && vertex.row===2);
  const reach=(line,along,out)=>line.flatMap((b,i)=>{
    const a=line[i-1];
    return a && (a[along.of]-along.at)*(b[along.of]-along.at)<=0 && a[along.of]!==b[along.of] ? [a[out]+(b[out]-a[out])*(along.at-a[along.of])/(b[along.of]-a[along.of])] : [];
  });
  const edgeAt=(side,y)=>Math.max(...reach(lines[(side+1)/2],{of:'y',at:y},'x').map(x=>side*x));
  const footAt=x=>Math.min(...reach(front,{of:'x',at:x},'y'));
  function colour(x,y) {
    const {corners,shares}=drawnAt(world.edge.geometry,vertices,{x,y}),near=shares.map((share,k)=>share/corners[k].w),whole=near.reduce((sum,v)=>sum+v,0);
    for (const [name,size] of given) {
      const value=Array.from({length:size},(_,j)=>corners.reduce((sum,corner,k)=>sum+near[k]/whole*[corner.given[name]].flat()[j],0));
      ink.call(name+'From',[size===1 ? value[0] : value]);
    }
    ink.call('main',[]);
    return ink.call('ink',[]);
  }
  return {edgeAt,footAt,colour};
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

const above=(world,{foot,tall,side},out)=>foot.clone().addScaledVector(world.down,tall).setX(side*out);
function onScreen(world,place,out) {
  const [x,y]=world.seen(above(world,place,out));
  return Math.abs(x)<half[0] && Math.abs(y)<half[1];
}
function sideWall(world) {
  const vertices=edgeVertices(world),{geometry}=world.edge;
  const at=(place,out)=>{
    const point=above(world,place,out),[x,y]=world.seen(point),drawn=drawnAt(geometry,vertices,{x,y});
    return drawn && {by:drawn.corners[0].at,hides:point.applyMatrix4(world.glass).project(world.camera).z>drawn.shares.reduce((sum,share,k)=>sum+share*drawn.corners[k].depth,0)};
  };
  const cut=place=>{
    let [stays,goes]=[Math.abs(place.foot.x)-16,Math.abs(place.foot.x)+16];
    if (at(place,stays)?.hides || !at(place,goes)?.hides) return;
    while (goes-stays>.01) { const middle=(stays+goes)/2; if (at(place,middle)?.hides) goes=middle; else stays=middle; }
    return {out:goes,by:at(place,goes).by};
  };
  return {at,cut};
}
const placesAtTheSide=({spots},columns,heights)=>Array.from({length:columns-3},(_,i)=>i+3).flatMap(i=>[[-1,spots[i]],[1,spots.at(-1-i)]])
  .filter(([,foot])=>foot.z>20).flatMap(([side,foot])=>heights.map(tall=>({side,foot,tall})));
const nods=[[0,40,550],[0,-40,550],[46,-28,550],[-46,28,550],[0,-65,550],[65,0,550],[-65,0,550]];
for (const kind of [...level,...hilly]) test(`In ${kind} what stands at the side of the land is cut at one place, from every seat`,t=>{
  let cuts=0,nearer=0;
  for (const inspect of [false,true]) {
    const look=shelf(t,kind,inspect),still=look(),atRest=sideWall(still),places=placesAtTheSide(still,spans.side-3,[4,8,12,20,30,45]).map(place=>({place,rest:atRest.cut(place)}));
    for (const [x,y,z] of nods) {
      const world=look({x,y,z}),{at,cut}=sideWall(world);
      for (const {place,rest} of places.filter(({place,rest})=>rest && onScreen(world,place,rest.out))) {
        const [inside,outside]=[-.1,.1].map(off=>at(place,rest.out+off));
        cuts++;
        if (inside?.hides && Math.abs(inside.by-rest.by)>1) { nearer++; continue; }
        assert.ok(!inside?.hides && outside?.hides,`${inspect ? 'close' : 'wide'}, ${place.tall} mm above the ${place.side<0 ? 'left' : 'right'} edge: cut ${((cut(place)?.out ?? Infinity)-rest.out).toFixed(1)} mm further out with the head at ${x},${y},${z}`);
      }
    }
  }
  assert.ok(cuts>40 && nearer<.05*cuts,`${cuts} cuts, ${nearer} behind a nearer part of the wall`);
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

for (const kind of [...level,...hilly]) test(`In ${kind} the side of the land runs on to the top of the screen, without a level cut under it`,t=>{
  for (const inspect of [false,true]) {
    const {spots,seen}=shelf(t,kind,inspect)();
    for (const end of [spots[0],spots.at(-1)]) assert.ok(seen(end)[1]>=half[1],`${inspect ? 'close' : 'wide'} ends at ${seen(end)[1]} mm of ${half[1]}`);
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
