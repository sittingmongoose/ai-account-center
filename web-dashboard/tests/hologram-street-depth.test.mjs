import assert from 'node:assert/strict';
import test from 'node:test';
import * as T from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { reflections } from '../hologram/worlds/mirror.js';

const seated=new T.Vector3(0,228.352,142.099);
const p=new T.Vector3(),q=new T.Vector4(),axis=new T.Vector3(),anchor=new T.Vector4();

function streets(t,gentle=true) {
  let view;
  const stored=new Map();
  try {
    scenerySource({collect:(key,value)=>stored.set(key,value)});
    view=foldedWorld(t,exhibit('skyline'),0,'cinematic',{gentle});
  } finally {
    scenerySource();
  }
  view.size.top=64;
  view.size.bottom=810;
  view.stage.resize();
  view.frame(seated,0,125.82993,0,seated,7.61);
  const mesh=view.scene.getObjectByName('Distant neighborhood');
  const {scenicLift,scenicPlane}=mesh.material.uniforms;
  const garden=view.scene.getObjectByName('Rain garden');
  return {...view,mesh,stored,garden,plane:scenicPlane.value,lift:scenicLift.value};
}

function place(view,point,site=point) {
  const {plane,lift}=view;
  q.set(point.x,point.y,point.z,1);
  q.addScaledVector(lift,Math.max(0,plane.dot(anchor.set(site.x,0,site.z,1))));
  return point.set(q.x,q.y,q.z).divideScalar(q.w);
}

function block(view,g,i,out,site) {
  const {x,z}=view.plane;
  axis.set(x,0,z);
  const {position,lotSite}=g.attributes;
  site.set(lotSite.getX(i),0,lotSite.getY(i));
  out.fromBufferAttribute(position,i);
  const s=1/(1+.0134*Math.max(0,site.dot(axis)-47));
  site.addScaledVector(axis,-47).multiplyScalar(s).addScaledVector(axis,47);
  return out.addScaledVector(axis,-47).multiplyScalar(s).addScaledVector(axis,47);
}

function behind(view,fold,point) {
  const tilt=(fold-90)*Math.PI/180;
  const m=point.clone().applyMatrix4(view.mesh.matrixWorld);
  return -(m.z*Math.cos(tilt)+m.y*Math.sin(tilt));
}

test('The distant city moves less than two millimeters for a sixteen millimeter sidestep without shifting the centered photograph',t=>{
  const v=streets(t);
  const seat=seated.clone();
  for(const yaw of [0,28]) {
    const fold=125.82993,angle=(fold-90)*Math.PI/180;
    v.frame(seat,yaw,fold,0,seat,7.61);
    const h=seat.z*Math.cos(angle)+seat.y*Math.sin(angle);
    const local=v.mesh.worldToLocal(seat.clone());
    const travel=[];
    for(const name of ['Distant neighborhood','Outer boroughs']) {
      const {geometry:g,material:{uniforms:u}}=v.scene.getObjectByName(name);
      const attr=g.attributes.position, site=new T.Vector3();
      for(let i=0;i<attr.count;i+=3) {
        block(v,g,i,p,site);
        if(u.viewer) {
          const back=g.attributes.lotSite.getX(i)*axis.x+g.attributes.lotSite.getY(i)*axis.z;
          p.y=T.MathUtils.lerp(-1,attr.getY(i),T.MathUtils.smoothstep(back,-12,68))/(1+.0134*Math.max(0,back-47));
        }
        const a=p.clone().applyMatrix4(v.mesh.matrixWorld);
        const raw=behind(v,fold,p);
        const scale=h/(h+raw);
        const y=scale*(a.z*Math.sin(angle)-a.y*Math.cos(angle))+(1-scale)*(seat.z*Math.sin(angle)-seat.y*Math.cos(angle));
        if(raw<=0||Math.abs(a.x*scale)>36||y < -60||y > -41) continue;
        const original=p.clone().sub(local).normalize();
        const after=behind(v,fold,place(v,p,site));
        assert.ok(original.distanceTo(p.clone().sub(local).normalize())<1e-11);
        travel.push(16*after/(h+after));
      }
    }
    assert.ok(travel.length>100);
    const median=travel.sort((a,b)=>a-b)[travel.length>>1];
    assert.ok(median>0 && median<2,`Turn ${yaw} gave ${median} mm`);
  }
});

test('A vertical wall keeps the same horizontal position at every level through the entire turn',t=>{
  const v=streets(t);
  const local=new T.Vector3(), site=new T.Vector3();
  for(let yaw=-180;yaw<180;yaw+=10) {
    v.frame(seated,yaw,125.82993,0,seated,7.61);
    const {position}=v.mesh.geometry.attributes;
    for(let i=0;i<position.count;i+=107) {
      block(v,v.mesh.geometry,i,p,site);
      local.copy(p).setY(0);
      place(v,p,site);
      place(v,local,site);
      assert.ok(Math.hypot(p.x-local.x,p.z-local.z)<1e-8,`Wall displacement at ${yaw} degrees`);
    }
  }
});

