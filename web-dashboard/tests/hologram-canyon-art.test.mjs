import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { inflateRawSync } from 'node:zlib';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { canyon } from '../hologram/worlds/canyon.js';
import { assembly, createWorld } from '../hologram/stage.js';
import { createProjection, defaults, fitScale, landscapeScale } from '../hologram/projection.js';
import { firmament } from '../hologram/worlds/firmament.js';

function scene(t) {
  const items = Array.from({length:9},(_,at)=>[46,.01,53.99].map((value,row)=>({
    at, row, value, id:at+'-'+row, label:'Day '+at, state:'measured',
  }))).flat();
  const root = new THREE.Group(), cleanup = [], time = {value:0};
  canyon({
    root, phase:{time}, style:'cinematic', selected:'3-1', exhibit:{items,max:100,id:'daily'},
    color:()=> '#259de8', label:()=>new THREE.Mesh(new THREE.PlaneGeometry(6,2)),
    animate:fn=>fn(1), tick:fn=>fn(0), pick:()=>{}, release:fn=>cleanup.push(fn),
  });
  t.after(()=>{
    const resources = new Set(root.children.flatMap(node=>[node.geometry,node.material]));
    resources.forEach(resource=>resource.dispose());
    cleanup.forEach(fn=>fn());
  });
  return {root,time};
}

test('wind-carved necks and caps vary by day and the thin bed shares both rock contours',t=>{
  const {root} = scene(t);
  const profiles = new Set();
  for (const node of root.children.filter(node=>node.name==='Navajo sandstone')) {
    const {position,stone,occlusion} = node.geometry.attributes;
    const rings = new Map();
    for (let i=0;i<position.count;i++) {
      const y = position.getY(i);
      if (!rings.has(y)) rings.set(y,[[],[],[]]);
      rings.get(y)[stone.getX(i)].push([position.getX(i),position.getZ(i)]);
      assert.ok(occlusion.getX(i)>0 && occlusion.getX(i)<=1);
    }
    for (const [i,total] of [46,46.01].entries()) {
      const layers = rings.get(Math.fround(.35*total));
      assert.ok(layers[i].length>2);
      assert.deepEqual(layers[i],layers[i+1]);
    }
    const widths = [...rings.values()].map(layers=>{
      const xs = layers.flat().map(([x])=>x);
      return Math.max(...xs)-Math.min(...xs);
    });
    const neck = Math.min(...widths.slice(0,-2));
    assert.ok(Math.max(...widths.slice(-4))>neck+.2);
    profiles.add(widths.map(w=>Math.round(w*2)).join(','));
  }
  assert.equal(profiles.size,9);
});

test('solid scenery stays below sightlines to the survey from every side of the basin',t=>{
  const {root} = scene(t);
  for (const name of ['Painted dunes','Painted cliffs','Yucca and scree']) {
    const mesh = root.getObjectByName(name);
    assert.equal(mesh.userData.light,true);
    const {position} = mesh.geometry.attributes;
    for (let i=0;i<position.count;i++) {
      const dx = Math.max(0,Math.abs(position.getX(i))-36);
      const dz = Math.max(0,Math.abs(position.getZ(i))-14);
      assert.ok(position.getY(i)<.31*Math.hypot(dx,dz),name+' vertex '+i);
    }
  }
  const {position,normal} = root.getObjectByName('Painted cliffs').geometry.attributes;
  const banks = new Set();
  for (let i=0;i<position.count;i++) {
    if (position.getY(i)<6 || Math.abs(normal.getY(i))>.35) continue;
    const x = position.getX(i), z = position.getZ(i);
    banks.add([Math.sign(x),Math.sign(z),Math.hypot(x,z)>100].join(','));
  }
  assert.equal(banks.size,8);
});

