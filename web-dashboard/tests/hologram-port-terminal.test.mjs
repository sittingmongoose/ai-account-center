import test from 'node:test';
import assert from 'node:assert/strict';
import { Box3, Matrix4, Mesh, PlaneGeometry, Vector3 } from 'three';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';
import { hornPeriod } from '../hologram/worlds/tug-clock.js';
import { surface } from '../hologram/worlds/port-light.js';
import { examples } from '../../scripts/hologram/metal/catalog.mjs';
import { functionSource, program } from './glsl-float.mjs';
import { terminal, terminalNames } from './fixtures/harbor-terminal.mjs';

const unit=new Box3(new Vector3(-.5,-.5,-.5),new Vector3(.5,.5,.5));
const seat=new Vector3(17.143,228.392,138.96);

function harbor(t,source) {
  const chart=source??exhibit('beams');
  if(!source)for(const item of chart.items)item.value=chart.max;
  const rig=assembly(chart,chart.items[0].id,'cinematic',true,(_,w,h)=>new Mesh(new PlaneGeometry(w,h)));
  t.after(()=>rig.dispose());
  const {root,phase}=rig;
  phase.folded=true;
  phase.config={tabletop:true,seat};
  const get=name=>root.getObjectByName(name);
  const yard=terminal(root),tug=get('Harbor tug'),ship=get('Strait feeder');
  const water=get('Singapore Strait').material.uniforms;
  function frame(time=0,entry=1,detail=0,eye=seat){
    phase.time.value=time;
    phase.closeup=detail;
    rig.frame(entry);
    rig.tick();
    root.updateMatrixWorld(true);
    rig.prepareView(eye,.8,400);
    root.updateMatrixWorld(true);
  }
  frame();
  function unforced() {
    for(const point of water.trail.value)point.set(0,0);
    rig.prepareView(seat,.8,400);
    return water.quayPose.value.clone();
  }
  return {root,phase,yard,tug,ship,water,frame,unforced};
}

function parts(mesh) {
  const blocks=[];
  const section=mesh.geometry.attributes.section;
  for(let i=0;i<mesh.count;i++) {
    const kind=section.getX(i);
    if(kind<0 || kind===surface.horizon) continue;
    const matrix=new Matrix4();
    mesh.getMatrixAt(i,matrix);
    matrix.premultiply(mesh.matrix);
    const box=unit.clone().applyMatrix4(matrix);
    blocks.push({box,matrix,kind,i});
  }
  return blocks;
}

function landing(yard) {
  return parts(yard).filter(({box:b})=>b.min.z>20 && b.max.z<55 && b.min.x> -37 && b.max.x<37);
}

function distance(a,b) {
  return Math.hypot(Math.max(0,a.min.x-b.max.x,b.min.x-a.max.x),Math.max(0,a.min.z-b.max.z,b.min.z-a.max.z));
}

test('Every point of both working vessels clears the shore, trestles and float through both turns',t=>{
  const {yard,ship,tug,frame}=harbor(t);
  const fixed=parts(yard).filter(({box})=>box.min.z>20 || box.max.z>23 && Math.abs(box.max.x)>36);
  const feeder=parts(ship);
  const point=new Vector3(),body=new Box3();
  const positions=tug.geometry.attributes.position;
  let tugGap=Infinity,shipGap=Infinity;
  for(const {box} of feeder) for(const other of fixed)shipGap=Math.min(shipGap,distance(box,other.box));
  for(let i=0;i<=360;i++) {
    frame(hornPeriod*i/360);
    body.makeEmpty();
    for(let j=0;j<positions.count;j++)body.expandByPoint(point.fromBufferAttribute(positions,j).applyMatrix4(tug.matrix));
    for(const {box} of fixed)tugGap=Math.min(tugGap,distance(body,box));
  }
  t.diagnostic(JSON.stringify({samples:361,tugGap,shipGap}));
  assert.ok(tugGap>.4 && shipGap>.6);
});

