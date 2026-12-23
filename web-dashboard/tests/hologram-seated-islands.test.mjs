import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { tidepools } from '../hologram/worlds/cove-tidepools.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

function pool() {
  const root=new THREE.Group();
  tidepools({root},{});
  return root.children[0].geometry;
}

function light(t,heatView) {
  const chart=exhibit('heat');
  chart.heatView=heatView;
  chart.items=chart.items.map(item=>({...item,value:0,state:'ready'}));
  const kit=foldedWorld(t,chart);
  kit.frame({x:-4.915,y:228.352,z:142.099},0,125.83);
  const ledge=kit.scene.getObjectByName('Puffin ledges');
  assert.ok(ledge?.geometry,'No Atlantic ledges across the lower pane');
  return {...kit,ledge};
}

function above(g,p,include) {
  const tri=new THREE.Triangle(),tip=new THREE.Vector3();
  const halves=[],index=g.index.array;
  for(let i=0;i<index.length;i+=3) {
    const [a,b,c]=index.subarray(i,i+3);
    if(!include(a))continue;
    tri.setFromAttributeAndIndices(p,a,b,c);
    halves.push(tri.clone());
  }
  const ray=new THREE.Ray();
  ray.direction.set(0,-1,0);
  return i=>{
    let level=-Infinity;
    ray.origin.fromBufferAttribute(p,i);
    ray.origin.y=60;
    for(const face of halves)if(ray.intersectTriangle(face.a,face.b,face.c,false,tip))level=Math.max(level,tip.y);
    return level-p.getY(i);
  };
}

test('Atlantic has three grounded birds above moving grass and surf, inside the cutter route',t=>{
  const {ledge}=light(t,'dial');
  const g=ledge.geometry,{position:p,pigment,hinge}=g.attributes;
  const cover=above(g,p,i=>pigment.getW(i)===0);
  const birds=new Map(),grass=[];
  const surface=new THREE.Triangle(),normal=new THREE.Vector3();
  const visible=[0,0];
  const index=g.index.array;
  for(let i=0;i<index.length;i+=3) {
    surface.setFromAttributeAndIndices(p,index[i],index[i+1],index[i+2]);
    assert.ok(surface.getArea()>1e-7);
    const mid=surface.getMidpoint(normal);
    if(mid.y>5)visible[Number(mid.x>0)]+=surface.getArea()*Math.max(0,surface.getNormal(normal).y);
  }
  assert.ok(visible.every(area=>area>25),visible.join(' '));
  for(let i=0;i<p.count;i++){
    const x=p.getX(i),z=p.getZ(i),kind=pigment.getW(i);
    assert.ok(Math.hypot(x,z)<45);
    assert.ok(Math.hypot(.4*x,z-12.8)>12.4);
    if(kind===1&&hinge.getX(i)===0)grass.push(cover(i));
    if(kind===2||kind===3) {
      const key=hinge.getX(i);
      if(!birds.has(key))birds.set(key,{foot:0,head:0});
      const bird=birds.get(key);
      if(kind===3)bird.head++;
      if(kind===2&&cover(i)>0)bird.foot++;
    }
  }
  assert.equal(birds.size,3);
  for(const p of birds.values())assert.ok(p.foot>1&&p.head>50);
  assert.ok(grass.length>=300);
  assert.ok(Math.min(...grass)>.05,'Exposed grass roots '+grass.filter(h=>h<=0).length);
});

test('Both sides of the folded cove rise in front of the ring and leave a swimming lane',()=>{
  const g=pool(),{position,foldedPlace:p,leaf,zone}=g.attributes;
  assert.ok(p,'No close volcanic shelves on the folded beach');
  const cover=above(g,p,i=>leaf.getX(i)===0);
  assert.equal(p.count,position.count);
  const roots=[],sides=[0,0];
  const normal=new THREE.Vector3(),triangle=new THREE.Triangle(),index=g.index.array;
  for(let i=0;i<p.count;i++) {
    const x=p.getX(i),z=p.getZ(i);
    assert.ok(Math.hypot(x,z-3.15)>23);
    assert.ok(Math.hypot(Math.abs(x)-14,z-21)>3.2&&Math.hypot(Math.abs(x)-21,z-12)>3.2);
    if(p.getY(i)<0)assert.ok(Math.hypot(x,z)<(Math.atan2(z,Math.abs(x))<.75?36.5:39.5));
    if(leaf.getX(i)>0&&zone.getY(i)===0)roots.push(cover(i));
  }
  assert.ok(roots.length>=400&&Math.min(...roots)>.1);
  for(let i=0;i<index.length;i+=3) {
    triangle.setFromAttributeAndIndices(p,index[i],index[i+1],index[i+2]);
    assert.ok(triangle.getArea()>1e-7);
    const mid=triangle.getMidpoint(normal);
    if(mid.y>5&&Math.abs(mid.x)<34&&mid.z<35.4){
      sides[Number(mid.x>0)]+=triangle.getArea()*Math.max(0,triangle.getNormal(normal).y);
    }
  }
  assert.ok(sides.every(v=>v>18),sides.join(' '));
});

