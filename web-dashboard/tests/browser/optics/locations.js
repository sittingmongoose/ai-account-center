import { exhibit, reel } from './samples.js';
import { createStage } from '../../../hologram/stage.js';
import { defaults } from '../../../hologram/projection.js';
import { tabletop } from '../../../../ios-app/Renderer/tabletop.js';

const config = { ...defaults, mode:'duo' };

async function completed(gl) {
  const marker=gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE,0);
  if (!marker) throw Error('No GPU sync object');
  const start=performance.now();
  gl.flush();
  try {
    for (;;) {
      await new Promise(resolve=>setTimeout(resolve,0));
      const status=gl.clientWaitSync(marker,0,0);
      if (status===gl.ALREADY_SIGNALED || status===gl.CONDITION_SATISFIED) return;
      if (status===gl.WAIT_FAILED || performance.now()-start>9000) throw Error('GPU did not finish');
    }
  } finally {
    gl.deleteSync(marker);
  }
}

function stationaryCheck(stage,gl,scale,seat,opening,yaw,clock,count){
  const view={...config,auto:true,tabletop:true,gentle:true,angle:opening,bendRadius:3.1*360/Math.PI/(180-opening),seat};
  const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
  const current=new Uint32Array(data.buffer);
  function draw(eye){
    if(!stage.frame(view,eye,1,clock,true,0,{angle:yaw*Math.PI/180}))throw Error('Invalid held view');
    gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
  }
  function changes(ref){
    let n=0;
    for(let i=0;i<ref.length;i++)n+=Number(current[i]!==ref[i]);
    return n;
  }
  stage.resolution(scale);
  draw(seat);
  const reference=current.slice();
  let frozen=0;
  for(let i=0;i<count;i++){
    draw(seat);
    frozen+=changes(reference);
  }
  draw({...seat,x:seat.x+12});
  const lean=changes(reference);
  draw(seat);
  return {scale,frozen,lean,returned:changes(reference),frames:count,pixels:current.length};
}

export function openPage(name,size,surround) {
  const mount=document.createElement('section'), canvas=document.createElement('canvas');
  globalThis.aacNativeHinge={nativeScale:1.5};
  const load=[];
  const observed=globalThis.Image;
  globalThis.Image=class extends observed {
    set src(value) {
      super.src=value;
      load.push(this.decode());
    }
    get src() { return super.src; }
  };
  document.body.append(mount);
  mount.dataset.kind=name;
  mount.append(canvas);
  canvas.style.cssText=size;
  const page={name,load,failed:false};
  page.stage=createStage(canvas,()=>{},()=>{page.failed=true;},surround);
  page.gl=canvas.getContext('webgl2');
  page.readings=exhibit(name);
  page.loaded=async()=>{
    await Promise.all(load);
    await new Promise(requestAnimationFrame);
  };
  page.ready=async render=>{
    page.stage.resize();
    page.stage.set(page.readings,page.readings.items[name==='heat'?144:0].id,'cinematic',true,'entry');
    await Promise.all(load);
    render(0);
    await page.loaded();
  };
  page.close=()=>{
    globalThis.Image=observed;
    delete globalThis.aacNativeHinge;
    page.stage.dispose();
    mount.remove();
  };
  return page;
}

function pathFrame(stage,view,i,control) {
  const eye={x:Math.sin(i*.064)*42,y:260+6*Math.cos(i*.13),z:350};
  control.angle=.08*Math.sin(i*.042);
  if (!stage.frame(view,eye,1,11.9+i/120,true,1000/120,control)) throw Error('Invalid frame');
}

