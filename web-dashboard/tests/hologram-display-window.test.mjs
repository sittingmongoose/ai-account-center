import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { applyMotion, limitOffset, measuredEye } from '../hologram/eye.js';
import { createProjection, defaults, tilts } from '../hologram/projection.js';

const config = { ...defaults, window: true, auto: true, eyeY: 0, eyeZ: 550, widthMm: 304, heightMm: 190 };
const levels = {skyline:19,columns:15,ring:11,deck:13,beams:3,stack:16,ribbon:15,heat:10};
const size = { width: 1520, height: 950, bufferWidth: 3040, bufferHeight: 1900 };
const corners = [];
for (const x of [-32,32]) for (const y of [0,36]) for (const z of [7,45]) corners.push(new Vector3(x,y,z));
const close = (a,b) => assert.ok(Math.abs(a-b)<1e-7, `${a} should be ${b}`);

test('A calibrated window accepts eyes on either side of screen center and keeps the tabletop safety limits separate', () => {
  const projection = createProjection();
  for (const y of [-65,0,65]) {
    const offset = {x:-75,y,z:120};
    const eye = applyMotion(config,offset,true);
    assert.deepEqual(eye,{x:-75,y,z:670});
    assert.equal(measuredEye(config),true);
    assert.equal(limitOffset(config,'y',y),y);
    assert.equal(projection.update({...size,config,eye}).length,1);
    for (const mode of ['flat','duo']) assert.equal(projection.update({...size,config:{...config,mode,window:false},eye}).length,0);
  }
  for (const z of [0,70,NaN]) assert.equal(projection.update({...size,config,eye:{x:0,y:0,z}}).length,0);
  for (const heightMm of [0,NaN,Infinity]) assert.equal(projection.update({...size,config:{...config,heightMm}}).length,0);
});

test('Calibrated overviews see the same tabletop from above as the folded observer', () => {
  const projection = createProjection();
  const horizontal = new Vector3(0,0,-1);
  function pitch(kind,level,options={},detail=0) {
    const framing = {kind,points:corners,top:0,bottom:size.height,detail,inspection:{pitch:0.35,level}};
    const [{camera}] = projection.update({...size,config:{...config,...options},framing});
    return Math.asin(-horizontal.clone().applyQuaternion(camera.quaternion).y);
  }
  for (const [kind,level,portrait] of [['skyline',19,.224],['columns',15,.258],['deck',13,.258],['stack',16,.36],['ring',11,.378],['ribbon',15,.46],['beams',3,.95],['heat',10,.82]]) {
    const angle = Math.atan2(defaults.eyeY-level,defaults.eyeZ-26);
    close(pitch(kind,level,{eyeZ:defaults.eyeZ}),Math.max(angle,portrait));
    const expected = Math.max(Math.atan2(defaults.eyeY-level,config.eyeZ-26),portrait);
    close(pitch(kind,level),expected);
    close(pitch(kind,level,{window:false,eyeY:defaults.eyeY,eyeZ:defaults.eyeZ}),portrait);
    close(pitch(kind,level,{},1),.35);
    close(pitch(kind,level,{},.5),(expected+.35)/2);
  }
});

test('A tabletop is seen from above at one angle while the physical display distance changes', () => {
  const projection = createProjection();
  const reference = new Vector3(0,0,-1);
  for (const [kind,level] of Object.entries(levels)) {
    const framing = {kind,points:corners,top:36,bottom:size.height-60,inspection:{pitch:.35,level}};
    function frame(eyeZ,detail,eye) {
      const layout = {...config,tabletop:true,eyeZ};
      const [pass] = projection.update({...size,config:layout,eye,framing:{...framing,detail}});
      const {camera,seat} = pass;
      const z = eye?.z ?? eyeZ;
      const p = camera.projectionMatrix.elements;
      close(p[0],2*z/layout.widthMm);
      close(p[5],2*z/layout.heightMm);
      if (!eye) close(camera.position.distanceTo(seat),0);
      return Math.asin(-reference.clone().applyQuaternion(camera.quaternion).y);
    }
    for (const depth of [420,550,680]) for (const detail of [0,.5,1]) {
      close(frame(depth,detail),tilts.wide);
      close(frame(depth,detail,{x:-68,y:46,z:depth-115}),tilts.wide);
      close(frame(depth,detail,{x:55,y:-48,z:depth+134}),tilts.wide);
    }
  }
});