test('Working piles meet the seabed, frame the open ladder wells and carry the timber at different levels',t=>{
  const {yard,water,frame}=harbor(t);
  const quay=landing(yard);
  const posts=quay.filter(({box:b,kind})=>kind===71&&b.min.y<0&&b.max.y>5);
  assert.equal(posts.length,44,'Submerged deck supports '+posts.length);
  const tops=new Set();
  for(const {box} of posts) {
    assert.ok(box.min.y<-.35);
    const cap=quay.filter(other=>other.box!==box&&other.box.intersectsBox(box)&&other.box.max.y>box.max.y);
    assert.ok(cap.length,'Disconnected pile at '+box.min.toArray());
    const center=box.getCenter(new Vector3());
    const blockers=quay.filter(({box:b})=>center.x>=b.min.x && center.x<=b.max.x && center.z>=b.min.z&&center.z<=b.max.z);
    const top=Math.max(...blockers.map(({box:b})=>b.max.y));
    assert.ok(top>=box.max.y+.65,JSON.stringify({center,top,cap:box.max.y}));
    tops.add(Math.round(top*10));
  }
  assert.ok(tops.size>=3);
  const boards=quay.filter(({kind,box:b})=>kind===70&&b.min.y>6&&Math.abs(b.max.y-b.min.y-.32)<1e-5);
  assert.equal(boards.length,232);
  const high=Math.max(...boards.map(({box:b})=>b.max.y));
  for(const [start,back,depth,count] of [[-33,21.2,5.9,6],[-12,45.6,8.48,4]]) {
    for(let i=0;i<count;i++){
      const x=start+5.5+11*i-1.17,z=back+depth*.5;
      const at=(u,v)=>quay.filter(({box:b})=>u>=b.min.x&&u<=b.max.x&&v>=b.min.z&&v<=b.max.z);
      assert.equal(at(x,z).length,0,'Closed well '+[x,z]);
      for(const side of [-1,1])assert.ok(at(x,z+side*depth*.31).some(part=>boards.includes(part)));
      const rungs=at(x,z-depth*.19+.19).filter(({box:b})=>b.max.y-b.min.y<.11&&b.min.y>4);
      assert.ok(rungs.length>=6);
    }
  }
  let level=0;
  for(const entry of [0,.12,.29,.37,.57,.68,1]) {
    frame(0,entry);
    const live=landing(yard);
    const piling=live.find(p=>p.i===posts[0].i);
    assert.ok(piling.box.min.y<0 && piling.box.max.y>0);
    const scale=water.quayPose.value.x;
    assert.ok(scale>=level);
    level=scale;
    for(const board of boards) {
      const actual=live.find(p=>p.i===board.i).box;
      assert.ok(Math.abs(actual.max.y-board.box.max.y*scale)<2e-6);
      assert.ok(Math.abs(actual.min.z-board.box.min.z)<2e-6);
    }
  }
  assert.equal(level,1);
  frame(0,1,1);
  assert.ok(water.quayPose.value.x<.16);
  frame();
  assert.equal(water.quayPose.value.x,level);
  t.diagnostic(JSON.stringify({posts:posts.length,boards:boards.length,high,topLevels:tops.size}));
});

test('Both ends of every transverse towpath plank bear directly on the landing frame',t=>{
  const {yard,frame}=harbor(t);
  for(const detail of [0,.4,1]) {
    frame(4,1,detail);
    const dock=landing(yard);
    const boards=dock.filter(({kind,box:b})=>kind===70&&b.max.x-b.min.x>10);
    assert.equal(boards.length,8);
    for(const {box:b} of boards)for(const x of [b.min.x+.83,b.max.x-.83]) {
      const z=(b.min.z+b.max.z)*.5;
      const bearing=dock.some(({box:s})=>s!==b&&s.min.x<x&&s.max.x>x&&s.min.z<z&&s.max.z>z
        &&s.min.y<b.min.y&&s.max.y>=b.min.y-1e-5);
      assert.ok(bearing,'Unsupported plank at '+[x,b.min.y,z]);
    }
  }
});

