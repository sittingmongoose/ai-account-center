import test from 'node:test';
import assert from 'node:assert/strict';
import { BoxGeometry, Group, Mesh, Vector3 } from 'three';
import { createProjection } from '../hologram/projection.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { defaults } from '../hologram/eye.js';

const size = {width:626, height:890, bufferWidth:1878, bufferHeight:2670};
const sill = -40, marginMm = 11.093;
const near = (a,b,message) => assert.ok(Math.abs(a-b)<1e-9,`${a} != ${b} ${message ?? ''}`);
const seat = (angle,reference,auto=true) => ({...defaults,mode:'duo',auto,tabletop:true,grid:'lines',angle,reference,
  bendRadius:3.1*360/(Math.PI*(180-angle))});
const eyes = [{x:-90,y:314,z:223},{x:0,y:400,z:450},{x:90,y:260,z:300},{x:40,y:400,z:300}];

function rig(t) {
  const projection=createProjection(), frame=tabletop(), scene=new Group();
  const target=new Mesh(new BoxGeometry(.08,.08,.08));
  t.after(()=>{
    for(const mesh of [frame.mesh,frame.reference,target]){
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  return {projection,frame,scene,target};
}

function uniforms(frame) {
  const {rim,grid,look}=frame.reference.material.uniforms;
  return {rim:rim.value.toArray(),grid:grid.value.toArray(),look:look.value.toArray()};
}

function panePick({projection,frame,target},passes,config,j,px,py,rise) {
  const pass=passes[j], {camera}=pass;
  frame.reference.onBeforeRender(null,null,camera);
  const plate=new Vector3(px,py,0).applyQuaternion(camera.quaternion);
  const ndc=plate.clone().project(camera);
  const u=(.5+px/config.widthMm)*size.width;
  let t=(1+(j===0?ndc.y:-ndc.y))/2;
  if (pass.arc) t+=pass.arc[3]*(1-t)/pass.arc[2];
  const v=(1-(pass.y+pass.height*(j===0?t:1-t))/size.bufferHeight)*size.height;
  const extent=-camera.matrixWorldInverse.elements[14];
  target.position.copy(plate).lerp(camera.position,rise/extent);
  return projection.pick(u,v,[target])?.object===target;
}

test('an unset or unknown glass reference keeps today\'s frame and never adds the reference surface',t=>{
  const {projection,frame,scene}=rig(t);
  const today=tabletop();
  t.after(()=>{
    today.mesh.geometry.dispose();
    today.mesh.material.dispose();
    today.reference.geometry.dispose();
    today.reference.material.dispose();
  });
  for (const reference of [undefined,'grid','toString','constructor','']) for (const kind of ['beams','ring']) {
    for (const [detail,spread] of [[0,0],[.5,0],[0,.5],[1,0]]) {
      const config=seat(132.3,reference), base=seat(132.3);
      const passes=projection.update({...size,config,eye:eyes[1]});
      frame.update(scene,passes,config,size,{kind},detail,spread);
      today.update(new Group(),passes,base,size,{kind},detail,spread);
      assert.equal(frame.reference.parent,null);
      assert.equal(frame.reference.visible,false);
      assert.equal(frame.mesh.visible,detail<1 && spread<1);
      for (const name of ['panel','rim','grid','bounce','beam']) {
        assert.deepEqual(frame.mesh.material.uniforms[name].value.toArray(),today.mesh.material.uniforms[name].value.toArray(),name);
      }
    }
  }
});

test('the frame look keeps today\'s rim in close-ups at a pane-sized inset with a bright etch drawn in millimetres',t=>{
  const {projection,frame,scene}=rig(t);
  const config=seat(132.3,'rim');
  const half=config.widthMm/2;
  let first;
  for (const eye of eyes) for (const kind of ['beams','ring','heat']) for (const width of [626,313]) {
    for (const [detail,spread] of [[0,0],[1,0],[0,1],[.4,.2]]) {
      const view={...size,width};
      const passes=projection.update({...view,config,eye});
      frame.update(scene,passes,config,view,{kind},detail,spread);
      assert.equal(frame.reference.visible,true);
      assert.equal(frame.mesh.visible,false);
      assert.equal(frame.reference.geometry.drawRange.count,frame.mesh.geometry.index.count);
      const values=uniforms(frame);
      first??=values;
      assert.deepEqual(values,first);
      const back=passes[0].farMm, floor=passes[1].farMm;
      near(values.rim[0],half-Math.min(7.2,half*.132));
      near(values.rim[1]+values.rim[2],back-Math.min(6,back*.106));
      near(values.rim[2]-values.rim[1],floor-Math.min(8,floor*.12));
      near(values.grid[0],config.widthMm/26);
      assert.equal(values.grid[1],1);
      assert.ok(values.look[0]>=6 && values.look[3]>=.15);
      assert.equal(values.look[1],1);
      assert.equal(values.look[2],0);
    }
  }
});

test('the dot lattice spans both panes on a pane-sized pitch in every view, one small quad per dot',t=>{
  const {projection,frame,scene}=rig(t);
  const config=seat(132.3,'lattice');
  let geometry;
  for (const eye of eyes) for (const kind of ['beams','ring']) for (const width of [626,313]) {
    for (const [detail,spread] of [[0,0],[1,0],[0,1]]) {
      const view={...size,width};
      const passes=projection.update({...view,config,eye});
      frame.update(scene,passes,config,view,{kind},detail,spread);
      assert.equal(frame.reference.visible,true);
      assert.equal(frame.reference.parent,scene);
      assert.equal(frame.reference.geometry.drawRange.count,Infinity);
      geometry??=frame.reference.geometry;
      assert.equal(frame.reference.geometry,geometry);
      const {rim,look}=uniforms(frame);
      const pitch=config.widthMm/16;
      near(look[2],pitch);
      assert.deepEqual([look[0],look[1],look[3]],[1,1,0]);
      near(rim[0],config.widthMm/2-Math.min(7.2,config.widthMm/2*.132)+22*Math.max(detail,spread));
      const ring=frame.mesh.geometry, rows=Math.ceil(Math.max(passes[0].farMm,passes[1].farMm)/pitch);
      assert.deepEqual([...geometry.index.array.slice(0,ring.index.count)],[...ring.index.array]);
      const position=geometry.attributes.position.array, arc=geometry.attributes.arc.array;
      const first=ring.attributes.position.count, quads=(geometry.attributes.position.count-first)/4;
      assert.equal(quads,16*2*rows);
      const centres=new Set();
      for (let q=0;q<quads;q++) {
        const v=first+4*q;
        for (let k=0;k<4;k++) {
          assert.deepEqual([...position.slice(3*(v+k),3*(v+k)+3)],[k&1?1:-1,k&2?1:-1,-1]);
          assert.deepEqual([...arc.slice(2*(v+k),2*(v+k)+2)],[...arc.slice(2*v,2*v+2)]);
        }
        const [cx,cy]=arc.slice(2*v,2*v+2);
        assert.equal(cx%1,cx>0?.5:-.5);
        assert.equal(Math.abs(cy%1),.5);
        centres.add(cx+','+cy);
      }
      assert.equal(centres.size,quads);
      assert.ok(rows*pitch>=Math.max(passes[0].farMm,passes[1].farMm));
    }
  }
});

test('the dark margin is a tenth of the width on all four sides; a wide view, a close-up and a spread ask the same of whatever enters it',t=>{
  const context=rig(t), {projection,frame,scene}=context;
  for (const angle of [111.13,132.3]) for (const eye of eyes) for (const [detail,spread] of [[0,0],[.5,0],[1,0],[0,1]]) {
    const config=seat(angle,'margin');
    const passes=projection.update({...size,config,eye});
    frame.update(scene,passes,config,size,{kind:'beams'},detail,spread);
    assert.equal(frame.reference.visible,true);
    assert.equal(frame.reference.geometry.drawRange.count,frame.mesh.geometry.index.count);
    const {rim,grid,look}=uniforms(frame);
    const half=config.widthMm/2, back=passes[0].farMm, floor=passes[1].farMm;
    const top=back-marginMm, bottom=floor-marginMm;
    near(rim[0],half-marginMm);
    near(rim[1]+rim[2],top);
    near(rim[2]-rim[1],bottom);
    assert.equal(grid[1],0);
    assert.equal(look[1],0);
    for (const [j,py] of [[0,back*.5],[1,-floor*.5],[0,back*.95],[1,-floor*.95],[0,top+.3],[1,-bottom-.3]]) {
      const extent=-passes[j].camera.matrixWorldInverse.elements[14];
      for (const px of [-half*.9,half*.9,0,-rim[0]-.3,rim[0]+.3]) {
        const dx=Math.abs(px)-rim[0]+rim[3],dy=Math.abs(py-rim[1])-rim[2]+rim[3];
        const distance=Math.hypot(Math.max(0,dx),Math.max(0,dy))-rim[3];
        const limit=distance<0?-Infinity:extent*sill/(extent+sill);
        const rises=[-120,-60,-30,-1,1,16,41];
        if(distance>=0) rises.push(limit-1,limit+1);
        for (const rise of rises) {
          assert.equal(panePick(context,passes,config,j,px,py,rise),rise>limit,JSON.stringify({angle,eye,j,px,py,rise,limit}));
        }
      }
    }
  }
});

test('on flat glass every reference stays on the same pixels whatever the head does',t=>{
  const {projection,frame,scene}=rig(t);
  for (const reference of ['rim','lattice','margin',undefined]) for (const [detail,spread] of [[0,0],[1,0]]) {
    const config=seat(132.3,reference,false);
    const surface=reference ? frame.reference : frame.mesh;
    let fixed;
    for (const eye of eyes) {
      const passes=projection.update({...size,config,eye});
      frame.update(scene,passes,config,size,{kind:'skyline'},detail,spread);
      if (!surface.visible) continue;
      const placed=passes.map(({camera,y,height})=>{
        surface.onBeforeRender(null,scene,camera);
        return [y,height,...surface.material.uniforms.panel.value.toArray(),...surface.material.uniforms.rim.value.toArray()];
      });
      fixed??=placed;
      assert.deepEqual(placed,fixed,JSON.stringify({reference,eye}));
    }
    assert.equal(!!fixed,reference!==undefined || detail<1);
  }
});
