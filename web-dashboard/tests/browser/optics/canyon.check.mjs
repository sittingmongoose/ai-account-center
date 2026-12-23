import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { desktopConfig, desktopTrajectory } from './parallax.js';
import { reel } from './samples.js';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/locations.js'));";

async function canyonPixels({view,poses,clock}) {
  const {openPage}=await import('/scene.js');
  let world;
  const page=openPage('stack','display:block;width:960px;height:624px',scene=>{world=scene;});
  const {gl,stage}=page;
  function draw(eye,time=clock) {
    if (!stage.frame(view,eye,1,time,true,500,{angle:0,inspect:true}) || page.failed || gl.getError()) throw Error('Canyon draw failed');
  }
  try {
    await page.ready(()=>draw(poses.neutral.eye));
    const sky=world.children.find(node=>node.material?.uniforms?.dip).material;
    const wind=world.getObjectByName('Crosswind');
    const source=sky.fragmentShader;
    const mask=source.replace('vec4 front, middle, distant;','vec4 front=vec4(0.), middle, distant;')
      .replace('vec4(sky,1.)','vec4(vec3(front.a),1.)');
    const unlit=source.replace('vec4(sky,1.)','vec4(0.,0.,0.,1.)');
    if (unlit===source || !mask.includes('vec3(front.a)')) throw Error('Missing range mask');
    const w=gl.drawingBufferWidth,h=gl.drawingBufferHeight;
    const rgba=new Uint8Array(w*h*4);
    function frame(eye,shader,time) {
      if (sky.fragmentShader!==shader) {
        sky.fragmentShader=shader;
        sky.needsUpdate=true;
      }
      draw(eye,time);
      gl.readPixels(0,0,w,h,gl.RGBA,gl.UNSIGNED_BYTE,rgba);
      const luma=new Float32Array(w*h);
      for(let i=0;i<luma.length;i++) luma[i]=.299*rgba[i*4]+.587*rgba[i*4+1]+.114*rgba[i*4+2];
      return luma;
    }
    const cliffs=['Painted cliffs','Painted ledge'].map(name=>world.getObjectByName(name).material);
    const original=cliffs[0].fragmentShader;
    function bands(shader) {
      for (const cliff of cliffs) Object.assign(cliff,{fragmentShader:shader,needsUpdate:true});
      return frame(poses.neutral.eye,source);
    }
    const coordinate=original.replace(/gl_FragColor\s*=\s*[^;]+;/,'gl_FragColor=vec4(vec3(fract(along)),1.);');
    const rotate=coordinate.replace('vec3 weights = N*N;', 'vec3 weights = N.yzx*N.yzx;');
    if (rotate===coordinate || coordinate===original) throw Error('Missing cliff material probe');
    const regular=bands(coordinate);
    const rotated=bands(rotate);
    const restored=bands(original);
    let exposed=0,shifted=0;
    for (let i=0;i<regular.length;i++) {
      if (Math.abs(regular[i]-restored[i])>2) exposed++;
      if (regular[i]!==rotated[i]) shifted++;
    }
    const rows=[];
    for(const name of ['neutral','near','far','upperLeft','lowerLeft','midLeftDown']){
      const {eye}=poses[name];
      const full=frame(eye,source);
      wind.visible=false;
      const clear=frame(eye,source);
      const laterClear=frame(eye,source,clock+.5);
      wind.visible=true;
      const later=frame(eye,source,clock+.5);
      const front=frame(eye,mask);
      const black=frame(eye,unlit);
      const back=frame(eye,source);
      let dx=0,dy=0,n=0,blown=0,dust=0,moving=0,peak=0,returned=0;
      const inside=i=>front[i]-black[i]>190;
      for(let i=0;i<full.length;i++){
        const d=Math.abs(full[i]-clear[i]);
        if(d>2)dust++;
        if(Math.abs((full[i]-clear[i])-(later[i]-laterClear[i]))>2)moving++;
        if(d>65)blown++;
        peak=Math.max(peak,d);
        if(full[i]!==back[i])returned++;
        if(i<w || i>=full.length-w || i%w===0 || i%w===w-1)continue;
        if(!inside(i)||!inside(i-1)||!inside(i+1)||!inside(i-w)||!inside(i+w))continue;
        dx+=Math.abs(full[i-1]-full[i+1]);
        dy+=Math.abs(full[i-w]-full[i+w]);
        n++;
      }
      rows.push({name,w,h,n,dx:dx/n,dy:dy/n,ratio:dx/dy,dust,moving,blown,peak,returned});
    }
    return {rows,exposed,shifted};
  } finally {
    page.close();
  }
}

export const tests={'Canyon distant beds and blowing sand at calibrated desktop seats in stack':async t=>{
  const body=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
  await t.page.route('**/scene.js',route=>route.fulfill({body,contentType:'text/javascript'}));
  await t.goto('/');
  const {poses}=desktopTrajectory();
  const {clock}=reel.scenes.find(scene=>scene.kind==='stack');
  const result=await t.page.evaluate(canyonPixels,{poses,view:desktopConfig,clock});
  const {rows,exposed,shifted}=result;
  console.log('CanyonPixels',JSON.stringify(result));
  await t.check('Changing cliff face weights preserves the rock layer coordinate',exposed>1000 && shifted===0,JSON.stringify({exposed,shifted}));
  for(const row of rows){
    await t.check(row.name+' restores the scene exactly',row.returned===0,JSON.stringify(row));
    await t.check(row.name+' has moving sand across half a second',row.moving>100,JSON.stringify(row));
    await t.check(row.name+' keeps airborne dust translucent',row.dust>100 && row.blown===0,JSON.stringify(row));
    await t.check(row.name+' keeps detail across the face of the nearest painted range',row.n>row.w*row.h*.0004 && row.dx>.3 && row.dy>.3 && row.ratio<1.5,JSON.stringify(row));
  }
}};