test('Landing stock and well ladders keep the equipment scale while deck levels travel',t=>{
  for(const chart of examples('beams')) {
    const {yard,frame,water}=harbor(t,chart);
    const dock=landing(yard);
    const boards=dock.filter(({kind,box:b})=>kind===70&&b.min.y>6&&(b.max.z<27.2||b.min.z>45.5));
    assert.equal(boards.length,178);
    const rungs=dock.filter(({box:b})=>Math.abs(b.max.x-b.min.x-1.61)<1e-5&&b.max.y-b.min.y<.11);
    assert.equal(rungs.length,60);
    for(const detail of [1,.62,.31,0]) {
      frame(6.7,1,detail);
      const live=new Map(landing(yard).map(({i,box})=>[i,box]));
      const lift=water.quayPose.value.x, scale=Math.sqrt(lift);
      for(const {i,box} of boards) {
        const b=live.get(i);
        assert.ok(Math.abs(b.max.y-box.max.y*lift)<2e-6);
        assert.ok(Math.abs(b.max.y-b.min.y-.32*scale)<2e-6,'Deck stock reduced to '+(b.max.y-b.min.y));
      }
      for(const {i,box} of rungs) {
        const next=rungs.find(r=>r.box.min.x===box.min.x&&r.box.min.z===box.min.z&&Math.abs(r.box.min.y-box.min.y-.47)<1e-5);
        if(next)assert.ok(Math.abs(live.get(next.i).min.y-live.get(i).min.y-.47*scale)<2e-6);
      }
    }
  }
});

test('The canopy overhang bears on both sides of each open ladder well',t=>{
  const {yard,frame}=harbor(t);
  for(const detail of [0,.41,1]) {
    frame(4,1,detail);
    const dock=landing(yard);
    for(const center of [-27.5,-16.5]) {
      const opening=center-1.17;
      const headers=dock.filter(({box:b})=>b.min.x>center-5.5&&b.max.x<center+5.5
        &&b.min.z>23&&b.max.z<24.2&&b.max.x-b.min.x>2);
      for(const side of [-1,1]) {
        const x=opening+side*1.42;
        const deck=Math.max(...dock.filter(({box:b,kind})=>kind===70&&b.min.x<x&&x<b.max.x&&b.min.z<23.75&&b.max.z>23.75).map(p=>p.box.max.y));
        assert.ok(Number.isFinite(deck));
        const post=dock.find(({box:b})=>b.min.x<=x&&b.max.x>=x&&b.min.z<23.75&&b.max.z>23.75
          &&Math.abs(b.min.y-deck)<1e-5&&b.max.y>deck+.6);
        assert.ok(post&&headers.some(h=>h.box.intersectsBox(post.box)),'Unsupported canopy beside '+[opening,side]);
      }
    }
  }
});

test('Sun reaches the boards through the canopy cutout while the adjacent overhang casts shade',t=>{
  const {yard,water,frame}=harbor(t);
  const shader=yard.material.fragmentShader;
  const light=shader.match(/const vec2 shadowDirection = vec2\(([^)]+)\)/)[1].split(',').map(Number);
  const functions=['nearestBay','towpath','railInset','caster','deckLight'].map(name=>functionSource(shader,name));
  for(const detail of [0,.4,1]) {
    frame(4,1,detail);
    const quayPose=water.quayPose.value.toArray();
    const deck=program(functions,{quayPose,shadowDirection:light,insideRow:[-33,6,21.2,27.1],outsideRow:[-12,4,45.6,54.08]});
    const dock=landing(yard);
    const wing=dock.find(({box:b})=>b.min.x< -32&&b.min.z>23&&b.max.z<24.2&&b.max.x-b.min.x>2&&b.max.y>8.13*quayPose[0]);
    const center=wing.box.getCenter(new Vector3());
    function shade(x) {
      const height=8.13*quayPose[0], drop=center.y-height;
      const p=new Vector3(x+drop*light[0],height,center.z+drop*light[1]);
      assert.ok(dock.some(({kind,box})=>kind===70&&box.clone().expandByScalar(1e-5).containsPoint(p)),p.toArray().join());
      return deck.call('deckLight',[p.toArray(),.01])[0];
    }
    assert.ok(shade(-32.27)<.55);
    const lit=shade(-28.02);
    assert.ok(lit>.95,'Solid shadow under an open well: '+lit);
  }
});

