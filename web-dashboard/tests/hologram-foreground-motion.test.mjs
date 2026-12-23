import test from 'node:test';
import assert from 'node:assert/strict';
import {Vector3} from 'three';
import {presentationEye} from '../../ios-app/Renderer/presentation-eye.js';
import {compareParallax} from '../../ios-app/Renderer/study.js';
import {foldedWorld} from './fixtures/hologram-fold.mjs';
import {exhibit} from './browser/optics/samples.js';
import {defaults} from '../hologram/projection.js';

const mounts=[
  [125.83,new Vector3(-4.915,228.352,142.099)],
  [130.851,new Vector3(17.143,228.392,138.96)],
];
const count={columns:5,stack:9,heat:1,ring:1,deck:5,ribbon:3,beams:1,skyline:3};
const dt=1000/120;
const halfArc=3.1;
const freeze=7.61;
const ease=t=>.5-.5*Math.cos(Math.PI*Math.max(0,Math.min(1,t)));
const round=n=>Math.round(n*1e6)/1e6;

function glass(x,y,angle,radius) {
  const opening=angle*Math.PI/180;
  const tangent=radius*Math.tan((Math.PI-opening)/2);
  if (Math.abs(y)<halfArc) {
    const a=(y+halfArc)/radius;
    return new Vector3(x,radius*(1-Math.cos(a)),tangent-radius*Math.sin(a));
  }
  if (y<0) return new Vector3(x,0,tangent-y-halfArc);
  const along=y-halfArc+tangent;
  return new Vector3(x,along*Math.sin(opening),along*Math.cos(opening));
}

function landmarks(scene,kind) {
  const pairs=[];
  const named={
    stack:'Navajo sandstone',columns:'Galvanized bin',ribbon:'Alpine ridge',deck:'Ribbed silk',
    beams:'Harbor tug',ring:'Caldera',heat:'Lighthouse',
  };
  scene.traverseVisible(node=>{
    if(kind==='skyline' ? !node.userData.roofY : node.name!==named[kind]) return;
    const world=p=>node.localToWorld(p);
    let top,foot;
    if(kind==='columns') {
      top=world(new Vector3(0,27.47,0));
      foot=world(new Vector3());
      assert.ok(Math.hypot(top.x-foot.x,top.z-foot.z)<1e-8);
    } else if(kind==='skyline') {
      top=world(new Vector3(0,node.userData.roofY,0));
      foot=world(new Vector3());
    } else if(kind==='heat') {
      foot=world(new Vector3());
      top=scene.getObjectByName('Fresnel beam').getWorldPosition(new Vector3());
    } else {
      const {position}=node.geometry.attributes;
      const p=new Vector3();
      for(let i=0;i<position.count;i++) {
        p.fromBufferAttribute(position,i);
        if(kind==='deck' && p.y < -12) continue;
        if(kind==='beams' && (p.y<0 || p.y>2.18)) continue;
        world(p);
        if(!top || p.y>top.y) top=p.clone();
        if(!foot || p.y<foot.y) foot=p.clone();
      }
    }
    pairs.push({node,transform:node.matrixWorld.clone(),top,foot});
  });
  assert.equal(pairs.length,count[kind]);
  return pairs;
}