test('The rear roofs stay behind the upper glass at every supported fold and the floor stays joined at the depth boundary',t=>{
  const v=streets(t);
  const mesh=v.scene.getObjectByName('Outer boroughs');
  let beyond=0;
  const site=new T.Vector3();
  for(const fold of [90,110,125.82993,130.851,145,150]) for(let yaw=-180;yaw<180;yaw+=15) {
    v.frame(seated,yaw,fold,0,seated,7.61);
    for(const g of [v.mesh.geometry,mesh.geometry]) {
      const {position}=g.attributes;
      for(let i=0;i<position.count;i++) {
        block(v,g,i,p,site);
        if(p.dot(axis)<=-v.plane.w && site.dot(axis)<=-v.plane.w)continue;
        beyond++;
        const z=behind(v,fold,place(v,p,site));
        if(z<-1e-6) assert.fail(`Roof at ${z} mm at fold ${fold} turn ${yaw}`);
      }
    }
    assert.equal(v.garden.material.uniforms.scenicPlane.value,v.plane);
    const boundary=new T.Vector3(v.plane.x,0,v.plane.z).multiplyScalar(-v.plane.w);
    assert.ok(place(v,boundary.clone()).distanceTo(boundary)<1e-10);
  }
  assert.ok(beyond>1000);
});

test('Measured mode keeps its unmodified screen-parallel plane and the live eye cannot move the gentle boundary',t=>{
  for(const gentle of [true,false]) {
    const v=streets(t,gentle);
    const {plane,lift}=v;
    if(!gentle) {
      assert.equal(plane.w,-70);
      assert.ok(Math.abs(plane.y+Math.tan(35.82993*Math.PI/180))<1e-10);
    }
    const before=plane.clone(), prior=lift.clone();
    for(const x of [-45,0,35]) {
      v.frame(new T.Vector3(x,192,179),0,125.82993,0,seated,7.61);
      assert.ok(plane.equals(before)&&lift.equals(prior));
    }
  }
});

test('Every omitted wall still faces away from both the real and reflected camera',t=>{
  const v=streets(t);
  const {geometry:g}=v.mesh;
  const original=v.stored.get('district/0').index.array;
  const lots=new Float64Array(v.stored.get('district/2').buffer);
  const pos=g.attributes.position,points=Array.from({length:pos.count},()=>new T.Vector3()),site=new T.Vector3();
  const camera=new T.PerspectiveCamera();
  const flagged=new Uint8Array(pos.count), u=new T.Vector3(),w=new T.Vector3(),rel=new T.Vector3();
  let checked=0;
  for(const fold of [110,125.82993,150]) for(let yaw=-180;yaw<180;yaw+=15) {
    for(const x of [-48,48]) {
      const eye=seated.clone().setX(x);
      v.frame(eye,yaw,fold,0,seated,7.61);
      const local=v.mesh.worldToLocal(eye.clone());
      for(let i=0;i<points.length;i++) place(v,block(v,g,i,points[i],site),site);
      for(const mirror of [false,true]) {
        camera.layers.set(mirror?reflections:0);
        v.mesh.onBeforeRender(null,null,camera);
        const {start,count}=g.drawRange;
        flagged.fill(0);
        for(let i=start;i<start+count;i++)flagged[g.index.array[i]]=1;
        if(mirror)local.y*=-1;
        for(let i=0;i<lots.length;i+=9) {
          const first=lots[i+4],end=lots[i+5];
          let any=false;
          for(let j=first;j<end&&!any;j++)any=flagged[original[j]];
          assert.ok(any,`An entire active lot disappeared at yaw ${yaw}, fold ${fold}`);
          for(let j=first;j<end;j+=3) {
            const a=original[j],b=original[j+1],c=original[j+2];
            if(flagged[a]&&flagged[b]&&flagged[c])continue;
            const facing=u.subVectors(points[b],points[a]).cross(w.subVectors(points[c],points[a])).dot(rel.subVectors(local,points[a]));
            if(facing>1e-6)assert.fail(JSON.stringify({yaw,fold,x,mirror,a,b,c,facing}));
            checked++;
          }
        }
      }
    }
  }
  assert.ok(checked>10000);
});

test('The station platforms, glazing, boulevards and fountain share the protected footprint on every heading',t=>{
  const v=streets(t);
  const inverse=new T.Matrix4().copy(v.mesh.matrixWorld).invert();
  const world=new T.Matrix4();
  const points=[];
  for(const name of ['Distant boulevard','West Hall platforms','West Hall glazing','Boulevard','Sunburst court']) {
    const object=v.scene.getObjectByName(name);
    const pos=object.geometry.attributes.position;
    world.multiplyMatrices(inverse,object.matrixWorld);
    for(let i=0;i<pos.count;i++)points.push(new T.Vector3().fromBufferAttribute(pos,i).applyMatrix4(world));
  }
  for(let yaw=-180;yaw<180;yaw+=3) {
    v.frame(seated,yaw,125.82993,0,seated,7.61);
    const {x,z,w}=v.plane;
    let extent=-Infinity;
    for(const point of points) extent=Math.max(extent,x*point.x+z*point.z+w);
    if(extent>1e-6)assert.fail(`Street extends ${extent} into background at ${yaw}`);
  }
});
