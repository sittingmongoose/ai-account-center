import assert from 'node:assert/strict';
import test from 'node:test';
import * as T from 'three';
import {foldedWorld} from './fixtures/hologram-fold.mjs';
import {exhibit} from './browser/optics/samples.js';
import {functionSource,program} from './glsl-float.mjs';

const {PI}=Math;

function scene(t,heatView='dial') {
  const chart=exhibit('heat');
  chart.heatView=heatView;
  const view=foldedWorld(t,chart);
  const seat={x:-4.915,y:228.352,z:142.099};
  view.frame(seat,0,125.83,0,seat,7.61);
  return {...view,seat};
}

function paint(eye,mesh,{columns,rows,cell,left,top},visit) {
  const {position}=mesh.geometry.attributes,at=mesh.geometry.index.array;
  const t=new T.Triangle(),v=new T.Vector3();
  const corners=Array.from({length:position.count},(_,i)=>new T.Vector3().fromBufferAttribute(position,i).applyMatrix4(mesh.matrixWorld));
  const screen=corners.map(p=>{
    const w=eye.y/(eye.y-p.y);
    return new T.Vector3((eye.x+(p.x-eye.x)*w-left)/cell,(eye.z+(p.z-eye.z)*w-top)/cell,w);
  });
  for(let j=0;j<at.length;j+=3){
    const a=screen[at[j]],b=screen[at[j+1]],c=screen[at[j+2]];
    const minX=Math.max(0,Math.floor(Math.min(a.x,b.x,c.x))),maxX=Math.min(columns,Math.ceil(Math.max(a.x,b.x,c.x)));
    const minY=Math.max(0,Math.floor(Math.min(a.y,b.y,c.y))),maxY=Math.min(rows,Math.ceil(Math.max(a.y,b.y,c.y)));
    if(minX>=maxX||minY>=maxY)continue;
    t.set(a,b,c);
    t.a.z=t.b.z=t.c.z=0;
    for(let i=minY;i<maxY;i++)for(let k=minX;k<maxX;k++){
      const out=t.getBarycoord(v.set(k+.5,i+.5,0),new T.Vector3());
      if(!out||Math.min(out.x,out.y,out.z)<0)continue;
      visit(i*columns+k,out.x*a.z+out.y*b.z+out.z*c.z,j);
    }
  }
  return corners;
}

function panels(eye,meshes) {
  const glass={columns:68,rows:52,cell:1,left:-34,top:8};
  const {rows,columns}=glass,buffer=new Float32Array(rows*columns);
  let peak=0;
  for(const mesh of meshes){
    const at=mesh.geometry.index.array,{pigment}=mesh.geometry.attributes;
    const corners=paint(eye,mesh,glass,(idx,w,j)=>{
      if(![1,3,6].includes(pigment.getW(at[j])))buffer[idx]=Math.max(buffer[idx],eye.y*(w-1)/w);
    });
    peak=corners.reduce((top,p)=>Math.max(top,p.y),peak);
  }
  const tiles=Array(9).fill(0),total=tiles.slice();
  for(let y=0;y<rows;y++)for(let x=0;x<columns;x++){
    const i=Math.floor(y*3/rows)*3+Math.floor(x*3/columns);
    total[i]++;
    if(buffer[y*columns+x]>5)tiles[i]++;
  }
  return {peak,cover:tiles.map((n,i)=>Math.round(1000*n/total[i])*.1)};
}

