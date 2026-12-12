import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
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