function obstacle(ledge) {
  const {attributes:{position},index:{array:index}}=ledge.geometry;
  const parts=[];
  for(let start=0;start<index.length;start+=180){
    const bounds=new THREE.Box3(),faces=[];
    for(let i=start;i<Math.min(index.length,start+180);i+=3){
      const face=new THREE.Triangle().setFromAttributeAndIndices(position,index[i],index[i+1],index[i+2]);
      faces.push(face);
      bounds.expandByPoint(face.a).expandByPoint(face.b).expandByPoint(face.c);
    }
    parts.push({bounds,faces});
  }
  const ray=new THREE.Ray(),hit=new THREE.Vector3();
  return (eye,to)=>{
    const len=eye.distanceTo(to);
    ray.origin.copy(eye);
    ray.direction.copy(to).sub(eye).normalize();
    for(const {bounds,faces} of parts){
      if(!ray.intersectsBox(bounds))continue;
      for(const f of faces){
        if(ray.intersectTriangle(f.a,f.b,f.c,false,hit)&&eye.distanceTo(hit)<len-.001)return true;
      }
    }
    return false;
  };
}

for(const [mode,field] of Object.entries({day:'Hourly totals',dial:'Day clock',city:'City blocks',map:'Weekly totals'})) {
  test(mode+' readings clear the stationary skerries in a low lean and through a full turn',t=>{
    const {scene,frame,ledge}=light(t,mode);
    const bars=scene.getObjectByName(field);
    const blocked=obstacle(ledge);
    const local=new THREE.Matrix4(),m=new THREE.Matrix4();
    const to=new THREE.Vector3(),eye=new THREE.Vector3();
    let rays=0;
    for(const [x,y,z,angle] of [[-4.915,228.352,142.099,125.83],[0,150,680,90],[0,310,680,140],[0,150,195,111],[0,314,223,126.02],[15,247,182,126.02]]){
      const seat={x,y,z};
      let scale;
      for(let yaw=0;yaw<360;yaw+=30)for(const lean of [-115,0,115]){
        eye.set(lean,lean===0?y:Math.max(150,y-60),lean===0?z:Math.min(680,z+60));
        frame(eye,yaw,angle,0,seat,7.61,false);
        scale??=ledge.scale.y;
        assert.equal(ledge.scale.y,scale);
        assert.equal(ledge.scale.y,ledge.scale.x);
        assert.equal(ledge.scale.y,ledge.scale.z);
        local.copy(ledge.matrixWorld).invert();
        eye.applyMatrix4(local);
        for(let j=0;j<bars.count;j++){
          bars.getMatrixAt(j,m);
          to.set(0,.5,0).applyMatrix4(m).applyMatrix4(bars.matrixWorld).applyMatrix4(local);
          if(blocked(eye,to))assert.fail('Concealed '+mode+' reading '+j+' at '+yaw+' degrees from '+[lean,y,z]);
          rays++;
        }
      }
    }
    assert.equal(rays,216*(mode==='day'||mode==='dial'?24:168));
  });
}

test('The wave cut and contact shadow take their scale from the same fitted island',t=>{
  for(const mode of ['dial','map']) {
    const {scene,frame,ledge}=light(t,mode);
    const ocean=scene.getObjectByName('Atlantic swell');
    const fit=ocean.material.uniforms.skerryScale;
    assert.ok(fit,'No shared fit between the moving surf and the ledge');
    assert.equal(fit,ledge.material.uniforms.skerryScale);
    for(const y of [150,247,400,680]) {
      frame({x:0,y,z:350},15,126.02);
      assert.equal(fit.value,ledge.scale.y);
      assert.ok(fit.value<=1&&fit.value>0);
    }
  }
});
