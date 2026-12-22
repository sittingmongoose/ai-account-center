import test from 'node:test';
import assert from 'node:assert/strict';
import { DoubleSide, Group, Mesh, MeshBasicMaterial, PlaneGeometry, Vector2, Vector3 } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { createProjection, defaults, tilts } from '../hologram/projection.js';
import { pickHistory } from '../../ios-app/Renderer/picking.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';

const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
const config={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,
  angle:125,bendRadius:3.1*360/(55*Math.PI),grid:'dots'};
const eyes=[{x:-18,y:400,z:382},{x:6.5,y:246,z:195}];
const sill=-40;
const held=(a,b)=>Math.abs(a-b)<1e-9;

function separate(a,b) {
  const axis=new Vector2();
  return [a,b].some(polygon=>polygon.some((point,i)=>{
    axis.subVectors(polygon[(i+1)%polygon.length],point);
    axis.set(-axis.y,axis.x);
    const left=a.map(p=>axis.dot(p)),right=b.map(p=>axis.dot(p));
    return Math.max(...left)<Math.min(...right) || Math.max(...right)<Math.min(...left);
  }));
}

test('all five Prairie plates fit the clear opening through the folded inspection',t=>{
  const chart=exhibit('columns');
  const {scene,stage,display}=foldedWorld(t,chart);
  const signs=scene.getObjectsByProperty('name','Enamel nameplate');
  assert.equal(signs.length,chart.items.length);
  const point=new Vector3();
  const plates=signs.map(sign=>Array.from({length:sign.geometry.attributes.position.count},()=>new Vector2()));
  for (const seat of eyes) for (const stripMm of [0,6]) for (const angle of [0,.7,-.7]) for(const travel of [0,45]) {
    const view={...config,seat,stripMm,reference:'margin'};
    const step=60,hold=Math.ceil(1360/step);
    for (let frame=0;frame<=hold+Math.ceil(940/step);frame++) {
      const inspect=frame>0 && frame<=hold;
      const eye={...seat,x:seat.x+travel*Math.sin(frame*.22)};
      assert.ok(stage.frame(view,eye,1,12+frame*step/1000,true,frame?step:500,{angle,inspect}));
      scene.updateMatrixWorld(true);
      for (const [index,sign] of signs.entries()) {
        const positions=sign.geometry.attributes.position;
        for(let i=0;i<positions.count;i++){
          sign.localToWorld(point.fromBufferAttribute(positions,i));
          const [x,y]=display(point);
          plates[index][i].set(x,y);
          const lip=.1*view.widthMm/view.heightMm;
          assert.ok(x>.1 && x<.9 && y>lip && y<1-lip,JSON.stringify({eye,stripMm,angle,frame,index,x,y}));
        }
        for(let i=0;i<index;i++) assert.ok(separate(plates[index],plates[i]),JSON.stringify({eye,stripMm,angle,frame,index,i}));
        if(!stage.inspected) assert.equal(stage.point(...display(sign.getWorldPosition(point)))?.item,chart.items[index]);
      }
    }
  }
});

function rise(pass,depth) {
  const extent=-pass.camera.matrixWorldInverse.elements[14];
  return extent*extent/depth-extent;
}

function edgeDepth(pass,d,side,y=0) {
  return pass.frameDepth(pass,side*(pass.rim.x+d)/pass.halfWidthMm,y);
}

