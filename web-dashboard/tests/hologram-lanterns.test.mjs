import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { lanterns } from '../hologram/worlds/lanterns.js';
import { focusTransition } from '../hologram/choreography.js';
import { caption } from '../hologram/inscription.js';
import { nativeCaption } from '../../ios-app/Renderer/labels.js';
import { fromGlass, shown } from './fixtures/hologram-flights.mjs';

const values = ['13.2%', '$12,745.95 USD', '41 h 59 min', 'Unavailable', '2,508,900,010 tokens'];
const data = values.map((text,i) => ({ id:'info-'+i, label:['Balance','Estimated cost','Time until reset','Account status','Total tokens'][i],text }));

function scene(selected,count=5,style='cinematic',label,items=data) {
  const root = new THREE.Group(), targets = new Map(), views = [];
  const phase = {time:{value:0}};
  const model = { kind:'deck',root,targets,phase };
  lanterns({
    root,exhibit:{ items:items.slice(0,count) },style,phase,selected:items[selected].id,
    label:label ?? ((text,w,h) => {
      const plane = new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial());
      plane.userData.text = text;
      return plane;
    }),
    animate:fn => model.frame=fn, tick:fn => model.tick=fn, follow:fn => model.placed=fn,
    prepareView:fn => views.push(fn), pick:(node,item) => targets.set(node,item),
  });
  model.view = eye => views.forEach(fn => fn(eye));
  return model;
}

test('Kyoto umbrellas follow the same folding and depth transfer as the trees all the way up the lane',()=>{
  const {root,phase,view}=scene(2);
  phase.folded=true;
  view(new THREE.Vector3(-70,180,240));
  const crowd=root.getObjectByName('Evening promenade').material;
  const pagoda=root.getObjectByName('Five storeys of Yasaka').material;
  assert.equal(crowd.uniforms.vista,pagoda.uniforms.vista);
  const transform=shader=>shader.match(/vec4 street\(vec3 p\)[^}]+}/)[0];
  assert.equal(transform(crowd.vertexShader),transform(pagoda.vertexShader));
  for(const shader of [crowd.vertexShader,pagoda.vertexShader]){
    assert.match(shader,/projectionMatrix\*modelViewMatrix\*street\(p\);\s*gl_Position.z=mix\(gl_Position.z,gl_Position.w,.64\)/);
  }
});

function lanternLines(text,label='Balance') {
  const printed=[];
  scene(0,1,'cinematic',(line,w,h)=>{
    printed.push(line);
    return new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial());
  },[{id:'only',label,text}]);
  assert.equal(printed.length,2);
  assert.equal(printed[0].replace('\n',' '),label);
  return printed[1].split('\n');
}
const separators=/ · | /u;

test('lantern amounts break between words, keep a number with its unit where it fits, and lose no word',()=>{
  for(const [text,lines] of [
    ['26.7M tokens · $34.38',['26.7M','tokens','$34.38']],
    ['62.5K credits · 1 banked',['62.5K','credits','1 banked']],
    ['a 2,508,900,010',['a','2,508,900,010']],
    ['41 h 59 min',['41 h','59 min']],
  ]) assert.deepEqual(lanternLines(text),lines);
  for(const text of ['26.7M tokens · $34.38','62.5K credits · 1 banked','$12,745.95 USD','41 h 59 min',
    '2,508,900,010 tokens','US$ 12.345.678,90 spent','Read 13m ago','2 of 3 resets left','1 banked · 62.5K credits']) {
    assert.deepEqual(lanternLines(text).flatMap(line=>line.split(separators)),text.split(separators));
  }
});

test('lantern text without a space keeps every character and short amounts stay on one line',()=>{
  for(const text of ['658M','97.5%','$1,827.02','Unavailable']) assert.deepEqual(lanternLines(text),[text]);
  const address='a.very.long.example.name.with.more.parts@example.invalid';
  const lines=lanternLines(address);
  assert.ok(lines.length>1);
  assert.equal(lines.join(''),address);
  assert.equal(lanternLines('Codex '+address).join('').replace(' ',''),'Codex'+address);
});

function check(model) {
  model.root.updateMatrixWorld(true);
  let edge = -36;
  for (const [sign,item] of model.targets) {
    const box = new THREE.Box3().setFromObject(sign,true);
    assert.ok(box.min.x>edge && box.max.x<36,item.id+' horizontal clearance');
    assert.ok(box.min.y>=0 && box.max.y<38 && box.min.z>=-19 && box.max.z<=19);
    edge = box.max.x;
  }
}