test('Water follows the actual mooring light and meets the lowered fender face',t=>{
  const {yard,root,water,frame}=harbor(t);
  const shader=root.getObjectByName('Singapore Strait').material.fragmentShader;
  const insideRow=[-33,6,21.2,27.1],outsideRow=[-12,4,45.6,54.08];
  const functions=['frameGap','pile','nearestBay','railInset','towpath','trestle','bayGap','landingGap','bayLights'].map(name=>functionSource(shader,name));
  for(const detail of [0,.4,1]) {
    frame(4,1,detail);
    const quayPose=water.quayPose.value.toArray();
    const sea=program(functions,{quayPose,insideRow,outsideRow,mooring:[-16.5,27.96]});
    const dock=landing(yard);
    const lamp=dock.find(({box:b})=>b.min.x< -32&&b.min.z>25&&Math.abs(b.max.x-b.min.x-.31)<1e-5);
    const {x,y,z}=lamp.box.getCenter(new Vector3());
    const ray=[.16,.37];
    assert.ok(sea.call('bayLights',[[x-ray[0]*y,z-ray[1]*y],ray,insideRow])>.9999);
    const pad=dock.find(({kind,box:b})=>kind===72&&b.min.x< -32);
    const contact=sea.call('landingGap',[[x,pad.box.max.z-.02]]);
    assert.equal(contact<0,pad.box.min.y<0,'Water distance '+contact+' at fender bottom '+pad.box.min.y);
  }
});

test('The sliding pontoon collars clear the pile heads, braces and fixed fenders during the lift',t=>{
  const {yard,frame}=harbor(t);
  const dock=landing(yard);
  const collars=dock.filter(({box:b})=>b.min.z>25&&b.max.z<28&&Math.abs(b.max.y-b.min.y-.23)<1e-5);
  assert.equal(collars.length,8);
  const fixed=dock.filter(({box:b})=>b.min.y>1&&b.max.z>25&&b.min.z<27.4&&b.max.x< -10&&b.min.x> -23);
  assert.ok(fixed.length>20);
  const matrix=new Matrix4();
  for(const detail of [0,.21,.42,.56,.62,.66,.71,.75,1]) {
    for(const time of [0,2,6.69,7.2,10,13.5]) {
      frame(time,1,detail);
      for(const part of [...collars,...fixed]) {
        yard.getMatrixAt(part.i,matrix);
        part.box.copy(unit).applyMatrix4(matrix.premultiply(yard.matrix));
      }
      for(const ring of collars)for(const part of fixed) {
        assert.ok(!ring.box.intersectsBox(part.box),'Blocked guide at '+[detail,time,ring.i,part.i]);
      }
    }
  }
});

