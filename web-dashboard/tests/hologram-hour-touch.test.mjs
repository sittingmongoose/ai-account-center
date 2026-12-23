import assert from 'node:assert/strict';
import test from 'node:test';
import {Matrix4,Vector3} from 'three';
import {defaults} from '../hologram/projection.js';
import {exhibit} from './browser/optics/samples.js';
import {foldedWorld} from './fixtures/hologram-fold.mjs';

function times(t,mode='dial') {
  const chart=exhibit('heat');
  chart.heatView=mode;
  for(const item of chart.items) {
    if(item.row===2) item.value=[0,100,50,2][item.col%4];
    if(item.row===2 && item.col===5) item.state='unavailable';
    if(item.col===0) item.spans=item.row===3?[[30,90]]:[[0,60]];
    if(item.col===6) item.spans=[[390,450]];
    if(item.col===12) item.spans=[[750,810]];
    if(item.col===18) item.spans=item.row===4?[[1125,1185]]:[[1080,1140]];
  }
  chart.max=100;
  const eye=new Vector3(-4.915,228.352,142.099);
  const {scene,frame,display,stage}=foldedWorld(t,chart,48);
  const field=scene.getObjectByName(mode==='dial'?'Day clock':'Hourly totals');
  const show=(strip=0,turn=0)=>frame(eye,turn,125.83,strip);
  show();
  const location=(col,level=.5,u=0,v=0)=>{
    const matrix=new Matrix4();
    field.getMatrixAt(field.userData.cells.findIndex(cell=>cell.col===col),matrix);
    return display(field.localToWorld(new Vector3(u,level,v).applyMatrix4(matrix)));
  };
  const point=([x,y],dx=0,dy=0,tap=true)=>stage.point(x+dx/defaults.widthMm,y+dy/defaults.heightMm,undefined,tap)?.item?.col;
  return {show,location,point,eye,frame,field,display,scene};
}

test('Physical reach includes the last part of three millimetres on bent glass',t=>{
  const {location,point}=times(t);
  const top=location(0);
  assert.equal(point(top,0,-2.5),0);
  assert.equal(point(top,0,-2.5,false),undefined);
  assert.equal(point(top,0,-3.05),undefined);
  assert.equal(point(top,0,-3),0);
});

test('Changing the inactive strip does not swap two equidistant hours',t=>{
  const {location,point,show}=times(t);
  const a=location(1), b=location(2);
  const middle=a.map((v,i)=>(v+b[i])/2);
  const choices=[];
  for(const strip of [0,2,0,2]){
    show(strip);
    assert.equal(point(a),1);
    assert.equal(point(b),2);
    assert.equal(point(middle,-.22),1);
    assert.equal(point(middle,.22),2);
    choices.push(point(middle));
  }
  assert.ok(choices.every(col=>col===choices[0] && col!==undefined),choices.join(','));
});

test('A crystal cut by the physical crease can still be tapped on exposed glass',t=>{
  const {location,point,show}=times(t);
  const [x]=location(0);
  show(6);
  for(const offset of [-2.8,0,2.8]) assert.equal(point([x,.5],0,offset),undefined);
  const actual=Array.from({length:9},(_,j)=>point([x,.5],0,3.25+j*.2));
  assert.ok(actual.every(col=>col===0),JSON.stringify(actual));
});

test('Hourly totals respond to the four printed time labels without stealing a direct crystal hit',t=>{
  const {scene,show,location,display,point}=times(t,'day');
  const hours=[];
  scene.traverse(node=>{
    if(node.userData.text && /^(6|12)(:\d\d)? [AP]M(\n|$)/.test(node.userData.text)) hours.push(node);
  });
  assert.equal(hours.length,4);
  show();
  const selected=hours.map(node=>point(display(node.getWorldPosition(new Vector3()))));
  assert.deepEqual(selected,[0,6,12,18]);
  for(let col=0;col<24;col++) assert.equal(point(location(col)),col);
});

