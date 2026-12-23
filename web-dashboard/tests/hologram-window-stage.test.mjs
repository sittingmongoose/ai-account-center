import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, InstancedMesh, MathUtils, Matrix3, Mesh, Raycaster, Vector2, Vector3, Vector4 } from 'three';
import { createProjection, defaults, tilts } from '../hologram/projection.js';
import { windowEye } from '../hologram/window-eye.js';
import { exhibit, reel } from './browser/optics/samples.js';
import { landmark, landmarkVertex } from './browser/optics/landmarks.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { groundHeight } from '../hologram/worlds/farm-relief.js';
import { pumpX, pumpZ } from '../hologram/worlds/farm-wind.js';
import { functionSource, program } from './glsl-float.mjs';
import { viewer } from './fixtures/hologram-viewer.mjs';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';

const seatDistance = 550;
const screens = [
  {name:'13.6 inch',widthMm:290.53,heightMm:188.84,width:1470,height:956,top:95,bottom:861},
  {name:'14.2 inch',widthMm:302.4,heightMm:196.4,width:1512,height:982,top:83,bottom:884},
  {name:'16.2 inch',widthMm:345.6,heightMm:223.4,width:1728,height:1117,top:83,bottom:1034},
  {name:'larger controls',widthMm:290.53,heightMm:188.84,width:1470,height:956,top:140,bottom:800},
  {name:'low window',widthMm:290.53,heightMm:140,width:1470,height:708,top:80,bottom:618},
  {name:'no controls',widthMm:290.53,heightMm:188.84,width:1470,height:956,top:0,bottom:956},
  {name:'tall controls',widthMm:290.53,heightMm:188.84,width:960,height:624,top:45,bottom:548},
  {name:'thin controls',widthMm:290.53,heightMm:188.84,width:1710,height:1112,top:38,bottom:1104},
];
const seats = [[0,0,550]];
for (const x of [-55,55]) for (const y of [-42,42]) for (const z of [370,550,730]) seats.push([x,y,z]);
const corners = [];
for (const x of [-12,12]) for (const y of [0,20]) for (const z of [18,40]) corners.push(new Vector3(x,y,z));
const sitting=seats.filter(([,,z])=>z>=seatDistance), leaning=[0,0,325];
const near = (a,b,message) => assert.ok(Math.abs(a-b)<1e-7,`${message}: ${a} should be ${b}`);

function opening({widthMm,heightMm,height,top,bottom}) {
  const inset=.065*Math.min(widthMm,heightMm);
  return {
    side:1-2*inset/widthMm,
    ceiling:Math.min(1-2*inset/heightMm,1-2*top/height),
    sill:Math.max(2*inset/heightMm-1,1-2*bottom/height),
  };
}

const settings = ({widthMm,heightMm}) => ({...defaults,mode:'flat',window:true,tabletop:true,auto:true,gentle:true,
  eyeY:0,eyeZ:seatDistance,widthMm,heightMm,angle:180});

function view(projection,screen,kind,eye,framing={}) {
  const {width,height,top,bottom}=screen;
  const passes=projection.update({width,height,bufferWidth:2*width,bufferHeight:2*height,config:settings(screen),
    eye:new Vector3(...eye),framing:{kind,points:corners,top,bottom,
      inspection:{pitch:.35,level:14,windowFrame:{pitch:.35,tilt:tilts.close,centre:new Vector3(0,10,29),corners}},...framing}});
  assert.equal(passes.length,1);
  return passes[0];
}

function glass({camera,seat,seatDepth}) {
  const right=new Vector3(1,0,0).applyQuaternion(camera.quaternion);
  const up=new Vector3(0,1,0).applyQuaternion(camera.quaternion);
  const normal=new Vector3(0,0,1).applyQuaternion(camera.quaternion);
  return {right,up,normal,point:seat.clone().addScaledVector(normal,-seatDepth),units:seatDepth/seatDistance};
}

const kinds=reel.scenes.map(({kind})=>kind);
const heatViews=kind=>kind==='heat' ? [undefined,'map','city','day','dial'] : [undefined];
const stops=[[0,0],[.5,0],[1,0],[0,.5],[0,1]];

const tilt=({camera})=>-Math.asin(new Vector3(0,0,-1).applyQuaternion(camera.quaternion).y);

test('One camera family looks down on every world, a little flatter when it comes in',()=>{
  const degrees=angle=>MathUtils.radToDeg(angle);
  assert.ok(degrees(tilts.wide)>35 && degrees(tilts.wide)<45,`wide ${degrees(tilts.wide)}`);
  assert.ok(degrees(tilts.wide-tilts.close)>5 && degrees(tilts.wide-tilts.close)<15,`close ${degrees(tilts.close)}`);
});

for (const kind of kinds) test(kind+' is seen from above by the camera of the set, level with the screen and without its sky',()=>{
  const projection=createProjection();
  for (const heatView of heatViews(kind)) for (const screen of screens) for (const eye of seats) for (const detail of [0,.25,.5,.75,1]) {
    const pass=view(projection,screen,kind,eye,{heatView,detail}), {ceiling,side}=opening(screen);
    near(glass(pass).right.y,0,'the horizon against the lower edge');
    near(tilt(pass),MathUtils.lerp(tilts.wide,tilts.close,detail),`${screen.name} tilt at ${detail}`);
    for (const across of [-side,0,side]) {
      const sight=new Vector3(across,ceiling,.5).unproject(pass.camera).sub(pass.camera.position).normalize();
      assert.ok(sight.y<-.08,`${screen.name} sees ${sight.y} above its horizon`);
    }
  }
});

