import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { compileProgram } from '../../scripts/hologram/metal/compile.mjs';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { defaults, marginInset } from '../hologram/projection.js';
import { createWorld } from '../hologram/stage.js';
import { alley } from '../hologram/worlds/alley.js';
import { HERO_LEAVES, sampleHeroLeaf } from '../hologram/worlds/kyoto-maples.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { lanes, stepRoute } from '../hologram/worlds/promenade.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { streetPoint } from '../hologram/worlds/kyoto-site.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { walkers } from './fixtures/hologram-walkers.mjs';
import { exhibit } from './browser/optics/samples.js';
import { functionSource, program } from './glsl-float.mjs';

const values=['13.2%','$12,745.95 USD','41 h 59 min','Unavailable','2,508,900,010 tokens'];
const data=values.map((text,i)=>({id:'info-'+i,label:['Balance','Estimated cost','Time until reset','Account status','Total tokens'][i],text}));

function openStage(t,selected=2,style='cinematic'){
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:748};
  let scene,passes;
  const stage=createWorld({
    init(root){scene=root;},
    textures:{acquire:()=>null,dispose(){}},
    measure:()=>size,
    label:(text,w,h)=>{
      const m=new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()}));
      m.userData.text=text;
      return m;
    },
    begin(_,v){passes=v;},draw(){},reflect(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  stage.resize();
  stage.set({kind:'deck',id:'info-kpis',items:data},data[selected].id,style,true,'entry');
  return {stage,scene,size,get passes(){return passes;}};
}

function projectStreet(point,vista,root,camera){
  const p=streetPoint(point.clone(),vista).applyMatrix4(root.matrixWorld);
  return p.project(camera);
}

test('budgets, reflection layers, 7-pointed leaf star cutout and Metal compilation all pass',t=>{
  const {stage,scene}=openStage(t);
  const cfg={...defaults,mode:'duo',auto:true,tabletop:true,angle:134.06,stripMm:6,seat:{x:0,y:314,z:223},bendRadius:3.1*360/(45.94*Math.PI)};
  stage.frame(cfg,{x:0,y:314,z:223},1,6.2,true,16,{angle:0});
  scene.updateMatrixWorld(true);
  const root=scene.children[0].children[0];
  let draws=0,tris=0;
  root.traverse(node=>{
    if(!node.isMesh) return;
    draws++;
    tris+=node.geometry.index.count/3*(node.geometry.instanceCount??node.count??1);
  });
  assert.ok(draws<40,`draws=${draws}`);
  assert.ok(tris<121500,`tris=${tris}`);
  for(const name of ['Japanese maple boughs','Autumn maples','Fallen and drifting momiji']){
    assert.equal(root.getObjectByName(name).layers.isEnabled(reflections),true,name);
  }
  const drift=root.getObjectByName('Fallen and drifting momiji');
  assert.equal(drift.count,486);
  assert.match(drift.material.vertexShader,/cameraPosition\.y<0\./);
  const petal=drift.material.uniforms.leaves.value.image;
  let lobes=0,prev=0;
  for(let k=0;k<240;k++){
    const a=-Math.PI*.2+k*Math.PI*1.4/239;
    const px=Math.round(128+Math.cos(a)*68),py=Math.round(112+Math.sin(a)*68);
    const idx=(px+256*py)*4;
    const hit=petal.data[idx+3]>128&&petal.data[idx+1]>20?1:0;
    if(hit&&!prev) lobes++;
    prev=hit;
  }
  assert.equal(lobes,7,`petal lobes=${lobes}`);
  let innerG=0,innerN=0,outerG=0,outerN=0;
  for(let y=0;y<256;y++) for(let x=0;x<256;x++){
    const idx=(x+256*y)*4;
    if(petal.data[idx+3]<200||petal.data[idx+1]<20) continue;
    const r=Math.hypot(x-128,y-112);
    if(r<38){innerG+=petal.data[idx+1];innerN++;}
    else if(r>62){outerG+=petal.data[idx+1];outerN++;}
  }
  assert.ok(outerG/outerN>innerG/innerN+24,'golden edge gradient');
  const compiled=new Set();
  for(const name of ['Japanese maple boughs','Autumn maples','Fallen and drifting momiji','Rain polished flagstones','Rain across Gion','Chochin haloes']){
    const mesh=root.getObjectByName(name);
    const prog=programFor(mesh);
    if(compiled.has(prog.key)) continue;
    compiled.add(prog.key);
    const out=compileProgram(prog);
    assert.ok(out.source.includes(`[[host_name("${prog.key}_v")]]`));
    assert.ok(out.source.includes(`[[host_name("${prog.key}_f")]]`));
  }
});