test('presented taps keep the crease and depth profile of their own glass after a preset switch',t=>{
  const history=pickHistory(),projection=createProjection(),glass=tabletop(),scene=new Group();
  const model={root:new Group(),expanded:new Group(),targets:new Map()};
  t.after(()=>{
    history.reset();
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  let id=0;
  for(const eye of eyes) {
    const snapshots=[];
    for(const reference of ['margin','rim','lattice',undefined,'margin']) {
      const view={...config,reference};
      const passes=projection.update({...size,config:view,eye});
      glass.update(scene,passes,view,size,{kind:'ring'},0,0);
      const depths=({passes})=>passes.flatMap(pass=>[-1,1].map(side=>{
        const extent=-pass.camera.matrixWorldInverse.elements[14];
        const crease=edgeDepth(pass,-.7,side,pass.y?-1:1);
        const lip=edgeDepth(pass,.3,side);
        const outer=edgeDepth(pass,4,side);
        return {extent,crease,lip,outer};
      }));
      const shown=depths({passes});
      for(const {extent,lip} of shown) assert.ok(reference==='margin' ? held(extent*extent/lip-extent,sill) : extent-3<lip && lip<extent-2);
      history.remember(++id,model,passes,size.bufferHeight);
      snapshots.push({id,shown});
      for(const snapshot of snapshots) {
        const remembered=history.point((x,y,frame)=>depths(frame),0,0,snapshot.id);
        assert.deepEqual(remembered,snapshot.shown);
      }
    }
    const [margin,rim,lattice,standard,returned]=snapshots.map(s=>s.shown);
    assert.deepEqual(margin,returned);
    assert.deepEqual(rim,lattice);
    assert.deepEqual(rim,standard);
    for(const [i,depth] of margin.entries()) {
      assert.equal(depth.crease,Infinity);
      assert.ok(Number.isFinite(rim[i].crease));
      assert.ok(depth.lip>rim[i].lip);
      assert.equal(depth.outer,depth.lip);
      assert.ok(rim[i].outer<rim[i].lip);
    }
  }
});

test('the dark margin keeps one opening and one depth line through every step of a close-up and of a spread',t=>{
  const glass=tabletop(),scene=new Group(),projection=createProjection();
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  let opening;
  for(const eye of eyes) for(const spreading of [false,true]) for(let step=0;step<=60;step++) {
    const [detail,spread]=spreading?[0,step/60]:[step/60,0];
    const view={...config,reference:'margin'};
    const passes=projection.update({...size,config:view,eye});
    glass.update(scene,passes,view,size,{kind:'beams'},detail,spread);
    assert.ok(glass.reference.visible && !glass.mesh.visible);
    for(const pass of passes) {
      opening??=pass.rim.clone();
      assert.deepEqual(pass.rim,opening);
      for(const side of [-1,1]) {
        assert.equal(edgeDepth(pass,-.01,side),Infinity);
        for(const d of [.01,.65,2,2.7,4,7.6,9]) assert.ok(held(rise(pass,edgeDepth(pass,d,side)),sill),JSON.stringify({step,side,d}));
      }
    }
  }
});

test('the border stays where it is on the glass, as deep in the set as before, while the world grows behind it',t=>{
  const glass=tabletop(),scene=new Group(),projection=createProjection(),view={...config,reference:'margin'};
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const dressed=eye=>{
    const passes=projection.update({...size,config:view,eye});
    glass.update(scene,passes,view,size,{kind:'beams'},0,0);
    return passes.map(pass=>({pass,rim:pass.rim.clone(),mitre:[...pass.mitre],
      sills:[-1,1].flatMap(side=>[.01,2,9].map(d=>rise(pass,edgeDepth(pass,d,side))))}));
  };
  for(const eye of eyes) {
    const rest=dressed(eye);
    for(const growth of [.9,1.12]) dressed({...eye,growth}).forEach(({rim,mitre,sills},pane)=>{
      const still=rest[pane];
      assert.deepEqual(rim,still.rim);
      assert.ok(sills.every(depth=>held(depth,sill)),sills.join());
      mitre.forEach((value,i)=>{
        const seated=i%4===3 ? still.mitre[i]/growth : still.mitre[i];
        assert.ok(Math.abs(value-seated)<1e-4*Math.max(1,Math.abs(seated)),JSON.stringify({pane,growth,i,value,seated}));
      });
    });
  }
});

test('the entire bend holds the glass opening against a far sheet and lets a sheet near the glass over it, through exposed and masked hinge rows',t=>{
  const projection=createProjection(),glass=tabletop(),scene=new Group();
  const target=new Mesh(new PlaneGeometry(1200,1200),new MeshBasicMaterial({side:DoubleSide}));
  t.after(()=>{
    for(const mesh of [target,glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const {width,height,bufferWidth,bufferHeight}=size;
  let rays=0;
  for(const angle of [105,125,140]) for(const stripMm of [0,2,6]) for(const x of [-115,115]) {
    for(const eye of [{x,y:150,z:680},{x,y:680,z:120}]) {
      const view={...config,angle,stripMm,bendRadius:3.1*360/((180-angle)*Math.PI),reference:'margin'};
      const passes=projection.update({...size,config:view,eye});
      glass.update(scene,passes,view,size,{kind:'stack'},1,0);
      const normal=new Vector3().addVectors(...passes.map(p=>p.camera.getWorldDirection(new Vector3()))).normalize();
      target.quaternion.setFromUnitVectors(new Vector3(0,0,1),normal);
      const lines=passes.map(({camera})=>sill/(camera.matrixWorldInverse.elements[14]-sill));
      const sheets=[[1.3*Math.max(...lines),false],[.7*Math.min(...lines),true]];
      for(const pass of passes) for(const side of [-1,1]) for(let row=0;row<110;row++) {
        const y=height*(1-(pass.y+(pass.y?row+.5:pass.height-row-.5))/bufferHeight);
        for(const offset of [-.5,.5]) {
          const u=width*(.5+side*(.4+offset/bufferWidth));
          for(const [share,over] of sheets) {
            target.position.copy(eye).multiplyScalar(-share);
            const visible=projection.pick(u,y,[target])?.object===target;
            assert.equal(visible,over||offset<0,JSON.stringify({angle,stripMm,eye,side,row,y,u,over}));
            rays++;
          }
        }
      }
    }
  }
  assert.equal(rays,2*31680);
});

test('a tap on a presented fold uses the border of that picture after movement and a glass change, and a close-up leaves it alone',t=>{
  const history=pickHistory(),projection=createProjection(),glass=tabletop(),scene=new Group();
  const model={root:new Group(),expanded:new Group(),targets:new Map()};
  t.after(()=>{
    history.reset();
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const read=({passes})=>passes.flatMap(pass=>[-1,1].flatMap(side=>[.01,.8,2,4].map(mm=>
    edgeDepth(pass,2,side,(pass.y?1:-1)*(2*mm/(pass.farMm-pass.nearMm)-1)))));
  const saved=[];
  const scale=({passes})=>passes.map(({unitsPerMm})=>unitsPerMm);
  for(const [reference,detail] of [['margin',0],['margin',1],['rim',0],['margin',.5],['margin',0]]) for(const [i,eye] of eyes.entries()) {
    const view={...config,reference}, growth=1+.06*i;
    const passes=projection.update({...size,config:view,eye:{...eye,growth}});
    glass.update(scene,passes,view,size,{kind:'ring'},detail,0);
    const depths=read({passes});
    assert.ok(depths.every(Number.isFinite));
    saved.push(depths);
    history.remember(saved.length,model,passes,size.bufferHeight);
    for(const [index,expected] of saved.entries()) {
      assert.deepEqual(history.point((x,y,frame)=>read(frame),0,0,index+1),expected);
      for(const units of history.point((x,y,frame)=>scale(frame),0,0,index+1)) assert.ok(held(units*(1+.06*(index%2)),1),`${units}`);
    }
  }
  assert.notDeepEqual(saved[0],saved[1]);
  assert.notDeepEqual(saved[0],saved[4]);
  for(const index of [2,6,8]) for(const eye of [0,1]) assert.deepEqual(saved[index+eye],saved[eye]);
});

test('the world can pitch through a close-up without moving the border or its tap depth',t=>{
  const glass=tabletop();
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const seat={x:-72,y:247,z:182};
  for(const kind of ['heat','columns']) {
    const {scene,stage,passes}=foldedWorld(t,exhibit(kind));
    for(const stripMm of [0,2]) {
      const view={...config,seat,stripMm,reference:'margin'};
      let rotation,original,travel=0;
      for(let i=0;i<=36;i++) {
        const inspect=i>0 && i<22;
        assert.ok(stage.frame(view,seat,1,12+i*.06,true,i?60:500,{angle:0,inspect}));
        const panes=passes();
        assert.equal(panes.length,2);
        glass.update(scene,panes,view,size,{kind},Number(inspect),0);
        rotation??=panes[1].camera.rotation.x;
        travel=Math.max(travel,Math.abs(panes[1].camera.rotation.x-rotation));
        const profile=panes.flatMap(pass=>{
          assert.ok(pass.arc);
          const samples=[-1,1].flatMap(side=>[.02,.25,.8,1.8].map(mm=>
            edgeDepth(pass,2,side,(pass.y?1:-1)*(2*mm/(pass.farMm-pass.nearMm)-1))));
          return [...pass.mitre,...samples];
        });
        assert.ok(profile.every(Number.isFinite));
        original??=profile;
        const error=Math.max(...profile.map((v,j)=>Math.abs(v-original[j])));
        assert.ok(error<1e-5,JSON.stringify({kind,stripMm,i,travel,error}));
      }
      assert.ok(travel>.01,JSON.stringify({kind,stripMm,travel}));
    }
  }
});

test('one flat window carries the margin on all four sides at its own glass',t=>{
  const glass=tabletop(),scene=new Group(),projection=createProjection();
  const target=new Mesh(new PlaneGeometry(4000,4000),new MeshBasicMaterial({side:DoubleSide}));
  t.after(()=>{
    for(const mesh of [target,glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const screen={width:1520,height:950,bufferWidth:3040,bufferHeight:1900};
  const points=[-32,32].flatMap(x=>[0,36].flatMap(y=>[7,45].map(z=>new Vector3(x,y,z))));
  const laptop={...defaults,window:true,auto:true,tabletop:true,widthMm:304,heightMm:190,eyeX:0,eyeY:0,eyeZ:550,reference:'margin'};
  const forward=new Vector3();
  for(const kind of ['beams','skyline']) for(const detail of [0,1]) for(const eye of [{x:0,y:0,z:550},{x:-70,y:40,z:430},{x:90,y:-45,z:690}]) {
    const framing={kind,points,top:0,bottom:950,detail,inspection:{pitch:.35,level:12}};
    const passes=projection.update({...screen,config:laptop,eye,framing});
    glass.update(scene,passes,laptop,screen,{kind},detail,0);
    assert.ok(glass.reference.visible && !glass.mesh.visible);
    const [pass]=passes,{camera}=pass;
    const [gate]=glass.overlays;
    gate.onBeforeRender(null,null,camera);
    assert.deepEqual(gate.material.uniforms.panel.value.toArray(),[152,-95,95,pass.crown]);
    const face=pass.unitsPerMm*eye.z;
    const extent=-camera.matrixWorldInverse.elements[14];
    assert.ok(Math.abs(extent*extent/(extent+pass.crown)-face)<1e-9);
    camera.getWorldDirection(forward);
    target.quaternion.copy(camera.quaternion);
    const inset=.065*190;
    for(const [part,shown] of [[1.002,false],[.998,true]]) {
      target.position.copy(camera.position).addScaledVector(forward,face*part);
      for(const [x,y] of [[-152+inset,0],[152-inset,0],[0,-95+inset],[0,95-inset]]) for(const step of [-1,1]) {
        const reach=1+step*.004;
        const u=(.5+x*reach/304)*1520,v=(.5-y*reach/190)*950;
        const seen=projection.pick(u,v,[target])?.object===target;
        assert.equal(seen,shown || step<0,JSON.stringify({kind,detail,eye,part,x,y,step}));
      }
    }
  }
});

test('the border sheet stays beyond the near plane when a small world is leaned into',t=>{
  const glass=tabletop(),scene=new Group(),projection=createProjection();
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const screen={width:1520,height:950,bufferWidth:3040,bufferHeight:1900};
  const laptop={...defaults,window:true,auto:true,tabletop:true,widthMm:304,heightMm:190,eyeX:0,eyeY:0,eyeZ:550,reference:'margin'};
  const seen=new Set();
  for(const breadth of [32,8,2]) for(const eye of [{x:0,y:0,z:550},{x:60,y:-40,z:400},{x:0,y:0,z:300}]) {
    const points=[-breadth,breadth].flatMap(x=>[0,breadth].flatMap(y=>[-breadth,breadth].map(z=>new Vector3(x,y,z))));
    const passes=projection.update({...screen,config:laptop,eye,framing:{kind:'beams',points,top:0,bottom:950,detail:1,inspection:{pitch:.35,level:12,windowFrame:{tilt:tilts.close,corners:points}}}});
    glass.update(scene,passes,laptop,screen,{kind:'beams'},1,0);
    const [{camera}]=passes;
    glass.reference.onBeforeRender(null,null,camera);
    const extent=-camera.matrixWorldInverse.elements[14], sheet=extent*extent/(extent+glass.reference.material.uniforms.panel.value.w);
    assert.ok(sheet>camera.near && sheet<=extent,JSON.stringify({breadth,eye,sheet,near:camera.near,extent}));
    seen.add(sheet/camera.near<1.03);
  }
  assert.ok(seen.has(true) && seen.has(false),'both a held and a free sheet are covered');
});

test('a flat screen without the margin keeps its picture clear',t=>{
  const glass=tabletop(),scene=new Group(),projection=createProjection();
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const screen={width:1520,height:950,bufferWidth:3040,bufferHeight:1900};
  for(const [settings,shown] of [[{window:true,reference:'margin'},true],[{window:true},false],[{window:true,reference:'rim'},false],[{window:false,reference:'margin',eyeY:260,eyeZ:350},false]]) {
    const view={...defaults,auto:true,tabletop:true,widthMm:304,heightMm:190,eyeY:0,eyeZ:550,...settings};
    const passes=projection.update({...screen,config:view});
    assert.equal(passes.length,1);
    glass.update(scene,passes,view,screen,{kind:'stack'},0,0);
    assert.equal(glass.reference.visible,shown);
    assert.equal(glass.mesh.visible,false);
    assert.equal(!!passes[0].frameDepth,shown);
  }
});