for (const kind of kinds) test(kind+' runs its ground from before the lower edge back through the glass, wide and close',()=>{
  const projection=createProjection();
  for (const heatView of heatViews(kind)) for (const screen of screens) for (const eye of seats) for (const detail of [0,1]) {
    const pass=view(projection,screen,kind,eye,{heatView,detail});
    const {side}=opening(screen);
    const {right,up,normal,point,units}=glass(pass);
    const foot=point.clone().addScaledVector(up,-point.y/up.y);
    const inward=new Vector3(normal.x,0,normal.z).normalize().multiplyScalar(-units);
    for (const across of [-side,0,side]) {
      const start=foot.clone().addScaledVector(right,across*units*screen.widthMm/2);
      const edge=start.clone().project(pass.camera);
      near(edge.x,across,`${screen.name} ground at the glass, sideways`);
      near(edge.y*screen.heightMm/2,pass.shore,`${screen.name} ground at the glass`);
      let last=edge.y;
      for (const depth of [10,40,120,300,900]) {
        const {y}=start.clone().addScaledVector(inward,depth).project(pass.camera);
        assert.ok(y>last,`${screen.name} ground at ${depth} mm must climb: ${y} after ${last}`);
        last=y;
      }
    }
    const sight=new Vector3(0,-1,.5).unproject(pass.camera).sub(pass.camera.position);
    const landing=pass.camera.position.clone().addScaledVector(sight,-pass.camera.position.y/sight.y);
    const ahead=landing.sub(point).dot(normal)/units;
    assert.ok(ahead>20 && ahead<eye[2],`${screen.name} ground meets the lower edge of the screen ${ahead} mm before the glass`);
  }
});

for (const kind of kinds) test(kind+' slides as one rigid set, pinned at the glass',()=>{
  const projection=createProjection();
  const {widthMm,heightMm}=screens[0];
  for (const [detail,spread] of stops) {
    const rest=view(projection,screens[0],kind,[0,0,seatDistance],{detail,spread});
    const {right,up,normal,point,units}=glass(rest);
    const samples=[];
    for (const depth of [-60,-20,0,35,150,600]) for (const across of [-.7,.2]) for (const rise of [-.4,.3]) {
      const place=point.clone().addScaledVector(right,across*units*widthMm/2).addScaledVector(up,rise*units*heightMm/2)
        .addScaledVector(normal,-units*depth);
      const seen=place.clone().project(rest.camera);
      samples.push([depth,place,seen.x*widthMm/2,seen.y*heightMm/2]);
    }
    for (const [x,y,z] of seats) {
      const {camera}=view(projection,screens[0],kind,[x,y,z],{detail,spread});
      for (const [depth,place,restX,restY] of samples) {
        const seen=place.clone().project(camera);
        const follow=(rest,eye)=>(eye*depth+rest*(seatDistance+depth)/seatDistance*z)/(z+depth);
        near(seen.x*widthMm/2,follow(restX,x),`${depth} mm deep, sideways`);
        near(seen.y*heightMm/2,follow(restY,y),`${depth} mm deep, upwards`);
      }
    }
  }
});

function room(world,inspect,places) {
  const reach=60, [left,right]=[-reach,reach].map(x=>{
    const {camera}=world.look([x,0,seatDistance],inspect,0);
    const {widthMm,heightMm}=screens[0];
    return places.map(place=>{
      const {x:across,y:upward}=place.clone().project(camera);
      return new Vector3(across*widthMm/2,upward*heightMm/2,0);
    });
  });
  return places.map((_,i)=>{
    const share=2*reach/(2*reach-(right[i].x-left[i].x));
    return new Vector3(0,0,seatDistance).lerp(left[i].clone().add(right[i]).multiplyScalar(.5),share);
  });
}

for (const scene of reel.scenes) test(scene.kind+' shows every right angle and length true, wide, close and on the way',t=>{
  const world=stand(t,scene,screens[0]), axes=[[0,0,0],[8,0,0],[0,8,0],[0,0,8]];
  const steps=[[false,500],[false,0],...Array(5).fill([true,220]),[true,500],[true,500]];
  for (const [inspect,delta] of steps) {
    const pass=world.look([0,0,seatDistance],inspect,delta), {point,units}=glass(pass);
    const [origin,...ends]=room(world,inspect,axes.map(([x,y,z])=>new Vector3(x,y,z).multiplyScalar(units*4).add(point)));
    const edges=ends.map(end=>end.sub(origin).multiplyScalar(1/32));
    const gram=new Matrix3().set(...edges.flatMap(a=>edges.map(b=>a.dot(b)))).elements;
    gram.forEach((value,i)=>assert.ok(Math.abs(value-Number(i%4===0))<1e-6,`${inspect ? 'close' : 'wide'} edges ${JSON.stringify(gram)}`));
  }
});

function shown(node) {
  for (let n=node;n;n=n.parent) if (!n.visible) return false;
  return true;
}