test('every page size keeps the enlarged selection clear of adjacent lanterns through reveal',() => {
  for (let n=1;n<=5;n++) {
    const model = scene(n-1,n);
    assert.deepEqual([...model.targets.values()],data.slice(0,n));
    for (const t of [0,.3,.68,1]) {
      model.frame(t);
      model.tick(t*11);
      model.view(new THREE.Vector3(-12,84,137));
      check(model);
    }
    assert.ok([...model.targets.keys()].every((sign,i) => i===n-1 || sign.parent.scale.x<[...model.targets.keys()][n-1].parent.scale.x));
  }
});

test('interrupted focus transfers preserve order and keep all text tappable',() => {
  let previous = scene(0);
  const eye = new THREE.Vector3(-12,77,139);
  for (const i of [4,1,3,2]) {
    const next = scene(i);
    const slide = focusTransition(previous,next);
    for (const ms of [0,53,81,i===2 ? 400 : 49]) {
      slide(ms);
      next.view(eye);
      check(next);
      for (const [sign,item] of next.targets) {
        for (const plane of sign.children.slice(1)) {
          for (const u of [-.45,0,.45]) {
            const p = plane.localToWorld(new THREE.Vector3(u*plane.geometry.parameters.width,0,0));
            const ray = new THREE.Raycaster(eye,p.sub(eye).normalize());
            const hit = ray.intersectObject(next.root)[0];
            assert.equal(hit.object,plane,item.id+' hidden');
            assert.equal(next.targets.get(hit.object.parent),item);
          }
        }
      }
    }
    previous = next;
  }
});

test('native ink uses Core Text fitting and hits only the covered texels on a lit selection',t => {
  const original = globalThis.__aacCaption;
  t.after(() => {
    if (original === undefined) delete globalThis.__aacCaption;
    else globalThis.__aacCaption=original;
  });
  const specs = [];
  globalThis.__aacCaption = json => {
    const spec = JSON.parse(json);
    specs.push(spec);
    const {width,height} = spec;
    const data = new Uint8Array(width*height*4);
    for (let y=0;y<height;y++) for (let x=0;x<width;x++) {
      data[(y*width+x)*4+3] = y>height/2 && x<width/2 ? 255 : 0;
    }
    return data;
  };
  const model = scene(0,1,'cinematic',nativeCaption);
  const [sign] = model.targets.keys();
  const [body,...lines] = sign.children;
  model.root.updateMatrixWorld(true);
  assert.deepEqual(specs.map(spec => spec.lines[0]),[data[0].label,data[0].text]);
  assert.ok(specs.every(spec => spec.fit && !spec.background && spec.weight>=700 && (spec.color&255)===255));
  assert.ok(specs[1].weight>specs[0].weight);
  assert.ok(body.material.uniforms.heat.value<.8);
  assert.ok(model.root.getObjectByName('Rain polished flagstones').material.uniforms.lights.value[0].z>1.5);
  for (const line of lines) {
    const {width,height} = line.geometry.parameters;
    const direction = new THREE.Vector3(0,0,-1).transformDirection(line.matrixWorld);
    for (const x of [-.25,.25]) for (const y of [-.25,.25]) {
      const from = line.localToWorld(new THREE.Vector3(x*width,y*height,10));
      const [hit] = new THREE.Raycaster(from,direction).intersectObject(sign);
      assert.equal(hit.object,x<0 && y>0 ? line : body);
    }
  }
});

test('the open brass handle joins the suspension and the high rope bows under the middle lamp',() => {
  const model = scene(2);
  model.root.updateMatrixWorld(true);
  const ropes = model.root.getObjectByName('Braided hemp');
  const anchors = [];
  const matrix = new THREE.Matrix4();
  for (const [i,sign] of [...model.targets.keys()].entries()) {
    const body = sign.children[0];
    const direction = new THREE.Vector3(0,0,-1).transformDirection(body.matrixWorld);
    const cast = (x,y) => new THREE.Raycaster(body.localToWorld(new THREE.Vector3(x,y,8)),direction).intersectObject(body);
    assert.equal(cast(0,11.45).length,0);
    for (const x of [-2,2]) {
      const [hit] = cast(x,11.8);
      assert.equal(body.geometry.attributes.part.getX(hit.face.a),2);
    }
    ropes.getMatrixAt(i,matrix);
    anchors.push(new THREE.Vector3(0,-.5,0).applyMatrix4(matrix));
    const knot = new THREE.Vector3(0,.5,0).applyMatrix4(matrix);
    assert.ok(knot.distanceTo(sign.localToWorld(new THREE.Vector3(0,12,0)))<.00001);
  }
  assert.ok(anchors[2].y<Math.min(anchors[0].y,anchors[4].y)-.45);
});

