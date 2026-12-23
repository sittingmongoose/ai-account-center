import test from 'node:test';
import assert from 'node:assert/strict';
import { Vector3, Box3, Triangle, Group, Ray } from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { reflections } from '../hologram/worlds/mirror.js';

function fixture() {
  const root=new Group();
  const phase={time:{value:0},closeup:0};
  let frame,view;
  const {cars}=boulevard({root,phase,tick:f=>frame=f,detail:f=>view=f,animate(){}});
  return {cars,root,frame,phase,view};
}

test('Every fastback enters and exits under solid cover before the loop in both passes',()=>{
  const {root,cars,frame}=fixture();
  const v=new Vector3(),target=new Vector3();
  for(const name of ['Distant boulevard','Boulevard']) {
    const street=root.getObjectByName(name);
    const roof=street.geometry;
    const pos=roof.attributes.position;
    const tris=[];
    const vertex=i=>new Vector3().fromBufferAttribute(pos,roof.index.getX(i));
    for(let i=0;i<roof.index.count;i+=3) {
      const tri=new Triangle(vertex(i),vertex(i+1),vertex(i+2));
      if (Math.min(tri.a.y,tri.b.y,tri.c.y)>1.3) tris.push(tri);
    }
    const cover=new Ray(v,new Vector3(0,1,0));
    const expected=new Set();
    let checked=0;
    for(let i=0;i<24*60;i++){
      frame(i/60);
      for(const [id,car] of cars.entries()){
        if(car.fade>.045 || car.fade===0) continue;
        const dir=Math.sign(car.dx ? car.x : car.z);
        expected.add(id+':'+dir);
        for(const f of [-1.91,0,1.91])for(const q of [-.89,0,.89]){
          v.set(car.x+f*car.dx-q*car.dz,1.19,car.z+q*car.dx+f*car.dz);
          const covered=tris.some(t=>cover.intersectTriangle(t.a,t.b,t.c,false,target)&&target.y<3.3);
          assert.ok(covered,`${name} exposes car ${id} at ${i/60}s near ${v.toArray()}`);
          checked++;
        }
      }
    }
    assert.equal(expected.size,24);
    assert.ok(checked>600);
  }
});
test('Parked and moving cars use material shading at passage mouths without screen-space holes',()=>{
  const {root,cars,frame}=fixture();
  frame(1.75);
  assert.ok(cars.some(c=>c.fade<1&&c.fade>0));
  assert.ok(cars.some(c=>c.fade===1));
  const fleet=root.getObjectByName('Distant traffic');
  assert.ok(fleet.layers.isEnabled(reflections));
  for(const name of ['Distant traffic','Grand touring cars','Boulevard','Distant boulevard']){
    const m=root.getObjectByName(name).material;
    assert.doesNotMatch(m.fragmentShader,/gl_FragCoord[.]xy|discard;/);
    assert.ok(m.depthWrite&&!m.transparent);
  }
});

test('The crown leaves both lanes free and its thin entrance lights do not pop through the mirror',async()=>{
  const {passUnder}=await import('../hologram/worlds/passage.js');
  const {root}=fixture();
  for(const distant of [true,false]){
    const mesh=root.getObjectByName(distant?'Distant boulevard':'Boulevard');
    const lights=[];
    const clearance=[
      new Box3(new Vector3(-79,0,8.53),new Vector3(79,1.48,13.47)),
      new Box3(new Vector3(29.03,0,-52),new Vector3(33.97,1.48,64)),
    ];
    const t=new Triangle();
    let checked=0;
    passUnder((k,tint,points,uv)=>{
      if(points.length===3&&points.every(p=>p[1]>=2.32)){
        assert.notEqual(k,1,'Polished gable flickers in the shallow reflected view');
        assert.ok(Math.min(...tint)>.01);
      }
      if(k===6) lights.push({points,uv,tint});
      for(let i=2;i<points.length;i++){
        t.a.fromArray(points[0]);
        t.b.fromArray(points[i-1]);
        t.c.fromArray(points[i]);
        assert.ok(t.getArea()>1e-8);
        for(const box of clearance) if(box.intersectsTriangle(t)){
          const mid=t.getMidpoint(new Vector3());
          assert.ok(Math.abs(mid.x)>=54.5||Math.abs(mid.z-6)>=36.5,mid.toArray().join(','));
        }
        checked++;
      }
    },distant);
    assert.equal(lights.length,4);
    if(distant) assert.equal(checked,120);
    for(const l of lights){
      assert.equal(l.points.length,4);
      assert.ok(l.tint[0]>1);
      for(let i=0;i<4;i++) assert.equal(l.points[i][1],l.uv[i][1]);
    }
    const shader=mesh.material.fragmentShader;
    const band=shader.match(/float overlap=([^;]+);/)[1];
    const coverage=Function('radius','coord','const {min,max}=Math;return ('+band+')/(radius*2)');
    for(const r of [.01,.035,.2,.68]) {
      let sum=0;
      for(let j=0;j<2000;j++){
        const value=coverage(r,{y:1.16+j*.001});
        assert.ok(value>=0&&value<=1+1e-10);
        sum+=value*.001;
      }
      assert.ok(Math.abs(sum-.058)<1e-5);
      assert.ok(coverage(r,{y:2.161})<=.029/r+1e-6);
    }
  }
});