function bounds(node,camera) {
  const {position}=node.geometry.attributes, point=new Vector3();
  const box={left:Infinity,right:-Infinity,bottom:Infinity,top:-Infinity};
  for (let i=0;i<position.count;i++) {
    if (!landmarkVertex(node,i) && node.userData.text===undefined) continue;
    point.fromBufferAttribute(position,i).applyMatrix4(node.matrixWorld).project(camera);
    box.left=Math.min(box.left,point.x);
    box.right=Math.max(box.right,point.x);
    box.bottom=Math.min(box.bottom,point.y);
    box.top=Math.max(box.top,point.y);
  }
  return box;
}

function stand(t,{kind,clock},screen) {
  const world=foldedWorld(t,exhibit(kind),kind==='heat' ? 144 : 0);
  const resize=next=>{
    const {width,height,top,bottom}=next;
    Object.assign(world.size,{width,height,top,bottom,bufferWidth:2*width,bufferHeight:2*height});
    world.stage.resize();
    screen=next;
  };
  const look=(eye,inspect=false,delta=500,time=clock)=>{
    assert.ok(world.stage.frame(settings(screen),new Vector3(...eye),1,time,true,delta,{angle:0,inspect}));
    world.scene.updateMatrixWorld(true);
    return world.passes()[0];
  };
  resize(screen);
  look([0,0,seatDistance]);
  return {...world,resize,look};
}

for (const scene of reel.scenes) test(scene.kind+' keeps every reading inside the opening from every normal seat and while he leans in',t=>{
  const world=stand(t,scene,screens[0]);
  for (const screen of screens) {
    world.resize(screen);
    world.look([0,0,seatDistance]);
    const rest=world.look([0,0,seatDistance],false,16);
    const home=rest.camera.matrixWorld.clone(), pose=rest.camera.quaternion.clone(), chair=rest.camera.position.clone();
    const {side,sill,ceiling}=opening(screen);
    let readings=0;
    for (const eye of [...sitting,leaning]) {
      const {camera,seat}=world.look(eye,false,16), wide=eye===leaning ? 1 : side;
      assert.ok(seat.distanceTo(chair)<1e-8 && camera.quaternion.equals(pose),'the seat and the viewing axes stay fixed');
      world.scene.traverse(node=>{
        if (!node.isMesh || !node.userData.text || !shown(node)) return;
        const box=bounds(node,camera);
        readings++;
        assert.ok(box.left>=-wide && box.right<=wide && box.bottom>=sill-1e-6 && box.top<=ceiling,
          JSON.stringify({reading:node.userData.text,screen:screen.name,eye,box,side,sill,ceiling}));
      });
    }
    assert.ok(readings>sitting.length,`${screen.name} must show readings`);
    assert.ok(world.look([0,0,seatDistance],false,16).camera.matrixWorld.equals(home),'the wide view returns exactly');
  }
});

for (const scene of reel.scenes) test(scene.kind+' keeps the eye and the front of its view above the land, however he ducks, moves aside and leans in',t=>{
  const world=stand(t,scene,screens[0]), land=[];
  world.scene.traverse(node=>{ if (node.isMesh && (node.userData.covers || node.userData.floods) && shown(node)) land.push(node); });
  assert.ok(land.length>0);
  const down=new Raycaster(), below=new Vector3(0,-1,0);
  const level=({x,z})=>{
    down.set(new Vector3(x,400,z),below);
    const hits=[];
    for (const node of land) Mesh.prototype.raycast.call(node,down,hits);
    met+=hits.length;
    return Math.max(...hits.map(({point})=>point.y));
  };
  let met=0;
  for (const inspect of [false,true]) {
    world.look([0,0,seatDistance],inspect);
    for (const x of [-84,0,84]) for (const y of [-84,-42,0]) for (const z of [325,seatDistance]) {
      const {camera}=world.look([x,y,z],inspect,16);
      for (const place of [camera.position,...[-1,1].flatMap(a=>[-1,1].map(b=>new Vector3(a,b,-1).unproject(camera)))]) {
        assert.ok(place.y-level(place)>.5,JSON.stringify({inspect,eye:[x,y,z],place,land:level(place)}));
      }
    }
  }
  assert.ok(met>100,`only ${met} looks down found land`);
});

const plates={title:[-141.5,-91,76,85.6],mixer:[120,141.5,76,85.6],bar:[-72,72,-90,-75]};
const told={columns:10,deck:10,ring:7};

for (const scene of reel.scenes) test(scene.kind+' close-up keeps every reading it shows on the screen and clear of the title, the mixer and the bar',t=>{
  const [screen]=screens, world=stand(t,scene,screen), shows=new Set();
  world.look([0,0,seatDistance],true);
  for (const eye of [leaning,...sitting]) {
    const {camera}=world.look(eye,true,16);
    world.scene.traverse(node=>{
      if (!node.isMesh || !node.userData.text || !node.layers.test(camera.layers) || !shown(node)) return;
      const {left,right,bottom,top}=bounds(node,camera), across=screen.widthMm/2, upward=screen.heightMm/2;
      shows.add(node);
      assert.ok(left>-1 && right<1 && bottom>-1 && top<1,JSON.stringify({reading:node.userData.text,eye,left,right,bottom,top}));
      for (const [plate,[west,east,south,north]] of Object.entries(plates)) {
        assert.ok(left*across>east || right*across<west || bottom*upward>north || top*upward<south,
          JSON.stringify({reading:node.userData.text,plate,eye,left:left*across,right:right*across,bottom:bottom*upward,top:top*upward}));
      }
    });
  }
  assert.equal(shows.size,told[scene.kind] ?? 0);
});