test('the hanging lanterns swing below fixed anchors and share their moving glow with wet leaves and paving',()=>{
  const model=scene(2);
  const lamps=[...model.targets.keys()];
  const ropes=model.root.getObjectByName('Braided hemp');
  const leaves=model.root.getObjectByName('Fallen and drifting momiji');
  const lights=model.root.getObjectByName('Rain polished flagstones').material.uniforms.lights.value;
  assert.equal(leaves.material.uniforms.lights.value,lights);
  assert.equal(leaves.material.uniforms.clock,model.phase.time);
  assert.equal(leaves.count,486);
  const wire=new THREE.Matrix4(),fixed=[],centers=[];
  for(let frame=0;frame<=144;frame++){
    const time=frame===144?0:frame/12;
    model.phase.time.value=time;
    model.tick(time);
    model.view(new THREE.Vector3(0,115,115));
    check(model);
    for(const [i,lamp] of lamps.entries()){
      ropes.getMatrixAt(i,wire);
      const hook=new THREE.Vector3(0,-.5,0).applyMatrix4(wire);
      const knot=new THREE.Vector3(0,.5,0).applyMatrix4(wire);
      const center=lamp.getWorldPosition(new THREE.Vector3());
      const arm=hook.distanceTo(center);
      if(!frame) fixed.push({hook,arm,center});
      assert.ok(hook.distanceTo(fixed[i].hook)<.00001);
      assert.ok(Math.abs(arm-fixed[i].arm)<.00001);
      assert.ok(knot.distanceTo(lamp.localToWorld(new THREE.Vector3(0,12,0)))<.00001);
      assert.ok(Math.abs(lights[i].x-center.x)<1e-6 && Math.abs(lights[i].w-center.y)<1e-6);
      if(!time) assert.ok(center.equals(fixed[i].center));
      if(i===2) centers.push(center.x);
    }
  }
  assert.ok(Math.max(...centers)-Math.min(...centers)>1.2);
});

test('The raised festival stand keeps the supplied readings legible through side turns and across the crease', t=>{
  const view=foldedWorld(t,{kind:'deck',id:'info-kpis',items:data},2);
  const {scene,stage,frame,display,size}=view;
  const stand=scene.getObjectByName('Braided hemp');
  const street=scene.getObjectByName('Rain polished flagstones');
  const lamps=[];
  scene.traverse(n=>{if(n.name==='Silk lantern') lamps.push(n);});
  assert.equal(lamps.length,5);
  const wire=new THREE.Matrix4();
  const v=new THREE.Vector3();
  for(const [y,z,angle] of [[314,223,134.06],[180,490,111.13],[150,120,134.06],[420,208,105],[680,120,90]]){
    const seat={x:0,y,z};
    for(const turn of [0,45,90,120,180,270,325]) for(const gap of [0,6]){
      const bases=[];
      for(const x of [-115,0,115]){
        frame({x,y,z},turn,angle,gap,seat);
        const posts=[];
        for(const [i,lamp] of lamps.entries()){
          const light=street.material.uniforms.lights.value[i];
          const source=street.worldToLocal(lamp.getWorldPosition(v));
          assert.ok(Math.abs(source.y-light.w)<1e-5);
          assert.ok(Math.abs(Math.hypot(source.x-light.x,source.z-light.y)-1.4)<1e-5);
          stand.getMatrixAt(i,wire);
          const end=stand.localToWorld(v.set(0,.5,0).applyMatrix4(wire));
          assert.ok(end.distanceTo(lamp.localToWorld(new THREE.Vector3(0,12,0)))<1e-4);
          for(const text of lamp.children.slice(1)){
            const center=display(text.getWorldPosition(v));
            assert.equal(stage.point(...center)?.item.id,data[i].id);
            const vertices=text.geometry.attributes.position;
            for(let j=0;j<vertices.count;j++){
              const [u,w]=display(text.localToWorld(v.fromBufferAttribute(vertices,j)));
              assert.ok(u>0 && u<1 && w*size.height>size.top && w*size.height<size.bottom,JSON.stringify({x,y,z,turn,angle,gap,u,w}));
              if(gap) assert.ok(w<.5-gap/(2*157.72));
            }
          }
        }
        for(const i of [stand.count-14,stand.count-7]){
          stand.getMatrixAt(i,wire);
          posts.push(stand.localToWorld(v.set(0,-.5,0).applyMatrix4(wire)).clone());
        }
        if(!bases.length) bases.push(...posts);
        else posts.forEach((p,i)=>assert.ok(p.distanceTo(bases[i])<1e-5));
      }
    }
  }
});