test('Two independent pontoons follow the passing wake, keep their draft and return exactly to still',t=>{
  const {root,yard,tug,water,frame,unforced}=harbor(t);
  const [fixed,floats]=terminalNames.map(name=>root.getObjectByName(name).instanceMatrix);
  const live=yard.instanceMatrix, initial=live.array.slice(), resting=fixed.version;
  const floating=landing(yard).filter(({box:b})=>b.min.y<0&&b.max.y>0&&b.max.x-b.min.x>4);
  assert.equal(floating.length,2,'Immersed pontoons beside tug');
  const guides=landing(yard).filter(({box:b,kind})=>kind===71&&b.min.y<0&&b.max.y>5&&b.max.z>26&&b.max.z<27);
  assert.equal(guides.length,12);
  const matrix=new Matrix4();
  const profile=water.quayPose.value.clone();
  let crest=-Infinity,trough=Infinity,peak=0,swing=0,away=0,changedBytes=0;
  for(let sample=0;sample<=360;sample++) {
    const clock=hornPeriod*sample/360;
    frame(clock);
    const calm=unforced();
    frame(clock);
    const livePose=water.quayPose.value;
    for(const [index,part] of floating.entries()) {
      yard.getMatrixAt(part.i,matrix);
      const bounds=unit.clone().applyMatrix4(matrix.premultiply(yard.matrix));
      const dy=bounds.max.y-part.box.max.y;
      const axis=index?'z':'y';
      assert.ok(Math.abs(dy-livePose[axis]+profile[axis])<1e-6);
      assert.ok(bounds.min.y<-.08 && bounds.max.y>.13);
      assert.ok(guides.some(({box:b})=>distance(b,bounds)<.8));
      const deflection=Math.abs(livePose[axis]-calm[axis]);
      if(tug.position.z>39.8)away=Math.max(away,deflection);
      if(deflection>swing) {swing=deflection;peak=clock;}
      crest=Math.max(crest,bounds.max.y);
      trough=Math.min(trough,bounds.max.y);
    }
    if(sample>0){
      assert.equal(fixed.version,resting);
      assert.equal(floats.updateRanges.length,1);
      const [{start,count}]=floats.updateRanges;
      assert.equal(start+count,floats.array.length);
      assert.ok(count<live.array.length*.02);
      changedBytes=Math.max(changedBytes,count*live.array.BYTES_PER_ELEMENT);
    }
  }
  t.diagnostic(JSON.stringify({crest,trough,swing,peak,away,changedBytes}));
  assert.ok(crest-trough>.2 && swing>.055 && away<swing*.35);
  frame();
  assert.deepEqual(live.array,initial);
  const version=floats.version;
  frame(0,1,0,new Vector3(-84,221,314));
  assert.deepEqual([fixed.version,floats.version],[resting,version]);
  assert.deepEqual(live.array,initial);
});

test('Opposite terminal sides stay exclusive through the depth bend, overhead and reverse views',t=>{
  const {root,phase,yard,water,frame}=harbor(t);
  const packed=yard.geometry.attributes.section;
  const matrix=new Matrix4();
  const compact=[];
  let pairs=0,near=0;
  assert.equal(yard.geometry.drawRange.count,18,'Expected three oriented faces per terminal instance');
  for(let i=0;i<yard.count;i++){
    const code=packed.getX(i);
    if(code<0) {
      assert.equal(-code-1,packed.getX(i-1));
      assert.equal(packed.getY(i),packed.getY(i-1));
      assert.equal(packed.getZ(i),packed.getZ(i-1));
      for(const attribute of [yard.instanceMatrix,yard.instanceColor]){
        const start=attribute.itemSize*i;
        for(let k=0;k<attribute.itemSize;k++)assert.equal(attribute.array[start+k],attribute.array[start-attribute.itemSize+k]);
      }
      pairs++;
    } else if(packed.getZ(i)===-3){
      yard.getMatrixAt(i,matrix);
      for(const j of [1,4,6,9])assert.ok(Math.abs(matrix.elements[j])<1e-6);
      compact.push(i);
    } else if(packed.getZ(i)===-2){
      yard.getMatrixAt(i,matrix);
      const footprint=unit.clone().applyMatrix4(matrix.premultiply(yard.matrix));
      const extent=Math.hypot(Math.max(Math.abs(footprint.min.x),Math.abs(footprint.max.x)),
        Math.max(Math.abs(footprint.min.z),Math.abs(footprint.max.z)));
      assert.ok(extent<129*.365,'A single oblique side crosses into the bend '+extent);
      near++;
    } else assert.equal(packed.getX(i+1),-code-1);
  }
  assert.ok(pairs>0&&compact.length>pairs);
  const corners=Array.from({length:4},()=>new Vector3());
  let axes=0,hinges=0,reversed=0;
  for(const eye of [seat,new Vector3(-90,180,490),new Vector3(97,318,159),new Vector3(0,294,0)]){
    phase.config.seat=eye;
    for(let j=0;j<32;j++){
      root.rotation.y=j*Math.PI/16;
      frame(j*.79,1,0,eye);
      const axis=water.portAxis.value;
      const view=root.worldToLocal(eye.clone());
      const inverse=root.matrixWorld.clone().invert();
      const dz=new Vector3(0,0,1).transformDirection(inverse);
      const front=(a,b)=>(b.z-a.z)*(view.x-a.x)-(b.x-a.x)*(view.z-a.z);
      for(const index of compact) {
        yard.getMatrixAt(index,matrix);
        matrix.premultiply(yard.matrix);
        let warped=0;
        for(let k=0;k<4;k++){
          const point=corners[k].set((k&1)-.5,0,(k>>1)-.5).applyMatrix4(matrix);
          const compression=Math.max(0,axis.x*point.x+axis.y*point.z-axis.z*.365)*axis.w;
          if(compression>0)warped++;
          point.addScaledVector(dz,compression);
        }
        if(warped>0&&warped<4)hinges++;
        const [a,b,c,d]=corners;
        const right=front(b,d),left=front(c,a),near=front(d,c),far=front(a,b);
        assert.ok(Math.min(right,left)<1e-7 && Math.min(near,far)<1e-7);
        if(left>0||far>0)reversed++;
        axes+=2;
      }
    }
  }
  t.diagnostic(JSON.stringify({compact:compact.length,pairs,near,axes,hinges,reversed}));
  assert.ok(hinges>100 && reversed>10000);
});