test('bent wind sheets share a single clock, noise map and transparent draw',t=>{
  const {root,time} = scene(t);
  const wind = root.getObjectByName('Crosswind');
  const {position,seed} = wind.geometry.attributes;
  const sheets = new Map();
  for (let i=0;i<position.count;i++) {
    if (!sheets.has(seed.getX(i))) sheets.set(seed.getX(i),new Set());
    sheets.get(seed.getX(i)).add(position.getZ(i));
  }
  assert.ok(sheets.size>1);
  for (const depths of sheets.values()) assert.ok(depths.size>4);
  assert.equal(wind.material.uniforms.time,time);
  assert.equal(wind.material.forceSinglePass,true);
  assert.equal(wind.material.depthWrite,false);
  const grain = wind.material.uniforms.grain.value;
  for (const name of ['Navajo sandstone','Painted dunes','Painted cliffs']) {
    assert.equal(root.getObjectByName(name).material.uniforms.grain.value,grain);
  }
  const decor = root.children.filter(mesh=>mesh.userData.light);
  assert.equal(decor.filter(mesh=>mesh.name==='Crosswind').length,1);
  assert.ok(decor.reduce((sum,{geometry})=>sum+Math.min((geometry.index||geometry.attributes.position).count,geometry.drawRange.count)/3,0)<32000);
});

function survey(t,gaps=false) {
  const items = Array.from({length:9},(_,at)=>(gaps && at%3===0 ? [null,null,null] : [31,at%2 ? 0 : null,31]).map((value,row)=>({
    at, row, value, id:at+'-'+row, label:'Dec '+(at+1), state:value===null ? 'unavailable' : 'measured',
    stackTotal:gaps && at%3===0 ? undefined : '$62.00',
  }))).flat();
  const rig = assembly({id:'daily',kind:'stack',items,max:100},'3-0','cinematic',true,(text,w,h,options)=>{
    const mat = new THREE.MeshBasicMaterial({map:new THREE.Texture()});
    const plate = new THREE.Mesh(new THREE.PlaneGeometry(w,h),mat);
    plate.userData = {text,secondary:options.secondary};
    return plate;
  });
  const sky = firmament({});
  const world = new THREE.Group();
  world.add(rig.root);
  let disposed = 0;
  rig.sky.addEventListener('dispose',()=>disposed++);
  t.after(()=>{
    sky.restore();
    sky.group.geometry.dispose();
    sky.group.material.dispose();
    rig.dispose();
    assert.equal(disposed,1);
  });
  function view(folded,overviewEye) {
    const [width,height] = folded ? [1252,1780] : [960,1280];
    const projection = createProjection();
    const passes = projection.update({
      width,height,bufferWidth:width,bufferHeight:height,config:{mode:folded?'duo':'flat'},eye:overviewEye,
      framing:{kind:'stack',points:rig.points,top:0,bottom:height},
    });
    const eye = passes[0].camera.position;
    const scale = overviewEye ? landscapeScale({mode:'duo'},rig,{height,bottom:height}) : fitScale();
    world.scale.setScalar(folded ? scale : 1);
    rig.phase.folded = folded;
    sky.set(rig,0,true,folded);
    assert.equal(sky.group.material,rig.sky);
    function frame(time,enabled=true) {
      rig.phase.enabled = enabled;
      rig.phase.time.value = enabled ? time : 0;
      rig.tick();
      rig.prepareView(eye);
      world.updateMatrixWorld(true);
    }
    frame(0);
    function project(point) {
      const pass = passes[folded && point.y*eye.z<point.z*eye.y ? 1 : 0];
      const clip = point.clone().project(pass.camera);
      return new THREE.Vector2((1+clip.x)*width/2,height-pass.y-pass.height*(1+clip.y)/2);
    }
    return {frame,project,projection,width,height,eye,camera:passes[0].camera};
  }
  return {rig,view,items};
}