function reach(parts,camera) {
  const whole={left:Infinity,right:-Infinity,bottom:Infinity,top:-Infinity};
  for (const part of parts) part.traverse(node=>{
    if (!node.isMesh || node.userData.overlay || node.userData.text!==undefined) return;
    const box=bounds(node,camera);
    whole.left=Math.min(whole.left,box.left);
    whole.right=Math.max(whole.right,box.right);
    whole.bottom=Math.min(whole.bottom,box.bottom);
    whole.top=Math.max(whole.top,box.top);
  });
  return whole;
}

for (const scene of reel.scenes) test(scene.kind+' comes closer when it is opened and returns to the same wide view',t=>{
  const world=stand(t,scene,screens[0]);
  const width=({left,right})=>right-left, height=({top,bottom})=>top-bottom;
  const rest=[0,0,seatDistance];
  const wide=world.look(rest,false,16), home=wide.camera.matrixWorld.clone(), frame=wide.camera.projectionMatrix.clone();
  const small=reach(landmark(world.scene,scene.kind),wide.camera);
  world.look(rest,true);
  const near=world.look(rest,true,16);
  const large=reach(landmark(world.scene,scene.kind),near.camera);
  assert.ok(width(large)>1.05*width(small) && height(large)>1.05*height(small),JSON.stringify({small,large}));
  world.look(rest,false);
  const {camera}=world.look(rest,false,16);
  assert.ok(camera.matrixWorld.equals(home) && camera.projectionMatrix.equals(frame));
});

function leanedIn(mm) {
  const tracker=windowEye(), config=settings(screens[0]);
  let eye;
  for (let time=0;time<=3000;time+=25) {
    tracker.receive({time,x:0,y:0,z:-mm*MathUtils.smoothstep(time,900,1900),valid:true},time,config);
    ({eye}=tracker.sample(time,25,config));
  }
  return eye.toArray?.() ?? [eye.x,eye.y,eye.z];
}

function outline(node,{camera}) {
  const box=new Box3().setFromObject(node), corner=new Vector3();
  const rim={left:Infinity,right:-Infinity,bottom:Infinity,top:-Infinity};
  for (let i=0;i<8;i++) {
    corner.set(i&1 ? box.max.x : box.min.x,i&2 ? box.max.y : box.min.y,i&4 ? box.max.z : box.min.z).project(camera);
    rim.left=Math.min(rim.left,corner.x);
    rim.right=Math.max(rim.right,corner.x);
    rim.bottom=Math.min(rim.bottom,corner.y);
    rim.top=Math.max(rim.top,corner.y);
  }
  return rim;
}

const extent=({left,right,bottom,top})=>Math.sqrt((right-left)*(top-bottom));

for (const scene of reel.scenes) test(scene.kind+' brings its heroes clearly closer when he leans in by 150 mm, wide and close',t=>{
  const world=stand(t,scene,screens[0]), rest=[0,0,seatDistance], near=leanedIn(150);
  const heroes=[...world.rig().targets.keys()], still=heroes.map(node=>outline(node,world.look(rest,false,16)));
  const seen=still.map(({left,right,bottom,top})=>left>-1 && left<right && right<1 && bottom>-1 && bottom<top && top<1);
  const pass=world.look(near,false,16);
  const growth=heroes.map((node,i)=>extent(outline(node,pass))/extent(still[i])).filter((_,i)=>seen[i]).sort((a,b)=>a-b);
  assert.ok(growth.length>1 && growth[growth.length>>1]>1.12 && growth[0]>1.05,'wide '+JSON.stringify({near,growth}));
  const subject=landmark(world.scene,scene.kind,true);
  world.look(rest,true);
  const [small,large]=[rest,near].map(eye=>extent(reach(subject,world.look(eye,true,16).camera)));
  assert.ok(large>1.12*small,'close '+JSON.stringify({near,growth:large/small}));
});

const opened=123.3, seated=new Vector3(-5,395,406);
const fold={...defaults,mode:'duo',auto:true,tabletop:true,gentle:true,viewResponse:'window',headShare:.55,angle:opened,
  bendRadius:3.1*360/(Math.PI*(180-opened)),eyeX:seated.x,eyeY:seated.y,eyeZ:seated.z,seat:seated};

function followed(side,closer) {
  const tracker=windowEye(), goal=viewer(fold).offset(side,0,-closer);
  let eye;
  for (let time=0;time<=6000;time+=25) {
    const [x,y,z]=goal.map(v=>v*MathUtils.smoothstep(time,900,1900));
    tracker.receive({time,x,y,z,valid:true,world:true},time,fold);
    ({eye}=tracker.sample(time,25,fold));
  }
  return eye;
}

function onTable(t,{kind,clock}) {
  const world=foldedWorld(t,exhibit(kind),kind==='heat' ? 144 : 0), rays=skyMotion();
  const look=(eye,inspect,delta=16)=>{
    assert.ok(world.stage.frame(fold,eye,1,clock,true,delta,{angle:0,inspect}));
    world.scene.updateMatrixWorld(true);
    const cameras=world.passes().map(({camera})=>camera.clone());
    const {uniforms}=world.scene.children.find(node=>node.renderOrder===1000 && node.geometry?.type==='SphereGeometry').material;
    const seen=rays(kind,cameras[0].position,uniforms);
    return {cameras,sky:{basis:new Matrix3().fromArray(seen),azimuth:seen[9],elevation:seen[10]}};
  };
  return {...world,look:(eye,inspect)=>{ for (let i=0;i<4;i++) look(eye,inspect,500); return look(eye,inspect); }};
}