test('Nine full cargo runs fit the Harbor limits even with both faces of the labels active',t=>{
  const {root,frame,phase,tug}=harbor(t);
  const eye=new Vector3(250,243,0);
  phase.config.seat=eye;
  frame(0,1,0,eye);
  const streams=new Set();
  let draws=0,normal=0,dense=0;
  root.traverse(node=>{
    if(!node.isMesh)return;
    const {geometry}=node;
    const count=Math.min(geometry.index.count,geometry.drawRange.count)/3*(node.count??geometry.instanceCount??1);
    draws++;
    normal+=count;
    dense+=node===tug?geometry.index.count/3:count;
    for(const a of [geometry.index,node.instanceMatrix,node.instanceColor,...Object.values(geometry.attributes)])if(a)streams.add(a.array);
  });
  const bytes=[...streams].reduce((n,b)=>n+b.byteLength,0);
  t.diagnostic(JSON.stringify({draws,normal,dense,bytes}));
  assert.equal(root.getObjectsByProperty('name','Harbor landing').length,1);
  assert.ok(draws-1<36&&normal<70000&&dense<90000);
});

test('Service cabins retain their proportions while the structure lowers',t=>{
  const {yard,frame}=harbor(t);
  const roofs=landing(yard).filter(({box:b})=>Math.abs(b.max.y-b.min.y-.2)<.001&&Math.abs(b.max.x-b.min.x-4.16)<.001);
  assert.equal(roofs.length,3);
  const shelter=landing(yard).filter(({box:b})=>Math.abs(b.max.x-b.min.x-10.88)<.001&&Math.abs(b.max.z-b.min.z-2.04)<.001);
  assert.equal(shelter.length,2);
  const sheltered=roofs.find(r=>shelter.some(s=>distance(r.box,s.box)===0));
  assert.ok(sheltered);
  for(const entry of [0,.1,.2,.3,.4,.5,.6,.7,1]){
    frame(0,entry);
    const current=landing(yard);
    for(const roof of roofs){
      const scaled=current.find(p=>p.i===roof.i);
      if(roof===sheltered){
        const awning=current.find(p=>shelter.some(s=>s.i===p.i)&&distance(p.box,scaled.box)===0);
        assert.ok(awning&&awning.box.min.y>scaled.box.max.y,'Cabin passes through canopy at '+entry);
      }
      const ratio=scaled.box.getSize(new Vector3()).divide(roof.box.getSize(new Vector3()));
      assert.ok(Math.abs(ratio.y-ratio.x)<1e-5&&Math.abs(ratio.y-ratio.z)<1e-5,'Cabin scale '+ratio.toArray());
    }
  }
});