test('native canyon scenery replays the same draws, shadows and motion on a different survey',t=>{
  t.after(()=>scenerySource(undefined));
  const {directory,bytes} = bakeScenery(()=>scene(t),{packed:true});
  const prepared=['basin/grain','basin/hawk','basin/dunes-grid','basin/cliffs-grid','desert-shade/clear'];
  for (const key of ['aerostat','basin/dunes','basin/cliffs','basin/brush','basin/wind','desert-shade',...prepared]) {
    assert.ok(directory[key],key);
  }
  function replay() {
    const {rig,view,items} = survey(t);
    const floor = rig.root.getObjectByName('Painted dunes').material.uniforms;
    const pins = rig.root.getObjectByName('Survey markers');
    const matrix = new THREE.Matrix4();
    pins.getMatrixAt(3,matrix);
    const hash = createHash('sha256');
    for (const map of [floor.grain,floor.sceneryDepth,floor.depths]) hash.update(map.value.image.data);
    hash.update(JSON.stringify(floor.clearShade.value.toArray()));
    for (const folded of [false,true]) {
      const {frame,project,projection} = view(folded);
      for (const [time,enabled] of [[0,true],[37,true],[37,false]]) {
        frame(time,enabled);
        hash.update(JSON.stringify([floor.aerostats.value,floor.foreshorten.value,rig.sky.uniforms.dip.value]));
        for (const node of rig.root.children) {
          const {geometry,material} = node;
          hash.update(JSON.stringify([node.name,node.visible,node.matrixWorld.elements,geometry.drawRange,
            material.vertexShader,material.fragmentShader]));
          for (const attr of [...Object.values(geometry.attributes),geometry.index,node.instanceMatrix]) {
            if (attr) hash.update(attr.array);
          }
        }
        const pin = project(new THREE.Vector3().applyMatrix4(matrix).applyMatrix4(pins.matrixWorld));
        assert.equal(rig.pick(projection,pin.x,pin.y),items[10]);
      }
    }
    return hash.digest('hex');
  }
  const procedural = replay();
  const reads=new Set();
  function read(start,size,packed) {
    reads.add(start);
    const data = bytes.subarray(start,start+(packed || size));
    return new Uint8Array(packed ? inflateRawSync(data) : data);
  }
  installScenery(directory,read);
  assert.equal(replay(),procedural);
  for (const key of prepared) assert.ok(reads.has(directory[key].start),key);
  const older={...directory};
  for (const key of prepared) delete older[key];
  reads.clear();
  installScenery(older,read);
  assert.equal(replay(),procedural);
  assert.ok(reads.has(directory['basin/cliffs'].start));
  for (const key of prepared) assert.ok(!reads.has(directory[key].start),key);
});

function projectedSite({foreshorten,direction},x,y,z) {
  const radial = Math.hypot(x,z);
  const front=x*direction.value.x+z*direction.value.y;
  const curve=THREE.MathUtils.smoothstep(front,-11,73);
  const skirt=direction.value.lengthSq()*(1-THREE.MathUtils.smoothstep(front,-35,43))*THREE.MathUtils.smoothstep(radial,94,136);
  const k=(1-curve*foreshorten.value*Math.max(0,1-60/Math.max(1,radial)))*(1+skirt*.68);
  return new THREE.Vector3(x*k,y*(1-skirt*.84),z*k);
}

test('the folded overview sees through the east mesa between thick piers and below a solid roof',t=>{
  const {rig,view} = survey(t);
  const cliff = rig.root.getObjectByName('Painted cliffs');
  const floor = rig.root.getObjectByName('Painted dunes');
  const compression = cliff.material.uniforms.foreshorten;
  assert.equal(floor.material.uniforms.foreshorten,compression);
  const material = new THREE.MeshBasicMaterial({side:THREE.DoubleSide});
  t.after(()=>material.dispose());
  function site(x,y,z) {
    return projectedSite(cliff.material.uniforms,x,y,z);
  }
  function terrain(mesh) {
    const geometry = mesh.geometry.clone();
    t.after(()=>geometry.dispose());
    const {position} = geometry.attributes;
    for (let i=0;i<position.count;i++) {
      site(position.getX(i),position.getY(i),position.getZ(i)).toArray(position.array,i*3);
    }
    return new THREE.Mesh(geometry,material);
  }
  for (const [y,z] of [[260,350],[310,350],[380,350],[380,240],[380,490]]) {
    const {camera,eye,project,width} = view(true,new THREE.Vector3(0,y,z));
    const local = rig.root.worldToLocal(eye.clone());
    const top = new THREE.Vector3(0,1,.5).unproject(camera).sub(eye).normalize();
    assert.ok(rig.sky.uniforms.dip.value+Math.asin(top.y)>.026);
    const rock = terrain(cliff), sand = terrain(floor);
    function probe(x,h) {
      const target = site(x,h,-99);
      const screen = project(target.clone().applyMatrix4(rig.root.matrixWorld));
      assert.ok(screen.x>width/2 && screen.x<width && screen.y>0);
      const ray = new THREE.Raycaster(local,target.clone().sub(local).normalize());
      const ground = ray.intersectObject(sand)[0];
      assert.ok(ground.distance>local.distanceTo(target));
      const hits = ray.intersectObject(rock);
      if (hits.length) assert.ok(hits[0].distance<ground.distance);
      return hits;
    }
    for (let x=34;x<=42;x+=2) {
      for (const h of [6,9,11]) assert.equal(probe(x,h).length,0);
    }
    for (const [x,h] of [[26,10],[38,18],[52,10]]) {
      const hits = probe(x,h);
      assert.ok(hits.length>=2);
      assert.ok(hits.at(-1).distance-hits[0].distance>(h===18 ? 3 : 8));
    }
  }
  view(false);
  assert.equal(compression.value,0);
});