function solids(scene) {
  const list=[];
  scene.traverse(node=>{
    const {transparent,depthWrite}=node.material ?? {};
    if (node.isMesh && shown(node) && !node.userData.twin && node.renderOrder>-50 && node.renderOrder<900 && (!transparent || depthWrite)) list.push(node);
  });
  return list;
}

function firstSolid(list,caster) {
  const hits=[];
  for (const node of list) if (node.layers.test(caster.camera.layers)) (node.isInstancedMesh ? InstancedMesh : Mesh).prototype.raycast.call(node,caster,hits);
  return hits.reduce((first,hit)=>!first || hit.distance<first.distance ? hit : first,null);
}

function drawn({object:{material:{uniforms}},point},{root}) {
  if (!(uniforms?.scenicLift?.value.w>0)) return point.clone();
  const {x,y,z}=root.worldToLocal(point.clone()), place=new Vector4(x,y,z,1);
  place.addScaledVector(uniforms.scenicLift.value,Math.max(0,place.dot(uniforms.scenicPlane.value)));
  return root.localToWorld(new Vector3(place.x,place.y,place.z).divideScalar(place.w));
}

function sized(camera,places) {
  const [centre,...ends]=places.map(place=>place.clone().project(camera));
  return Math.sqrt(ends.reduce((area,end)=>area*Math.hypot((end.x-centre.x)*camera.aspect,end.y-centre.y),1));
}

const upward=camera=>new Vector3(0,1,0).applyQuaternion(camera.quaternion);

function enlarged(from,to,point) {
  const places=[point,point.clone().setX(point.x+.02),point.clone().addScaledVector(upward(from),.02)];
  return sized(to,places)/sized(from,places);
}

function skyEnlarged(kind,rest,next,ray) {
  const back=next.sky.basis.clone().invert(), turned=['columns','deck'].includes(kind);
  const same=ray=>{
    const seen=ray.clone().applyMatrix3(rest.sky.basis);
    if (turned) seen.setFromSphericalCoords(1,
      Math.PI/2-Math.asin(seen.y/seen.length())-next.sky.elevation+rest.sky.elevation,
      Math.PI-Math.atan2(seen.x,-seen.z)-next.sky.azimuth+rest.sky.azimuth);
    return seen.applyMatrix3(back);
  };
  const size=({cameras:[camera]},rays)=>sized(camera,rays.map(ray=>camera.position.clone().addScaledVector(ray,900)));
  const rays=[ray,ray.clone().setX(ray.x+1e-4),ray.clone().addScaledVector(upward(rest.cameras[0]),1e-4)];
  return size(next,rays.map(same))/size(rest,rays);
}

function surveyed(list,rig,rest,nexts) {
  const caster=new Raycaster(), things=[];
  rest.cameras.forEach((camera,pane)=>{
    const out=new Vector3(0,0,1).applyQuaternion(camera.quaternion);
    for (const x of [-.8,-.4,0,.4,.8]) for (const y of [-.8,-.4,0,.4,.8]) {
      caster.setFromCamera(new Vector2(x,y),camera);
      const hit=firstSolid(list,caster);
      if (!hit) continue;
      const point=drawn(hit,rig);
      things.push({ahead:point.dot(out),sizes:nexts.map(({cameras})=>enlarged(camera,cameras[pane],point)),
        place:`${hit.object.name} at ${[pane,x,y]}, ${point.dot(out).toFixed(1)} mm before the glass,`});
    }
  });
  return things;
}

for (const scene of reel.scenes) test(scene.kind+' comes closer as a whole when he leans toward the folded screen, wide and close',t=>{
  const world=onTable(t,scene), eyes=[followed(0,150),followed(0,-100)], caster=new Raycaster();
  for (const inspect of [false,true]) {
    const nexts=eyes.map(eye=>world.look(eye,inspect)), rest=world.look(seated,inspect), view=inspect ? 'close' : 'wide';
    const things=surveyed(solids(world.scene),world.rig(),rest,nexts), heroes=things.filter(({ahead})=>ahead>0 && ahead<50);
    assert.ok(things.length>40 && heroes.length,`${view}: ${things.length} things, ${heroes.length} heroes`);
    for (const {place,sizes:[closer]} of heroes) assert.ok(closer>1.119 && closer<1.16,`${view}: ${place} grows ${closer} times`);
    for (const {place,sizes:[closer,farther]} of things) assert.ok(closer>1.01 && farther<.99,`${view}: ${place} goes ${closer} and ${farther}`);
    if (!inspect) for (const x of [-.8,0,.8]) for (const y of [.6,.9]) {
      caster.setFromCamera(new Vector2(x,y),rest.cameras[0]);
      const [closer,farther]=nexts.map(next=>skyEnlarged(scene.kind,rest,next,caster.ray.direction));
      assert.ok(closer>1 && closer<1.065 && farther<1 && farther>.95,`the sky at ${[x,y]} goes ${closer} and ${farther}`);
    }
  }
});

function panes(projection,eye) {
  const passes=projection.update({width:626,height:890,bufferWidth:1878,bufferHeight:2670,config:fold,eye});
  assert.equal(passes.length,2);
  return passes.map(({camera,...pass})=>({...pass,camera:camera.clone()}));
}