test('Davit lines pay out without pulling loose from the sheaves or striking the deck',t=>{
  const {yard,frame}=harbor(t);
  const dock=landing(yard);
  const blocks=dock.filter(({box:b})=>Math.abs(b.max.x-b.min.x-.48)<.001 && Math.abs(b.max.y-b.min.y-.57)<.001);
  assert.equal(blocks.length,3);
  const matrix=new Matrix4();
  const now=({i})=>{
    yard.getMatrixAt(i,matrix);
    return unit.clone().applyMatrix4(matrix.premultiply(yard.matrix));
  };
  let travel=0;
  for(const [slot,block] of blocks.entries()){
    const lines=dock.filter(({box:b})=>b.intersectsBox(block.box)&&Math.abs(b.max.x-b.min.x-.055)<.001);
    assert.equal(lines.length,2);
    const sheave=dock.find(({box:b})=>lines.every(l=>l.box.intersectsBox(b))&&b.min.y>block.box.max.y);
    assert.ok(sheave);
    const planks=dock.filter(({box:b,kind})=>kind===70&&distance(b,block.box)===0);
    assert.ok(planks.length);
    const deck=Math.max(...planks.map(p=>p.box.max.y));
    const hook=dock.find(({box:b})=>distance(b,block.box)===0&&Math.abs(b.max.x-b.min.x-.45)<1e-5&&Math.abs(b.max.y-b.min.y-.14)<1e-5);
    assert.ok(hook);
    let min=Infinity,max=-Infinity;
    for(let i=0;i<100;i++){
      frame(i*.19);
      const weight=now(block);
      const shadow=yard.material.uniforms.davits.value.getComponent(slot);
      assert.ok(Math.abs((weight.max.y+weight.min.y)*.5-deck-1.74-shadow)<2e-6);
      assert.ok(now(hook).min.y>deck+.45);
      for(const line of lines) {
        const rope=now(line);
        assert.ok(rope.intersectsBox(now(sheave)) && rope.intersectsBox(weight));
      }
      min=Math.min(min,weight.min.y);
      max=Math.max(max,weight.min.y);
    }
    travel=Math.max(travel,max-min);
    assert.ok(max-min>1,'Davit travel '+(max-min));
    assert.ok(min>deck+.53,JSON.stringify({min,deck}));
  }
  t.diagnostic(JSON.stringify({travellingBlocks:blocks.length,travel}));
});

test('A prepared terminal is finite before the caller advances the clock',t=>{
  const chart=exhibit('beams');
  const rig=assembly(chart,chart.items[0].id,'cinematic',true,(_,w,h)=>new Mesh(new PlaneGeometry(w,h)));
  t.after(()=>rig.dispose());
  rig.frame(1);
  rig.prepareView(seat);
  const attr=terminal(rig.root).instanceMatrix;
  assert.ok(attr.array.every(Number.isFinite),'Nonfinite terminal before first tick');
  rig.tick();
  rig.prepareView(seat);
  assert.ok(attr.array.every(Number.isFinite));
});