function terrainProfile(rig,{project,width},name) {
  const mesh = rig.root.getObjectByName(name);
  const {index,attributes:{position}} = mesh.geometry;
  const points = Array.from({length:position.count},(_,i)=>{
    const p = new THREE.Vector3().fromBufferAttribute(position,i);
    return projectedSite(mesh.material.uniforms,p.x,p.y,p.z);
  });
  const screen = points.map(p=>project(p.clone().applyMatrix4(mesh.matrixWorld)));
  const top = new Float64Array(width+1).fill(Infinity);
  for (let i=0;i<index.count;i+=3) {
    const a = index.getX(i), b = index.getX(i+1), c = index.getX(i+2);
    if (name==='Painted dunes') {
      const u = points[b].clone().sub(points[a]), v = points[c].clone().sub(points[a]);
      assert.ok(u.cross(v).y>0,'folded dune facet '+i/3);
    }
    for (const [start,end] of [[a,b],[b,c],[c,a]]) {
      const u = screen[start], v = screen[end];
      if (v.x<=u.x) continue;
      for (let x=Math.max(0,Math.ceil(u.x));x<=Math.min(width,v.x);x++) {
        top[x] = Math.min(top[x],u.y+(v.y-u.y)*(x-u.x)/(v.x-u.x));
      }
    }
  }
  const feet = screen.filter((p,i)=>points[i].y<0 && p.x>=0 && p.x<=width);
  return {top,feet};
}

test('the exposed dune rim rises and falls across the full display through turns and steep views',t=>{
  const {rig,view} = survey(t);
  const floor = rig.root.getObjectByName('Painted dunes');
  const {position} = floor.geometry.attributes;
  let peaks = 0;
  for (let i=0;i<position.count;i++) {
    const r = Math.hypot(position.getX(i),position.getZ(i));
    if (r>119 && position.getY(i)>10) peaks++;
    assert.ok(r<140);
  }
  assert.ok(peaks>100);
  for (const [folded,x,y,z,angle] of [
    [true,0,260,350,0],[true,70,380,240,0],[true,-70,180,490,1.2],
    [true,0,310,350,Math.PI],[true,0,310,350,-.4],[true,0,260,350,-.96],
    [false,0,260,350,0],[false,0,260,350,-1.5],
  ]) {
    rig.root.rotation.y = angle;
    const camera = view(folded,new THREE.Vector3(x,y,z));
    const {top:rim} = terrainProfile(rig,camera,'Painted dunes');
    const {feet} = terrainProfile(rig,camera,'Painted cliffs');
    assert.ok(feet.length && feet.every(p=>p.y>rim[Math.round(p.x)]),'exposed cliff base');
    assert.ok(rim.every(y=>y>0 && y<camera.height*.5),[folded,x,y,z,angle,Math.min(...rim),Math.max(...rim)].join('/'));
    let bends = 0;
    for (let i=8;i<rim.length-8;i++) {
      if (rim[i]<=rim[i-1] && rim[i]<rim[i+1] && rim[i]+2<Math.min(rim[i-8],rim[i+8])) bends++;
    }
    assert.ok(bends>=3,'visible crests '+bends+' at '+[x,y,z,angle]);
  }
});

