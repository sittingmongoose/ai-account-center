import assert from 'node:assert/strict';
import test from 'node:test';
import { MathUtils, Matrix4, Vector3 } from 'three';
import { viewerTravel } from '../hologram/eye.js';
import { createProjection, tilts, windowOpening } from '../hologram/projection.js';
import { reel } from './browser/optics/samples.js';
import { controlsHidden, controlsShown, laptop, shown } from './fixtures/hologram-flights.mjs';

const away=laptop.eyeZ,pictureTurn=1.5,round=Array.from({length:360/pictureTurn+3},(_,i)=>(i-1)*pictureTurn-180);
const spots=[-111,0,111].flatMap(x=>[-53,0,53].flatMap(y=>[0,-97].map(z=>new Vector3(x*(away-z)/away,y*(away-z)/away,z))));

function onGlass({camera,seat,seatDepth},{matrixWorld}) {
  const size=seatDepth/away,middle=new Vector3(0,0,-seatDepth).applyQuaternion(camera.quaternion).add(seat);
  return new Matrix4().compose(middle,camera.quaternion,new Vector3(size,size,size)).invert().multiply(matrixWorld);
}

function seen(glass,thing) {
  const {x,y,z}=thing.clone().applyMatrix4(glass),nearer=away/(away-z);
  return [x*nearer,y*nearer];
}

function strongestKick(turns,look) {
  const glasses=turns.map(look);
  let strongest={millimetres:0};
  for (let i=1;i<glasses.length-1;i++) {
    const back=glasses[i].clone().invert();
    for (const spot of spots) {
      const thing=spot.clone().applyMatrix4(back),[before,now,after]=[i-1,i,i+1].map(at=>seen(glasses[at],thing));
      const millimetres=Math.hypot(before[0]-2*now[0]+after[0],before[1]-2*now[1]+after[1]);
      if (millimetres>strongest.millimetres) strongest={millimetres,turn:turns[i]};
    }
  }
  return strongest;
}

function kickOf({passes,rig,show,follow},zoom,turns=round) {
  show(77,zoom,turns[0]-pictureTurn);
  return strongestKick(turns,turn=>{
    follow(77,zoom,turn);
    return onGlass(passes()[0],rig().root);
  });
}

const looks=[['wide',controlsHidden,0,.8],['halfway',controlsHidden,.5,.8],['close',controlsHidden,1,1.1],['close with the controls shown',controlsShown,1,1.1]];

for (const {kind} of reel.scenes) test(`${kind} turns all the way round, and nothing at the glass gets a kick`,t=>{
  const world=shown(t,{kind});
  for (const [look,pane,zoom,most] of looks) {
    world.resize(pane);
    const {millimetres,turn}=kickOf(world,zoom);
    t.diagnostic(`${look}: at most ${millimetres.toFixed(2)} mm in one picture, at ${turn} degrees`);
    assert.ok(millimetres<most,`${look}: ${millimetres.toFixed(2)} mm at ${turn} degrees`);
  }
});

test('Every world sets off without a kick in a measured browser window as well',t=>{
  for (const {kind} of reel.scenes) {
    const {millimetres}=kickOf(shown(t,{kind,pane:controlsHidden,config:{...laptop,tabletop:undefined}}),0,[-pictureTurn,0,pictureTurn]);
    t.diagnostic(`${kind}: ${millimetres.toFixed(2)} mm`);
    assert.ok(millimetres<1.2,`${kind}: ${millimetres.toFixed(2)} mm`);
  }
});

const shapes={broad:[18,10,7],deep:[7,8,18],tall:[8,22,8]},fits={'the stage':true,'a measured browser window':undefined};

function boxInView(tabletop,[broad,tall,deep],station,{widthMm,heightMm}=laptop) {
  const projection=createProjection(),centre=new Vector3(0,tall,26),upright=new Vector3(0,1,0);
  const straight=[-deep,deep].flatMap(z=>[-tall,tall].flatMap(y=>[-broad,broad].map(x=>new Vector3(x,y,z)))),corners=straight.map(corner=>corner.clone());
  const config={...laptop,tabletop,widthMm,heightMm},{width,height,top,bottom}=controlsHidden,matrixWorld=new Matrix4();
  return swing=>{
    const turn=MathUtils.degToRad(station+swing);
    corners.forEach((corner,i)=>corner.copy(straight[i]).applyAxisAngle(upright,turn).add(centre));
    const [pass]=projection.update({width,height,bufferWidth:2*width,bufferHeight:2*height,config,eye:new Vector3(0,0,away),
      framing:{kind:'heat',points:corners,top,bottom,detail:1,inspection:{pitch:.35,level:12,windowFrame:{pitch:.35,tilt:tilts.close,centre,corners,swing:MathUtils.degToRad(swing)}}}});
    return {pass,corners,box:{matrixWorld:matrixWorld.makeRotationY(turn).setPosition(centre)}};
  };
}

for (const [fit,tabletop] of Object.entries(fits)) test(`A box turns all the way round before ${fit}, and nothing at the glass gets a kick`,t=>{
  for (const [shape,sides] of Object.entries(shapes)) for (const station of [0,13,-48]) {
    const view=boxInView(tabletop,sides,station),{millimetres,turn}=strongestKick(round,swing=>{ const {pass,box}=view(swing); return onGlass(pass,box); });
    t.diagnostic(`${shape}, resting at ${station} degrees: at most ${millimetres.toFixed(2)} mm in one picture, at ${turn} degrees`);
    assert.ok(millimetres<1,`${shape}, resting at ${station} degrees: ${millimetres.toFixed(2)} mm at ${turn} degrees`);
  }
});

function shareOfFrame({pass,corners}) {
  const glass=onGlass(pass,{matrixWorld:new Matrix4()}),points=corners.map(corner=>corner.clone().applyMatrix4(glass)),{halfWidth,halfHeight}=windowOpening(laptop);
  const share=(along,half,travel)=>{
    const [one,other]=[1,-1].map(way=>Math.max(...points.map(point=>way*point[along]+(half*point.z+travel*Math.abs(point.z))/away)));
    return (one+other)/(2*half);
  };
  const [less,more]=[share('x',.97*halfWidth,viewerTravel.x),share('y',.97*halfHeight,viewerTravel.y)].sort((a,b)=>a-b);
  return {share:more,undecided:less>.96*more};
}

test('A close subject that stands straight fills its frame exactly, at whatever angle it rests, and turned it takes hardly more',t=>{
  const turned=[],decided=[],undecided=[];
  for (const sides of Object.values(shapes)) for (let station=-90;station<90;station+=5) {
    const view=boxInView(true,sides,station),straight=shareOfFrame(view(0));
    (straight.undecided ? undecided : decided).push(straight.share);
    for (let swing=-180;swing<180;swing+=6) turned.push(shareOfFrame(view(swing)).share);
  }
  const range=shares=>[Math.min(...shares),Math.max(...shares)],told=shares=>range(shares).map(share=>share.toFixed(4)).join(' to ');
  t.diagnostic(`straight ${told(decided)}, straight with width and height equally tight ${told(undecided)}, turned ${told(turned)} of its frame`);
  for (const [shares,least,most] of [[decided,.9999,1.0001],[undecided,.989,1.0001],[turned,.9,1.08]]) {
    const [smallest,largest]=range(shares);
    assert.ok(smallest>least && largest<most,`${told(shares)} of its frame, not ${least} to ${most}`);
  }
});
