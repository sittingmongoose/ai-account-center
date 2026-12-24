import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, Group, Line3, Mesh, Raycaster, Triangle, Vector3 } from 'three';
import { metro } from '../hologram/worlds/metro.js';
import { servicePeriod } from '../hologram/worlds/metro-clock.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

function railway(){
  const root=new Group(),phase={enabled:true,time:{value:0}};
  let tick,entry;
  metro({root,phase,tick:f=>tick=f,animate:f=>entry=f});
  const [line]=root.children;
  const [bridge,cab]=line.children;
  const hall=line.getObjectByName('West Hall platforms');
  const clock=(time,live=true)=>{
    phase.enabled=live;
    phase.time.value=live?time:0;
    tick(time);
  };
  entry(1);
  clock(0);
  return {line,bridge,hall,cab,clock,entry};
}

test('both running rails and deck edges stay within the original sharp bend chord error',t=>{
  const {bridge,line}=railway();
  let triangles=0;
  for(const mesh of line.children)triangles+=mesh.geometry.index.count/3;
  assert.ok(triangles<=34664);
  assert.equal(line.children.length,8);
  const {position}=bridge.geometry.attributes;
  const near=(y,h)=>Math.abs(y-h)<1e-5;
  const point=i=>new Vector3().fromBufferAttribute(position,i);
  const outer=1.92,curve=11.6,lead=40.4,half=Math.atan2(8,39.6);
  const tolerance=(curve+outer)*(1-Math.cos(.45/(2*curve)));
  let error=0,worstAngle=0;
  for(const [height,offsets] of [[4.2375,[-outer,outer]],[4.615,[-.599,-.481,.481,.599]]]){
    const segments=[];
    for(let i=0;i<position.count;i+=4){
      if(![0,1,2,3].every(j=>near(position.getY(i+j),height)))continue;
      segments.push(new Line3(point(i),point(i+3)),new Line3(point(i+1),point(i+2)));
    }
    assert.ok(segments.length>100);
    const testPoint=new Vector3(),closest=new Vector3(),delta=new Vector3();
    function sample(x,z,theta){
      testPoint.set(x,height,z);
      let distance=Infinity,angle=Infinity;
      for(const edge of segments){
        const d=edge.closestPointToPoint(testPoint,true,closest).distanceTo(testPoint);
        if(d>distance)continue;
        edge.delta(delta).normalize();
        angle=Math.asin(Math.min(1,Math.abs(delta.x*Math.cos(theta)-delta.z*Math.sin(theta))));
        distance=d;
      }
      error=Math.max(error,distance);
      worstAngle=Math.max(worstAngle,angle);
    }
    for(const x of offsets)for(let i=0;i<=400;i++){
      const a=half*i/400,b=Math.PI*i/800;
      sample(x-33,-20+7.4*i/400,0);
      sample(7.4-(lead-x)*Math.cos(a),-12.6+(lead-x)*Math.sin(a),a);
      sample(-71.8+(lead+x)*Math.cos(a),3.4-(lead+x)*Math.sin(a),a);
      sample(-43+(curve+x)*Math.cos(b),3.4+(curve+x)*Math.sin(b),-b);
    }
  }
  t.diagnostic(JSON.stringify({triangles,error,tolerance,worstAngle}));
  assert.ok(error<tolerance);
  assert.ok(worstAngle<.45/(2*curve)+1e-5);
});

test('the seams of the deck, rail webs, fascia, clips, posts and braces stay inside their supporting solids',t=>{
  const {bridge}=railway();
  const {attributes:{position},index}=bridge.geometry;
  const faces=[];
  for(let i=0;i<index.count;i+=3){
    const tri=new Triangle().setFromAttributeAndIndices(position,index.getX(i),index.getX(i+1),index.getX(i+2));
    const y=[tri.a.y,tri.b.y,tri.c.y];
    faces.push({tri,low:Math.min(...y),high:Math.max(...y)});
  }
  const near=(a,b)=>Math.abs(a-b)<1e-5;
  const surface=y=>faces.filter(f=>near(f.low,y)&&near(f.high,y)).map(f=>f.tri);
  const sample=new Vector3(),hit=new Vector3();
  const parts=[
    [4.19,3.75,4.1825,4.2375],
    [4.56,4.42,4.545,4.615],
    [3.135,3.705,3.09,3.17],
    [4.377,4.435,4.24,4.38],
    [4.345,5.255,4.33,4.47],
    [3.15,3.71,3.09,3.17],
  ];
  const counts=[];
  for(const [joint,far,lower,upper] of parts){
    assert.ok(lower<joint&&joint<upper);
    const caps=[[lower,surface(lower)],[upper,surface(upper)]];
    let edges=0;
    for(const {tri,low,high} of faces){
      if(!near(low,Math.min(joint,far))||!near(high,Math.max(joint,far)))continue;
      const edge=[tri.a,tri.b,tri.c].filter(p=>near(p.y,joint));
      if(edge.length!==2)continue;
      edges++;
      for(const ratio of [0,.5,1])for(const [y,cover] of caps){
        sample.lerpVectors(...edge,ratio).y=y;
        assert.ok(cover.some(cap=>cap.closestPointToPoint(sample,hit).distanceToSquared(sample)<1e-9),
          'Open seam at '+joint+' near '+sample.toArray());
      }
    }
    assert.ok(edges>60);
    counts.push(edges);
  }
  t.diagnostic('Joint edges enclosed at three points on both sides '+counts);
});

