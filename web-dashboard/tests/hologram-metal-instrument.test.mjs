import test from 'node:test';
import assert from 'node:assert/strict';
import { BoxGeometry, Group, Mesh, Vector3 } from 'three';
import { createProjection } from '../hologram/projection.js';
import { constants } from '../../ios-app/Renderer/constants.js';
import { calibrationModel } from '../../ios-app/Renderer/instrument.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { defaults } from '../hologram/eye.js';

const size = {width:626, height:890, bufferWidth:1878, bufferHeight:2670};
const near = (a,b) => assert.ok(Math.abs(a-b)<1e-8,`${a} != ${b}`);

function sight(model,config,eye,rise=1,reference) {
  const images = [];
  const output = {
    begin(dims,passes,opaque) {
      assert.equal(dims,size);
      assert.equal(passes.length,2);
      assert.ok(opaque);
    },
    draw(scene,{camera}) {
      const [panel,vault,body] = scene.children;
      const p = (mesh,x,y,z) => new Vector3(x,y,z).applyMatrix4(mesh.matrixWorld).project(camera);
      const upper = images.length === 0;
      assert.equal(vault.visible,upper);
      assert.equal(panel.material.uniforms.opening.value.x>0,upper);
      assert.equal(panel.material.uniforms.grid.value.y,{off:0,lines:1,dots:2}[config.grid]);
      assert.ok(body.visible && panel.visible);
      const contact=new Vector3(0,0,32).applyMatrix4(body.matrixWorld);
      near(panel.material.uniforms.bodyScale.value * 32,contact.z);
      near(contact.y,0);
      const position = eye ?? {x:config.eyeX,y:config.eyeY,z:config.eyeZ};
      for (const axis of ['x','y','z']) near(camera.position[axis],position[axis]);
      const {mast,lift}=body.material.uniforms, arm=mast.value;
      const grade=vault.material.uniforms.grade.value;
      const top=8.6+arm.x*arm.w+lift.value.x;
      images.push({foot:p(body,0,0,32),globe:p(body,0,top,32+arm.y*arm.w),
        grade,window:p(vault,0,0,0),rim:p(vault,39,0,0),sun:p(vault,0,1-.81*138*grade,-136+.19*138),
        height:top*body.scale.y,opening:lift.value.y*body.scale.x});
    },
    present(){assert.equal(images.length,2);},
    result(moving){assert.equal(moving,rise<1);return images;},
  };
  return model.render(output,size,config,eye,rise,reference);
}

test('physical references hold their position while the foreground and the recessed sky exhibit opposite parallax',t=>{
  const model = calibrationModel();
  t.after(()=>model.dispose());
  for (const angle of [90,105,115.91,126,150]) for (const hinge of [.4,.5,.6]) {
    for (const [widthMm,heightMm,stripMm,grid] of [[110.93,157.72,0,'lines'],[80,95,6,'dots'],[190,220,3,'off']]) {
      const config = {...defaults,mode:'duo',hinge,angle,widthMm,heightMm,stripMm,grid};
      const [left,mid,right] = [-70,0,70].map(x=>sight(model,config,{x,y:260,z:350}));
      for (const axis of ['x','y']) {
        near(left[1].foot[axis],right[1].foot[axis]);
        near(left[0].rim[axis],right[0].rim[axis]);
      }
      assert.ok(right[0].sun.x>mid[0].sun.x && mid[0].sun.x>left[0].sun.x);
      for (const i of [0,1]) {
        assert.ok(left[i].globe.x>mid[i].globe.x && mid[i].globe.x>right[i].globe.x);
        assert.ok(left[i].globe.z > -1 && left[i].globe.z < 1);
      }
      assert.deepEqual(sight(model,{...config,eyeX:70}),right);
    }
  }
});