test('Walkways, fenders and service gear form continuous assemblies down to the water',t=>{
  const {yard,frame}=harbor(t);
  for(const [time,entry,detail] of [[0,1,0],[6.69,1,0],[2,.39,0],[4,1,1]]){
    frame(time,entry,detail);
    const dock=landing(yard);
    const afloat=dock.filter(part=>part.box.min.y<0);
    assert.ok(afloat.length>=46);
    const air=new Set(dock.filter(part=>part.box.min.y>=0));
    for(const part of afloat) {
      const outside=part.box.clone().expandByScalar(.013);
      for(const other of air){
        if(!outside.intersectsBox(other.box))continue;
        afloat.push(other);
        air.delete(other);
      }
    }
    if(air.size) {
      const loose=[...air].slice(0,18).map(({box,kind,i})=>[kind,i,...box.getCenter(new Vector3()).toArray().map(n=>Math.round(n*100)/100)]);
      t.diagnostic(JSON.stringify({time,entry,detail,loose}));
    }
    assert.equal(air.size,0,'Unattached fittings');
  }
});

test('Each floating fender swings on its own pin as the mooring passes through the wake',t=>{
  const {yard,frame}=harbor(t);
  const dock=landing(yard);
  const pins=dock.filter(({box:b})=>b.min.y>.65&&b.max.y<1.3&&b.max.z-b.min.z>.7&&b.min.z>27);
  assert.equal(pins.length,4,'Swinging fender hinges');
  const matrix=new Matrix4();
  for(const pin of pins){
    const pad=dock.find(({box:b})=>b.intersectsBox(pin.box)&&b.max.y-b.min.y>.9&&b.max.z>28.7);
    assert.ok(pad);
    const axis=new Vector3(),pivot=new Vector3();
    let lo=Infinity,hi=-Infinity;
    for(const time of [0,1,2.2,4.13,5.31,6.69,7.24,7.5,8.3,15,20.73]){
      frame(time);
      yard.getMatrixAt(pin.i,matrix);
      axis.setFromMatrixPosition(matrix);
      yard.getMatrixAt(pad.i,matrix);
      pivot.set(0,.5,0).applyMatrix4(matrix);
      assert.ok(Math.hypot(pivot.x-axis.x,pivot.y-axis.y)<1e-5);
      assert.ok(pivot.z>axis.z&&pivot.z-axis.z<.42);
      assert.ok(Math.abs(new Vector3().setFromMatrixColumn(matrix,1).length()-.96)<1e-6);
      lo=Math.min(lo,matrix.elements[4]);
      hi=Math.max(hi,matrix.elements[4]);
    }
    assert.ok(hi-lo>.08);
  }
});

test('The stacked cargo stands on the stepped yard roofs clear of the truck lanes',t=>{
  const {yard,frame,phase}=harbor(t);
  phase.folded=false;
  const levels=new Set();
  for(const eye of [seat,new Vector3(-147,43,-85)]) {
    frame(4.19,1,0,eye);
    const site=parts(yard);
    const bases=site.filter(({kind})=>kind===75);
    const trucks=site.filter(({box:b})=>Math.abs(b.max.x-b.min.x-1.39)<1e-5&&Math.abs(b.max.z-b.min.z-5.46)<1e-5);
    assert.equal(trucks.length,8);
    assert.equal(bases.length,8,'Stepped loading bays');
    let firstCourse=0;
    for(const {box:base} of bases){
      assert.ok(Math.abs(base.min.y-.56)<1e-5);
      levels.add(Math.round(base.max.y*100));
      const roof=site.find(({kind,box:b})=>kind===76&&b.intersectsBox(base)&&b.max.y>base.max.y);
      assert.ok(roof);
      const top=roof.box;
      assert.ok(trucks.every(({box:b})=>distance(top,b)>1.3));
      const loads=site.filter(({kind,box:b})=>kind===surface.cargo&&distance(b,top)===0&&Math.abs(b.min.y-top.max.y)<1e-5);
      assert.ok(loads.length>15);
      firstCourse+=loads.length;
      for(const {box:b} of loads) {
        assert.ok(b.min.x>=top.min.x&&b.max.x<=top.max.x);
        assert.ok(b.min.z>=top.min.z&&b.max.z<=top.max.z);
      }
    }
    assert.equal(levels.size,4);
    t.diagnostic(JSON.stringify({bays:bases.length,firstCourse}));
  }
});
