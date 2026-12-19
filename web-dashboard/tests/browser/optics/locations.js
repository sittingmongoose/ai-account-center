import { exhibit } from './samples.js';
import { createStage } from '../../../hologram/stage.js';
import { defaults } from '../../../hologram/projection.js';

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

export async function measureLocation({name,scales,count}) {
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
  canvas.style.cssText='display:block;width:1252px;height:1780px';
  let failed=false;
  const stage=createStage(canvas,()=>{},()=>{failed=true;});
  const gl=canvas.getContext('webgl2');
  const readings=exhibit(name);
  const results=[];
  try {
    stage.resize();
    stage.set(readings,readings.items[name==='heat'?144:0].id,'cinematic',true,'entry');
    await Promise.all(load);
    render(0);
    await Promise.all(load);
    globalThis.Image=observed;
    await new Promise(requestAnimationFrame);
    function render(i) {
      const eye={x:Math.sin(i*.064)*42,y:260+6*Math.cos(i*.13),z:350};
      if (!stage.frame(config,eye,1,11.9+i/120,true,1000/120,{angle:.08*Math.sin(i*.042)})) throw Error('Invalid frame');
    }
    for (const scale of scales) {
      stage.resolution(scale);
      for (let i=0;i<6;i++) render(i);
      await completed(gl);
      const start=performance.now();
      for(let i=0;i<count;i++) render(i+6);
      const submit=performance.now();
      await completed(gl);
      const finish=performance.now();
      const error=gl.getError();
      if(error || failed || gl.isContextLost()) throw Error(name+' WebGL / asset failure '+error);
      results.push({name,scale,pixels:stage.pixels,frames:count,
        submitMs:(submit-start)/count,completedMs:(finish-start)/count,assets:load.length});
    }
  } finally {
    globalThis.Image=observed;
    delete globalThis.aacNativeHinge;
    stage.dispose();
    mount.remove();
  }
  return results;
}
