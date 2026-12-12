import * as THREE from 'three';
import { assets } from './assets.js';
import { stageCaptions } from './labels.js';
import { constants } from './constants.js';
import { mirrorCamera } from '../../web-dashboard/hologram/worlds/mirror.js';
import { surfaceMap } from '../../web-dashboard/hologram/worlds/textures.js';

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
  const projection = new THREE.Matrix4();
  const frustum = new THREE.Frustum();
  const projected = new THREE.Vector3();
  const viewport = new THREE.Vector4();
  const queried = {getCurrentViewport:target=>target.copy(viewport)};
  let words = new Uint32Array(65536);
  let floats = new Float32Array(words.buffer);
  let next = 0;
  const rows = [];
  const pool = [];
  let size;
  let jx = 0, jy = 0;
  function reserve(length) {
    if (next + length <= words.length) return;
    if (next + length > 4194304) throw Error('Landscape command storage limit exceeded');
    const larger = new Uint32Array(Math.max(next+length,words.length*2));
    larger.set(words);
    words=larger;
    floats=new Float32Array(larger.buffer);
  }
  function visit(node, camera, groupOrder) {
    if (!node.visible) return;
    if (node.layers.test(camera.layers)) {
      if (node.isGroup) groupOrder = node.renderOrder;
      if (node.material?.visible && node.geometry && (!node.frustumCulled || frustum.intersectsObject(node))) {
        const bounds = node.boundingSphere !== undefined ? node : node.geometry;
        if (!bounds.boundingSphere) bounds.computeBoundingSphere();
        projected.copy(bounds.boundingSphere.center).applyMatrix4(node.matrixWorld).applyMatrix4(projection);
        const row = pool[rows.length] ??= {};
        row.depth = projected.z;
        row.node = node;
        row.order = node.renderOrder;
        row.groupOrder = groupOrder;
        row.layer = +node.material.transparent;
        row.material = node.material.id;
        rows.push(row);
      }
    }
    for (const child of node.children) visit(child,camera,groupOrder);
  }
  function write(node, draw, cull, count, instances) {
    const { material, geometry } = node;
    const { layout } = draw;
    reserve(12+layout.textures.length+(layout.bytes>>2));
    words[next++] = draw.id;
    words[next++] = geometry.drawRange.start;
    words[next++] = count;
    words[next++] = instances;
    words[next++] = cull;
    words[next++] = +(node.matrixWorld.determinant()<0);
    for (const { name } of layout.textures) {
      const texture = material.isShaderMaterial ? material.uniforms[name]?.value : material.map;
      words[next++] = storage.texture(texture);
    }
    next = aligned(next);
    constantsTable.write(floats,words,next,node,draw);
    next += layout.bytes>>2;
  }
  function encode(scene,camera,width,height,top,mirror) {
    const totalHeight = mirror ? height : size.bufferHeight;
    viewport.set(0,totalHeight-top-height,width,height);
    projection.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse);
    frustum.setFromProjectionMatrix(projection);
    constantsTable.prepare(camera,totalHeight,width,height,mirror?0:jx,mirror?0:jy);
    rows.length=0;
    visit(scene,camera,0);
    rows.sort(order);
    words[0]++;
    const start=next;
    reserve(24);
    words[next++]=+mirror;
    words[next++]=width;
    words[next++]=height;
    words[next++]=top;
    let countDraws=0;
    floats.set(projection.elements,next+4);
    next+=20;
    for (const row of rows) {
      const node = row.node;
      const {geometry,material} = node;
      node.onBeforeRender(queried,scene,camera,geometry,material,null);
      const {start: first, count: desired} = geometry.drawRange;
      const available = geometry.index?.count ?? geometry.attributes.position?.count ?? desired;
      const count = Math.min(available - first, desired);
      const instances = node.isInstancedMesh ? node.count : geometry.isInstancedBufferGeometry ? geometry.instanceCount : 1;
      if (!(count>0 && instances>0)) continue;
      if (!Number.isSafeInteger(count) || !Number.isSafeInteger(instances)) throw Error('Invalid geometry '+node.name);
      const draw = storage.draw(node);
      const split = material.side===THREE.DoubleSide && material.transparent && !material.forceSinglePass;
      if (split) {
        write(node,draw,2,count,instances);
        countDraws++;
      }
      const cull = material.side===THREE.BackSide ? 2 : split || material.side===THREE.FrontSide ? 1 : 0;
      write(node,draw,cull,count,instances);
      countDraws++;
    }
    words[start+4]=countDraws;
    for (const row of rows) row.node=null;
  }
  return {
    label, textures, vertexMotion: true,
    init() {},
    size(bounds, dx, dy) { size=bounds; jx=dx; jy=dy; },
    measure() { return size; },
    begin() {
      words[0]=0;
      next=4;
      storage.next();
    },
    draw(scene,{camera,width,height,y}) {
      encode(scene,camera,width,height,size.bufferHeight-y-height,false);
    },
    reflect(scene,rig,viewer,quality) {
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
      rows.length=0;
      pool.length=0;
    },
  };
}