test('asymmetrical near maple bough clears roofs, stand cylinder and pagoda while casting street shade',t=>{
  t.after(()=>scenerySource(undefined));
  const archive=bakeScenery(()=>{
    const root=new THREE.Group(),clock={value:0};
    const lights=Array.from({length:5},(_,i)=>new THREE.Vector4(i*14-28,1.4,1,18.9));
    alley({root,style:'cinematic',phase:{time:clock},exhibit:{items:lights},prepareView(){}},lights);
    return root;
  });
  installScenery(archive.directory,(start,size)=>new Uint8Array(archive.bytes.subarray(start,start+size)));
  const root=new THREE.Group(),clock={value:0};
  const lights=Array.from({length:5},(_,i)=>new THREE.Vector4(i*14-28,1.4,1,18.9));
  alley({root,style:'cinematic',phase:{time:clock},exhibit:{items:lights},prepareView(){}},lights);
  const boughs=root.getObjectByName('Japanese maple boughs');
  const maples=root.getObjectByName('Autumn maples');
  const pos=boughs.geometry.attributes.position;
  let leftInward=-99,rightInward=99;
  for(let i=0;i<pos.count;i++){
    const x=pos.getX(i),y=pos.getY(i),z=pos.getZ(i);
    if(z>-54&&y>14){
      if(x<0) leftInward=Math.max(leftInward,x);
      if(x>0) rightInward=Math.min(rightInward,x);
    }
    if(z>-52) assert.ok(Math.hypot(x,z)>=46.4,`bough invades stand at ${x},${y},${z}`);
  }
  assert.ok(leftInward>-5,`left bough reach=${leftInward}`);
  assert.ok(rightInward>14,`right asymmetry=${rightInward}`);
  const m=new THREE.Matrix4(),v=new THREE.Vector3();
  const maturity=Array.from({length:6},()=>[0,0]);
  let heroClusterCount=0;
  for(let i=0;i<maples.count;i++){
    maples.getMatrixAt(i,m);
    assert.ok(v.setFromMatrixScale(m).x<3.8);
    v.setFromMatrixPosition(m);
    if(v.z>-53&&v.x>-32&&v.x<2&&v.y>14&&v.y<45) heroClusterCount++;
    const strip=Math.floor((v.x+32)/5);
    if(strip>=0 && strip<maturity.length && v.z>-54 && v.y>14 && v.y<42) maturity[strip][v.y<28?0:1]++;
    for(const cx of [-.5,.5]) for(const cy of [-.5,.5]){
      const corner=new THREE.Vector3(cx,cy,0).applyMatrix4(m);
      assert.ok(corner.z<-14);
    }
  }
  for(const [i,[lower,upper]] of maturity.entries()) {
    assert.ok(lower>=10 && upper>=15,`thin canopy at section ${i}: ${lower} lower, ${upper} upper clusters`);
  }
  assert.ok(heroClusterCount>=90,`hero clusters=${heroClusterCount}`);
  const shadow=maples.material.uniforms.shadowHeights.value.image;
  let streetShade=0;
  for(let x=-22;x<=6;x+=2) for(let z=-68;z<=-44;z+=2){
    const u=Math.floor((x+64)*3),w=Math.floor((z+141)*3);
    if(shadow.data[u+shadow.width*w]/4>12) streetShade++;
  }
  assert.ok(streetShade>=25,`streetShade=${streetShade}`);
  for(const mesh of root.children){
    mesh.geometry.dispose();
    mesh.material.dispose();
    mesh.dispose?.();
  }
});