function station(world,kind,chart,angle,seat,turn) {
  const reference={x:0,y:seat.y,z:seat.z};
  const bendRadius=halfArc*360/(Math.PI*(180-angle));
  const config={...defaults,mode:'duo',seat:reference,angle,auto:true,tabletop:true,bendRadius,gentle:true};
  const control={angle:turn*Math.PI/180};
  function pose(eye) {
    assert.ok(world.stage.frame(config,eye,1,freeze,true,dt,control));
    world.scene.updateMatrixWorld(true);
  }
  pose(seat);
  const pairs=landmarks(world.scene,kind);
  const result={kind,angle,turn,pairs:pairs.length,ray:0,upper:0,lower:0,bend:0};
  const label=kind==='columns'?'Enamel nameplate':kind==='stack'?'Survey label':null;
  const signs=label?world.scene.getObjectsByProperty('name',label):[];
  if(label) assert.equal(signs.length,pairs.length);
  function picks() {
    for(const [index,sign] of signs.entries()) {
      const target=world.display(sign.getWorldPosition(new Vector3()));
      assert.equal(world.stage.point(...target)?.item.id,chart.items[kind==='stack'?3*index:index].id);
    }
    return signs.length;
  }
  function onScreen(p,eye,viewer) {
    const [u,v]=world.display(p);
    const x=(u-.5)*config.widthMm,y=(.5-v)*config.heightMm;
    const surface=glass(x,y,angle,bendRadius);
    const toEye=new Vector3().subVectors(eye,surface);
    const rayError=new Vector3().subVectors(p,surface).cross(toEye).length()/toEye.length();
    result.ray=Math.max(result.ray,rayError);
    const along=(p.y-surface.y)/(viewer.y-surface.y);
    return {x,y,z:surface.z+(viewer.z-surface.z)*along};
  }
  function capture(eye,actual=eye) {
    pose(eye);
    return pairs.map(({node,transform,top,foot})=>{
      assert.ok(node.matrixWorld.equals(transform),kind+' moved at '+[angle,turn,eye.x,eye.y,eye.z]);
      const high=onScreen(top,eye,actual),low=onScreen(foot,eye,actual);
      return {high,low,dx:high.x-low.x,dy:high.y-low.y,pitch:Math.abs(high.z-low.z-(top.z-foot.z))};
    });
  }
  if(label) {
    result.vertices=0;
    result.footDrift=0;
    const probe=new Vector3();
    function bounds(eye,baseline) {
      pose(eye);
      return pairs.map(({node,transform})=>{
        assert.ok(node.matrixWorld.equals(transform));
        const {position,surface}=node.geometry.attributes;
        let left=Infinity,right=-Infinity,top=-Infinity,bottom=Infinity;
        for(let i=0;i<position.count;i++) {
          if(surface?.getX(i)===6) continue;
          if(baseline) result.vertices++;
          probe.fromBufferAttribute(position,i).applyMatrix4(node.matrixWorld);
          const {x,y}=onScreen(probe,eye,eye);
          if(probe.y===0 && y<-halfArc) {
            const projected=glass(x,y,angle,bendRadius);
            result.footDrift=Math.max(result.footDrift,projected.distanceTo(probe));
          }
          left=Math.min(x,left);
          right=Math.max(x,right);
          top=Math.max(y,top);
          bottom=Math.min(y,bottom);
        }
        assert.ok(left<right && bottom<top);
        return {width:right-left,height:top-bottom};
      });
    }
    const original=bounds(seat,true);
    for(const axis of 'xyz') {
      const near=bounds({...seat,[axis]:seat[axis]-8});
      const far=bounds({...seat,[axis]:seat[axis]+8});
      for(const dimension of ['width','height']) {
        const percent=original.map((box,i)=>100*Math.abs(near[i][dimension]-far[i][dimension])/box[dimension]);
        result[dimension+'Pct'+axis.toUpperCase()]=Math.max(...percent);
      }
    }
    assert.ok(result.vertices>0 && result.footDrift<.00001);
  }
  const center=capture(seat);
  for (const {high,low} of center) for(const p of [high,low]) {
    result[p.y>halfArc?'upper':p.y<-halfArc?'lower':'bend']++;
    assert.ok(Math.abs(p.x)<config.widthMm/2 && Math.abs(p.y)<config.heightMm/2,JSON.stringify({kind,angle,turn,p}));
  }
  const relative=(a,b=center)=>Math.max(...a.map((p,i)=>Math.hypot(p.dx-b[i].dx,p.dy-b[i].dy)));
  const absolute=(a,b=center)=>Math.max(...a.map((p,i)=>Math.hypot(p.high.x-b[i].high.x,p.high.y-b[i].high.y)));
  const left=capture({...seat,x:seat.x-8});
  const right=capture({...seat,x:seat.x+8});
  const normal=new Vector3(0,-Math.cos(angle*Math.PI/180),Math.sin(angle*Math.PI/180));
  result.flatError=0;
  for(const [i,pair] of pairs.entries()) {
    for(const [part,point] of [['high',pair.top],['low',pair.foot]]) {
      const l=left[i][part],r=right[i][part];
      if(Math.abs(l.y)<halfArc) continue;
      const h=l.y<0?point.y:point.dot(normal);
      const D=l.y<0?seat.y:seat.dot(normal);
      const expected=-16*h/(D-h);
      result.flatError=Math.max(result.flatError,Math.abs(r.x-l.x-expected),Math.abs(r.y-l.y));
    }
  }
  assert.ok(result.flatError<.00001,JSON.stringify(result));
  result.parallel16=relative(left,right);
  result.peak16=absolute(left,right);
  result.repeat=absolute(capture(seat));
  assert.ok(result.peak16>.01);
  assert.ok(result.repeat<1e-7);
  return {result,config,capture,relative,absolute,picks};
}