test('In the upright window the front lantern faces the glass, covered ones turn into their open side, and all hold still when the head moves', t=>{
  const exhibit={kind:'deck',items:data.map((item,i)=>({...item,value:5-i,tone:'accent'}))};
  const upright={...defaults,mode:'flat',window:true,auto:true,tabletop:true,gentle:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:0,eyeZ:550,headShare:.7,reference:'margin'};
  const azimuth=direction=>Math.atan2(direction.x,direction.z)*180/Math.PI;
  function turns(config,seat,eye,inspect) {
    const {scene,stage,passes}=foldedWorld(t,exhibit),faces=[],own=[];
    for (let i=0;i<3;i++) assert.ok(stage.frame({...config,seat},eye,1,8,true,500,{inspect}));
    scene.updateMatrixWorld(true);
    const glass=new THREE.Vector3(0,0,1).applyQuaternion(passes()[0].camera.quaternion);
    scene.traverse(({userData,children:[sign]})=>{
      if (!userData.motionId?.startsWith('lantern:')) return;
      faces.push(azimuth(new THREE.Vector3(0,0,1).transformDirection(sign.matrixWorld))-azimuth(glass));
      own.push(Math.abs(sign.rotation.y));
    });
    assert.equal(faces.length,5);
    return {faces,own};
  }
  const seat={x:0,y:0,z:550};
  for (const inspect of [false,true]) {
    const {faces:still,own}=turns(upright,seat,seat,inspect);
    assert.ok(Math.abs(still[0])<3,`${still}`);
    assert.ok(still.slice(1).every(degrees=>degrees>-3 && degrees<25),`${still}`);
    if (inspect) assert.ok(still.slice(1).every(degrees=>degrees>15) && own.every(turn=>turn>.3),`${still}`);
    turns(upright,seat,{x:-42,y:20,z:550},inspect).faces.forEach((degrees,i)=>assert.ok(Math.abs(degrees-still[i])<1e-6));
  }
  const table={...defaults,mode:'flat',window:false,auto:true,tabletop:true,widthMm:290.53,heightMm:188.84,eyeX:0,eyeY:260,eyeZ:350};
  assert.ok(turns(table,{x:0,y:260,z:350},{x:0,y:260,z:350},true).own.every(turn=>turn<.06));
});

test('The whole Kyoto amount clears the upper lip while rising and zooming from every quarter', t=>{
  const items=data.slice();
  items[2]={...items[2],label:'Cost',text:'$184.20'};
  const {scene,stage,frame,display,size}=foldedWorld(t,{kind:'deck',id:'info-kpis',items},2);
  let amount;
  scene.traverse(n=>{ if(n.userData.text===items[2].text) amount=n; });
  assert.ok(amount);
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,angle:134.06,stripMm:6,seat,tabletop:true,bendRadius:3.1*360/(45.94*Math.PI)};
  const v=new THREE.Vector3();
  for(const turn of [0,90,180,270]) for(const x of [-90,0,90]){
    const eye={...seat,x};
    frame(eye,turn,134.06,6,seat);
    for(let i=0;i<58;i++){
      const progress=Math.min(1,i/20);
      stage.frame(config,eye,progress,i*.068,true,68,{angle:turn*Math.PI/180,inspect:i>20 && i<=41});
      const vertices=amount.geometry.attributes.position;
      for(let j=0;j<vertices.count;j++){
        const [a,b]=display(amount.localToWorld(v.fromBufferAttribute(vertices,j)));
        assert.ok(a>0 && a<1 && b*size.height>size.top && b<.5-3/157.72,JSON.stringify({i,a,b,x,turn}));
      }
    }
  }
});