test('above the fold the stand grows through a fixed lower opening and each planetary ring stays on its planet', t=>{
  const model=calibrationModel();
  t.after(()=>model.dispose());
  for(const [angle,y,z] of [[125.28,410,280],[115.91,485,245],[110,350,300],[124.93,314,223],[124.93,286,211],[124.93,345,154]]) {
    const config={...defaults,mode:'duo',angle,grid:'lines'};
    const [left,mid,right]=[-65,0,65].map(x=>sight(model,config,{x,y,z}));
    for(const image of [left,mid,right]) {
      near(image[1].foot.x,mid[1].foot.x);
      near(image[1].foot.y,mid[1].foot.y);
      near(image[1].opening,20.94);
      assert.ok(image[1].opening<=21);
      assert.ok(image[1].height>43 && image[1].height<44);
    }
    const start=sight(model,config,{x:0,y,z},0)[1];
    const rising=sight(model,config,{x:0,y,z},.46)[1];
    assert.ok(start.height<0 && rising.height>0 && rising.height<mid[1].height);
    assert.ok(start.opening===0 && rising.opening>mid[1].opening);
    for(const phase of [start,rising]) {
      near(phase.foot.x,mid[1].foot.x);
      near(phase.foot.y,mid[1].foot.y);
    }
    assert.ok(left[1].globe.x>mid[1].globe.x && right[0].sun.x>mid[0].sun.x);
  }
  const {position,station,finish}=model.scene.children[1].geometry.attributes;
  let rings=0;
  for(let i=0;i<station.count;i++) {
    if(position.getZ(i) < -59 || position.getZ(i) > -29 || finish.getX(i)!==2 ||
       Math.abs(position.getX(i)-24)>13 || Math.abs(position.getY(i)-7)>13) continue;
    near(station.getX(i),-44);
    rings++;
  }
  assert.ok(rings>1500);
});

test('the back of the tunnel lines up at the measured seat and stays in place while leaning',t=>{
  const model=calibrationModel();
  t.after(()=>model.dispose());
  for(const [angle,y,z] of [[125.28,410,280],[115.91,485,245],[124.93,314,223],[124.93,286,211],[124.93,324,158]]) {
    const config={...defaults,angle,mode:'duo',grid:'dots'};
    const seat={x:0,y,z};
    const [overview]=sight(model,config,seat,1,seat);
    assert.ok(Math.abs(overview.window.y-overview.sun.y)<.05);
    for(const dx of [-85,0,85]) for(const dy of [-30,25]) {
      const [upper,lower]=sight(model,config,{x:dx,y:y+dy,z:z+25},1,seat);
      near(overview.grade,upper.grade);
      near(overview.window.y,upper.window.y);
      near(overview.rim.x,upper.rim.x);
      near(lower.opening,20.94);
    }
  }
});

test('curved glass keeps the brass window, foot and landscape frame registered to the same millimetres on both panels',t=>{
  const model=calibrationModel();
  const frame=tabletop();
  t.after(()=>{
    model.dispose();
    frame.mesh.geometry.dispose();
    frame.mesh.material.dispose();
  });
  const [floor,vault,foot]=model.scene.children;
  for (const angle of [111.13,121.71]) for(const [y,z] of [[223,201],[314,223],[420,280]]) {
    const bendRadius=3.1*360/(Math.PI*(180-angle));
    const config={...defaults,angle,bendRadius,mode:'duo',auto:true,tabletop:true,grid:'lines'};
    for(const x of [-115,-65,0,65,115]) {
      let upper;
      const output={
        begin(dims,passes){
          upper=passes[0];
          frame.update(model.scene,passes,config,dims,{kind:'stack'},0,0);
        },
        draw(scene,pass){
          const {camera}=pass;
          const mm=floor.material.uniforms.span.value;
          const panel=pass===upper ? vault : foot;
          frame.mesh.onBeforeRender(null,scene,camera);
          const rim=frame.mesh.material.uniforms.panel.value;
          assert.ok(mm.x>config.widthMm/2);
          for (const side of [-1,1]) {
            const local=pass===upper ? new Vector3(side*44,0,0) : new Vector3(side*18,0,32);
            const world=local.applyMatrix4(panel.matrixWorld);
            const horizontal=world.x;
            const height=pass===upper ? 32.5 : -32;
            const projected=world.project(camera);
            for(const span of [mm,rim]) {
              near(projected.x*span.x,horizontal);
              near(span.y+(projected.y+1)*(span.z-span.y)/2,height);
            }
          }
        },
        present(){},
        result(){return true;},
      };
      assert.equal(model.render(output,size,config,{x,y,z}),true);
    }
  }
});

test('the panel and bezel follow the virtual camera through all eight temporal samples',t=>{
  const model=calibrationModel(), frame=tabletop(), uniforms=constants();
  const [surface]=model.scene.children;
  t.after(()=>{
    model.dispose();
    frame.mesh.geometry.dispose();
    frame.mesh.material.dispose();
  });
  const render={
    begin(){}, present(){}, result(){return true;},
    draw(scene,{camera,width,height}){
      const data=new Float32Array(20);
      const draw={layout:{uniforms:[
        {name:'projectionMatrix',type:'mat4',count:1,offset:0},
        {name:'aacProjectionOffset',type:'vec2',count:1,offset:64},
      ]}};
      for(const [dx,dy] of [[0,0],[0,-1/6],[-.25,1/6],[.25,-7/18],[-.375,-1/18],[.125,5/18],[-.125,-5/18],[.375,1/18],[-.4375,7/18]]){
        uniforms.prepare(camera,size.bufferHeight,width,height,dx,dy);
        for(const mesh of [frame.mesh,surface]){
          uniforms.write(data,new Int32Array(data.buffer),0,mesh,draw);
          for(const [index,extent,travel] of [[0,width,dx],[1,height,-dy]]){
            const delta=(camera.projectionMatrix.elements[8+index]-data[8+index])*extent/2;
            assert.ok(Math.abs(delta-travel)<.0005);
            assert.ok(Math.abs(data[16+index]*extent/2-delta)<.0005);
          }
        }
      }
    },
  };
  for(const angle of [111.13,121.71]) for(const x of [-90,0,90]){
    const config={...defaults,angle,bendRadius:3.1*360/(Math.PI*(180-angle)),mode:'duo',auto:true};
    assert.ok(model.render(render,size,config,{x,y:314,z:223}));
  }
});

