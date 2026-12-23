import test from 'node:test';
import assert from 'node:assert/strict';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { survey } from '../../scripts/hologram/metal/catalog.mjs';
import { drawStyle, programFor } from '../../ios-app/Renderer/programs.js';
import { costumeWords } from '../../ios-app/Renderer/packet.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { tabletop } from '../../ios-app/Renderer/tabletop.js';
import { roleOf } from '../hologram/looks.js';
import { defaults } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';

const {layouts,styles}=JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const pipelines=new Set(styles.map(style=>JSON.stringify(style)));
const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
const folded={...defaults,mode:'duo',tabletop:true,angle:134.06}, open={...defaults,mode:'flat',window:true};
const weights={cinematic:[0,0,0],sculpted:[1,0,0],mechanical:[0,1,0],holographic:[0,0,1]};

function label(text,width,height,options) {
  const mesh=new THREE.Mesh(new THREE.PlaneGeometry(width,height),new THREE.MeshBasicMaterial({transparent:true,depthWrite:false}));
  mesh.material.toneMapped=false;
  mesh.userData={text,secondary:options?.secondary};
  return mesh;
}

function staged(t,kind,config=folded) {
  const uploads=[], world=metalWorld(layouts,label,(...call)=>uploads.push(call)), chart=exhibit(kind);
  t.after(()=>world.dispose());
  return {
    uploads,
    set:(style,reason,dark=true)=>world.set(chart,chart.items[0].id,style,dark,reason),
    frame:(delta=1000/60,inspect=false,grid)=>world.frame({size,config:{...config,grid},eye:{x:0,y:314,z:223},time:9,progress:1,delta,effects:true,control:{inspect}}),
  };
}

const drawn=uploads=>uploads.filter(([kind])=>kind===3).map(([,,text])=>JSON.parse(text));

const worn=({costume})=>costume && [...costume.subarray(32,35)];

for (const [position,config,panes] of [['half folded',folded,2],['unfolded',open,1]]) {
  test('A picture '+position+' carries a look only while one is worn',t=>{
    const {set,frame}=staged(t,'skyline',config);
    for (const [style,look] of Object.entries(weights)) {
      set(style,'exhibit');
      let shown;
      for (let i=0;i<4;i++) shown=frame(500);
      if (style==='cinematic') {
        assert.equal(shown.costume,undefined);
        continue;
      }
      assert.equal(shown.costume.length,panes*costumeWords);
      for (let pane=0;pane<panes;pane++) assert.deepEqual([...shown.costume.subarray(pane*costumeWords+32,pane*costumeWords+35)],look,style);
      assert.ok(shown.costume.every(Number.isFinite));
    }
  });
}

const worlds=['skyline','columns','ribbon','ring','stack','beams','heat','deck'];

for (const kind of worlds) {
  test('In '+kind+' whatever is drawn over the scene without a depth of its own says what a look finds there',t=>{
    for (const config of [folded,open]) {
      const {set,frame,uploads}=staged(t,kind,config);
      set('sculpted','entry');
      for (const inspect of [false,true]) for (let i=0;i<4;i++) frame(500,inspect,'lines');
      const over=drawn(uploads).filter(({style})=>style.blend!=='opaque' && !style.writesDepth);
      assert.ok(over.length>8,`${over.length}`);
      assert.deepEqual(over.filter(({role})=>!role).map(({style})=>style),[]);
    }
  });
}

test('The glass and its frame never take a look as the solid parts of a scene do, and its front edge is no outline',()=>{
  const glass=tabletop(), parts=[];
  for (const top of [glass.mesh,glass.reference,...glass.overlays,...glass.foreground]) top.traverse(node=>{ if (node.material) parts.push(node); });
  assert.ok(parts.length>8,`${parts.length}`);
  for (const node of parts) {
    const {name,material:{transparent,blending}}=node, role=roleOf(node);
    if (name.startsWith('Glass shoreline')) assert.equal(role,'air',name);
    else if (!transparent || blending===THREE.NoBlending) assert.equal(role,'frame',name);
    else assert.ok(['glass','air','stain'].includes(role),`${name} is ${role}`);
  }
});

for (const kind of worlds) {
  test('In '+kind+' lines and dots draw with prepared pipelines, folded and open, wide and close',t=>{
    for (const config of [folded,open]) {
      const {set,frame,uploads}=staged(t,kind,config);
      set('cinematic','entry');
      for (const inspect of [false,true]) {
        for (let i=0;i<6;i++) frame(500,inspect);
        const plain=frame(0,inspect).length;
        for (const grid of ['lines','dots']) {
          uploads.length=0;
          assert.ok(frame(0,inspect,grid).length>plain,grid);
          for (const {style} of drawn(uploads)) assert.ok(pipelines.has(JSON.stringify(style)),JSON.stringify(style));
        }
        assert.equal(frame(0,inspect).length,plain);
      }
    }
  });
}

test('In the app a new style takes effect on the very next picture and uploads nothing',t=>{
  const {set,frame,uploads}=staged(t,'columns');
  set('cinematic','entry');
  for (let i=0;i<4;i++) frame(500);
  frame();
  uploads.length=0;
  set('mechanical','style');
  let last=0, pictures=0;
  do {
    const shown=frame(), [clay=0,metal=0,light=0]=worn(shown) ?? [];
    assert.equal(shown.dissolve,undefined);
    assert.ok(clay===0 && light===0 && metal>last && metal-last<.08,`${last} then ${metal}`);
    last=metal;
  } while (last<1 && ++pictures<60);
  assert.ok(pictures>20 && pictures<30,`${pictures} pictures`);
  assert.deepEqual(uploads,[]);
  set('cinematic','style');
  for (let i=0;i<30;i++) frame();
  assert.equal(frame().costume,undefined);
});

test('Every draw finds its program and pipeline in the archive and brings every value the program asks for',()=>{
  const builtins=new Set(['projectionMatrix','viewMatrix','modelMatrix','modelViewMatrix','normalMatrix','cameraPosition','aacViewportHeight','aacProjectionOffset']);
  const missing=new Set();
  let draws=0;
  survey(mesh=>{
    const {material}=mesh, {key}=programFor(mesh), layout=layouts[key];
    draws++;
    if (!layout) return missing.add('the program of '+mesh.name);
    if (!pipelines.has(JSON.stringify(drawStyle(mesh,layout)))) missing.add('the pipeline of '+mesh.name);
    for (const {name} of layout.uniforms) {
      if (builtins.has(name)) continue;
      const value=material.isShaderMaterial ? material.uniforms[name]?.value : name==='tint' ? material.color : material.opacity;
      if (value==null) missing.add(`${name} of ${mesh.name}`);
    }
  });
  assert.ok(draws>2000);
  assert.deepEqual([...missing],[]);
});