test('The back of a time caption cannot take the reading behind its edge',t=>{
  const {show,location,point}=times(t,'day');
  show(0,180);
  for(const col of [1,17,2,16]){
    const center=location(col);
    assert.equal(point(center,0,0,false),col);
    assert.equal(point(center),col);
  }
});

test('A turned chart retains exact hits on the foreground hour and touch access to the visible lip behind it',t=>{
  const {show,location,point}=times(t,'day');
  for (const [yaw,back,front] of [[-70,0,1],[90,11,9]]) {
    show(0,yaw);
    const aim=location(back);
    assert.equal(point(aim,0,0,false),front);
    assert.equal(point(aim),front);
    assert.equal(point(location(front)),front);
    let nearby=0;
    for(let i=-6;i<=6;i++) for(let j=-6;j<=6;j++) {
      const exact=point(aim,i*.25,j*.25,false);
      const actual=point(aim,i*.25,j*.25);
      if (exact!=null) assert.equal(actual,exact);
      if (actual===back && exact==null) nearby++;
    }
    assert.ok(nearby>0,[yaw,back,nearby].join(' '));
  }
});

test('Day markers select their printed times with the same reach as the dial',t=>{
  const {display,point,scene}=times(t,'day');
  const markers=[];
  scene.traverse(node=>{if(node.userData.text && /^(6|12)(:\d\d)? [AP]M(\n|$)/.test(node.userData.text)) markers.push(node);});
  assert.equal(markers.length,4);
  for (const [i,node] of markers.entries()) {
    const p=display(node.getWorldPosition(new Vector3()));
    for (const dy of [0,1.25,2.5,3]) {
      assert.equal(point(p,0,dy),i*6,node.userData.text+' + '+dy);
      assert.equal(point(p,0,dy,false),undefined);
    }
    assert.equal(point(p,0,3.05),undefined);
  }
});

test('Full-height day crystals leave all four printed hours usable through a turn',t=>{
  const chart=exhibit('heat');
  chart.heatView='day';
  for (const item of chart.items) item.value=chart.max=100;
  const {stage,scene,frame,display}=foldedWorld(t,chart,48);
  const markers=[];
  scene.traverse(node=>{if(node.userData.text && /^(6|12)(:\d\d)? [AP]M(\n|$)/.test(node.userData.text)) markers.push(node);});
  assert.equal(markers.length,4);
  for (const [opening,x,y,z] of [[125.83,-4.915,228.352,142.099],[126.02,15.64,247.1,180.62]]) {
    const seat=new Vector3(x,y,z);
    for (const yaw of [0,180,155,205,130,230]) {
      frame(seat,yaw,opening,0,seat);
      const still=markers.map(node=>node.getWorldPosition(new Vector3()));
      for (const shift of [0,-12,12]) {
        const eye=seat.clone();
        eye.x+=shift;
        frame(eye,yaw,opening,0,seat);
        for (const [i,node] of markers.entries()) {
          const p=node.getWorldPosition(new Vector3());
          assert.ok(p.distanceTo(still[i])<1e-7);
          const [u,v]=display(p);
          const actual=stage.point(u,v,undefined,true)?.item?.col;
          assert.equal(actual,i*6,[opening,yaw,shift,i*6,actual].join('/'));
        }
      }
    }
  }
});

test('Both fold extremes keep all four printed times outside the inactive strip',t=>{
  const chart=exhibit('heat');
  chart.heatView='day';
  const {stage,scene,frame,display}=foldedWorld(t,chart,48);
  const markers=[];
  scene.traverse(node=>{if(node.userData.text && /^(6|12)(:\d\d)? [AP]M(\n|$)/.test(node.userData.text)) markers.push(node);});
  assert.equal(markers.length,4);
  for(const [opening,y,z] of [[110,180,260],[150,241,200]]){
    const eye=new Vector3(0,y,z);
    for(const yaw of [0,70,85,90,95,120,135,155,180,205,240,265,270,275,290]){
      frame(eye,yaw,opening,6);
      for(const [i,node] of markers.entries()) {
        const [u,v]=display(node.getWorldPosition(new Vector3()));
        assert.ok(Math.abs(v-.5)*defaults.heightMm>3,[opening,yaw,i*6,v].join('/'));
        assert.equal(stage.point(u,v,undefined,true)?.item?.col,i*6);
      }
      assert.equal(stage.point(.5,.5,undefined,true),null);
    }
  }
});