test('Both folded panes and the eye draw together around the fold while the world grows, through an unchanged lens',()=>{
  const projection=createProjection(), rest=panes(projection,seated);
  for (const growth of [.9,1.12]) panes(projection,{...seated,growth}).forEach((pass,pane)=>{
    const {camera}=rest[pane];
    near(pass.unitsPerMm*growth,rest[pane].unitsPerMm,'world units on one millimeter of glass');
    assert.deepEqual(pass.camera.projectionMatrix.elements,camera.projectionMatrix.elements);
    assert.deepEqual(pass.camera.quaternion.toArray(),camera.quaternion.toArray());
    for (const axis of ['x','y','z']) near(pass.camera.position[axis]*growth,camera.position[axis],`${axis} of the eye`);
    for (const x of [-50,20]) for (const rise of [5,70]) {
      const mark=new Vector3(x,0,0).addScaledVector(upward(camera),pane ? -rise : rise), seen=mark.clone().project(camera);
      const same=mark.multiplyScalar(pass.unitsPerMm).project(pass.camera);
      near(same.x,seen.x,'a mark on the glass, sideways');
      near(same.y,seen.y,'a mark on the glass, up');
    }
  });
});

test('Moving only along the folded screen changes no size, before or behind the glass',()=>{
  const eye=followed(80,0), projection=createProjection();
  near(eye.x,seated.x+fold.headShare*80,'sideways');
  near(eye.y,seated.y,'height');
  near(eye.z,seated.z,'distance');
  assert.equal(eye.growth,undefined);
  const [rest,next]=[seated,eye].map(eye=>panes(projection,eye).map(({camera})=>camera));
  rest.forEach((camera,pane)=>{
    const out=new Vector3(0,0,1).applyQuaternion(camera.quaternion);
    for (const x of [-30,30]) for (const rise of [30,90]) for (const ahead of [-400,-60,0,50]) {
      const point=new Vector3(x,0,0).addScaledVector(upward(camera),pane ? -rise : rise).addScaledVector(out,ahead);
      const size=enlarged(camera,next[pane],point);
      assert.ok(Math.abs(size-1)<1e-3,`pane ${pane}, ${ahead} mm before the glass: ${size}`);
    }
  });
});

const play=kind=>reel.scenes.find(scene=>scene.kind===kind);

function outInFront(world,hero) {
  const corner=new Vector3();
  for (const eye of sitting) {
    const pass=world.look(eye,false,16);
    const {normal,point,units}=glass(pass);
    let front=-Infinity;
    hero.traverse(node=>{
      if (!node.isMesh || node.userData.overlay) return;
      const {position}=node.geometry.attributes;
      for (let i=0;i<position.count;i++) front=Math.max(front,corner.fromBufferAttribute(position,i).applyMatrix4(node.matrixWorld).sub(point).dot(normal)/units);
    });
    const box=reach([hero],pass.camera);
    assert.ok(front>5,`${hero.name} stands ${front} mm in front of the glass`);
    const past=(size,travel)=>travel>0 ? size/3 : 0, wide=box.right-box.left, tall=box.top-box.bottom;
    assert.ok(box.left>-1-past(wide,eye[0]) && box.right<1+past(wide,-eye[0]) && box.bottom>-1-past(tall,eye[1]) && box.top<1+past(tall,-eye[1]),
      JSON.stringify({eye,box}));
  }
}

function stride(world,hero,clock) {
  const [forward,home]=[true,false].map(tabletop=>{
    for (const time of [clock-.5,clock]) {
      assert.ok(world.stage.frame({...settings(screens[0]),tabletop},new Vector3(0,0,seatDistance),1,time,true,16,{angle:0,inspect:false}));
    }
    world.scene.updateMatrixWorld(true);
    return new Vector3().setFromMatrixPosition(hero.matrixWorld);
  });
  return forward.sub(home);
}

for (const [kind,name,later] of [['beams','Harbor tug',0],['ribbon','Rescue helicopter',8],['stack','Red-tailed hawk',12],['deck','Silk lantern',0]]) {
  test(name+' stands out in front of the glass and stays on the screen',t=>{
    const {clock}=play(kind), world=stand(t,{kind,clock:clock+later},screens[0]);
    outInFront(world,world.scene.getObjectByName(name));
  });
}

test('An hour mark of the lighthouse gives way while the readout stands on it, and only then',t=>{
  const world=stand(t,play('heat'),screens[0]), seen={covered:0,clear:0,away:0};
  for (const screen of screens) {
    world.resize(screen);
    for (const inspect of [false,true]) for (const eye of [...seats,leaning]) {
      const {camera}=world.look(eye,inspect), sign=world.scene.getObjectByName('Selected local hour');
      const marks=sign.parent.children.filter(node=>node.renderOrder===18), card=bounds(sign,camera);
      assert.equal(marks.length,4);
      for (const mark of marks) {
        const ink=mark.layers.test(camera.layers) ? mark.material.opacity : 0;
        if (inspect) {
          seen.away++;
          assert.equal(ink,0,`a mark stays in the close view at ${eye} on ${screen.name}`);
          continue;
        }
        const own=bounds(mark,camera), height=own.top-own.bottom;
        const gap=Math.max(own.left-card.right,card.left-own.right,own.bottom-card.top,card.bottom-own.top);
        if (gap<-1e-6) {
          seen.covered++;
          assert.equal(ink,0,`a mark shines through the readout at ${eye} on ${screen.name}`);
        } else if (gap>height) {
          seen.clear++;
          assert.equal(ink,1,`a free mark is hidden at ${eye} on ${screen.name}`);
        }
      }
    }
  }
  assert.ok(seen.covered>40 && seen.clear>300 && seen.away>300,JSON.stringify(seen));
});