function rockFaces(eye,mesh) {
  const glass={columns:300,rows:220,cell:.5,left:-75,top:0};
  const {columns,rows,cell}=glass,near=new Float32Array(columns*rows),seen=new Int32Array(columns*rows).fill(-1);
  const at=mesh.geometry.index.array,{pigment}=mesh.geometry.attributes;
  const corners=paint(eye,mesh,glass,(idx,w,j)=>{
    if(w>near[idx]){
      near[idx]=w;
      seen[idx]=pigment.getW(at[j])===0?j:-1;
    }
  });
  const facing=new Map(),t=new T.Triangle();
  function normal(j){
    if(!facing.has(j))facing.set(j,t.set(...[0,1,2].map(k=>corners[at[j+k]])).getNormal(new T.Vector3()));
    return facing.get(j);
  }
  const heights=[];
  let rock=0,ledges=0;
  for(let x=0;x<columns;x++){
    let last=null,length=0;
    for(let y=0;y<=rows;y++){
      const j=y<rows?seen[y*columns+x]:-1,n=j<0?null:normal(j);
      if(n){
        rock++;
        if(n.y>.5)ledges++;
      }
      if(n&&last&&n.dot(last)>Math.cos(PI/12))length++;
      else{
        if(last)heights.push(length*cell);
        length=1;
      }
      last=n;
    }
  }
  heights.sort((a,b)=>a-b);
  let rest=.9*heights.reduce((sum,h)=>sum+h,0);
  return {tall:heights.find(h=>(rest-=h)<=0),ledges:ledges/rock};
}

test('Stone outcrops break up the nearest water across the width of the glass without replacing the channel',t=>{
  const {seat,scene:root,frame}=scene(t);
  const meshes=[];
  root.traverse(mesh=>{if(mesh.geometry?.attributes.pigment && mesh.geometry.attributes.hinge && mesh.material.uniforms?.skerryScale)meshes.push(mesh);});
  assert.ok(meshes.length>0);
  for(const [x,y,z,opening]of [[seat.x,seat.y,seat.z,125.83],[17.143,228.392,138.96,130.85]]){
    for(const yaw of [0,28]){
      const eye={x,y,z};
      frame(eye,yaw,opening,0,eye,7.61);
      const {peak,cover}=panels(eye,meshes);
      const front=cover.slice(6);
      assert.ok(Math.min(...front)>10,JSON.stringify({opening,yaw,peak,front}));
      assert.ok(Math.max(...front)<85);
      assert.ok(peak<17);
    }
  }
});

for(const [mode,group] of Object.entries({dial:'Day clock',day:'Hourly totals',map:'Weekly totals',city:'City blocks'})){
  test('The outer reef is fixed across lateral leans and clears the smallest '+mode+' readings',t=>{
    const chart=exhibit('heat');
    chart.heatView=mode;
    chart.items=chart.items.map(item=>({...item,value:0,state:'ready'}));
    const {frame,scene:root}=foldedWorld(t,chart,0);
    const shore=root.getObjectByName('Sounding rocks');
    const field=root.getObjectByName(group);
    assert.ok(shore && field);
    const ray=new T.Raycaster(),target=new T.Vector3(),m=new T.Matrix4();
    const mesh=new T.Mesh(shore.geometry,new T.MeshBasicMaterial({side:T.DoubleSide}));
    t.after(()=>mesh.material.dispose());
    for(const [x,y,z,opening]of [[0,150,680,90],[0,120,240,110],[-4.915,228.352,142.099,125.83]]){
      const seat={x,y,z};
      for(let yaw=0;yaw<360;yaw+=30){
        let fixed;
        for(const shift of [0,-90,90]){
          const eye={x:x+shift,y,z};
          frame(eye,yaw,opening,0,seat,7.61,false);
          assert.ok(field.count>0 && shore.visible && shore.scale.y>0);
          if(!fixed)fixed=shore.matrixWorld.clone();
          assert.deepEqual(shore.matrixWorld.elements,fixed.elements);
          mesh.matrixWorld.copy(shore.matrixWorld);
          ray.ray.origin.set(eye.x,eye.y,eye.z);
          for(let i=0;i<field.count;i++){
            field.getMatrixAt(i,m);
            target.set(0,.5,0).applyMatrix4(m).applyMatrix4(field.matrixWorld);
            ray.ray.direction.subVectors(target,ray.ray.origin);
            ray.far=ray.ray.direction.length()-.001;
            ray.ray.direction.normalize();
            assert.equal(ray.intersectObject(mesh,false).length,0,JSON.stringify({mode,i,yaw,eye}));
          }
        }
      }
    }
  });
}