test('Inspection departs from and returns to the same turned day chart',t=>{
  const chart=exhibit('heat');
  chart.heatView='day';
  const {stage,scene}=foldedWorld(t,chart,48);
  const eye=new Vector3(-4.915,228.352,142.099);
  const field=scene.getObjectByName('Hourly totals');
  const angle=125.83;
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat:eye,angle,bendRadius:3.1/((180-angle)*Math.PI/360)};
  for(const stripMm of [0,6]) for(const turn of [0,90,180,-145]) {
    config.stripMm=stripMm;
    const step=(inspect,delta)=>{
      stage.frame(config,eye,1,10,true,delta,{angle:turn*Math.PI/180,inspect});
      scene.updateMatrixWorld(true);
      return field.getWorldPosition(new Vector3());
    };
    const start=step(false,16);
    const first=step(true,1);
    assert.ok(start.distanceTo(first)<.01,[turn,'start',start.distanceTo(first)].join('/'));
    const near=step(true,500);
    assert.ok(near.distanceTo(start)>1);
    const last=step(false,500);
    const returned=step(false,16);
    assert.ok(start.distanceTo(last)<1e-6,[turn,'last',start.distanceTo(last)].join('/'));
    assert.ok(start.distanceTo(returned)<1e-6);
  }
});

test('Changing the crease with a still chart keeps its rear crystal on the touched glass',t=>{
  const chart=exhibit('heat');
  chart.heatView='day';
  for (const item of chart.items) item.value=chart.max=100;
  const {scene,stage,display}=foldedWorld(t,chart,48);
  const field=scene.getObjectByName('Hourly totals');
  const eye=new Vector3(0,180,260);
  function hold(yaw,stripMm,seat=eye) {
    const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:110,bendRadius:3.1/(70*Math.PI/360),stripMm};
    stage.frame(config,seat,1,10,true,16,{angle:yaw*Math.PI/180,lift:0,spread:0});
    scene.updateMatrixWorld(true);
  }
  function tip(col) {
    const matrix=new Matrix4();
    field.getMatrixAt(field.userData.cells.findIndex(cell=>cell.col===col),matrix);
    return field.localToWorld(new Vector3(0,.99,0).applyMatrix4(matrix));
  }
  for (const [yaw,col] of [[-90,0],[90,23]]) {
    hold(yaw,0);
    const start=tip(col);
    hold(yaw,6);
    const [u,v]=display(tip(col));
    assert.ok(v>.5+3/defaults.heightMm,[v,yaw].join('/'));
    assert.equal(stage.point(u,v,undefined,true)?.item?.col,col);
    assert.equal(stage.point(u,.5,undefined,true),null);
    const closer=new Vector3(0,320,400);
    const farther=new Vector3(0,320,440);
    hold(yaw,6,closer);
    const level=tip(col);
    hold(yaw,6,farther);
    const shifted=tip(col);
    hold(yaw,0,farther);
    hold(yaw,6,farther);
    assert.ok(shifted.distanceTo(tip(col))<1e-7,[yaw,'new seat',shifted.distanceTo(tip(col))].join('/'));
    hold(yaw,6,closer);
    assert.ok(level.distanceTo(tip(col))<1e-7,[yaw,'old seat'].join('/'));
    hold(yaw,0);
    assert.ok(start.distanceTo(tip(col))<1e-7);
  }
});
