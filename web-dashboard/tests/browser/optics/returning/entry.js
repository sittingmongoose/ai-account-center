import { exhibit } from '../samples.js';
import { openDevice } from '../devices.js';

const step=1/24;
const objects=['Buffer','Texture','Framebuffer','Renderbuffer','VertexArray','Program','Shader'];
const shared=new Set(['id','uuid','version']);

function hash(values,seed=2166136261) {
  let sum=seed;
  for (const value of values) sum=Math.imul(sum^value,16777619);
  return sum>>>0;
}

function numbers(array) {
  const words=array.byteLength>>2,bytes=words*4;
  const whole=array.byteOffset%4 ? new Uint8Array(array.buffer,array.byteOffset,bytes) : new Uint32Array(array.buffer,array.byteOffset,words);
  return hash(new Uint8Array(array.buffer,array.byteOffset+bytes,array.byteLength-bytes),hash(whole));
}
const text=value=>hash(Array.from(value,letter=>letter.charCodeAt(0)));

function count(gl) {
  const live=Object.fromEntries(objects.map(name=>[name,0]));
  for (const name of objects) {
    const create=gl['create'+name],remove=gl['delete'+name],known=new WeakSet();
    gl['create'+name]=function(...args) {
      const made=create.apply(this,args);
      known.add(made);
      live[name]++;
      return made;
    };
    gl['delete'+name]=function(object) {
      if (object && known.delete(object)) live[name]--;
      return remove.call(this,object);
    };
  }
  return live;
}

function record(gl) {
  const sources=new WeakMap(),link=gl.linkProgram;
  let list=null;
  gl.linkProgram=function(program) {
    sources.set(program,this.getAttachedShaders(program).map(shader=>text(this.getShaderSource(shader))).join(':'));
    return link.call(this,program);
  };
  for (const name of ['drawArrays','drawElements','drawArraysInstanced','drawElementsInstanced']) {
    const draw=gl[name];
    gl[name]=function(...args) {
      list?.push(name+' '+args.join(' ')+' '+sources.get(this.getParameter(this.CURRENT_PROGRAM)));
      return draw.apply(this,args);
    };
  }
  return draw=>{
    list=[];
    try { draw(); return list; } finally { list=null; }
  };
}

function plain(value) {
  if (value==null || ['number','boolean','string'].includes(typeof value)) return value;
  if (ArrayBuffer.isView(value)) return numbers(value);
  if (Array.isArray(value)) return value.map(plain);
  if (value.isTexture) return [value.name,value.image?.width,value.image?.height,value.wrapS,value.wrapT,value.minFilter,value.magFilter,...value.repeat.toArray(),...value.offset.toArray()];
  if (value.toArray) return value.toArray();
  return undefined;
}

function described(node,owned) {
  const {geometry,material}=node,parts={
    node:[node.type,node.name,node.visible,node.layers.mask,node.renderOrder,node.castShadow,node.receiveShadow,node.frustumCulled],
    place:node.matrixWorld.elements.slice(),
  };
  if (node.isInstancedMesh) parts.instances=[node.count,numbers(node.instanceMatrix.array),node.instanceColor && numbers(node.instanceColor.array)];
  if (node.isLight) parts.light=[node.intensity,node.color.toArray(),node.distance,node.angle];
  if (geometry) parts.geometry=[geometry.drawRange.start,geometry.drawRange.count,geometry.instanceCount,geometry.index && numbers(geometry.index.array),
    Object.entries(geometry.attributes).map(([name,{array,data}])=>[name,numbers(array ?? data.array)])];
  if (owned) for (const [i,each] of [material ?? []].flat().entries()) {
    for (const [name,value] of Object.entries(each)) if (!shared.has(name) && plain(value)!==undefined) parts['material '+i+' '+name]=plain(value);
    const program=(each.vertexShader ?? '')+(each.fragmentShader ?? '');
    for (const [name,{value}] of Object.entries(each.uniforms ?? {})) if (new RegExp('\\b'+name+'\\b').test(program)) parts['uniform '+i+' '+name]=plain(value);
  }
  return parts;
}

function snapshot(root,{root:world,expanded}) {
  const found=[],own=new Set();
  for (const part of [world,expanded]) part.traverse(node=>own.add(node));
  root.traverse(node=>{
    const trail=[];
    let shown=true;
    for (let at=node;at!==root;at=at.parent) {
      trail.unshift((at.name || at.type)+'#'+at.parent.children.indexOf(at));
      shown&&=at.visible;
    }
    const parts=described(node,own.has(node)),unusedByThisWorld=!shown && !own.has(node);
    for (const [part,value] of Object.entries(unusedByThisWorld ? {node:parts.node} : parts)) found.push([trail.join(' / ')+' '+part,JSON.stringify(value ?? null)]);
  });
  return Object.fromEntries(found);
}

function differences(before,after) {
  return [...new Set([...Object.keys(before),...Object.keys(after)])].filter(key=>before[key]!==after[key])
    .map(key=>({key,before:String(before[key]).slice(0,300),after:String(after[key]).slice(0,300)}));
}

function apart(before,after) {
  const a=new Uint32Array(before.buffer),b=new Uint32Array(after.buffer);
  return a.reduce((count,value,i)=>count+Number(value!==b[i]),0);
}

export function returningView(first,device) {
  let scene,rig,renderer;
  const {page,show}=openDevice(first,device,.5,seen=>{ ({scene,rig}=seen); });
  const {stage,gl}=page,live=count(gl),listed=record(gl),kept=new Map();
  function pixels() {
    const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
    gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
    return data;
  }
  function held() {
    const {geometries,textures}=renderer.info.memory;
    return {geometries,textures,materials:renderer.info.programs.reduce((sum,{usedTimes})=>sum+usedTimes,0),...live};
  }
  function watchRenderer() {
    scene.traverseVisible(node=>{
      if (renderer || !node.material) return;
      const after=node.onAfterRender;
      node.onAfterRender=function(...args) { renderer=args[0]; node.onAfterRender=after; after.apply(this,args); };
    });
  }
  return {
    async ready() {
      await page.ready(()=>show(12,{delta:500}));
      watchRenderer();
      show(12);
    },
    async visit(kind,from,clock,compared) {
      const spent=performance.now(),readings=exhibit(kind);
      stage.set(readings,readings.items[kind==='heat' ? 144 : 0].id,'cinematic',true,'exhibit',1);
      for (let t=0;t<1;t+=step) show(from+t,{t,delta:1000*step});
      show(from+1,{delta:500});
      await page.loaded();
      const views={},arrived=performance.now()-spent;
      if (compared) for (const view of ['wide','close']) {
        const inspect=view==='close';
        show(clock,{delta:500,inspect});
        show(clock,{inspect});
        const now={draws:listed(()=>show(clock,{inspect})),image:pixels(),state:snapshot(scene,rig)};
        const id=kind+' '+view,before=kept.get(id);
        if (!before) kept.set(id,now);
        views[view]={nodes:Object.keys(now.state).length,draws:now.draws.length,...before && {
          state:differences(before.state,now.state),
          drawing:differences(before.draws,now.draws),
          painted:apart(before.image,now.image),
        }};
      }
      show(clock,{delta:500});
      return {memory:held(),views,arrived,took:performance.now()-spent};
    },
    close:page.close,
  };
}
