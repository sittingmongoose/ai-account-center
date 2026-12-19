import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { lanterns } from '../hologram/worlds/lanterns.js';
import { focusTransition } from '../hologram/choreography.js';
import { caption } from '../hologram/inscription.js';
import { nativeCaption } from '../../ios-app/Renderer/labels.js';

const values = ['13.2%', '$12,745.95 USD', '41 h 59 min', 'Unavailable', '2,508,900,010 tokens'];
const data = values.map((text,i) => ({ id:'info-'+i, label:['Balance','Estimated cost','Time until reset','Account status','Total tokens'][i],text }));

function scene(selected,count=5,style='cinematic',label) {
  const root = new THREE.Group(), targets = new Map(), views = [];
  const phase = {time:{value:0}};
  const model = { kind:'deck',root,targets,phase };
  lanterns({
    root,exhibit:{ items:data.slice(0,count) },style,phase,selected:data[selected].id,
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
      triangles += node.geometry.index.count/3*(node.count ?? 1);
      if (node.material.isShaderMaterial) {
        assert.match(node.material.fragmentShader,/#include <tonemapping_fragment>/);
        assert.match(node.material.fragmentShader,/#include <colorspace_fragment>/);
      }
    });
    assert.ok(draws<40 && triangles<90000,JSON.stringify({draws,triangles}));
    for (const [sign,item] of model.targets) {
      assert.deepEqual(sign.children.slice(1).map(n => n.userData.text),[item.label,item.text]);
      const {paper,lacquer,ribs} = sign.children[0].material.uniforms;
      colors.add([paper.value.getHex(),lacquer.value.getHex(),ribs.value].join());
    }
    assert.ok(words.includes("2,508,900,010"));
    assert.equal(words.join('').replaceAll(' ',''),data.map(item => item.label+item.text).join('').replaceAll(' ',''));
  }
  assert.equal(colors.size,4);
});