test('both moving baskets clear the visible ridge and the arch along the folded flight path',t=>{
  const {rig,view} = survey(t);
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>rig.root.getObjectByName(name));
  const {position,panel} = fleet[0].geometry.attributes;
  const basket = [];
  for (let i=0;i<position.count;i++) {
    if (panel.getX(i)===1) basket.push(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  assert.ok(basket.length);
  for (const [x,y,z] of [[0,260,350],[-70,315,240],[-70,380,240],[70,380,240],[0,380,490],[0,180,490]]) {
    const camera = view(true,new THREE.Vector3(x,y,z));
    const {top:rim} = terrainProfile(rig,camera,'Painted dunes');
    const {top:cliffs} = terrainProfile(rig,camera,'Painted cliffs');
    for (let time=0;time<=135;time+=1.5) {
      camera.frame(time);
      for (const node of fleet) for (const point of basket) {
        const p = camera.project(point.clone().applyMatrix4(node.matrixWorld));
        const u = Math.round(p.x);
        assert.ok(p.y+3<Math.min(rim[u],cliffs[u]),node.name+' at '+[x,y,z,time]);
      }
    }
  }
});

test('both balloon envelopes clear the top of the folded overview throughout a drift cycle',t=>{
  const {rig,view} = survey(t);
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>rig.root.getObjectByName(name));
  const {position} = fleet[0].geometry.attributes;
  const vertex = new THREE.Vector3();
  for (const [y,z] of [[260,350],[310,350],[380,240],[380,490]]) {
    const {frame,project} = view(true,new THREE.Vector3(0,y,z));
    for (let time=0;time<=135;time+=3) {
      frame(time);
      for (const node of fleet) {
        assert.ok(node.visible);
        for (let i=0;i<position.count;i++) {
          vertex.fromBufferAttribute(position,i).applyMatrix4(node.matrixWorld);
          assert.ok(project(vertex).y>0);
        }
      }
    }
  }
});

test('readings stay upright and each zero or missing marker owns its sightline around the basin',t=>{
  const poses=[[0,260,350],[50,260,217],[-60,315,235],[0,180,490],[70,350,330],[-70,190,350],[90,314,223],[0,480,210]];
  function inside(corners,p) {
    return [0,1,3,2].every((k,index)=>{
      const a=corners[k], b=corners[[1,3,2,0][index]];
      return (b.x-a.x)*(p.y-a.y)-(b.y-a.y)*(p.x-a.x)>0;
    });
  }
  for (const gaps of [false,true]) {
    const {rig,view,items}=survey(t,gaps);
    const labels=rig.root.children.filter(m=>m.name==='Survey label');
    const pins=rig.root.getObjectByName('Survey markers'), matrix=new THREE.Matrix4();
    const readings=items.filter(item=>item.state==='unavailable'||item.value===0);
    assert.equal(pins.count,readings.length);
    for (const folded of [true,false]) for (const v of poses) {
      const {project,projection,eye}=view(folded,new THREE.Vector3(...v));
      for (let step=0;step<120;step+=gaps?4:1) {
        const a=step*Math.PI/60;
        rig.root.rotation.y=a;
        rig.root.scale.setScalar(1/(1+.35*Math.abs(Math.sin(a))));
        rig.root.updateMatrixWorld(true);
        rig.prepareView(eye);
        rig.root.updateMatrixWorld(true);
        const spans=labels.map(label=>{
          const corners=Array.from({length:4},(_,k)=>project(new THREE.Vector3()
            .fromBufferAttribute(label.geometry.attributes.position,k).applyMatrix4(label.matrixWorld)));
          assert.ok(corners[0].x<corners[1].x && corners[0].y<corners[2].y);
          return corners;
        });
        for (const [i,corners] of spans.entries()) {
          for (const [j,other] of spans.entries()) {
            if (i!==j) assert.ok(!corners.some(p=>inside(other,p)),[folded,v,step,i,j].join('/'));
          }
        }
        for (const [i,item] of readings.entries()) {
          pins.getMatrixAt(i,matrix);
          const p=project(new THREE.Vector3().applyMatrix4(matrix).applyMatrix4(pins.matrixWorld));
          assert.equal(rig.pick(projection,p.x,p.y),item,[folded,v,step,i].join('/'));
          assert.ok(!spans.some(corners=>inside(corners,p)),[folded,v,step,i].join('/'));
        }
      }
    }
  }
});