export async function compareShadowFrames(name) {
  let main, key, force, updates;
  const page=openPage(name,'display:block;width:360px;height:512px',(scene,passes)=>{
    main=passes[0].camera;
    if (key) return;
    key=scene.children.find(node=>node.isDirectionalLight&&node.castShadow);
    const update=key.shadow.updateMatrices;
    key.shadow.updateMatrices=function(...args){
      updates++;
      return update.apply(this,args);
    };
    scene.onBeforeRender=(renderer,_,camera)=>{
      if (force&&camera===main) renderer.shadowMap.needsUpdate=true;
    };
  });
  const {stage,gl}=page;
  const {clock}=reel.scenes.find(scene=>scene.kind===name);
  const seat={x:0,y:260,z:350};
  const fold=angle=>({...config,auto:true,tabletop:true,seat,angle,bendRadius:3.1*360/(180-angle)/Math.PI});
  const panes={...fold(125),stripMm:6,gentle:true,contactShading:true,paneShadows:true,midGlass:true};
  function draw(view,time,x,inspect,refresh,dt){
    force=refresh;
    updates=0;
    const control={angle:0,lift:0,spread:0,inspect};
    if(!stage.frame(view,{...seat,x},1,clock+time,true,dt,control)) throw Error('Missing landscape frame');
    const w=gl.drawingBufferWidth,h=gl.drawingBufferHeight;
    const data=new Uint8Array(w*h*4);
    gl.readPixels(0,0,w,h,gl.RGBA,gl.UNSIGNED_BYTE,data);
    const pixels=new Uint32Array(data.buffer);
    if(!pixels.some(v=>v!==pixels[0])||gl.getError()||gl.isContextLost()||page.failed) throw Error('Invalid landscape image');
    if(updates>1||refresh&&updates!==1) throw Error('Invalid shadow pass count');
    return pixels;
  }
  function changed(a,b){
    if(a.length!==b.length) throw Error('Different frame extents');
    let changes=0;
    for(let i=0;i<a.length;i++) changes+=Number(a[i]!==b[i]);
    return changes;
  }
  try {
    await page.ready(()=>draw(fold(125),0,0,false,false,500));
    const rows=[];
    for(const [view,time,x=0,inspect=false] of [
      [defaults,0],[defaults,1,31],[fold(110),0],[fold(115),0],[fold(120),0],
      [panes,0],[panes,1],[panes,1,37],[panes,1],[panes,2.016,36],[panes,2.032,35],
      [panes,2,35,true],[panes,3,35,true],[defaults,0],
    ]) {
      const shown=draw(view,time,x,inspect,false,500);
      const scheduled=updates;
      const fresh=draw(view,time,x,inspect,true,0);
      const repeat=draw(view,time,x,inspect,true,0);
      rows.push({time,x,inspect,scheduled,pixels:shown.length,stale:changed(shown,fresh),drift:changed(fresh,repeat)});
    }
    return rows;
  } finally {
    page.close();
  }
}

async function timedBatch(page,count,next) {
  const {gl}=page;
  for (let i=0;i<6;i++) next();
  await completed(gl);
  const start=performance.now();
  for(let i=0;i<count;i++) next();
  const submit=performance.now();
  await completed(gl);
  const finish=performance.now();
  const error=gl.getError();
  if(error || page.failed || gl.isContextLost()) throw Error(page.name+' WebGL / asset failure '+error);
  return {submitMs:(submit-start)/count,completedMs:(finish-start)/count};
}

export async function measureLocation({name,scales,count,station}) {
  const page=openPage(name,station?'display:block;width:626px;height:890px':'display:block;width:1252px;height:1780px');
  const {stage,gl,load}=page;
  const results=[];
  try {
    await page.ready(i=>pathFrame(stage,config,i,{}));
    for (const scale of scales) {
      if(station){
        const {eye,opening,yaw,clock}=station;
        results.push(stationaryCheck(stage,gl,scale,eye,opening,yaw,clock,count));
        if(gl.getError()||page.failed||gl.isContextLost())throw Error(name+' camera or render failure');
        continue;
      }
      stage.resolution(scale);
      let i=0;
      const timing=await timedBatch(page,count,()=>pathFrame(stage,config,i++,{}));
      results.push({name,scale,pixels:stage.pixels,frames:count,...timing,assets:load.length});
    }
  } finally {
    page.close();
  }
  return results;
}

export async function measureReference({name,scale,count,rounds,looks,closeup}) {
  const glass=tabletop();
  const page=openPage(name,'display:block;width:1252px;height:1780px',glass.update);
  const {stage,gl}=page;
  let draws=0,glassDraws=0;
  glass.mesh.onAfterRender=glass.reference.onAfterRender=()=>glassDraws++;
  for (const call of ['drawElements','drawArrays','drawElementsInstanced','drawArraysInstanced']) {
    const original=gl[call];
    gl[call]=function(...args) {
      draws++;
      return original.apply(this,args);
    };
  }
  const views=looks.map(look=>({...config,tabletop:look!=='none',grid:'lines',reference:look==='today'||look==='none'?undefined:look}));
  const control={inspect:!!closeup};
  const render=(i,view)=>{
    draws=glassDraws=0;
    pathFrame(stage,view,i,control);
  };
  const results=[];
  try {
    await page.ready(i=>render(i,views[0]));
    stage.resolution(scale);
    let frame=1;
    for (let i=0;i<(closeup?360:6);i++) render(frame++,views[0]);
    const held=frame++;
    const counted=views.map(view=>{
      render(held,view);
      return {draws,glassDraws};
    });
    for (let round=0;round<rounds;round++) {
      for (const [k,look] of looks.entries()) {
        const timing=await timedBatch(page,count,()=>render(frame++,views[k]));
        results.push({name,look,round,scale,closeup:!!closeup,detail:stage.inspected,pixels:stage.pixels,frames:count,...counted[k],...timing});
      }
    }
  } finally {
    page.close();
  }
  return results;
}