const degrees=THREE.MathUtils.radToDeg;
function signsIn(root) {
  const signs=[];
  root.traverse(node=>{ if(node.userData.motionId?.startsWith('lantern:')) signs.push(node.children[0]); });
  return signs;
}

test('In the display window every lantern shows its reading to the viewer all the way round, wide and close',t=>{
  const {passes,rig,show,follow}=shown(t,{kind:'deck'}),front=new THREE.Vector3(),toward=new THREE.Vector3(),step=1.5;
  for(const zoom of [0,1]) {
    let aside=0,swung=0,before=[];
    show(46,zoom,-180-step);
    for(let turn=-180-step;turn<=180+step;turn+=step) {
      follow(46,zoom,turn);
      const signs=signsIn(rig().root);
      assert.equal(signs.length,5);
      signs.forEach((sign,i)=>{
        sign.getWorldDirection(front).setY(0);
        sign.getWorldPosition(toward).sub(passes()[0].camera.position).negate().setY(0);
        aside=Math.max(aside,degrees(front.angleTo(toward)));
        if(before[i]) swung=Math.max(swung,degrees(sign.quaternion.angleTo(before[i])));
      });
      before=signs.map(({quaternion})=>quaternion.clone());
    }
    t.diagnostic(`zoom ${zoom}: a reading looks at most ${aside.toFixed(0)} degrees past the viewer and turns at most ${swung.toFixed(1)} degrees while the world turns ${step}`);
    assert.ok(aside<=55,`a reading looks ${aside.toFixed(0)} degrees past the viewer, zoom ${zoom}`);
    assert.ok(swung<=2*step,`a lantern jumps by ${swung.toFixed(0)} degrees, zoom ${zoom}`);
  }
});

test('In the display window the rack stays before the viewer while the town turns around it, wide and close',t=>{
  const view=shown(t,{kind:'deck'}),{rig,show}=view,places=()=>signsIn(rig().root).map(sign=>fromGlass(view,sign.getWorldPosition(new THREE.Vector3())));
  for(const zoom of [0,1]) {
    show(46,zoom,0);
    const home=places(),apart=(row,i)=>row[i+1].x-row[i].x;
    let moved=0,closest=1;
    for(let turn=-180;turn<180;turn+=15) {
      show(46,zoom,turn);
      const now=places();
      if(zoom) moved=Math.max(moved,Math.hypot(now[0].x-home[0].x,now[0].y-home[0].y));
      for(let i=0;i<4;i++) closest=Math.min(closest,apart(now,i)/apart(home,i));
    }
    t.diagnostic(`zoom ${zoom}: neighbours stay ${(100*closest).toFixed(0)} % as far apart as in the straight view${zoom ? `, the selected lantern moves by at most ${moved.toFixed(1)} mm` : ''}`);
    assert.ok(closest>.6,`two lanterns stand ${(100*closest).toFixed(0)} % as far apart as in the straight view, zoom ${zoom}`);
    assert.ok(moved<8,`the close view loses the selected lantern by ${moved.toFixed(0)} mm`);
  }
});

const longAmounts=chart=>({...chart,items:chart.items.map((item,i)=>({...item,text:'$'+['98,310.44','12,745.95','64,108.27','35,926.71','41,607.53'][i]}))});
for(const [amounts,data] of [['short number',chart=>chart],['long amount',longAmounts]])
test(`In the close view no neighbour covers a digit of a ${amounts}, however the town is turned`,t=>{
  const digit=.62,ray=new THREE.Raycaster(),eye=new THREE.Vector3(),at=new THREE.Vector3(),seen=new THREE.Vector3();
  for(const chosen of [0,1,2,3,4]) {
    const {rig,passes,show}=shown(t,{kind:'deck',chosen,data}),covered=[];
    let read=0;
    show(46,1,0);
    for(let turn=-180;turn<180;turn+=30) {
      show(46,1,turn);
      const [{camera}]=passes(),lit=signsIn(rig().root).map(sign=>{
        const number=[],solid=[];
        sign.traverse(node=>{ if(node.isMesh) (node.userData.text===undefined ? solid : number).push(node); });
        return {number:number.find(node=>/^\$?\d/.test(node.userData.text)),solid};
      });
      eye.setFromMatrixPosition(camera.matrixWorld);
      lit.forEach(({number},i)=>{
        const {width,height}=number.geometry.parameters,{text}=number.userData,size=Math.min(.84*height,.95*width/(digit*text.length)),others=lit.flatMap(({solid},j)=>j===i ? [] : solid);
        for(let k=0;k<text.length;k++) for(const edge of [.1,.5,.9]) {
          at.set((k+edge-text.length/2)*digit*size,0,0);
          number.localToWorld(at);
          seen.copy(at).project(camera);
          if(Math.max(Math.abs(seen.x),Math.abs(seen.y))>1) continue;
          ray.set(eye,seen.copy(at).sub(eye).normalize());
          ray.far=at.distanceTo(eye)*.9995;
          read++;
          if(ray.intersectObjects(others,false).length) covered.push(`${text[k]} of ${text} on lantern ${i+1} at ${turn} degrees`);
        }
      });
    }
    t.diagnostic(`lantern ${chosen+1} chosen: ${read} places on the digits looked at, ${covered.length} covered`);
    assert.ok(read>200,`only ${read} places on the digits were on the screen`);
    assert.deepEqual([...new Set(covered)],[],`with lantern ${chosen+1} chosen a neighbour covers`);
  }
});