test('live daily pages separate adjacent provider markers and keep their full footprints above the dock',t=>{
  for (const [mode,width,height,top,bottom,hinge,heightMm,eye,missing] of [
    ['duo',626,890,104,748,.5,157.72,{x:0,y:260,z:350},1],
    ['flat',626,890,104,803,.5,157.72,{x:0,y:314,z:223},1],
    ['duo',520,710,101,603,.55,141.948,{x:0,y:314,z:223},3],
  ]) {
    const items=Array.from({length:18},(_,at)=>{
      const gap=at>=9&&at%missing===0;
      return (gap?[null,null,null]:[31,0,31]).map((value,row)=>({
        id:at+'-'+row, at, row, label:'Day '+at, value, state:gap?'unavailable':'measured',
        stackTotal:gap?undefined:'$62.00',
      }));
    }).flat();
    const expected=items.filter(item=>item.at>=9&&!item.value);
    const config={...defaults,mode,hinge,heightMm,tabletop:true,angle:134.06,auto:true,bendRadius:3.1*360/(Math.PI*45.94)};
    let scene,camera;
    const stage=createWorld({
      init(root){scene=root;},
      textures:{acquire:()=>null,dispose(){}},
      measure:()=>({width,height,top,bottom,bufferWidth:width*3,bufferHeight:height*3}),
      label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()})),
      begin(_,passes){camera=passes[0].camera;}, draw(){}, present(){}, dispose(){},
    });
    t.after(()=>stage.dispose());
    stage.resize();
    stage.set({id:'daily',items,kind:'stack',max:100},'9-0','cinematic',true,'entry');
    const pins=scene.getObjectByName('Survey markers');
    assert.equal(pins.count,expected.length);
    const slot=new THREE.Matrix4();
    for(let degrees=0;degrees<360;degrees+=5) {
      stage.frame(config,eye,1,10,true,16,{angle:degrees*Math.PI/180});
      scene.updateMatrixWorld(true);
      for (const [i,item] of expected.entries()) {
        pins.getMatrixAt(i,slot);
        const hint=[mode,height,degrees,item.id].join('/');
        for (const [a,b] of [[0,0],[-1,-1],[1,-1],[-1,1],[1,1]]) {
          const p=new THREE.Vector3(a*1.06,b*1.06,0).applyMatrix4(slot).applyMatrix4(pins.matrixWorld);
          let x,y;
          if (mode==='flat') {
            p.project(camera);
            x=(1+p.x)*.5;
            y=(1-p.y)*.5;
          } else {
            const k=eye.y/(eye.y-p.y);
            const floor=eye.z+(p.z-eye.z)*k;
            assert.ok(floor>=3.1,hint+' floor '+floor);
            x=.5+(eye.x+(p.x-eye.x)*k)/config.widthMm;
            const half=(180-config.angle)*Math.PI/360;
            y=hinge+(floor-config.bendRadius*(Math.tan(half)-half))/heightMm;
          }
          assert.ok(y*height<bottom,hint+' dock '+y*height);
          if (!a&&!b) assert.equal(stage.point(x,y)?.item,item,hint);
        }
      }
    }
  }
});

test('the survey keeps total, date, marker and mesa aligned with a level baseline on both displays',t=>{
  const {rig,view,items} = survey(t);
  const labels = rig.root.children.filter(m=>m.name==='Survey label');
  const mesas = rig.root.children.filter(m=>m.name==='Navajo sandstone');
  const pins = rig.root.getObjectByName('Survey markers');
  const matrix = new THREE.Matrix4();
  for (const folded of [false,true]) {
    const {project,projection,width,height} = view(folded);
    let previous = 0;
    for (const [i,label] of labels.entries()) {
      const corners = Array.from({length:4},(_,k)=>project(new THREE.Vector3()
        .fromBufferAttribute(label.geometry.attributes.position,k).applyMatrix4(label.matrixWorld)));
      const left = Math.min(...corners.map(p=>p.x)), right = Math.max(...corners.map(p=>p.x));
      assert.ok(left>previous+2 && right<width);
      assert.ok(corners.every(p=>p.y>0 && p.y<height));
      assert.ok(Math.abs(corners[0].y-corners[1].y)<1);
      const base = project(mesas[i].getWorldPosition(new THREE.Vector3()));
      assert.ok(Math.abs(.5*(left+right)-base.x)<.17*(right-left));
      assert.equal(label.userData.secondary,'$62.00');
      assert.equal(label.material.uniforms.chosen.value,+(i===3));
      pins.getMatrixAt(i,matrix);
      const center = project(new THREE.Vector3().applyMatrix4(matrix).applyMatrix4(pins.matrixWorld));
      assert.ok(center.x>left && center.x<right && center.y<corners[0].y);
      assert.equal(rig.pick(projection,center.x,center.y),items[3*i+1]);
      previous = right;
    }
  }
});