test('braking, entry and Reduced Motion use the live cab and rain clock with pinned cloth and drip anchors',t=>{
  const {line,hall,cab,clock,entry}=railway();
  const {material,geometry:{attributes:{position,finish}}}=hall;
  const {head,dispatch}=material.uniforms;
  assert.equal(head.value,cab.material.uniforms.head.value);
  assert.equal(dispatch.value,cab.material.uniforms.dispatch.value);
  const cloth=[],drops=new Map();
  for(let i=0;i<position.count;i++){
    if(finish.getW(i)===-8&&finish.getY(i)===0)cloth.push(new Vector3().fromBufferAttribute(position,i));
    if(finish.getW(i)===-9.5){
      const phase=finish.getX(i);
      if(!drops.has(phase))drops.set(phase,{box:new Box3(),height:finish.getY(i)});
      drops.get(phase).box.expandByPoint(new Vector3().fromBufferAttribute(position,i));
    }
  }
  assert.ok(cloth.length>=8&&drops.size>=12,'Missing hanging fabric or water beads');
  const probe=new Mesh(hall.geometry,hall.material);
  const pin=new Raycaster(new Vector3(),new Vector3(0,1,0));
  for(const point of cloth){
    pin.ray.origin.copy(point).y-=.05;
    const hit=pin.intersectObject(probe)[0];
    assert.ok(hit&&hit.point.distanceTo(point)<1e-5);
    assert.equal(finish.getW(hit.face.a),-9);
  }
  const drip=new Raycaster(new Vector3(),new Vector3());
  for(const {box,height} of drops.values()){
    const center=box.getCenter(new Vector3());
    pin.ray.origin.copy(center);
    const anchor=pin.intersectObject(probe).find(x=>finish.getW(x.face.a)!==-9.5);
    assert.ok(anchor&&Math.abs(anchor.point.y-box.max.y)<1e-5);
    assert.equal(finish.getW(anchor.face.a),-9);
    for(const wind of [.1675,.2115,.2555]){
      drip.ray.origin.copy(center).y=box.max.y-.21;
      drip.ray.direction.set(-wind*.09,-1,-.085*.09).normalize();
      const catchment=drip.intersectObject(probe).find(x=>finish.getW(x.face.a)!==-9.5);
      const floor=box.max.y-height;
      assert.ok(Math.abs((catchment?.point.y??0)-floor)<1e-5,'Water misses its landing at '+center.toArray());
    }
  }
  entry(0);
  assert.equal(line.visible,false);
  entry(.38);
  assert.ok(line.visible&&Math.abs(line.scale.y-.5)<1e-6);
  entry(1);
  const frozen=[...head.value,...dispatch.value];
  let closest=Infinity,furthest=0;
  for(let i=0;i<270;i++){
    const time=i*servicePeriod/270;
    clock(time);
    assert.equal(dispatch.value.z,time);
    const tip=new Vector3(0,0,2.5).applyMatrix4(cab.matrix);
    assert.ok(Math.hypot(head.value.x-tip.x,head.value.y-tip.z)<1e-5);
    const distance=Math.min(...cloth.map(p=>Math.hypot(p.x-tip.x,p.z-tip.z)));
    closest=Math.min(closest,distance);
    furthest=Math.max(furthest,distance);
  }
  clock(8.8);
  assert.equal(dispatch.value.x,1);
  clock(11.5);
  assert.equal(dispatch.value.x,0);
  clock(18,false);
  assert.deepEqual([...head.value,...dispatch.value],frozen);
  assert.ok(closest<10&&furthest>24);
  assert.match(material.vertexShader,/weathered\(position,finish,head,dispatch.z\)/);
  assert.match(material.vertexShader,/head\.zw\*wake/);
  assert.match(material.vertexShader,/rainSlope\(t[^;]*\*fall/);
  t.diagnostic(JSON.stringify({closest,furthest,anchors:cloth.length,drips:drops.size}));
});

for(const count of [1,2,3])test('the readings in a city of '+count+' stay visible and pickable at rest and through the turn',t=>{
  const chart=exhibit('skyline');
  Object.assign(chart.items[0],{value:0,text:'0%'});
  Object.assign(chart.items[1],{value:null,text:'No data',state:'unavailable'});
  Object.assign(chart.items[2],{value:100,text:'100%'});
  chart.items.length=count;
  const {size,stage,frame,display,scene}=foldedWorld(t,chart);
  const signs=[];
  scene.traverse(node=>{if(node.name==='Skyline reading')signs.push(node);});
  assert.equal(signs.length,count);
  for(const [angle,seat] of [[130.851,new Vector3(17.143,228.392,138.96)],[126.02,new Vector3(15,247,182)]]){
    for(const yaw of [0,28])for(const dx of [0,-8,8]){
      const eye=seat.clone();
      eye.x+=dx;
      frame(eye,yaw,angle,6.2,seat,8.9,dx!==0);
      for(const [i,sign] of signs.entries()){
        assert.equal(sign.visible,true);
        const ink=sign.children.find(n=>n.userData.text===chart.items[i].text);
        const [u,v]=display(ink.getWorldPosition(new Vector3()));
        assert.ok(u>0&&u<1&&v>0&&v<1);
        assert.equal(stage.pick(u*size.width,v*size.height)?.id,chart.items[i].id);
      }
    }
  }
});