test('hero maple leaves are deterministic, launch from near bough, clear umbrellas and sync ripples at t=0 and t=6.2',t=>{
  const {stage,scene}=openStage(t);
  const cfg={...defaults,mode:'duo',auto:true,tabletop:true,angle:134.06,stripMm:6,seat:{x:0,y:314,z:223},bendRadius:3.1*360/(45.94*Math.PI)};
  stage.frame(cfg,{x:0,y:314,z:223},1,6.2,true,16,{angle:0});
  scene.updateMatrixWorld(true);
  const root=scene.children[0].children[0];
  const boughs=root.getObjectByName('Japanese maple boughs').geometry.attributes.position;
  const flagstones=root.getObjectByName('Rain polished flagstones').material.fragmentShader;
  const mirror=root.getObjectByName('Fallen and drifting momiji').material.vertexShader;
  assert.equal(mirror.match(/if\(cameraPosition\.y<0\.\) d\*=smoothstep\(0\.,\.65,air\);/g)?.length,2);
  for (let i=0;i<HERO_LEAVES.length;i++) {
    const row=HERO_LEAVES[i],clock=row[6]*(1+row[8]-row[7]);
    let previous=1;
    for (let frame=-60;frame<=0;frame++) {
      const {air}=sampleHeroLeaf(i,clock+frame/120);
      const reflection=THREE.MathUtils.smoothstep(air,0,.65)**2;
      assert.ok(reflection<=previous && previous-reflection<.135);
      previous=reflection;
    }
    assert.equal(previous,0);
  }
  const canopy=root.getObjectByName('Autumn maples').material;
  root.traverse(node=>{
    for(const shader of [node.material?.vertexShader,node.material?.fragmentShader]){
      if(!shader) continue;
      for(const [call,lo,hi] of shader.matchAll(/\bsmoothstep\(\s*(-?[.\d]+)\s*,\s*(-?[.\d]+)\s*,/g)){
        assert.ok(Number(lo)<Number(hi),node.name+' uses unordered edges in '+call);
      }
    }
  });
  assert.doesNotMatch(canopy.vertexShader+canopy.fragmentShader,/smoothstep\(-4\.,-40\./);
  assert.match(canopy.vertexShader+canopy.fragmentShader,/1\.-smoothstep\(-40\.,-4\.,p\.z\)/);
  const splash=flagstones.match(/leafRipple\([^}]+/)[0];
  assert.match(splash,/exp\(-crest\*crest\)/);
  assert.doesNotMatch(splash,/pow\((?!age,)/);
  for(let i=0;i<HERO_LEAVES.length;i++){
    const [x0,y0,z0,x1,y1,z1,per,ph,fl]=HERO_LEAVES[i];
    let minDist=Infinity;
    for(let j=0;j<boughs.count;j++){
      minDist=Math.min(minDist,Math.hypot(boughs.getX(j)-x0,boughs.getY(j)-y0,boughs.getZ(j)-z0));
    }
    assert.ok(minDist<0.45,`hero ${i} launch dist=${minDist}`);
    assert.ok(flagstones.includes(`leafRipple(p,vec2(${x1},${z1}),float(${per}),float(${ph}),float(${fl}),clock,aa,water)`),`ripple sync ${i}`);
    const a=sampleHeroLeaf(i,6.2),b=sampleHeroLeaf(i,6.2);
    assert.deepEqual(a,b);
    const landTime=(fl-ph+1)*per;
    const pre=sampleHeroLeaf(i,landTime-.05);
    const at=sampleHeroLeaf(i,landTime+.02);
    const linger=sampleHeroLeaf(i,landTime+2.5);
    assert.equal(pre.landed,false);
    assert.equal(at.landed,true);
    assert.equal(at.ripple,true);
    assert.ok(Math.hypot(at.x-x1,at.z-z1)<1e-6);
    assert.ok(Math.abs(at.y-y1)<1e-6);
    assert.equal(linger.landed,true);
    assert.ok(linger.fade>.8);
  }
  const reach=walkers(false).people.map(({cover})=>Math.max(...cover.map(v=>Math.hypot(v.position[0],v.position[2]))));
  assert.ok(Math.min(...reach)>.6);
  const o=new THREE.Vector4(),g=new THREE.Vector4();
  for(let step=0;step<1200;step++){
    const time=step*.1;
    for(let i=0;i<HERO_LEAVES.length;i++){
      const lf=sampleHeroLeaf(i,time);
      assert.ok(lf.y>=0.0419);
      if(lf.y>9.2) continue;
      for(const [k,plan] of lanes[0].entries()){
        stepRoute(plan,false,time,o,g);
        const umbR=reach[k]*plan[4]+0.6;
        const dx=lf.x-o.x,dz=lf.z-o.y;
        assert.ok(Math.hypot(dx,dz)>umbR,`hero ${i} hits umbrella at t=${time.toFixed(1)}`);
      }
    }
  }
  for(const time of [0,6.2]){
    const states=HERO_LEAVES.map((_,i)=>sampleHeroLeaf(i,time));
    assert.ok(states.filter(s=>!s.landed&&s.air>.5).length>=2,`mid-flight at t=${time}`);
    assert.ok(states.filter(s=>s.ripple&&s.age>.05&&s.age<.85).length>=1,`active ripple at t=${time}`);
    assert.ok(states.filter(s=>s.landed&&s.age>=.85&&s.fade>.5).length>=1,`lingering leaf at t=${time}`);
  }
});

test('small folded Duo, standard Duo, yaw and close-up keep bough, leaves and labels coherent with no clipping or interpenetration',t=>{
  const setups=[
    ['smallDuo',{...defaults,mode:'duo',auto:true,tabletop:true,widthMm:80,heightMm:95,angle:120,stripMm:6,seat:{x:0,y:260,z:350},bendRadius:3.1*360/(60*Math.PI)},{x:0,y:260,z:350}],
    ['stdDuo',{...defaults,mode:'duo',auto:true,tabletop:true,angle:134.06,stripMm:6,seat:{x:0,y:314,z:223},bendRadius:3.1*360/(45.94*Math.PI)},{x:0,y:314,z:223}],
    ['duo105',{...defaults,mode:'duo',angle:105,stripMm:0},{x:0,y:260,z:350}],
    ['flat',{...defaults,mode:'flat'},{x:0,y:260,z:350}],
  ];
  for(const sel of [0,2,4]){
    const view=openStage(t,sel);
    const {stage,scene}=view;
    for(const [name,cfg,eye] of setups){
      for(const time of [0,6.2]){
        stage.frame(cfg,eye,1,time,true,500,{angle:0,inspect:false});
        scene.updateMatrixWorld(true);
        const root=scene.children[0].children[0];
        const vista=scene.getObjectByName('Rain polished flagstones').material.uniforms.vista.value;
        const lamps=[];
        scene.traverse(n=>{if(n.name==='Silk lantern') lamps.push(n);});
        const lampBoxes=lamps.map(l=>{
          const b=new THREE.Box3().setFromObject(l),loc=new THREE.Box3();
          for(const x of [b.min.x,b.max.x]) for(const y of [b.min.y,b.max.y]) for(const z of [b.min.z,b.max.z])
            loc.expandByPoint(root.worldToLocal(new THREE.Vector3(x,y,z)));
          return loc;
        });
        for(let step=0;step<240;step++){
          const ts=step*.08;
          for(let i=0;i<HERO_LEAVES.length;i++){
            const lf=sampleHeroLeaf(i,ts);
            const pt=new THREE.Vector3(lf.x,lf.y,lf.z);
            const placed=streetPoint(pt.clone(),vista);
            for(const box of lampBoxes){
              assert.equal(box.containsPoint(placed),false,`projected hero ${i} enters lantern in ${name} sel=${sel} t=${ts.toFixed(2)}`);
              assert.equal(box.containsPoint(pt),false,`hero ${i} enters lantern in ${name} sel=${sel} t=${ts.toFixed(2)}`);
            }
          }
        }
        if(sel===2&&(name==='smallDuo'||name==='stdDuo')){
          const p0=view.passes[0].camera,p1=view.passes[1].camera;
          const boughMid=projectStreet(new THREE.Vector3(-18.6,30.8,-47.4),vista,root,p0);
          const boughTip=projectStreet(new THREE.Vector3(-3.2,24.4,-50.8),vista,root,p0);
          const boughHigh=projectStreet(new THREE.Vector3(-7.6,38.4,-50.6),vista,root,p0);
          for(const pt of [boughMid,boughTip,boughHigh]){
            assert.ok(Math.abs(pt.x)<.92&&pt.y>-.82&&pt.y<.82,`${name} bough clip ${pt.toArray()}`);
          }
          const lampRects=lamps.map(l=>{
            const r=new THREE.Box2(),pr=new THREE.Vector3();
            l.traverse(({geometry,matrixWorld})=>{
              const outline=geometry?.attributes.position;
              for(let i=0;i<(outline?.count??0);i++){
                pr.fromBufferAttribute(outline,i).applyMatrix4(matrixWorld).project(p0);
                r.expandByPoint(new THREE.Vector2(pr.x,pr.y));
              }
            });
            return r;
          });
          let visibleFloorHero=0,visibleAirHero=0,unoccludedAir=0,visibleRipple=0;
          for(let i=0;i<HERO_LEAVES.length;i++){
            const lf=sampleHeroLeaf(i,time);
            const pos=new THREE.Vector3(lf.x,lf.y,lf.z);
            const pr0=projectStreet(pos,vista,root,p0);
            const pr1=projectStreet(pos,vista,root,p1);
            const onFloor=Math.abs(pr1.x)<.92&&pr1.y>-.92&&pr1.y<.98;
            if(lf.landed&&onFloor) visibleFloorHero++;
            if(lf.ripple&&lf.age>.05&&lf.age<.85&&onFloor) visibleRipple++;
            if(!lf.landed&&lf.air>.4){
              const onTop=Math.abs(pr0.x)<.92&&pr0.y>-.98&&pr0.y<.92;
              if(onTop||onFloor) visibleAirHero++;
              const blocked=onTop&&lampRects.some(r=>r.containsPoint(new THREE.Vector2(pr0.x,pr0.y)));
              if((onTop&&!blocked)||onFloor) unoccludedAir++;
            }
          }
          assert.ok(visibleFloorHero>=2,`${name} t=${time} floor heroes=${visibleFloorHero}`);
          assert.ok(visibleRipple>=1,`${name} t=${time} visible ripples=${visibleRipple}`);
          assert.ok(visibleAirHero>=2,`${name} t=${time} air heroes=${visibleAirHero}`);
          assert.ok(unoccludedAir>=2,`${name} t=${time} unoccluded air=${unoccludedAir}`);
        }
      }
      if(sel===2&&name==='stdDuo'){
        for(const yaw of [0,45,90,180,270]){
          for(const inspect of [false,true]){
            stage.frame(cfg,eye,1,6.2,true,500,{angle:yaw*Math.PI/180,inspect});
            scene.updateMatrixWorld(true);
            const lamps=[];
            scene.traverse(n=>{if(n.name==='Silk lantern') lamps.push(n);});
            for(const [li,l] of lamps.entries()){
              const c=l.children[1].getWorldPosition(new THREE.Vector3());
              const pr=c.clone().project(view.passes[0].camera);
              assert.ok(Math.abs(pr.x)<1&&Math.abs(pr.y)<1,`lantern ${li} offscreen yaw=${yaw} inspect=${inspect}`);
            }
          }
        }
      }
    }
  }
});

function attachmentPoints(boughs) {
  const p=boughs.geometry.attributes.position;
  const v=i=>new THREE.Vector3().fromBufferAttribute(p,i);
  const stems=36, stop=p.count-12*stems;
  const wood=[];
  for(let i=0;i<stop;i++){
    for(const n of [3,4,7]){
      if(i+n*4>stop||!v(i).equals(v(i+n*4-1))) continue;
      const start=new THREE.Vector3(),end=new THREE.Vector3();
      let continuous=true;
      for(let j=0;j<n;j++){
        const a=i+j*4,k=i+((j+1)%n)*4;
        if(!v(a+3).equals(v(k))||!v(a+2).equals(v(k+1))) continuous=false;
        start.add(v(a));
        end.add(v(a+1));
      }
      if(continuous) wood.push(new THREE.Line3(start.divideScalar(n),end.divideScalar(n)));
    }
  }
  const gaps=[];
  for(let i=stop;i<p.count;i+=12){
    const stem=v(i).add(v(i+4)).add(v(i+8)).divideScalar(3);
    gaps.push(Math.min(...wood.map(line=>line.closestPointToPoint(stem,true,new THREE.Vector3()).distanceTo(stem))));
  }
  return gaps;
}

test('Maple leaves blow in over the top of the border of the folded phone and over both its sides and settle on it, while the leaves that lie in the street stay inside',t=>{
  const phone={widthMm:110.93,heightMm:157.72,reference:'margin'},half=phone.widthMm*(.5-marginInset),tall=phone.heightMm/2,upper=tall-phone.widthMm*marginInset;
  const {scene,frame,display}=foldedWorld(t,exhibit('deck'),0,'cinematic',phone);
  frame({x:0,y:260,z:350});
  const leaves=scene.getObjectByName('Fallen and drifting momiji'),wind=leaves.getObjectByName('Momiji on the wind');
  const {vertexShader,uniforms}=leaves.material;
  assert.ok(wind.userData.crosses && !leaves.userData.crosses);
  assert.equal(wind.geometry,leaves.geometry);
  assert.equal(wind.material.uniforms,uniforms);
  assert.equal(wind.material.vertexShader,vertexShader);
  assert.equal(wind.instanceMatrix.array.buffer,leaves.instanceMatrix.array.buffer);
  const place=new THREE.Matrix4(),lying=[],airborne=[];
  for(let i=0;i<leaves.count;i++){
    leaves.getMatrixAt(i,place);
    (place.elements[13]>1 ? airborne : lying).push(place.elements.slice(12,15));
  }
  assert.equal(wind.count,airborne.length);
  assert.ok(lying.length>460 && airborne.length>HERO_LEAVES.length);
  const {call}=program([functionSource(vertexShader,'falling')]);
  const onScreen=point=>{
    try{
      const [u,v]=display(streetPoint(point,uniforms.vista.value).applyMatrix4(leaves.matrixWorld));
      return [(u-.5)*phone.widthMm,(.5-v)*phone.heightMm];
    } catch{ return [Infinity,Infinity]; }
  };
  const moments=[],sides={left:0,right:0,top:0};
  let settled=0;
  for(let time=0;time<=120;time+=.5){
    let over=0;
    for(const seed of airborne.slice(HERO_LEAVES.length)){
      const [x,y,z,u]=call('falling',[seed,time]),[seen,height]=onScreen(new THREE.Vector3(x,y,z));
      assert.ok([x,y,z,u].every(Number.isFinite));
      if(u>.04 && Math.abs(seen)<half && height>upper+1 && height<tall) sides.top++;
      if(u<.06 || u>.95 || Math.abs(seen)<half+1 || Math.abs(seen)>phone.widthMm/2) continue;
      over++;
      sides[seen<0 ? 'left' : 'right']++;
      if(u>.74) settled++;
    }
    moments.push(over);
  }
  const some=moments.filter(count=>count>0).length;
  assert.ok(some>.9*moments.length,`${some} of ${moments.length} moments`);
  assert.ok(Math.max(...moments)<=7,`${Math.max(...moments)} at once`);
  assert.ok(sides.left>60 && sides.right>60 && sides.top>20 && settled>60,JSON.stringify({...sides,settled}));
});

test('The folded phone carries the airborne maple leaves over its border with a drawing of their own, and the upright window, which already draws every solid there, draws them once',t=>{
  const {stage,scene}=openStage(t),wind=scene.getObjectByName('Momiji on the wind');
  const folded={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,reference:'margin',seat:{x:0,y:260,z:350}};
  const upright={...defaults,mode:'flat',window:true,auto:true,tabletop:true,widthMm:290.53,heightMm:188.84,eyeY:0,eyeZ:550,reference:'margin',seat:{x:0,y:0,z:550}};
  for(const [config,shown] of [[folded,true],[upright,false],[folded,true]]){
    stage.frame(config,config.seat,1,12,true,16,{angle:0});
    assert.equal(wind.visible,shown);
  }
});

test('Every small spray grows from the center of the real bent maple branch',t=>{
  const {scene}=openStage(t);
  const gaps=attachmentPoints(scene.getObjectByName('Japanese maple boughs'));
  assert.ok(Math.max(...gaps)<1e-5);
});

test('A falling maple blade clears the stone through its last turn and settles on the ripple',t=>{
  const {scene}=openStage(t);
  const leaf=scene.getObjectByName('Fallen and drifting momiji');
  const p=leaf.geometry.attributes.position;
  const src=leaf.material.vertexShader;
  const [,lo,hi]=src.match(/settle=1\.-smoothstep\(([\d.]+),([\d.]+),s\)/);
  const start=Number(lo),end=Number(hi);
  const spinEnd=Number(src.match(/sp\*6.283185\*smoothstep\(\.08,([.\d]+),s\)/)[1]);
  const tilt=Number(src.match(/sin\(age\*15\.\)\*\(1\.-air\)\*([.\d]+)/)[1]);
  assert.match(src,/sway=settle\*settle\*smoothstep/);
  const {sin,cos,PI}=Math;
  let low=Infinity;
  for(const [index,[x0,,z0,,,,period,phase,fall,spin,scale]] of HERO_LEAVES.entries()){
    for(let cycle=1;cycle<=6;cycle++){
      const impact=(cycle+fall-phase)*period;
      for(let k=-450;k<=220;k++){
        const time=impact+k/240;
        const {air,s,fade,y}=sampleHeroLeaf(index,time);
        const gust=sin(.86*time+.06*x0+.08*z0);
        const arc=s*15+phase*2*PI+time*.45*spin;
        const age=Math.max(k/240,0);
        const rock=Math.exp(-age*2.6)*sin(age*15)*(1-air)*tilt;
        const sway=(1-THREE.MathUtils.smoothstep(s,start,end))**2;
        const roll=(.88*sin(arc)+.26*gust)*sway+rock;
        const pitch=(.62*cos(arc*1.18)+.34*sin(2*arc))*sway+spin*2*PI*THREE.MathUtils.smoothstep(s,.08,spinEnd)+rock*.6;
        for(let i=0;i<p.count;i++){
          const rise=sin(roll)*p.getX(i)+cos(roll)*p.getY(i)*(.24+.76*air);
          const h=y+scale*fade*(cos(pitch)*rise-sin(pitch)*p.getZ(i));
          low=Math.min(low,h);
          if(k===0&&i===1) assert.ok(Math.abs(h-.042)<1e-4);
        }
      }
    }
  }
  assert.ok(low>0,'lowest leaf '+low);
});