for (const layout of [config,{...config,tabletop:true}]) test('A step left, rise and lean leave the display fixed and move near and far points in opposite directions'+(layout.tabletop ? ' on a tabletop' : ''), () => {
  for(const kind of [null,'skyline','columns','ring','deck','beams','stack','ribbon','heat']) {
    const framing = kind && {kind,points:corners,top:0,bottom:size.height};
    const projection = createProjection();
    let pass;
    const from = (x,y,z) => {
      const passes = projection.update({...size,config:layout,eye:{x,y,z},framing});
      assert.equal(passes.length,1,kind ?? 'preview');
      pass = passes[0];
      return pass.camera;
    };
    const origin = from(0,0,550);
    const ahead = origin.position.clone();
    const right = new Vector3(1,0,0).applyQuaternion(origin.quaternion);
    const up = new Vector3(0,1,0).applyQuaternion(origin.quaternion);
    const normal = new Vector3(0,0,1).applyQuaternion(origin.quaternion);
    const plane = kind && layout.tabletop ? pass.seat.clone().addScaledVector(normal,-pass.seatDepth)
      : new Vector3(0,kind ? levels[kind] : 21,26);
    const offset = plane.clone().addScaledVector(right,9).addScaledVector(up,5);
    const pin = offset.clone().project(origin);
    const front = offset.clone().addScaledVector(normal,12);
    const back = offset.clone().addScaledVector(normal,-12);
    const xFront = front.clone().project(origin).x;
    const xBack = back.clone().project(origin).x;
    const span = camera => front.clone().addScaledVector(right,1).project(camera).x - front.clone().project(camera).x;
    const neutralWidth = span(origin);
    for(const [x,y,z] of [[-80,-60,550],[-80,60,550],[75,-40,550],[0,0,390],[0,0,770]]) {
      const view = from(x,y,z);
      const pinned = offset.clone().project(view);
      close(pinned.x,pin.x);
      close(pinned.y,pin.y);
      const travel = view.position.clone().sub(ahead);
      if(x) {
        close(travel.dot(up)/travel.dot(right),y/x);
        assert.ok((front.clone().project(view).x-xFront)*x < 0);
        assert.ok((back.clone().project(view).x-xBack)*x > 0);
      } else {
        assert.ok((span(view)-neutralWidth)*(550-z)>0);
      }
    }
  }
});

for (const tabletop of [false,true]) test('Moving the viewer reuses an unchanged fit, including freshly supplied equal points'+(tabletop ? ' on a tabletop' : ''), t => {
  const projection = createProjection();
  const framing = {kind:'skyline', points:corners, top:35, bottom:size.height-25};
  const view = {...size, config:{...config,tabletop}, framing};
  const apply = t.mock.method(Vector3.prototype, 'applyMatrix4');
  const [{camera}] = projection.update(view);
  const initial = camera.position.clone();
  apply.mock.resetCalls();
  framing.points = corners.map(point => point.clone());
  const [{camera:moved}] = projection.update({...view, eye:new Vector3(-34,27,435)});
  assert.ok(initial.distanceTo(moved.position) > 0);
  assert.equal(apply.mock.callCount(), 0, 'Unchanged framing points were projected again after an eye-only movement');
});

for (const tabletop of [false,true]) test('Every live edit produces the same camera and airspace fit as a fresh projection'+(tabletop ? ' on a tabletop' : ''), () => {
  const warm = createProjection();
  const framing = {kind:'ring',points:corners.map(point => point.clone()),top:0,bottom:size.height};
  const layout = {...config,tabletop};
  const view = {...size, config:layout, framing, eye:new Vector3(-40,33,492)};
  const snapshot = projection => {
    const [{camera,seat}] = projection.update(view);
    assert.equal(Boolean(seat), layout.window);
    return [camera.matrixWorld, camera.matrixWorldInverse, camera.projectionMatrix, camera.projectionMatrixInverse]
      .flatMap(matrix => matrix.elements).concat(seat?.toArray(), framing.airspace?.captionScale);
  };
  const check = () => {
    const expected = snapshot(createProjection());
    if (framing.airspace) framing.airspace.captionScale = NaN;
    const actual = snapshot(warm);
    assert.deepEqual(actual,expected);
    return actual;
  };
  const previous = check();
  for (const axis of ['x','y','z']) {
    const index = corners.length-1;
    framing.points[index][axis] += 33;
    const next = check();
    if (tabletop) assert.deepEqual(next,previous,'the stage is fixed by the world and the opening: '+axis);
    else assert.notDeepEqual(previous,next,axis);
    framing.points[index].copy(corners[index]);
    assert.deepEqual(check(),previous);
  }
  framing.points.push(new Vector3(-129,20,28));
  check();
  framing.points.pop();
  check();
  framing.top = 88;
  check();
  framing.bottom -= 165;
  check();
  layout.widthMm = 263;
  check();
  layout.heightMm = 148;
  check();
  layout.eyeZ = 432;
  check();
  framing.airspace = {rotation:.3,scale:1,lift:8,overflight:{radius:15,path:[new Vector3(15,184,24),new Vector3(-75,33,44)]}};
  check();
  framing.airspace.overflight.path[0].y = 235;
  check();
  framing.kind = 'heat';
  framing.heatView = 'dial';
  check();
  framing.inspection = {pitch:.38,level:7};
  for (const key of ['detail','turn','spread']) {
    for (const value of [.25,.9,0]) {
      framing[key] = value;
      check();
    }
  }
  layout.tabletop = !tabletop;
  check();
  layout.window = false;
  assert.deepEqual(warm.update(view), []);
  view.eye.set(-30,260,350);
  check();
});
