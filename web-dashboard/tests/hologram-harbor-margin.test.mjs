import test from 'node:test';
import assert from 'node:assert/strict';
import { Matrix4, Vector3 } from 'three';
import { tabletop, readingWidthMm } from '../../ios-app/Renderer/tabletop.js';
import { defaults, foldedTravel, measuredSide, seatBounds } from '../hologram/eye.js';
import { surface, transferReach } from '../hologram/worlds/port-light.js';
import { transferMotion } from '../hologram/worlds/port-channel.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const near=(x,y)=>assert.ok(Math.abs(x-y)<.00001,x+' != '+y);

function terminal(t,values) {
  const chart=exhibit('beams');
  chart.items=values.map((value,i)=>({...chart.items[i],value,text:value===null?'Unavailable':'$'+value,
    state:value===null?'unavailable':'measured'}));
  const view=foldedWorld(t,chart);
  const {scene,size,stage,passes,display}=view;
  Object.assign(size,{top:54,bottom:816});
  stage.resize();
  const glass=tabletop();
  t.after(()=>{
    for(const mesh of [glass.mesh,glass.reference]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
  });
  const rows=scene.getObjectsByProperty('name','Mooring berth').map(n=>n.parent);
  assert.equal(rows.length,values.length);
  function frame(config,eye,progress=1,angle=0,inspect=false,delta=500,lift=0) {
    assert.ok(stage.frame(config,eye,progress,12,true,delta,{angle,inspect,lift}));
    glass.update(scene,passes(),config,size,{kind:'beams'},stage.inspected,0);
  }
  function check(config,pick=true) {
    const half=readingWidthMm(config)/2;
    const point=new Vector3();
    for(const [i,row] of rows.entries()) {
      const item=chart.items[i];
      const [mesh,name,price]=row.children;
      assert.equal(name.userData.text,item.label);
      assert.equal(price.userData.text,item.text);
      for(const sign of [name,price]) {
        const {position}=sign.geometry.attributes;
        assert.ok(sign.visible && sign.layers.isEnabled(0) && sign.scale.x>0 && sign.scale.y>0);
        for(const vertex of [0,1,6,7]) {
          sign.localToWorld(point.fromBufferAttribute(position,vertex));
          const [x,y]=display(point);
          const gap=half-Math.abs(x-.5)*config.widthMm;
          assert.ok(gap>0 && y>.05 && y<.95,JSON.stringify({i,text:sign.userData.text,x,y,gap}));
          const pane=passes()[Number(point.clone().project(passes()[0].camera).y< -1)];
          point.project(pane.camera);
          assert.equal(pane.frameDepth(pane,point.x,point.y),Infinity);
        }
        if(pick) {
          const center=display(sign.getWorldPosition(point));
          assert.equal(stage.point(...center)?.item.id,item.id);
          assert.equal(stage.point(...center,undefined,true)?.item.id,item.id);
        }
      }
      if(pick) {
        const x=mesh.material.uniforms.ends.value[i];
        const end=mesh.localToWorld(point.set(x,item.value?2.19:.77,0));
        assert.equal(stage.point(...display(end))?.item.id,item.id);
      }
    }
  }
  return {display,chart,rows,frame,check,stage,scene};
}

function margin(y,z,angle,bend=0) {
  return {...defaults,mode:'duo',auto:true,tabletop:true,reference:'margin',seat:{x:0,y,z},angle,
    bendRadius:bend*360/(Math.PI*(180-angle))};
}

test('Folded port keeps both complete plates, endpoints and taps in the opening without following a lean',t=>{
  const {rows,frame,check}=terminal(t,[100,74,51,34,24,12,6,3,1]);
  for(const config of [margin(247,182,126.02,3.1),margin(260,350,105),margin(400,382,125,3.1)]) {
    for(const angle of [0,.26,-.26,Math.PI/2,Math.PI,1.5*Math.PI]) {
      let fixed;
      for(const x of [-72,0,72,-measuredSide,measuredSide]) {
        const low=Math.max(seatBounds.y[0],config.seat.y-foldedTravel.y);
        const eye={...config.seat,x,y:Math.abs(x)===measuredSide?low:config.seat.y};
        frame(config,eye,1,angle);
        check(config);
        const pose=rows.map(row=>[...row.children.map(node=>node.matrixWorld.toArray()),row.children[0].instanceMatrix.array.slice()]);
        fixed??=pose;
        assert.deepEqual(pose,fixed);
      }
    }
  }
});

test('Selections keep the same ruler, carrier travel, feet and caption proportions on short and full pages',t=>{
  for(const values of [[100],[0,100,null],[100,87,54.1,48,28,11,0,null,.0001]]) {
    const {chart,rows,stage,frame,check,scene}=terminal(t,values);
    const view=margin(247,182,126.02,3.1);
    const sea=scene.getObjectByName('Singapore Strait').material.uniforms;
    const matrix=new Matrix4();
    let previous;
    for(const index of [0,values.length-1,Math.floor(values.length/2),0]) {
      assert.equal(stage.set(chart,chart.items[index].id,'cinematic',true,'selection'),true);
      frame(view,{...view.seat,x:-72});
      check(view);
      const ratio=rows[0].children[0].material.uniforms.berthScale.value;
      assert.ok(ratio>0 && ratio<1);
      const plates=[];
      for(const [i,row] of rows.entries()) {
        const [mesh,name,price]=row.children;
        const {ends,reaches}=mesh.material.uniforms;
        const end=(-15+40*(values[i]??0)/chart.max)*ratio;
        near(ends.value[i],end);
        near(row.position.y,16.9);
        near(row.position.y,sea.hoist.value);
        near(name.position.y,1.78);
        near(price.position.y,1.78);
        near(name.scale.x,name.scale.y);
        near(price.scale.x,price.scale.y);
        if(values.length===9 && i===0) near(price.scale.x,1);
        const {width}=price.geometry.parameters, overhang=width-9.42;
        assert.ok(values[i]==null ? overhang>2 : overhang===0);
        near(price.position.x,end+(1.32+width/2)*price.scale.x);
        assert.ok(name.position.x+name.geometry.parameters.width*name.scale.x/2< -15*ratio);
        assert.ok(price.position.x+width*price.scale.x/2<=reaches.value[i]+overhang+1e-6);
        assert.ok(price.position.x<reaches.value[i]);
        plates.push(name.matrixWorld.toArray(),price.matrixWorld.toArray());
        const {section}=mesh.geometry.attributes;
        let left=Infinity,right=-Infinity,ticks=0;
        const piles=[];
        for(let j=0;j<mesh.count;j++) {
          mesh.getMatrixAt(j,matrix);
          const e=matrix.elements, kind=section.getX(j);
          if(j===1) {
            near(e[12]-e[0]/2,-36);
            near(e[12]+e[0]/2,sea.reaches.value[i]);
          }
          if(Math.abs(e[0]-1.13)<1e-5 && Math.abs(e[10]-2.4)<1e-5) {
            near(row.position.y+e[13]-e[5]/2,-.23);
            piles.push(+e[12].toFixed(2));
          }
          if(kind===surface.cargo && Math.abs(e[5]-1.46)<1e-5) {
            left=Math.min(left,e[12]-e[0]/2);
            right=Math.max(right,e[12]+e[0]/2);
          }
          if(kind===surface.steel+transferMotion) {
            near(section.getY(j),ratio);
            assert.ok(e[12]-e[0]/2-transferReach*ratio> -15*ratio);
            assert.ok(e[12]+e[0]/2+transferReach*ratio<end);
          }
          if(Math.abs(e[13]-.65)<1e-5 && Math.abs(e[14]-1.08)<1e-5) {
            near(e[12],(-15+2*ticks++)*ratio);
            near(e[0],.079*ratio);
          }
        }
        assert.deepEqual(piles,[-34.35,-12.5,12.5,34.35]);
        assert.ok(ticks>0);
        if(values[i]) {
          near(left,-15*ratio);
          near(right,end);
        } else assert.equal(right,-Infinity);
      }
      previous??=plates;
      assert.deepEqual(plates,previous);
    }
  }
});

test('Arrival, inspection and return keep the native layer timing and restore the anchored signs',t=>{
  const {rows,stage,frame,check}=terminal(t,[100,78,30,12,0,null,1,2,4]);
  const config=margin(247,182,126.02,3.1);
  const eye={...config.seat,x:-72};
  for(let i=0;i<=20;i++) {
    frame(config,eye,i/20);
    check(config,i===20);
  }
  const pose=()=>rows.map(row=>[row.children[0].instanceMatrix.array.slice(),...row.children.map(n=>n.matrixWorld.toArray())]);
  const before=pose();
  for(let i=0;i<44;i++) {
    frame(config,eye,1,0,i<24,60);
    const visible=stage.inspected<.08;
    for(const row of rows) for(const sign of row.children.slice(1)) assert.equal(sign.layers.isEnabled(0),visible);
    if(visible) check(config,!stage.inspected);
    if(i===23) {
      assert.equal(stage.inspected,1);
      near(rows[0].children[0].material.uniforms.berthScale.value,1);
    }
  }
  assert.equal(stage.inspected,0);
  assert.deepEqual(pose(),before);
  for(const reference of ['rim','lattice',undefined]) {
    frame({...config,reference},eye);
    for(const [mesh,name,price] of rows.map(row=>row.children)) {
      near(mesh.material.uniforms.berthScale.value,1);
      near(name.scale.x,1);
      near(price.scale.x,1);
    }
  }
  frame(config,eye);
  assert.deepEqual(pose(),before);
});


test('Turning a fully lifted port preserves the deck height, label contact and taps on either side',t=>{
  const {rows,frame,check}=terminal(t,[100,73,64,33,16,7,5,3,0]);
  const config=margin(247,182,126.02,3.1);
  for(const x of [-72,0,72]) for(const lift of [1,.5,0]) for(let step=0;step<16;step++) {
    frame(config,{...config.seat,x},1,step*Math.PI/8,false,500,lift);
    near(rows[0].parent.position.y,lift*10.2);
    for(const row of rows) {
      near(row.position.y,16.9);
      near(row.children[1].position.y,1.78);
      near(row.children[2].position.y,1.78);
    }
    check(config);
  }
});
test('Both sign supports meet the deck and touch the back of the plate without piercing it',t=>{
  const {rows,stage,chart,frame}=terminal(t,[100,87,54.1,48,28,11,0,null,.0001]);
  const point=new Vector3();
  const local=new Vector3();
  const matrix=new Matrix4();
  for(const config of [margin(150,680,141),margin(247,182,126.02,3.1),margin(680,120,104)]) {
    for(let n=0;n<32;n++) {
      assert.equal(stage.set(chart,chart.items[n%rows.length].id,'cinematic',true,'selection'),true);
      const yaw=n*Math.PI/16;
      frame(config,{...config.seat,x:measuredSide*Math.cos(yaw)},1,yaw,false,500,n%3/2);
      for(const row of rows) {
        const [mesh,...signs]=row.children;
        const {section}=mesh.geometry.attributes;
        let floor;
        for(let i=0;i<mesh.count;i++) {
          if(section.getX(i)!==surface.pier+rows.indexOf(row))continue;
          mesh.getMatrixAt(i,matrix);
          const e=matrix.elements;
          floor={top:e[13]+e[5]/2,left:e[12]-e[0]/2,right:e[12]+e[0]/2,half:e[10]/2};
          break;
        }
        assert.ok(floor);
        const hinge=sign=>{
          const normal=new Vector3(0,0,1).applyQuaternion(sign.quaternion);
          let found=0;
          for(let j=0;j<mesh.count;j++) {
            mesh.getMatrixAt(j,matrix);
            const e=matrix.elements;
            if(Math.abs(e[12]-sign.position.x)>.00001||Math.abs(e[13]-e[5]/2-floor.top)>.00001)continue;
            assert.ok(e[5]>0&&e[0]>0&&e[10]>0);
            let best=-Infinity;
            for(const x of [-.5,.5])for(const z of [-.5,.5]) {
              point.set(x,.5,z).applyMatrix4(matrix);
              assert.ok(point.x>=floor.left-.00001&&point.x<=floor.right+.00001&&Math.abs(point.z)<=floor.half+.00001);
              local.copy(point).sub(sign.position);
              const side=local.dot(normal);
              if(side>best) {
                best=side;
                local.applyQuaternion(sign.quaternion.clone().invert()).divide(sign.scale);
                assert.ok(Math.abs(local.y)<=sign.geometry.parameters.height/2+.00001);
                assert.ok(Math.abs(local.x)<=sign.geometry.parameters.width/2+.00001);
              }
            }
            near(best,0);
            found++;
          }
          assert.equal(found,1,'one support per sign from the real deck surface');
        };
        for(const sign of signs) hinge(sign);
      }
    }
  }
});

test('Hidden sign hardware leaves inspection together with its lettering and returns unchanged',t=>{
  const {rows,stage,frame}=terminal(t,[100,66,54,12,0,null,1]);
  const config=margin(150,680,112);
  const counts=()=>rows.map(row=>row.children[0].count);
  frame(config,config.seat);
  const open=counts();
  const matrices=rows.map(r=>r.children[0].instanceMatrix.array.slice());
  for(let i=0;i<44;i++) {
    frame(config,config.seat,1,0,i<24,60);
    assert.deepEqual(counts(),open.map(count=>stage.inspected<.08?count:count-2));
    if(i===23) assert.equal(stage.inspected,1);
  }
  assert.equal(stage.inspected,0);
  assert.deepEqual(rows.map(r=>r.children[0].instanceMatrix.array.slice()),matrices);
});

test('The highest and lowest seated angles retain type, taps and markers throughout a lift',t=>{
  const {frame,check}=terminal(t,[100,81,56,43,32,18,12,7,1]);
  for(const config of [margin(150,680,141),margin(155,185,141),margin(680,120,90.5)]) {
    for(let i=0;i<32;i++) for(const lift of [0,.25,.5,.7,1]) {
      const eye={...config.seat,x:i%2?measuredSide:-measuredSide};
      frame(config,eye,1,i*Math.PI/16,false,500,lift);
      check(config);
    }
  }
});

function emptyBerth(mesh,compact) {
  const start=mesh.count-(compact?2:0)-15;
  const live=mesh.instanceMatrix.array;
  const paint=mesh.instanceColor.array;
  const colour=index=>paint.slice(index*3,(index+1)*3);
  const height=index=>live[16*index+13];
  near(live[16*start+5],.105);
  return {colour,height,start};
}

test('A zero keeps its contrasting centre after another berth is selected',t=>{
  const {rows,stage,chart,frame}=terminal(t,[0,82,null,0,13]);
  const config=margin(150,680,141);
  for(const choice of [0,2,1,3,0]) {
    assert.ok(stage.set(chart,chart.items[choice].id,'cinematic',true,'selection'));
    frame(config,config.seat);
    for(const index of [0,3]){
      const {colour,start}=emptyBerth(rows[index].children[0],true);
      assert.notDeepEqual(colour(start),colour(start+1));
      for(let i=2;i<=12;i++)assert.deepEqual(colour(start+1),colour(start+i));
    }
  }
});

test('The endpoint marker stays seated while the name disappears in a close-up',t=>{
  const {rows,stage,chart,frame}=terminal(t,[0,82,null,0,13]);
  const config=margin(150,680,141);
  assert.ok(stage.set(chart,chart.items[0].id,'cinematic',true,'selection'));
  frame(config,config.seat);
  const mesh=rows[0].children[0];
  for(let i=0;i<68;i++) {
    frame(config,config.seat,1,0,i<34,40);
    if(i===33)assert.equal(stage.inspected,1);
    const {height,start}=emptyBerth(mesh,rows[0].children[1].layers.isEnabled(0)&&stage.inspected<.8);
    near(height(start),2.19);
  }
  assert.equal(stage.inspected,0);
});

test('Raised zero and unavailable symbols land on their own berths at a low angle',t=>{
  const values=[0,100,null,100,100,null,1,100,0];
  const {chart,rows,frame,display,stage}=terminal(t,values);
  const config=margin(150,680,141);
  const p=new Vector3();
  const m=new Matrix4();
  for(const lift of [0,.5,1])for(let i=0;i<32;i++) {
    assert.ok(stage.set(chart,chart.items[i%rows.length].id,'cinematic',true,'selection'));
    for(const x of [-measuredSide,0,measuredSide]) {
      frame(config,{...config.seat,x},1,i*Math.PI/16,false,500,lift);
      for(const [k,row]of rows.entries()) {
        const [mesh,model,price]=row.children;
        const id=chart.items[k].id;
        const end=mesh.material.uniforms.ends.value[k];
        for(const target of [mesh.localToWorld(p.set(end,2.19,0)),model.getWorldPosition(new Vector3()),price.getWorldPosition(new Vector3())]) {
          assert.equal(stage.point(...display(target))?.item.id,id);
        }
        if(values[k])continue;
        const count=mesh.count;
        let top;
        for(let j=0;j<count;j++) {
          if(mesh.geometry.attributes.section.getX(j)===surface.pier+k) {
            mesh.getMatrixAt(j,m);
            top=m.elements[13]+m.elements[5]/2;
            break;
          }
        }
        assert.ok(Number.isFinite(top));
        const first=count-4-(values[k]===null?2:13);
        for(let j=first;j<count-4;j++)near(mesh.instanceMatrix.array[j*16+13],2.19);
        for(let j=count-4;j<count-2;j++) {
          mesh.getMatrixAt(j,m);
          near(m.elements[13]-m.elements[5]/2,top);
          near(m.elements[13]+m.elements[5]/2,2.19-.08);
          p.set(m.elements[12],m.elements[13]+m.elements[5]/2,m.elements[14]);
          let touches=0;
          for(let part=first;part<count-4;part++) {
            mesh.getMatrixAt(part,m);
            const local=p.clone().applyMatrix4(m.invert());
            if(Math.abs(local.x)<=.5&&Math.abs(local.z)<=.5&&Math.abs(local.y+.5)<.00001)touches++;
          }
          assert.ok(touches);
        }
      }
    }
  }
});

test('The last visible Harbor labels stay inside the dark margin throughout the tug approach and return',t=>{
  const {frame,check,stage}=terminal(t,[100,78,30,12,0,null,1,2,4]);
  for(const config of [margin(155,185,141,3.1),margin(247,182,126.02,3.1),margin(260,350,105,3.1)]) {
    for(const x of [-measuredSide,measuredSide]) for(const lift of [0,.5,1]) for(const yaw of [0,Math.PI/2,Math.PI,Math.PI*1.5]) {
      const eye={x,y:Math.max(seatBounds.y[0],config.seat.y-foldedTravel.y),
        z:Math.max(seatBounds.z[0],config.seat.z-foldedTravel.approach)};
      const show=(active,dt)=>frame(config,eye,1,yaw,active,dt,lift);
      show(false,500);
      check(config,false);
      for(let step=0;step<6;step++) {
        show(true,step===5?7:60);
        assert.ok(stage.inspected>0 && stage.inspected<.08);
        check(config,false);
      }
      show(true,60);
      assert.ok(stage.inspected>=.08);
      show(false,45);
      assert.ok(stage.inspected>0 && stage.inspected<.08);
      check(config,false);
      show(false,500);
      assert.equal(stage.inspected,0);
      check(config,false);
    }
  }
});
