import { openPage } from './locations.js';
import { reel } from './samples.js';
import { DoubleSide, Group, Mesh, MeshBasicMaterial, PlaneGeometry, Scene, Vector3, WebGLRenderer } from 'three';
import { createProjection, defaults } from '../../../hologram/projection.js';
import { tabletop } from '../../../../ios-app/Renderer/tabletop.js';
import { borderStart, dark, edgeLight, frame, mute, parts, share } from './crossers.js';

const digest=async arr=>Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',arr)),x=>x.toString(16).padStart(2,'0')).join('');
const base={...defaults,mode:'duo',auto:true,tabletop:true,reference:'margin'};
const sill=-40,lipDepth=7;
const poses=[{x:-65,y:165,z:340},{x:65,y:165,z:340},{x:-65,y:425,z:190},{x:65,y:425,z:190},{x:0,y:260,z:350}];

function region(gl,left,top,width,height) {
  const pixels=new Uint8Array(width*height*4);
  gl.readPixels(left,gl.drawingBufferHeight-top-height,width,height,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
  const canvas=document.createElement('canvas');
  canvas.width=width;
  canvas.height=height;
  const ctx=canvas.getContext('2d');
  const image=ctx.createImageData(width,height);
  for(let y=0;y<height;y++) image.data.set(pixels.subarray(4*y*width,4*(y+1)*width),4*(height-y-1)*width);
  ctx.putImageData(image,0,0);
  return canvas;
}

export function crossing() {
  const renderer=new WebGLRenderer({antialias:false});
  const gl=renderer.getContext(),width=1878,height=2670;
  renderer.setSize(width,height);
  renderer.setScissorTest(true);
  const size={width,height,bufferWidth:width,bufferHeight:height};
  const scene=new Scene(),glass=tabletop(),projection=createProjection();
  const sheet=(...settings)=>new Mesh(new PlaneGeometry(6000,6000),new MeshBasicMaterial(Object.assign({color:0x57cca1,side:DoubleSide},...settings)));
  const plane=sheet({transparent:true,depthWrite:false}),hero=sheet();
  hero.userData.crosses=true;
  const [root,marked]=[plane,hero].map(mesh=>new Group().add(mesh));
  scene.add(root,marked);
  const band=256,rows=[],data=new Uint8Array(width*4*band*2);
  let sample,checks=0,bandChecks=0,covers=0,holes=0;
  try {
    for(const angle of [105,125,140]) for(const bend of [false,true]) for(const eye of poses) {
      const config={...base,angle,bendRadius:bend?3.1*360/((180-angle)*Math.PI):0};
      const passes=projection.update({...size,config,eye});
      function show(mesh,share) {
        glass.update(scene,passes,config,size,{kind:'stack',root:mesh.parent},1,0);
        glass.overlays.at(-1).visible=false;
        for(const group of [root,marked]) group.visible=group===mesh.parent;
        mesh.position.copy(eye).multiplyScalar(-share);
        for(const pass of passes) {
          renderer.setViewport(0,pass.y,width,pass.height);
          renderer.setScissor(0,pass.y,width,pass.height);
          renderer.render(scene,pass.camera);
        }
        gl.readPixels(0,height/2-band,width,band*2,gl.RGBA,gl.UNSIGNED_BYTE,data);
      }
      const lines=passes.map(({camera})=>sill/(camera.matrixWorldInverse.elements[14]-sill));
      const far=Math.max(...lines),near=Math.min(...lines);
      const normal=new Vector3().addVectors(...passes.map(p=>p.camera.getWorldDirection(new Vector3()))).normalize();
      for(const mesh of [plane,hero]) mesh.quaternion.setFromUnitVectors(new Vector3(0,0,1),normal);
      for(const [mesh,share] of [[plane,.7*near],[plane,-.09],[hero,-.09],[hero,1.6*far]]) {
        show(mesh,share);
        covers++;
        for(let i=4*width*(band-100)+1;i<4*width*(band+100);i+=4) if(data[i]<=100) holes++;
      }
      for(const beyond of [1.3,1.6,2,2.6]) {
        const share=beyond*far;
        show(plane,share);
        const point=(x,y)=>projection.pick(x,y,[plane])?.object===plane;
        const profiles=[];
        for(const side of [-1,1]) {
          let residual=0,bow=0,thin=0,thick=0;
          const reach=Math.abs(side*.4*base.widthMm-eye.x),open=side*eye.x>=.4*base.widthMm;
          const walls=[[lipDepth/Math.cos((180-angle)*Math.PI/360),Math.abs(normal.dot(eye))],...passes.map(({camera})=>[lipDepth,-camera.matrixWorldInverse.elements[14]])]
            .map(([depth,distance])=>width/base.widthMm*reach*depth/(depth+distance));
          const profile=[];
          const pair=passes.map(({camera,height:h,y:start},j)=>{
            let first;
            for(let offset=0;offset<=100;offset+=5) {
              const y=height/2+(j?1:-1)*(offset+.5);
              let lo=0,hi=width/2;
              for(let i=0;i<20;i++) {
                const mid=(lo+hi)/2;
                if(point(width/2+side*mid,y)) lo=mid;
                else hi=mid;
              }
              profile.push(lo);
              const x=width/2+side*lo;
              const ndc=projection.cursor(x,y,plane.position).project(camera);
              const predicted=(1+ndc.x)*width/2;
              const row=Math.floor((ndc.y+1)*h/2)+start-height/2+band;
              const visible=col=>data[(row*width+col)*4+1]>100;
              let col=side<0?0:width-1;
              while(col>=0 && col<width && !visible(col)) col-=side;
              const boundary=col+(side>0?1:0);
              if(!point(x-side,y)||point(x+side,y)||row<0||row>=2*band||col<0||col>=width) throw Error('Missing aperture crossing');
              bow=Math.max(bow,Math.abs(lo-width*.4));
              const wall=side*(predicted-boundary);
              if(open) residual=Math.max(residual,Math.abs(wall));
              else {
                thin=Math.max(thin,Math.min(...walls)-wall);
                thick=Math.max(thick,wall-Math.max(...walls));
              }
              bandChecks+=2;
              if(offset===0) {
                const next=projection.cursor(x+1,y,plane.position).project(camera);
                const scale=(next.x-ndc.x)*width/2;
                first={x,boundary,physical:x+(boundary-predicted)/scale};
                checks+=2;
              }
            }
            return first;
          });
          profiles.push(profile);
          const [a,b]=pair;
          const asymmetry=Math.max(...profile.map((distance,i)=>Math.abs(distance-profiles[0][i])));
          rows.push({angle,bend,eye,beyond,side,open,thin,thick,bow,asymmetry,residual,tap:Math.abs(a.x-b.x),raw:Math.abs(a.boundary-b.boundary),physical:Math.abs(a.physical-b.physical)});
          if(!bend && angle===125 && eye===poses[0] && side===-1 && beyond===1.3) {
            sample={...rows.at(-1),crop:region(gl,side<0?0:width-320,height/2-110,320,220)};
          }
        }
      }
    }
    if(gl.getError() || gl.isContextLost()) throw Error('Lost aperture probe');
    const {crop,...held}=sample;
    crop.id='joint';
    document.body.replaceChildren(crop);
    return {rows,checks,bandChecks,covers,holes,held};
  } finally {
    for(const mesh of [plane,hero,glass.mesh,glass.reference,...glass.overlays]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
    renderer.dispose();
    renderer.forceContextLoss();
  }
}

export function sceneProbe(kind) {
  const glass=tabletop();
  let draws=0,root;
  glass.reference.onAfterRender=()=>draws++;
  let shown=true;
  const page=openPage(kind,'display:block;width:626px;height:890px',(scene,passes,config,size,rig,...rest)=>{
    root=rig.root;
    glass.update(scene,passes,shown?config:{...config,tabletop:false},size,rig,...rest);
  });
  const {stage,gl}=page;
  const {clock}=reel.scenes.find(scene=>scene.kind===kind);
  const canvas=gl.canvas;
  globalThis.aacNativeHinge.nativeScale=3;
  const viewport=canvas.parentElement;
  viewport.style.position='relative';
  viewport.insertAdjacentHTML('beforeend','<div class="hx-title" style="position:absolute;top:0;height:11.6854%"></div><div class="hx-dock" style="position:absolute;top:84.0449%;height:1px"></div>');
  const view={...base,angle:125,bendRadius:3.1*360/(55*Math.PI),contactShading:true,paneShadows:true,closeupBase:true,gentle:true};
  let shot;
  const draw=(eye,inspect,flat=false,time=clock,delta=500)=>{
    const config={...view,seat:eye,mode:flat?'flat':'duo'};
    draws=0;
    const drawn=stage.frame(config,eye,1,time,true,delta,{inspect}),panes=flat||!shown?0:borderStart(root,1)?1:2;
    if(!drawn||page.failed||draws!==panes||stage.inspected!==Number(inspect))
      throw Error(JSON.stringify({kind,inspect,flat,eye,draws,detail:stage.inspected,failed:page.failed}));
  };
  function size(width,height) {
    canvas.style.width=width+'px';
    canvas.style.height=height+'px';
    stage.resize();
  }
  async function sample({width,height,flat},eyeIndex,inspect,save) {
    size(width,height);
    const eye=poses[eyeIndex];
    draw(eye,inspect,flat);
    draw(eye,inspect,flat,clock,0);
    const w=gl.drawingBufferWidth,h=gl.drawingBufferHeight;
    const pixels=new Uint8Array(w*h*4);
    gl.readPixels(0,0,w,h,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    if(gl.getError()||gl.isContextLost()) throw Error('Scene pixels unavailable');
    const crop=save&&{left:eye.x<0?w-384:0,top:Math.floor(h/2)-228,width:384,height:456};
    if(crop) shot=region(gl,crop.left,crop.top,crop.width,crop.height);
    const frameDraws=draws;
    const from=borderStart(root,h),restore=mute(root,...Object.values(parts));
    draw(eye,inspect,flat,clock,0);
    const clean=share(w,h,dark(frame(gl)),from);
    restore();
    const clear=new Uint8Array(pixels.length);
    shown=false;
    draw(eye,inspect,flat,clock,0);
    gl.readPixels(0,0,w,h,gl.RGBA,gl.UNSIGNED_BYTE,clear);
    shown=true;
    if(gl.getError()||gl.isContextLost()) throw Error('Missing unobstructed image');
    let bright=0,interior=0,readings=0,delta=0,changed=0;
    const core=new Uint8Array(4*Math.floor(w*.6)*Math.floor(h*.7));
    for(let j=0;j<Math.floor(h*.7);j++) {
      const first=4*((j+Math.floor(h*.15))*w+Math.floor(w*.2));
      const limit=first+4*Math.floor(w*.6);
      core.set(pixels.subarray(first,limit),4*j*Math.floor(w*.6));
      for(let i=first;i<limit;i+=4) if(Math.max(Math.abs(pixels[i]-clear[i]),Math.abs(pixels[i+1]-clear[i+1]),Math.abs(pixels[i+2]-clear[i+2]))>5) changed++;
    }
    for(let i=0;i<core.length;i+=4) {
      if(Math.max(core[i],core[i+1],core[i+2])>=45) bright++;
      if(i>0) delta+=Math.abs(core[i]-core[i-4])+Math.abs(core[i+1]-core[i-3])+Math.abs(core[i+2]-core[i-2]);
      interior++;
    }
    draw(eye,inspect,flat,clock,0);
    const ids=[];
    for(let row=1;row<20;row++) for(let col=1;col<20;col++) {
      const id=stage.point(col/20,row/20)?.item.id;
      if(id) {ids.push([row,col,id]);readings++;}
    }
    if(crop) crop.rgba=await digest(shot.getContext('2d').getImageData(0,0,crop.width,crop.height).data);
    return {kind,width,height,eyeIndex,inspect,flat,draws:frameDraws,changed:changed/interior,readings,ids,detail:bright/interior,contrast:delta/interior,clean,edge:edgeLight(pixels,w,h,from),pixels:stage.pixels,crop,
      core:await digest(core),frame:await digest(pixels),hdr:stage.supportsExtended};
  }
  function timing() {
    size(626,890);
    const eye=poses[4],last=new Uint8Array(4);
    const seal=()=>gl.readPixels(0,0,1,1,gl.RGBA,gl.UNSIGNED_BYTE,last);
    let index=0;
    function next() {
      const i=index++;
      draw({...eye,x:42*Math.sin(i*.064)},true,false,clock+i/120,1000/120);
    }
    draw(eye,true);
    for(let i=0;i<12;i++) next();
    seal();
    const batches=[];
    for(let batch=0;batch<3;batch++) {
      const start=performance.now();
      for(let i=0;i<24;i++) next();
      const submit=performance.now();
      seal();
      batches.push({submit:(submit-start)/24,complete:(performance.now()-start)/24});
    }
    if(page.failed||gl.getError()||gl.isContextLost()) throw Error('Timing failed');
    return {kind,batches,pixels:stage.pixels,frames:72};
  }
  return {ready:()=>page.ready(()=>draw(poses[4],false)),sample,timing,show(){
    shot.id='region';
    document.body.replaceChildren(shot);
    return shot.toDataURL();
  },close:page.close};
}