test('The Atlantic store and boarding walk stand on the reef and stay between the moving boat lanes',t=>{
  const {scene:root}=scene(t);
  const shelf=root.getObjectByName('Sounding rocks').geometry;
  const {position:p,pigment:c,hinge}=shelf.attributes;
  let warm=0,outer=0,low=Infinity,high=0;
  const bounds=new T.Box3(),v=new T.Vector3();
  let wind=0;
  for(let i=0;i<p.count;i++){
    const kind=c.getW(i);
    v.fromBufferAttribute(p,i);
    const r=Math.hypot(v.x,v.z),drift=kind===6?hinge.getX(i)*.64:kind===1?hinge.getX(i)*.377:0;
    if(r<62){
      assert.ok(r-drift>52.4 && r+drift<58.98,'inner water '+r+' +/- '+drift);
    }else{
      assert.ok(r-drift>66.07 && r+drift<74.94,'outer water '+r+' +/- '+drift);
    }
    if(kind===5 && r<62)warm++;
    if(kind===7){
      bounds.expandByPoint(v);
      outer++;
      high=Math.max(high,v.y);
      low=Math.min(low,v.y);
    }
    if(kind===6 && r<62 && hinge.getX(i)>0)wind++;
  }
  assert.ok(outer>340 && warm>=16,'The waterfront is missing a working store or the light in its windows');
  assert.ok(high>12 && high<18 && low<=0 && bounds.getSize(v).length()>16);
  assert.ok(wind>8);
});

test('The front reef shows the seat broken faces and ledges for no more triangles than its old tall sides',t=>{
  const {frame,scene:root}=scene(t);
  const seat={x:-5,y:395,z:406};
  frame(seat,0,123.3,0,seat);
  const reef=root.getObjectByName('Sounding rocks');
  const {tall,ledges}=rockFaces(seat,reef);
  assert.ok(tall<=5.5,'A tenth of the rock on the glass is in unbroken sides taller than '+tall+' mm');
  assert.ok(ledges>.28,'Only '+(100*ledges).toFixed(1)+'% of the rock on the glass is top or ledge');
  assert.ok(reef.geometry.index.count/3<=12922);
});

test('The flags, the lamp and the boathouse stilts still stand on rock',t=>{
  const {scene:root}=scene(t);
  const {geometry}=root.getObjectByName('Sounding rocks');
  const {position,pigment}=geometry.attributes,at=geometry.index.array,feet=[];
  const v=new T.Vector3();
  for(let i=0;i<position.count;i++){
    if(pigment.getW(i)!==4)continue;
    v.fromBufferAttribute(position,i);
    const foot=feet.find(p=>Math.hypot(p.x-v.x,p.z-v.z)<1.5);
    if(!foot)feet.push(v.clone());
    else if(v.y<foot.y)foot.copy(v);
  }
  assert.equal(feet.length,3);
  const down=new T.Ray(new T.Vector3(),new T.Vector3(0,-1,0)),t3=new T.Triangle(),hit=new T.Vector3();
  function rockUnder(x,z){
    down.origin.set(x,40,z);
    let top=-Infinity;
    for(let j=0;j<at.length;j+=3){
      if(pigment.getW(at[j])!==0)continue;
      t3.setFromAttributeAndIndices(position,at[j],at[j+1],at[j+2]);
      if(down.intersectTriangle(t3.a,t3.b,t3.c,false,hit))top=Math.max(top,hit.y);
    }
    return top;
  }
  for(const foot of feet)assert.ok(rockUnder(foot.x,foot.z)>foot.y+1,'A pole ends in the air at '+foot.toArray());
  const angle=-31.78/55.5,[c,s]=[Math.cos(angle),Math.sin(angle)];
  const stilts=[-2,-1,0,1,2].flatMap(j=>[-1.45,1.45].map(z=>rockUnder(c*2.86*j+s*(55.5+z),c*(55.5+z)-s*2.86*j)));
  assert.ok(stilts.filter(y=>y>1).length>=8,'The boathouse stands in open water: '+stilts);
});