function replay(at,seat,rate) {
  const {config,capture,relative,absolute}=at;
  const compare=compareParallax();
  const filter=presentationEye();
  const lag=rate===30?63:48;
  function movement(frame) {
    const out=seat.clone();
    for(let d=2;d<=4;d++) {
      const q=frame-120*(d-1);
      out.x+=d*(ease(q/24)-ease((q-60)/24));
    }
    out.x+=48*(ease((frame-480)/54)-ease((frame-600)/54));
    const retreat=ease((frame-720)/(460/dt))-ease((frame-840)/(430/dt));
    out.y-=3*retreat;
    out.z+=22*retreat;
    out.x+=48*(ease((frame-1120)/54)-ease((frame-1480)/54));
    return out;
  }
  const row={...at.result,rate,still:0,noise:0,spike:0,spikeStep:0,small2:0,small3:0,small4:0,
    lean:0,held:0,speed:0,delayMs:null,peakPitch:0,holdPitch:0,retreat:0,home:0,active:0,release:0,picks:0,loss:0,pause:0,modePeak:0,modeReturn:0,final:0};
  let last,held,measured;
  const traces=[[],[],[],[]];
  for(let i=-132;i<=1632;i++) {
    const now=i*dt;
    const missing=i>=1220 && i<1252;
    const lost=i>=1260 && i<1292;
    config.gentle=i<1312 || i>=1392;
    if(i%(120/rate)===0 && !missing) {
      const p=movement(i-lag/dt);
      if(i>=12 && i<60) {
        p.x+=.65*Math.sin(i*1.73);
        p.y+=.45*Math.cos(i*.61);
        p.z+=.6*Math.sin(i*.94);
      }
      if(i===84) p.x+=19;
      filter.receive({x:p.x,y:p.y-260,z:p.z-350,time:now-lag,valid:!lost,world:true},now,config);
    }
    const pose=filter.sample(now,dt,config);
    if(i<0) continue;
    if(lost || (missing && i>=1240)) assert.equal(pose.fresh,false);
    else if(!missing && i!==1252 && i!==1292) assert.ok(pose.fresh);
    const active=i>=960 && i<1040;
    const control=active?{wave:2,travel:6,rate:.5}:{};
    const eye=compare(config,pose.eye,control,now,true,pose.fresh);
    const view=capture(eye,movement(i));
    const drift=relative(view);
    const step=last ? absolute(view,last) : 0;
    last=view;
    if([0,84,192,336,455,526,593,636,809,857,1000,1221,1272,1380,1472,1620].includes(i)) row.picks+=at.picks();
    if(i<12) row.still=Math.max(row.still,absolute(view));
    else if(i<84) row.noise=Math.max(row.noise,absolute(view));
    else if(i<120) {
      row.spike=Math.max(row.spike,absolute(view));
      row.spikeStep=Math.max(row.spikeStep,step);
    } else if(i<480) {
      const key='small'+(Math.floor(i/120)+1);
      row[key]=Math.max(row[key],drift);
      traces[Math.floor(i/120)-1].push({drift,step});
    } else if(i<720) {
      row.lean=Math.max(row.lean,drift);
      row.speed=Math.max(row.speed,step*120);
      traces[3].push({drift,step});
      if(i===594) row.held=drift;
    } else if(i<960) {
      const pitch=Math.max(...view.map(p=>p.pitch));
      row.peakPitch=Math.max(row.peakPitch,pitch);
      if(i>=816 && i<840) row.holdPitch=Math.max(row.holdPitch,pitch);
      row.retreat=Math.max(row.retreat,drift);
      if(i>=948) row.home=Math.max(row.home,absolute(view));
    } else if(active) row.active=Math.max(row.active,drift);
    else if(i<1120) {
      if(i>1080) row.release=Math.max(row.release,absolute(view));
    } else if(i===1219) held=view;
    else if(missing) row.pause=Math.max(row.pause,absolute(view,held));
    else if(lost) row.loss=Math.max(row.loss,absolute(view,held));
    else if(i>=1312 && i<1392) {
      if(!measured) measured=capture({...seat,x:seat.x+48});
      row.modePeak=Math.max(row.modePeak,drift-relative(measured));
    } else if(i>=1460 && i<1480) row.modeReturn=Math.max(row.modeReturn,absolute(view,held));
    else if(i>=1610) row.final=Math.max(row.final,absolute(view));
  }
  for(const [j,distance] of [2,3,4,48].entries()) {
    const samples=traces[j];
    const limit=Math.max(...samples.map(s=>s.drift))*.05;
    const onset=samples.findIndex(s=>s.drift>limit);
    assert.ok(onset>0);
    if(distance===48) row.delayMs=dt*onset;
    else {
      row['delayMs'+distance]=dt*onset;
      row['speed'+distance]=Math.max(...samples.map(s=>s.step))*120;
    }
  }
  row.ray=at.result.ray;
  row.overshoot=row.lean-row.held;
  return row;
}

