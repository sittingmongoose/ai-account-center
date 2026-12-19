import * as THREE from 'three';
import { assets } from './assets.js';
import { stageCaptions } from './labels.js';
import { constants } from './constants.js';
import { resolveStorm } from './volume.js';
import { mirrorCamera } from '../../web-dashboard/hologram/worlds/mirror.js';
import { surfaceMap } from '../../web-dashboard/hologram/worlds/textures.js';

const defaultRender=THREE.Object3D.prototype.onBeforeRender;
const aligned = k => (k + 3) & ~3;

function order(a,b) {
  return a.layer - b.layer || a.groupOrder - b.groupOrder || a.order - b.order
    || (a.layer ? b.depth - a.depth : a.material - b.material || a.depth - b.depth)
    || a.node.id - b.node.id;
}

export function scenePacket(layouts, label, bind) {
  const storage = assets(layouts, bind);
  const constantsTable = constants();
  const seen = new Map();
  const textures = {
    acquire(name) {
      if (!seen.has(name)) seen.set(name, surfaceMap(name));
      return seen.get(name);
    },
    dispose() {
      for (const map of seen.values()) map.dispose();
      seen.clear();
    },
  };
  const reflect = mirrorCamera();
  const planar = new THREE.Texture();
  planar.isRenderTargetTexture = true;
  const viewport = new THREE.Vector4();
  const queried = {getCurrentViewport:target=>target.copy(viewport)};
  let words = new Uint32Array(65536);
  let floats = new Float32Array(words.buffer);
  let next = 0;
  let frame = 0;
  let size;
  let reduceStorm;
  let jx = 0, jy = 0;
  function reserve(length) {
    if (next + length <= words.length) return;
    if (next + length > 4194304) throw Error('Landscape command storage limit exceeded');
    const larger = new Uint32Array(Math.max(next+length,words.length*2));
    larger.set(words);
    words=larger;
    floats=new Float32Array(larger.buffer);
  }
  function panel() {
    return {rows:[],pool:[],projection:new THREE.Matrix4(),frustum:new THREE.Frustum(),mask:0};
  }
  const first=panel(), second=panel();
  const sphere=new THREE.Sphere();
  function prepare(panel,camera) {
    panel.mask=camera.layers.mask;
    panel.projection.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse);
    panel.frustum.setFromProjectionMatrix(panel.projection);
    panel.rows.length=0;
  }
  function add(panel,node,groupOrder) {
    if(node.frustumCulled && !panel.frustum.intersectsSphere(sphere))return;
    const rows=panel.rows;
    const row=panel.pool[rows.length]??={};
    const {x,y,z}=sphere.center, m=panel.projection.elements;
    row.depth=(m[2]*x+m[6]*y+m[10]*z+m[14])*(1/(m[3]*x+m[7]*y+m[11]*z+m[15]));
    row.node=node;
    row.order=node.renderOrder;
    row.groupOrder=groupOrder;
    row.layer=+node.material.transparent;
    row.material=node.material.id;
    rows.push(row);
  }
  function visit(node,topOrder,bottomOrder,both) {
    if(!node.visible)return;
    const mask=node.layers.mask;
    const top=mask & first.mask;
    const bottom=both && (mask & second.mask);
    if(top || bottom){
      if(node.isGroup) {
        if(top) topOrder=node.renderOrder;
        if(bottom) bottomOrder=node.renderOrder;
      }
      if(node.geometry && node.material?.visible) {
        const source=node.boundingSphere!==undefined ? node : node.geometry;
        if(!source.boundingSphere) source.computeBoundingSphere();
        sphere.center.copy(source.boundingSphere.center).applyMatrix4(node.matrixWorld);
        if(node.frustumCulled) sphere.radius=source.boundingSphere.radius*node.matrixWorld.getMaxScaleOnAxis();
        if(top) add(first,node,topOrder);
        if(bottom) add(second,node,bottomOrder);
      }
    }
    const children=node.children;
    for(let i=0;i<children.length;i++)visit(children[i],topOrder,bottomOrder,both);
  }
  function write(node, draw, cull, count, instances, shared) {
    const { material, geometry } = node;
    const { layout } = draw;
    reserve(12+layout.textures.length+(layout.bytes>>2));
    const stable=shared && layout.panel && draw.material===material && !material.uniformsNeedUpdate;
    if (stable && draw.frame===frame) {
      words.copyWithin(next,draw.start,draw.end);
      words[next+1]=geometry.drawRange.start;
      words[next+2]=count;
      words[next+3]=instances;
      words[next+4]=cull;
      constantsTable.write(floats,words,next+draw.constants,node,draw,true);
      next+=draw.end-draw.start;
      return;
    }
    const start=next;
    words[next++] = draw.id;
    words[next++] = geometry.drawRange.start;
    words[next++] = count;
    words[next++] = instances;
    words[next++] = cull;
    const m = node.matrixWorld.elements;
    words[next++] = +(m[0]*(m[5]*m[10]-m[9]*m[6]) + m[4]*(m[9]*m[2]-m[1]*m[10]) + m[8]*(m[1]*m[6]-m[5]*m[2]) < 0);
    for(let i=0;i<layout.textures.length;i++) {
      const name=layout.textures[i].name;
      const texture = material.isShaderMaterial ? material.uniforms[name]?.value : material.map;
      const id = storage.texture(texture);
      if (id === 0 && name !== 'planar') throw new Error('Unexpected landscape render target');
      words[next++] = id;
    }
    next = aligned(next);
    constantsTable.write(floats,words,next,node,draw);
    next += layout.bytes>>2;
    if(stable) {
      draw.frame=frame;
      draw.start=start;
      draw.end=next;
      draw.constants=next-start-(layout.bytes>>2);
    }
  }
  function encode(scene,camera,width,height,top,mirror,panel) {
    if(!panel){
      prepare(first,camera);
      visit(scene,0,0,false);
      panel=first;
    }
    const {projection,rows}=panel;
    const totalHeight = mirror ? height : size.bufferHeight;
    viewport.set(0,totalHeight-top-height,width,height);
    constantsTable.prepare(camera,totalHeight,width,height,mirror?0:jx,mirror?0:jy);
    rows.sort(order);
    words[0]++;
    const start=next;
    reserve(24);
    words[next++]=+mirror;
    words[next++]=width;
    words[next++]=height;
    words[next++]=top;
    let countDraws=0;
    let stormStart=0, stormEnd=0;
    floats.set(projection.elements,next+4);
    next+=20;
    for (let i=0; i<rows.length; i++) {
      const row=rows[i];
      const node = row.node;
      row.node=null;
      const {geometry,material} = node;
      const staticInputs=node.onBeforeRender===defaultRender;
      if(!staticInputs) node.onBeforeRender(queried,scene,camera,geometry,material,null);
      const {start: first, count: desired} = geometry.drawRange;
      const available = geometry.index?.count ?? geometry.attributes.position?.count ?? desired;
      const count = Math.min(available - first, desired);
      const instances = node.isInstancedMesh ? node.count : geometry.isInstancedBufferGeometry ? geometry.instanceCount : 1;
      if (!(count>0 && instances>0)) continue;
      if (!Number.isSafeInteger(count) || !Number.isSafeInteger(instances)) throw Error('Invalid geometry '+node.name);
      const storm = reduceStorm && node.name==='Supercell' && !stormStart && width>=64 && height>=64;
      const shared=staticInputs && !storm;
      const draw = storage.draw(node,shared);
      const split = material.side===THREE.DoubleSide && material.transparent && !material.forceSinglePass;
      if (split) {
        write(node,draw,2,count,instances,shared);
        countDraws++;
      }
      const cull = material.side===THREE.BackSide ? 2 : split || material.side===THREE.FrontSide ? 1 : 0;
      const source=next;
      write(node,draw,cull,count,instances,shared);
      countDraws++;
      if (storm) {
        stormStart=source;
        stormEnd=next;
        words[3]|=1;
        const mesh = resolveStorm(node,planar,viewport,totalHeight,draw.layout,floats,next);
        write(mesh,storage.draw(mesh),cull,count,instances,false);
        countDraws++;
      }
    }
    words[start+4]=countDraws;
    words[start+5]=stormStart;
    words[start+6]=stormEnd;
    words[start+7]=next;
  }
  return {
    label, textures, vertexMotion: true,
    stageEntry: storage.stage,
    init() {},
    size(bounds, dx, dy) { size=bounds; jx=dx; jy=dy; },
    measure() { return size; },
    begin(_bounds,passes) {
      frame++;
      words[0]=0;
      words[3]=0;
      reduceStorm=!(globalThis.__aacFullStorm===true || passes?.some(pass=>pass.height<64));
      next=4;
      if (passes?.length===2 && passes[0].arc && passes[1].arc) {
        words[3]=2;
        floats.set(passes[0].arc,4);
        floats.set(passes[1].arc,12);
        next=20;
      }
      storage.next();
    },
    pair(scene,a,b) {
      prepare(first,a.camera);
      prepare(second,b.camera);
      visit(scene,0,0,true);
      encode(scene,a.camera,a.width,a.height,size.bufferHeight-a.y-a.height,false,first);
      encode(scene,b.camera,b.width,b.height,size.bufferHeight-b.y-b.height,false,second);
    },
    draw(scene,{camera,width,height,y}) {
      encode(scene,camera,width,height,size.bufferHeight-y-height,false);
    },
    reflect(scene,rig,viewer,quality) {
      reduceStorm=false;
      const width = quality < .86 ? 384 : 640;
      encode(scene,reflect(rig,viewer,planar),width,width*5/8,0,true);
    },
    present() {
      stageCaptions(storage);
      storage.trim();
    },
    result(changing) {
      words[1]=next;
      words[2]=+changing;
      return words.subarray(0,next);
    },
    dispose() {
      storage.dispose();
      planar.dispose();
      first.rows.length=first.pool.length=second.rows.length=second.pool.length=0;
    },
  };
}