test('the horizon clears the basin and both drifting baskets stay behind the readings',t=>{
  const {rig,view} = survey(t);
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>rig.root.getObjectByName(name));
  const sand = rig.root.getObjectByName('Painted dunes').material.uniforms;
  const cliffs = rig.root.getObjectByName('Painted cliffs').material.uniforms;
  assert.equal(sand.aerostats,cliffs.aerostats);
  assert.equal(rig.sky.uniforms.grain.value,sand.grain.value);
  assert.equal(rig.sky.uniforms.time,rig.phase.time);
  assert.equal(fleet[0].geometry,fleet[1].geometry);
  const {position,panel} = fleet[0].geometry.attributes;
  const basket = new THREE.Box3();
  for (let i=0;i<panel.count;i++) {
    if (panel.getX(i)===1) basket.expandByPoint(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  assert.ok(basket.getSize(new THREE.Vector3()).toArray().every(length=>length>1));
  for (const folded of [false,true]) {
    const {frame,eye,project,camera,width} = view(folded);
    const local = rig.root.worldToLocal(eye.clone());
    const dip = rig.sky.uniforms.dip.value;
    const top = new THREE.Vector3(0,1,.5).unproject(camera).sub(eye).normalize();
    assert.ok(dip+Math.asin(top.y)>(folded ? .065 : .15));
    const start = fleet.map(node=>node.position.clone());
    for (let time=0;time<=135;time+=3) {
      frame(time);
      for (const [i,node] of fleet.entries()) {
        assert.ok(node.visible && node.userData.light);
        assert.equal(node.material.uniforms.time,rig.phase.time);
        const shadow = sand.aerostats.value[i];
        assert.deepEqual(shadow.toArray(),[...node.position.toArray(),node.scale.x]);
        const center = project(node.getWorldPosition(new THREE.Vector3()));
        const label = project(rig.root.getObjectByName('Survey label').getWorldPosition(new THREE.Vector3()));
        assert.ok(center.x>0 && center.x<width && center.y>0 && center.y+150<label.y);
        assert.ok(local.x*node.position.x+local.z*node.position.z<0);
      }
    }
    assert.ok(fleet.every((node,i)=>node.position.distanceTo(start[i])>1));
    frame(39,false);
    assert.deepEqual(fleet.map(node=>node.position),start);
    rig.prepareView(new THREE.Vector3(0,70,-160));
    assert.ok(fleet.every(node=>!node.visible));
    assert.ok(sand.aerostats.value.every(center=>center.w===0));
  }
});

test('the glow on the sand follows only selected stone and its rise through quick reading changes',t=>{
  const {rig,items}=survey(t);
  const site=rig.root.getObjectByName('Painted dunes').material.uniforms.site.value;
  const mesas=rig.root.children.filter(node=>node.name==='Navajo sandstone');
  const check=index=>{
    rig.frame(1);
    const {x,z}=mesas[index].position;
    assert.deepEqual(site.toArray(),[x,z,1]);
  };
  const select=id=>assert.ok(rig.retarget({id:'daily',kind:'stack',items,max:100},id));
  check(3);
  select('7-2');
  rig.frame(.1);
  assert.equal(site.z,0);
  rig.frame(.31);
  assert.ok(site.z>0 && site.z<1);
  check(7);
  for (const id of ['7-1','2-1']) {
    select(id);
    rig.frame(1);
    assert.equal(site.z,0);
  }
  select('1-0');
  check(1);
});

test('banking swifts clear the survey and cast on the flat basin along the canyon sun',t=>{
  const {rig}=survey(t);
  const birds=rig.root.getObjectByName('Soaring swifts');
  const shadows=rig.root.getObjectByName('Swift shadows');
  const p=new THREE.Vector3(), ray=new THREE.Vector3();
  const sun=new THREE.Vector3(-.86,.46,-.55).normalize();
  for (let i=0;i<168;i++) {
    rig.phase.time.value=i*.35;
    rig.tick();
    const positions=birds.geometry.attributes.position;
    for (let j=0;j<positions.count;j++) {
      p.fromBufferAttribute(positions,j);
      assert.ok(p.z<-15 && p.y>11);
      ray.copy(p).applyMatrix4(shadows.matrix);
      assert.ok(Math.abs(ray.x)<36 && ray.z>-14 && ray.z<5.8 && Math.abs(ray.y)<.02);
      assert.ok(ray.sub(p).normalize().dot(sun)<-.99999);
    }
  }
});
