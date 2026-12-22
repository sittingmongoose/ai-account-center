import test from 'node:test';
import assert from 'node:assert/strict';
import {Vector3,Ray,Triangle} from 'three';
import {islandShelf} from '../hologram/worlds/skerry-chart.js';
import {naturalBridge,landing} from '../hologram/worlds/haven.js';

function shape(build) {
  const vertices=[],faces=[],index=[];
  build((x,y,z,...color)=>vertices.push({p:new Vector3(x,y,z),color})-1,index);
  for(let i=0;i<index.length;i+=3) {
    const tri=new Triangle(...index.slice(i,i+3).map(j=>vertices[j].p));
    assert.ok(tri.getArea()>1e-7);
    faces.push(tri);
  }
  return {vertices,faces};
}

function crosses(faces,x,y) {
  const ray=new Ray(new Vector3(x,y,15),new Vector3(0,0,1));
  const hit=new Vector3();
  return faces.some(({a,b,c})=>ray.intersectTriangle(a,b,c,false,hit));
}

test('The sea arch stays open between grounded columns and bears a continuous lintel',()=>{
  const {faces}=shape(naturalBridge);
  for(let y=.12;y<=5.9;y+=.21){
    for(let x=9;x<=11;x+=.12)assert.ok(!crosses(faces,x,y),'Blocked arch '+x+' '+y);
    for(const x of [5.65,14.62])assert.ok(crosses(faces,x,y),'Missing arch leg '+x+' '+y);
  }
  for(let x=6.1;x<14.5;x+=.07)assert.ok(crosses(faces,x,8.92),'Break in lintel '+x);
});

test('Surf reaches both sides of the natural bridge and leaves free water between them',()=>{
  const {faces}=shape(naturalBridge);
  const shapes=[...islandShelf.matchAll(/q=\(p-vec2\(([^)]+)\)\)\*mat2\(([^)]+)\);\s*d=min\(d,\(length\(q\)-1\.\)\*([\d.]+)/g)].map(([,p,m,l])=>{
    const [x,z]=p.split(',').map(Number),[a,b,c,d]=m.split(',').map(Number);
    return (u,v)=>(Math.hypot(a*(u-x)+b*(v-z),c*(u-x)+d*(v-z))-1)*Number(l);
  });
  const coast=(x,z)=>Math.min(...shapes.map(fn=>fn(x,z)));
  const left=[],right=[];
  for(const {a,b,c} of faces) {
    for(const [u,v] of [[a,b],[b,c],[c,a]]) {
      if(u.y*v.y>=0)continue;
      const {x,z}=u.clone().lerp(v,-u.y/(v.y-u.y));
      (x<10?left:right).push(coast(x,z));
    }
  }
  for(const side of [left,right]) {
    assert.ok(side.length>20);
    const miss=Math.max(...side);
    assert.ok(miss<.32,'Surf misses arch by '+miss);
    assert.ok(Math.min(...side)<0);
  }
  for(let z=35;z<42;z+=.05)assert.ok(coast(10,z)>1.44,'Surf across passage '+z);
});

test('Keeper landing has braced pilings driven through sea level and a flexible flag with a fixed hoist',()=>{
  const {vertices}=shape(landing);
  const s=Math.sin(.42),c=Math.cos(.42);
  for(const u of [-3.3,-1.1,1.1,3.3])for(const v of [-2.51,0,2.51]) {
    const posts=vertices.filter(({p})=>Math.hypot(p.x+11.91-u*c-v*s,p.z-36.05-v*c+u*s)<.23);
    for(const [low,high] of [[-2,-.8],[4.47,4.85]])assert.ok(posts.filter(({p})=>p.y>=low&&p.y<=high).length>=4);
  }
  const weights=vertices.filter(({color})=>color[3]===6).map(({color})=>color[4]);
  assert.equal(weights.filter(w=>w===0).length,2);
  assert.equal(weights.filter(w=>w===1).length,2);
  assert.ok(new Set(weights).size>=8);
});