test('Every rock corner carries the open sky above it, so crevices are darker than free tops',t=>{
  const {scene:root}=scene(t);
  for(const name of ['Sounding rocks','Puffin ledges']){
    const {position,pigment,normal}=root.getObjectByName(name).geometry.attributes;
    const mean=list=>list.reduce((a,b)=>a+b,0)/list.length,feet=[],tops=[],all=[];
    for(let i=0;i<position.count;i++){
      if(pigment.getW(i)!==0)continue;
      const open=pigment.getX(i),y=position.getY(i);
      all.push(open);
      if(y<0)feet.push(open);
      if(y>5&&normal.getY(i)>.85)tops.push(open);
    }
    assert.ok(Math.min(...all)>0&&Math.max(...all)<=1,name);
    assert.ok(mean(tops)>.7&&mean(feet)<.5*mean(tops),name+' tops '+mean(tops)+' feet '+mean(feet));
    assert.ok(all.filter(open=>open<.35).length>.05*all.length,name+' has no dark crevice');
  }
});

function wallLight(shader) {
  const lit=functionSource(shader,'main').replace('void main()','vec3 lit()').replace(/gl_FragColor=vec4\(color,1\.\);[^}]*/,'return color;');
  const unit=v=>v.map(x=>x/Math.hypot(...v));
  const cross=([a,b,c],[d,e,f])=>[b*f-c*e,c*d-a*f,a*e-b*d];
  const flat=step=>v=>v.length===3?step:[0,0];
  const natives={normalize:unit,cross,dFdx:flat([.06,0,0]),dFdy:flat([0,.06,0]),textureGrad:texel=>texel,exp2:x=>2**x};
  const still={ridge:[0,0,1],hingeSeat:[40,40],perspective:[-5,395,406],sun:[.31,.83,.46],sweepAngle:0,skerryScale:1,
    castAxis:[0,0,0,0],castShape:[0,0,0,0],castShift:[0,0],gl_FrontFacing:true};
  return state=>{
    const color=program([functionSource(shader,'towerShadow'),lit],{...still,...state},natives).call('lit',[]);
    return .2126*color[0]+.7152*color[1]+.0722*color[2];
  };
}

const hours=[[0,0],[.2,.8],[.5,1],[1,0]];
const grains=[[[.1,.1,.1],[.5,.5,1]],[[.23,.23,.23],[.42,.6,.9]],[[.45,.45,.45],[.6,.38,.9]]];
const standing={rock:[.8,.45,.5,0],stilt:[.127,.048,.021,7],pole:[.143,.07,.029,4]};

for(const [name,hue] of Object.entries(standing)){
  const shades=t=>{
    const light=wallLight(scene(t).scene.getObjectByName('Sounding rocks').material.fragmentShader);
    return hours.flatMap(([daylight,twilight])=>grains.flatMap(([rock,stoneNormal])=>[0,.7,1.4,2.1,3.3].map(seconds=>
      y=>light({p:[2.3,y,58],hue,rock,stoneNormal,daylight,twilight,seconds}))));
  };
  test('A '+name+' ends dark in the sea and never carries a line of light along its foot',t=>{
    for(const at of shades(t)){
      const side=at(4.5),foot=[-1.6,-1.1,-.6,-.1,.4,.9,1.4,1.9,2.4].map(at);
      assert.ok(foot[1]<.06*side,'The lower end stays visible: '+foot[1]/side+' of the side');
      for(let i=1;i<foot.length;i++)assert.ok(foot[i]>=foot[i-1]-.02*side,'A bright line at the foot: '+foot.map(v=>(v/side).toFixed(2)));
      assert.ok(foot.at(-1)<1.02*side);
    }
  });
}

test('The dark foot leaves a stilt and a pole above the swell in full light',t=>{
  const light=wallLight(scene(t).scene.getObjectByName('Sounding rocks').material.fragmentShader);
  for(const hue of [standing.stilt,standing.pole])for(const [daylight,twilight] of hours){
    const at=y=>light({p:[2.3,y,58],hue,rock:[0,0,0],stoneNormal:[.5,.5,1],daylight,twilight,seconds:0});
    assert.ok(Math.abs(at(2.2)/at(6)-1)<.02);
  }
});