test('In the display window a lantern swings on its rope from behind as it does from the front',t=>{
  const {rig,show,follow}=shown(t,{kind:'deck'}),rope=new THREE.Matrix4(),upright=new THREE.Vector3(),hangs=new THREE.Vector3(),lean=({x,y})=>degrees(Math.atan2(x,y));
  const [front,behind]=[0,180].map(turn=>{
    let off=0;
    show(46,0,turn);
    for(let clock=46;clock<51;clock+=.25) {
      follow(clock,0,turn);
      signsIn(rig().root).forEach((sign,i)=>{
        rig().root.getObjectByName('Braided hemp').getMatrixAt(i,rope);
        const {elements}=rope,{position,scale}=sign.parent;
        hangs.set(elements[12]-elements[4]/2,elements[13]-elements[5]/2,0).sub(sign.position.clone().multiply(scale).add(position));
        upright.set(0,1,0).applyQuaternion(sign.quaternion);
        off=Math.max(off,Math.abs(lean(upright)-lean(hangs)));
      });
    }
    return off;
  });
  t.diagnostic(`a lantern leans at most ${front.toFixed(1)} degrees out of line with its rope from the front, ${behind.toFixed(1)} from behind`);
  assert.ok(behind<=front+2,`a lantern leans ${behind.toFixed(1)} degrees out of line from behind, ${front.toFixed(1)} from the front`);
});

test('four finishes retain supplied text and fit the mobile draw and triangle budgets',t => {
  const original = globalThis.document;
  t.after(() => {
    if (original === undefined) delete globalThis.document;
    else globalThis.document=original;
  });
  const words = [];
  globalThis.document = { createElement:() => ({ getContext:() => ({
    measureText(word) { return {width:word.length*.61*parseFloat(this.font.split(' ')[1])}; },fillText:word => words.push(word),drawImage:() => {},
  }) }) };
  const colors = new Set();
  for (const style of ['cinematic','mechanical','sculpted','holographic']) {
    words.length=0;
    const model = scene(2,5,style,caption);
    let draws=0, triangles=0;
    model.root.traverse(node => {
      if (!node.isMesh) return;
      draws++;
      triangles += node.geometry.index.count/3*(node.geometry.instanceCount ?? node.count ?? 1);
      if (node.material.isShaderMaterial) {
        assert.match(node.material.fragmentShader,/#include <tonemapping_fragment>/);
        assert.match(node.material.fragmentShader,/#include <colorspace_fragment>/);
      }
    });
    assert.ok(draws<40 && triangles<121500,JSON.stringify({draws,triangles}));
    for (const [sign,item] of model.targets) {
      assert.deepEqual(sign.children.slice(1).map(n => n.userData.text.replaceAll('\n',' ')),[item.label,item.text]);
      const {paper,lacquer,ribs} = sign.children[0].material.uniforms;
      colors.add([paper.value.getHex(),lacquer.value.getHex(),ribs.value].join());
    }
    assert.ok(words.includes("2,508,900,010"));
    assert.equal(words.join('').replaceAll(' ',''),data.map(item => item.label+item.text).join('').replaceAll(' ',''));
  }
  assert.equal(colors.size,4);
});