for (const [kind,name] of [['columns','Farm windpump'],['ribbon','Rescue helicopter'],['stack','Red-tailed hawk']]) {
  test(name+' takes its step in the same frame as the camera',t=>{
    const world=stand(t,play(kind),screens[0]), hero=world.scene.getObjectByName(name), stops=[];
    for (const inspect of [true,false]) {
      const [arrived,settled]=[500,0].map(delta=>{
        world.look([0,0,seatDistance],inspect,delta);
        return new Vector3().setFromMatrixPosition(hero.matrixWorld);
      });
      near(arrived.distanceTo(settled),0,inspect ? 'coming in' : 'going out');
      stops.push(settled);
    }
    assert.ok(stops[0].distanceTo(stops[1])>1,`${name} steps by ${stops[0].distanceTo(stops[1])}`);
  });
}

function heights(root,names,cell) {
  const top=new Map(), corners=[new Vector3(),new Vector3(),new Vector3()], point=new Vector3();
  const at=({x,z})=>`${Math.floor(x/cell)},${Math.floor(z/cell)}`;
  for (const name of names) for (const {geometry:{attributes:{position},index,drawRange},matrixWorld} of root.getObjectsByProperty('name',name)) {
    const end=Math.min(index?.count ?? position.count,drawRange.start+drawRange.count);
    for (let i=drawRange.start;i<end;i+=3) {
      const [a,b,c]=corners.map((corner,j)=>corner.fromBufferAttribute(position,index ? index.getX(i+j) : i+j).applyMatrix4(matrixWorld));
      const parts=Math.min(24,Math.max(1,Math.ceil(Math.max(a.distanceTo(b),b.distanceTo(c),c.distanceTo(a))/cell)));
      for (let p=0;p<=parts;p++) for (let q=0;q<=parts-p;q++) {
        point.copy(a).multiplyScalar((parts-p-q)/parts).addScaledVector(b,p/parts).addScaledVector(c,q/parts);
        top.set(at(point),Math.max(top.get(at(point)) ?? -Infinity,point.y));
      }
    }
  }
  return place=>top.get(at(place)) ?? -Infinity;
}

for (const [kind,name,below,round] of [['ribbon','Rescue helicopter',['Alpine ridge','Chalet','Glacier lift'],42],['stack','Red-tailed hawk',['Navajo sandstone','Painted cliffs','Painted ledge'],60]]) {
  test(name+' flies clear of everything that stands under its route before the glass',t=>{
    const {clock}=play(kind), world=stand(t,{kind,clock},screens[0]), place=new Vector3();
    const roof=heights(world.scene,below,.5), flyer=world.scene.getObjectByName(name);
    let over=0;
    for (let i=0;i<round;i++) {
      world.look([0,0,seatDistance],false,16,clock+i);
      flyer.traverse(node=>{
        if (!node.isMesh || node.userData.overlay) return;
        const {position}=node.geometry.attributes;
        for (let v=0;v<position.count;v+=5) {
          place.fromBufferAttribute(position,v).applyMatrix4(node.matrixWorld);
          const floor=roof(place);
          if (floor>0) over++;
          assert.ok(place.y>floor,JSON.stringify({second:i,place,floor}));
        }
      });
    }
    assert.ok(over>50,`${name} passes over ${over} built places`);
  });
}