test('the tunnel mouth cannot depth-fight the fixed rim during a lean',t=>{
  const model=calibrationModel();
  t.after(()=>model.dispose());
  const {position,station,finish}=model.scene.children[1].geometry.attributes;
  let walls=0, edges=0;
  for(let i=0;i<position.count;i++) {
    if(finish.getX(i)<7.5) continue;
    const z=position.getZ(i)-.19*station.getX(i);
    assert.ok(z<-.035,'trim on the plane of the window at '+i);
    if(finish.getX(i)===8) {
      assert.ok(z<-.30,'full wall cap touches the faceplate at '+i);
      walls++;
    }
    if(z>-1) edges++;
  }
  assert.ok(walls>=8*24 && edges>900);
});

test('the two orbiting counterweights clear the brass cradle throughout the seated raise',t=>{
  const model=calibrationModel();
  t.after(()=>model.dispose());
  const [floor,,body]=model.scene.children;
  const {position,finish,station}=body.geometry.attributes;
  const moons=new Map(), cradle=[];
  const point=new Vector3();
  for(let i=0;i<position.count;i++){
    const part=station.getX(i), paint=finish.getX(i);
    point.fromBufferAttribute(position,i);
    point.z-=32;
    if(part===6){
      assert.ok(Math.hypot(point.x,point.z)<29.28);
      if(paint<3.08) continue;
      const moon=moons.get(paint)??{left:Infinity,right:-Infinity,top:-Infinity,bottom:Infinity};
      moon.left=Math.min(moon.left,point.x);
      moon.right=Math.max(moon.right,point.x);
      moon.top=Math.max(moon.top,point.y);
      moon.bottom=Math.min(moon.bottom,point.y);
      moons.set(paint,moon);
    }
    if(part===1 && i%3===0) cradle.push(point.clone());
  }
  assert.equal(moons.size,2);
  assert.ok(cradle.length>500);
  const uniforms=body.material.uniforms;
  assert.equal(floor.material.uniforms.orbits,uniforms.orbits);
  assert.equal(floor.material.uniforms.orbit,uniforms.orbit);
  const config={...defaults,mode:'duo',auto:true,angle:134.06};
  const output={begin(){},draw(){},present(){},result(){}};
  let clearance=Infinity;
  for(let i=0;i<=528;i+=2) {
    const winding=i/528;
    model.render(output,size,config,{x:0,y:314,z:223},Math.min(1,i/222),null,winding);
    const {x:c,y:s,z:lift}=uniforms.mast.value;
    const yaw=.08+.68*lift;
    const u=Math.cos(yaw),v=Math.sin(yaw);
    const {x:cos,y:sin}=uniforms.orbit.value;
    for (const plane of uniforms.orbits.value) near(plane.length(),1);
    const tilt=Math.atan2(s,c),pitch=Math.atan2(uniforms.rings.value.y,uniforms.rings.value.x);
    const axis=uniforms.orbits.value[0];
    near(axis.x,v*Math.cos(pitch));
    near(axis.y,-Math.sin(pitch)*Math.cos(tilt)-Math.cos(pitch)*u*Math.sin(tilt));
    for (const moon of moons.values()) {
      const x=(moon.left+moon.right)*.5, y=(moon.top+moon.bottom)*.5;
      for(const p of cradle){
        const a=u*p.x+v*p.z, b=p.y-8.6+lift*11.5, d=-v*p.x+u*p.z;
        const gap=Math.hypot(a-x*cos,8.6+c*b-s*d-y,s*b+c*d+x*sin);
        clearance=Math.min(clearance,gap-(moon.top-y)-.56);
      }
    }
  }
  assert.ok(clearance>.55,'minimum satellite clearance '+clearance);
});

