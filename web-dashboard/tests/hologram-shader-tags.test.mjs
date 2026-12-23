import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';

const kinds=['skyline','beams','heat','ring','deck','columns','stack','ribbon'];
const phone={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin'};
const laptop={...defaults,mode:'flat',window:true,auto:true,tabletop:true,eyeY:0,eyeZ:550,widthMm:290.53,heightMm:188.93,reference:'margin'};

const lanes=(name='xyzw')=>[...name].map(c=>'xyzw'.includes(c) ? 'xyzw'.indexOf(c) : 'rgba'.indexOf(c));

function tags({index,attributes}) {
  return Object.fromEntries(Object.entries(attributes).map(([name,data])=>[name,Array.from({length:data.itemSize},(_,lane)=>{
    const values=new Set(), corners=data.isInstancedBufferAttribute ? 1 : 3, count=corners===1 ? data.count : index?.count ?? data.count;
    const at=i=>data.getComponent(corners===3 && index ? index.getX(i) : i,lane);
    for (let i=0;i+corners<=count;i+=corners) {
      for (let k=0;k<corners;k++) if (at(i+k)!==at(i) || !Number.isInteger(at(i))) return null;
      values.add(at(i));
    }
    return values;
  })]));
}

const assignments=text=>[...text.matchAll(/\b(\w+)(?:\.([xyzwrgba]+))?\s*[-+*/]?=(?!=)\s*([^;,]+)/g)].map(([,name,put='xyzw',value])=>{
  const copy=/^(\w+)(?:\.([xyzwrgba]+))?\s*$/.exec(value);
  return {name,lanes:lanes(put),from:copy?.[1],source:lanes(copy?.[2])};
});

function carried(vertex,fragment,attributes) {
  const passed=new Set([...fragment.matchAll(/(?<!flat )\bvarying\s+(?:(?:high|medium|low)p\s+)?\w+\s+([^;]+);/g)]
    .flatMap(([,list])=>list.split(',').map(name=>name.trim())));
  const known=new Map();
  for (const [text,tag,wanted] of [
    [vertex,(name,lane)=>attributes[name]?.[lane],name=>passed.has(name)],
    [fragment,(name,lane)=>known.get(name)?.[lane],name=>!passed.has(name)],
  ]) {
    const recalculated=new Set();
    for (const {name,lanes:put,from,source} of assignments(text)) {
      if (!wanted(name)) continue;
      const values=known.get(name) ?? [];
      put.forEach((lane,i)=>{
        const copied=!recalculated.has(name+lane) && tag(from,source[i]);
        if (!copied) recalculated.add(name+lane);
        values[lane]=copied || null;
      });
      known.set(name,values);
    }
  }
  return known;
}

function exactLimits(vertex,fragment,geometry) {
  const known=carried(vertex,fragment,tags(geometry)), found=[];
  const defined=Object.fromEntries([...fragment.matchAll(/#define (\w+) ([\d.]+)/g)].map(([,name,value])=>[name,value]));
  const values=(name,lane='x')=>[...known.get(name)?.[lanes(lane)[0]] ?? []].filter(Boolean);
  const side='([A-Za-z_]\\w*)(?:\\.([xyzwrgba]))?', limit='([\\d.]+|[A-Z]\\w*)', compare='\\s*(?:[=!<>]=|[<>])\\s*';
  for (const [pattern,name,lane,at] of [
    [side+compare+limit+'(?![\\w.(])',1,2,3],
    ['(?<![\\w.])'+limit+compare+side,2,3,1],
    ['\\bstep\\('+limit+'\\s*,\\s*'+side+'\\)',2,3,1],
    ['\\bstep\\('+side+'\\s*,\\s*'+limit+'\\)',1,2,3],
  ]) for (const match of fragment.matchAll(new RegExp(pattern,'g'))) {
    if (values(match[name],match[lane]).includes(Number(defined[match[at]] ?? match[at]))) found.push(match[0]);
  }
  for (const [text,name,lane] of fragment.matchAll(new RegExp('\\b(?:int|floor|fract)\\('+side+'\\)','g'))) {
    if (values(name,lane).length) found.push(text);
  }
  return found;
}

function lostColumns(shader) {
  const matrices=new Set([...shader.matchAll(/\bmat[234](?:x[234])?\s+(\w+)/g)].map(([,name])=>name));
  return [...shader.matchAll(/\b(\w+)\[\d+\]\.[xyzwrgba]+\s*[-+*/]?=(?!=)/g)].filter(({0:text,1:name,index})=>{
    if (!matrices.has(name)) return false;
    const [rest]=shader.slice(index+text.length).split(new RegExp(`\\bmat[234](?:x[234])?\\s+${name}\\b`));
    return new RegExp(`\\b${name}\\[(?!\\s*\\d+\\s*\\])`).test(rest);
  }).map(([text])=>text);
}

test('A limit on the value of a tag is found, one between two tags or on a rounded or flat tag is not',()=>{
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('mark',new THREE.Float32BufferAttribute([0,1,2].flatMap(tag=>[-1,0,1].flatMap(x=>[tag,x])),2));
  const read=(body,varying='varying vec2 type')=>exactLimits('type = mark;',varying+'; void main() { '+body+' }',geometry);
  assert.deepEqual(read('float bead = type.x; if (bead == 2.) discard;'),['bead == 2.']);
  assert.deepEqual(read('if (type.x<2.) discard;'),['type.x<2.']);
  assert.deepEqual(read('float a = step(1.,type.x); int tag = int(type.x);'),['step(1.,type.x)','int(type.x)']);
  assert.deepEqual(read('float bead = floor(type.x+.5); if (bead == 2.) discard;'),[]);
  assert.deepEqual(read('if (type.x>1.5 || type.x == 0. || type.y == 1.) discard;'),[]);
  assert.deepEqual(read('if (type.x == 2.) discard;','flat varying vec2 type'),[]);
  assert.deepEqual(exactLimits('type = mark; type.x = mark.x*time;','varying vec2 type; void main() { if (type.x == 2.) discard; }',geometry),[]);
});

test('No shader asks for the exact value of a tag that was interpolated over a face',t=>{
  let tagged=0;
  for (const kind of kinds) {
    const {scene,stage}=foldedWorld(t,exhibit(kind));
    for (const [config,seat] of [[phone,{x:0,y:260,z:350}],[laptop,{x:0,y:0,z:550}]]) {
      for (let i=0;i<4;i++) assert.ok(stage.frame({...config,seat},seat,1,12+i,true,500,{inspect:false}));
      scene.traverse(({name,parent,geometry,material})=>{
        if (!material?.fragmentShader) return;
        const {vertexShader,fragmentShader}=material;
        assert.deepEqual(exactLimits(vertexShader,fragmentShader,geometry),[],`${kind}: ${name || parent.name}, ${config.mode}`);
        tagged+=[...carried(vertexShader,fragmentShader,tags(geometry)).values()].flat().some(values=>values?.size>1);
      });
    }
  }
  assert.ok(tagged>=40,`${tagged} drawn parts carry a tag`);
});

test('A matrix is found when a loop reaches its columns after a part of one was changed, and only then',()=>{
  const read=body=>lostColumns(`void turn(inout mat4 part,vec2 slip){ vec4 list[4]; ${body} }`);
  const each=body=>`for(int i=0;i<4;i++) ${body}`;
  assert.deepEqual(read('part[3].xz -= slip;'+each('part[i].xyz = part[i].zyx;')),['part[3].xz -=']);
  assert.deepEqual(read('part[3].xz -= slip;'+each('list[i] = part[i];')),['part[3].xz -=']);
  assert.deepEqual(read('part[3] = part[3]-slip.xyxy;'+each('part[i].xyz = part[i].zyx;')),[]);
  assert.deepEqual(read(each('part[i].xyz = part[i].zyx;')+'part[3].xz -= slip;'),[]);
  assert.deepEqual(read('part[3].xz -= slip; part[0].x = part[3].x;'),[]);
  assert.deepEqual(read('list[3].xz -= slip;'+each('part[i] = list[i];')),[]);
  assert.deepEqual(read('part[3].xz -= slip; } void next(mat4 part){ '+each('gl_Position += part[i];')),[]);
});

test('No shader lets a loop reach the columns of a matrix after it changed a part of one, which Chrome misses on an NVIDIA card',t=>{
  const found=new Set();
  let read=0;
  for (const kind of kinds) {
    const {scene,stage}=foldedWorld(t,exhibit(kind)),seat={x:0,y:260,z:350};
    for (let i=0;i<4;i++) assert.ok(stage.frame({...phone,seat},seat,1,12+i,true,500,{inspect:false}));
    scene.traverse(({name,parent,material})=>{
      if (!material?.vertexShader) return;
      read++;
      for (const text of [material.vertexShader,material.fragmentShader].flatMap(lostColumns)) found.add(`${kind}: ${name || parent.name}, ${text}`);
    });
  }
  assert.ok(read>=150,`${read} drawn parts have a shader of their own`);
  assert.deepEqual([...found],[]);
});