test('Coast drifts its paintings past both of their ends without a step, a seam or a mirror image',t=>{
  const {scene}=stand(t,play('heat'),screens[0]);
  const shaders=new Set();
  scene.traverse(({material})=>{ if(/\boverhead\(/.test(material?.fragmentShader)) shaders.add(material.fragmentShader); });
  assert.equal(shaders.size,2);
  const row=u=>{ const at=u-Math.floor(u); return [at,.5+.5*Math.sin(at*9),at*at]; };
  for(const source of shaders) {
    assert.doesNotMatch(source,/texture2D\((?:trade|polar)/,'a painting is read without its drift');
    const globals={seconds:0,painting:null};
    const paint=program([functionSource(source,'overhead')],globals,{textureGrad:(_,[u])=>row(u)});
    for(const seconds of [0,60,240,900]) {
      const at=u=>paint.call('overhead',['painting',[u+seconds*.0021,.3],[0,0],[0,0]]);
      let last=at(-1.4), rising=0, steps=0;
      for(let u=-1.4+1/512;u<2.4;u+=1/512) {
        const next=at(u);
        next.forEach((value,i)=>assert.ok(Math.abs(value-last[i])<.03,`a step of ${value-last[i]} at ${u}`));
        rising+=next[0]>last[0];
        steps++;
        last=next;
      }
      assert.ok(rising>.6*steps,'the clouds run backwards');
    }
  }
});

test('Farm windpump stands on the field with its wheel over the left border and every reading clear',t=>{
  const world=stand(t,{kind:'columns',clock:9},screens[0]);
  const {side}=opening(screens[0]);
  const pump=world.scene.getObjectByName('Farm windpump'), shadow=world.scene.getObjectByName('Windpump shadow');
  outInFront(world,pump);
  for (const eye of sitting.filter(([x])=>x>=0)) {
    const {camera}=world.look(eye,false,16), wheel=reach([pump],camera);
    assert.ok(wheel.left< -side-.01 && wheel.right> -side+.02,JSON.stringify({eye,wheel,side}));
  }
  for (const eye of sitting) {
    const {camera}=world.look(eye,false,16);
    const wheel=reach([pump],camera), readings=reach(landmark(world.scene,'columns'),camera);
    assert.ok(wheel.right<readings.left,JSON.stringify({eye,wheel,readings}));
  }
  const step=stride(world,pump,9);
  assert.ok(step.z>1,`the windpump steps by ${step.toArray()}`);
  near(step.y,groundHeight(pumpX+step.x,pumpZ+step.z)-groundHeight(pumpX,pumpZ),'its feet against the field');
  world.look([0,0,seatDistance],false,16);
  assert.ok(shadow.position.equals(pump.position));
  const {position,rig}=pump.geometry.attributes, tip=new Vector3();
  world.look([0,0,seatDistance],true);
  for (const eye of sitting) {
    const {camera}=world.look(eye,true,16);
    let left=Infinity, right=-Infinity;
    for (let i=0;i<position.count;i++) {
      if (Math.round(rig.getX(i))!==2) continue;
      const {x}=tip.fromBufferAttribute(position,i).applyMatrix4(pump.matrixWorld).project(camera);
      left=Math.min(left,x);
      right=Math.max(right,x);
    }
    assert.ok(left>-1.01 && right> -side && (eye[0]<0 || left< -side-.01),JSON.stringify({close:eye,left,right,side}));
  }
});

test('Harbor tug rides the water that runs over the lower edge',t=>{
  const world=stand(t,{kind:'beams',clock:1},screens[0]);
  const tug=world.scene.getObjectByName('Harbor tug');
  for (let i=0;i<40;i++) {
    const {camera,shore}=world.look([0,0,seatDistance],false,16,1+3*i), {bottom,top,left,right}=reach([tug],camera);
    assert.ok(top*screens[0].heightMm/2<shore && left>-1 && right<1,JSON.stringify({clock:1+3*i,top,bottom,left,right}));
  }
});

test('Cove shows its whole ring of shares above the controls, wide and close, and comes in on it',t=>{
  const world=stand(t,play('ring'),screens[0]);
  for (const screen of screens) {
    world.resize(screen);
    const {sill,side,ceiling}=opening(screen), widths=[];
    for (const inspect of [false,true]) {
      world.look([0,0,seatDistance],inspect);
      for (const eye of [...sitting,leaning]) {
        const box=bounds(world.scene.getObjectByName('Caldera'),world.look(eye,inspect,16).camera);
        assert.ok(box.bottom>=sill && box.top<=ceiling && box.left>=-side && box.right<=side,JSON.stringify({screen:screen.name,inspect,eye,box,sill}));
        if (eye[1]) continue;
        const face=(box.top-box.bottom)*screen.heightMm/((box.right-box.left)*screen.widthMm);
        assert.ok(face>.5,`${screen.name} shares seen at ${face}`);
        if (eye[2]===seatDistance && !eye[0]) widths.push(box.right-box.left);
      }
    }
    assert.ok(widths[1]>1.4*widths[0],`${screen.name} ring grows from ${widths}`);
  }
});

test('Cove runs over both side borders without a gap in the wide view: its mountain meets its sea in front of the glass, from every seat',t=>{
  const world=stand(t,play('ring'),screens[0]),shown=['Stratovolcano and lava deltas','Cove surface'].map(name=>world.scene.getObjectByName(name));
  const ray=new Raycaster(),toward=new Vector3();
  for (const screen of screens.slice(0,3)) {
    world.resize(screen);
    const [halfWidth,halfHeight]=[screen.widthMm/2,screen.heightMm/2];
    for (const eye of [...sitting,leaning]) {
      const pass=world.look(eye,false,16),{right,up,point,units}=glass(pass),{position}=pass.camera,behind=[];
      for (const side of [-1,1]) for (const inward of [7,10]) for (let y=halfHeight-6;y>0;y-=3) {
        toward.copy(point).addScaledVector(right,side*(halfWidth-inward)*units).addScaledVector(up,y*units).sub(position);
        const away=toward.length(),hits=[];
        ray.set(position,toward.normalize());
        for (const node of shown) Mesh.prototype.raycast.call(node,ray,hits);
        const nearest=Math.min(...hits.map(({distance})=>distance));
        if (!(nearest<away)) behind.push({side,inward,y,mm:(nearest/away-1)*seatDistance});
      }
      assert.deepEqual(behind,[],`${screen.name} from ${eye}`);
    }
  }
});

test('The strip of land before the scene belongs to the wide view: the close view and the opened chart keep the whole opening',()=>{
  const projection=createProjection();
  for (const screen of screens.slice(0,3)) for (const kind of kinds) {
    const sill=framing=>view(projection,{...screen,top:0,bottom:screen.height},kind,[0,0,seatDistance],framing).opening.sill,whole=.065*screen.heightMm-screen.heightMm/2;
    assert.ok(Math.abs(sill({})-whole-7)<1e-6,`${kind} wide ${sill({})-whole}`);
    near(sill({detail:1}),whole,`${kind} close`);
    near(sill({spread:1}),whole,`${kind} opened`);
  }
});