for(const kind of Object.keys(count)) test('Rigid foreground on the measured glass in '+kind,t=>{
  const chart=exhibit(kind);
  const world=foldedWorld(t,chart);
  const rows=[];
  for(const [angle,seat] of mounts) for(const turn of [0,28]) {
    const at=station(world,kind,chart,angle,seat,turn);
    for(const side of [-1,1]) at.capture({x:seat.x+side*35,y:seat.y+side*25,z:seat.z+side*18});
    for(const rate of [30,60]) {
      const row=replay(at,seat,rate);
      rows.push(row);
      t.diagnostic(JSON.stringify(row,(_,v)=>typeof v==='number'?round(v):v));
    }
  }
  for(const row of rows) {
    const reason=JSON.stringify(row);
    assert.ok(row.ray<2e-5 && row.repeat<1e-7,reason);
    assert.ok(row.still<1e-6 && row.home<.002 && row.release<.002,reason);
    assert.ok(row.noise<.04 && row.spike<.08 && row.spikeStep<.03,reason);
    assert.ok(row.pause<.005 && row.loss<.005 && row.final<.005,reason);
    assert.ok(row.modePeak<.01 && row.modeReturn<.005,reason);
    assert.ok(row.small2>0 && row.small2<row.small3 && row.small3<row.small4,reason);
    assert.ok(row.held>row.parallel16 && row.active>row.small4 && row.active<row.held,reason);
    assert.ok(row.delayMs>0 && row.delayMs<275 && row.overshoot<.01,reason);
    if(kind==='columns' && !row.turn) {
      assert.ok(row.holdPitch<.75 && row.peakPitch<(row.rate===60?1.18:1.4),reason);
    }
  }
});