test('the native depth check is folded-only and frees all calibration geometry and materials',()=>{
  const model = calibrationModel();
  assert.equal(model.render({},size,defaults),null);
  const resources=model.scene.children.flatMap(mesh=>[mesh.material,mesh.geometry]);
  const calls=resources.map(()=>0);
  resources.forEach((resource,i)=>resource.addEventListener('dispose',()=>calls[i]++));
  model.dispose();
  assert.deepEqual(calls,[1,1,1,1,1,1]);
});

test('the solid border occludes taps on both curved panes except readings drawn above it',t=>{
  const projection=createProjection(), frame=tabletop(), scene=new Group();
  const target=new Mesh(new BoxGeometry(2,2,2));
  t.after(()=>{
    for(const mesh of [frame.mesh,target]){
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const rig={kind:'heat'}, anchor=new Vector3(0,20,30);
  const hit=(u,v,plane=anchor)=>{
    const x=u*size.width,y=v*size.height;
    target.position.copy(projection.cursor(x,y,plane));
    return projection.pick(x,y,[target])?.object ?? null;
  };
  for (const angle of [111.13,134.06]) for(const x of [-90,0,90]) for(const stripMm of [0,6]){
    const config={...defaults,angle,stripMm,mode:'duo',auto:true,tabletop:true,
      bendRadius:3.1*360/(Math.PI*(180-angle))};
    const passes=projection.update({...size,config,eye:{x,y:314,z:223}});
    for(const [detail,spread] of [[0,0],[1,0],[0,1],[0,0]]){
      frame.update(scene,passes,config,size,rig,detail,spread);
      for(const v of [.23,.499,.501,.79]){
        if(stripMm && Math.abs(v-.5)<.02) continue;
        for(const u of [.015,.985]){
          assert.equal(hit(u,v)===target,!!(detail||spread));
          target.userData.overlay=true;
          assert.equal(hit(u,v),target);
          target.userData.overlay=false;
          assert.equal(hit(.1+.8*u,v),target);
        }
      }
      for(const v of [.018,.978]) assert.equal(hit(.5,v)===target,!!(detail||spread));
      const behind=new Vector3(0,0,-80).applyQuaternion(passes[0].camera.quaternion);
      assert.equal(hit(.07,.046,behind)===target,!!(detail||spread));
      assert.equal(hit(.097,.07),target);
    }
  }
});

test('the rounded brass edge blocks low targets and releases a raised silhouette at the same pixel',t=>{
  const projection=createProjection(), frame=tabletop(), scene=new Group();
  const target=new Mesh(new BoxGeometry(.08,.08,.08));
  t.after(()=>{
    for(const mesh of [frame.mesh,target]){
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const config={...defaults,mode:'duo',tabletop:true,auto:true};
  for (const angle of [111.13,134.06]) for(const x of [-90,0,90]) for(const stripMm of [0,6]){
    config.angle=angle;
    config.stripMm=stripMm;
    config.bendRadius=3.1*360/(Math.PI*(180-angle));
    const eye=new Vector3(x,314,223);
    const passes=projection.update({...size,config,eye});
    frame.update(scene,passes,config,size,{kind:'ring'},0,0);
    const rim=frame.mesh.material.uniforms.rim.value;
    for (const [j,pass] of passes.entries()) {
      const {camera}=pass;
      frame.mesh.onBeforeRender(null,scene,camera);
      const {x:width,y:low,z:high}=frame.mesh.material.uniforms.panel.value;
      const extent=-camera.matrixWorldInverse.elements[14];
      for (const side of [-1,1]) for (const angle of [0,Math.PI*.25,Math.PI*.5]) {
        const reach=rim.w+.34;
        const px=side*(rim.x-rim.w+Math.cos(angle)*reach);
        const py=rim.y+(j===0?1:-1)*(rim.z-rim.w+Math.sin(angle)*reach);
        const plate=new Vector3(px,py,0).applyQuaternion(camera.quaternion);
        const ndc=plate.clone().project(camera);
        near(ndc.x,px/width);
        near(ndc.y,2*(py-low)/(high-low)-1);
        const u=(.5+px/config.widthMm)*size.width;
        let t=(1+(j===0?ndc.y:-ndc.y))/2;
        if (pass.arc) t+=pass.arc[3]*(1-t)/pass.arc[2];
        const v=(1-(pass.y+pass.height*(j===0?t:1-t))/size.bufferHeight)*size.height;
        for (const rise of [-1,1,3,16]) {
          target.position.copy(plate).lerp(eye,rise/extent);
          assert.equal(projection.pick(u,v,[target])?.object===target,rise>2.4,JSON.stringify({u,v,x,j,side,angle,stripMm,rise,arc:pass.arc}));
        }
      }
    }
  }
});
