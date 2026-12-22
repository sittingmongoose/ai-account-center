import { Group, LessEqualDepth, Mesh, MeshBasicMaterial, PlaneGeometry, Scene, ShaderMaterial, Vector3, WebGLRenderer } from 'three';
import { createProjection, defaults } from '../../../hologram/projection.js';
import { tabletop } from '../../../../ios-app/Renderer/tabletop.js';
import { openPage } from './locations.js';
import { borderStart, dark, differs, edgeLight, frame, mute, parts, share } from './crossers.js';

const config={...defaults,mode:'duo',auto:true,tabletop:true,widthMm:110.93,heightMm:157.72,
  angle:125,bendRadius:3.1*360/(55*Math.PI),reference:'margin',grid:'dots'};
const poses=[{x:-18,y:400,z:382},{x:6.5,y:246,z:195}];
const sill=-40,usual={x:0,y:395,z:406};
const tour=[{},{zoom:.25},{zoom:.5},{zoom:.75},{zoom:1},
  ...[0,1].flatMap(zoom=>[[55,0,0],[-55,0,0],[0,55,0],[0,-55,0],[0,42,45],[0,-42,-45]].map(([x,y,z])=>({zoom,x,y,z}))),
  ...[45,90,135,180,225,270,315].map(turn=>({turn})),...[90,200,290].map(turn=>({turn,zoom:1}))];

function farCard() {
  const card=new Mesh(new PlaneGeometry(2,2),new ShaderMaterial({transparent:true,depthWrite:false,depthFunc:LessEqualDepth,
    vertexShader:'void main(){gl_Position=vec4(position.xy,1.,1.);}',fragmentShader:'void main(){gl_FragColor=vec4(1.,0.,1.,1.);}'}));
  card.frustumCulled=false;
  card.renderOrder=1e5;
  card.visible=false;
  return card;
}

export function marginView(kind) {
  const glass=tabletop(),card=farCard();
  let draws,shown,root,stagedScene;
  glass.reference.onAfterRender=()=>draws++;
  const page=openPage(kind,'display:block;width:626px;height:890px',(scene,passes,view,size,rig,...rest)=>{
    root=rig.root;
    stagedScene=scene;
    if (!card.parent) scene.add(card);
    glass.update(scene,passes,shown?view:{...view,tabletop:false},size,rig,...rest);
  });
  const {stage,gl}=page;
  const mount=gl.canvas.parentElement;
  mount.style.position='relative';
  mount.insertAdjacentHTML('beforeend','<div class="hx-title" style="position:absolute;top:0;height:104px"></div><div class="hx-dock" style="position:absolute;top:748px;height:1px"></div>');
  function render(close,visible,delta=0,seat=poses[Number(close)]) {
    shown=visible;
    draws=0;
    if (!stage.frame({...config,seat},seat,1,12,true,delta,{inspect:close})) throw Error('No folded view');
    const panes=borderStart(root,1) ? 1 : 2;
    if (draws!==(visible?panes:0) || stage.inspected!==Number(close)) throw Error(JSON.stringify({kind,draws,close,detail:stage.inspected}));
  }
  function pixels(close,visible,seat) {
    render(close,visible,0,seat);
    const data=frame(gl);
    if (page.failed || gl.getError() || gl.isContextLost()) throw Error('Folded scene failed');
    return data;
  }
  function readings() {
    const ids=[];
    for (let y=3;y<=17;y++) for (let x=3;x<=17;x++) ids.push(stage.point(x/20,y/20)?.item.id);
    return ids;
  }
  return {
    ready:()=>page.ready(()=>render(false,true)),
    sample(close) {
      render(close,true,500);
      const baseline=pixels(close,false);
      const expected=readings();
      const scene=pixels(close,true);
      const actual=readings();
      const width=gl.drawingBufferWidth,height=gl.drawingBufferHeight;
      const without=(seat,...chosen)=>{
        const restore=mute(root,...chosen);
        const data=pixels(close,true,seat);
        restore();
        return data;
      };
      const from=borderStart(root,height);
      const steady=share(width,height,differs(scene,pixels(close,true)));
      const clean=share(width,height,dark(without(undefined,...Object.values(parts))),from);
      const whole=pixels(close,true,usual);
      const [solid,body,smoke,air]=[parts.solid,parts.body,parts.smoke,parts.air].map(part=>share(width,height,differs(whole,without(usual,part)),from));
      let light=0, changed=0, inside=0;
      for(let y=0,i=0;y<height;y++) for (let x=0;x<width;x++,i+=4) {
        const insetX=Math.min(x,width-x-1)/width,insetY=Math.min(y,height-y-1)/height;
        const peak=Math.max(scene[i],scene[i+1],scene[i+2]);
        if(insetX>.2 && insetY>.15) {
          inside++;
          if (peak>=45) light++;
          if (Math.max(Math.abs(scene[i]-baseline[i]),Math.abs(scene[i+1]-baseline[i+1]),Math.abs(scene[i+2]-baseline[i+2]))>5) changed++;
        }
      }
      return {kind,close,draws,clean,solid,body,smoke,air,steady,edge:edgeLight(scene,width,height,from),detail:light/inside,changed:changed/inside,
        readings:actual.filter(Boolean).length,mismatches:expected.filter((id,i)=>id!==actual[i]).length};
    },
    floor() {
      const width=gl.drawingBufferWidth,rows=gl.drawingBufferHeight/2;
      const read=()=>{
        const data=new Uint8Array(4*width*rows);
        gl.readPixels(0,0,width,rows,gl.RGBA,gl.UNSIGNED_BYTE,data);
        return data;
      };
      const portion=(a,b)=>{
        let count=0;
        for (let i=0;i<a.length;i+=4) if (a[i]!==b[i] || a[i+1]!==b[i+1] || a[i+2]!==b[i+2]) count++;
        return count/(width*rows);
      };
      return tour.map(({zoom=0,turn=0,x=0,y=0,z=0})=>{
        const eye={x:usual.x+x,y:usual.y+y,z:usual.z+z};
        const step=(delta,inspect=zoom>0)=>stage.frame({...config,seat:usual},eye,1,12,true,delta,{inspect,angle:turn*Math.PI/180});
        shown=true;
        step(500,false);
        if (zoom===1) step(500);
        else for (let i=0;i<200 && stage.inspected<zoom;i++) step(16);
        step(0);
        const scene=read();
        card.visible=true;
        step(0);
        card.visible=false;
        const sky=portion(scene,read());
        const ink=[glass.reference,...glass.overlays].map(({material})=>[material,{colorWrite:material.colorWrite,depthWrite:material.depthWrite}]);
        for (const [material] of ink) Object.assign(material,{colorWrite:false,depthWrite:false});
        step(0);
        for (const [material,state] of ink) Object.assign(material,state);
        return {zoom,turn,x,y,z,sky,border:portion(scene,read())};
      });
    },
    rises(part,clock,close) {
      const width=gl.drawingBufferWidth,height=gl.drawingBufferHeight,mm=height/config.heightMm;
      const shoot=()=>{
        shown=true;
        if (!stage.frame({...config,seat:usual},usual,1,clock,true,500,{inspect:close})) throw Error('No folded view');
        return frame(gl);
      };
      shoot();
      const whole=shoot(),restore=mute(root,parts[part]),bare=shoot();
      restore();
      const lip=height-.1*config.widthMm*mm,side=width-.1*width;
      const light=(data,i)=>Math.max(data[i],data[i+1],data[i+2]);
      const touched=differs(whole,bare);
      let columns=0,above=0,below=0,top=0,beside=0,area=0;
      for (let x=0;x<width;x++) {
        const row=mmAway=>4*(Math.round(lip+mmAway*mm)*width+x);
        if (light(whole,row(1.5))-light(bare,row(1.5))>30) {
          columns++;
          above+=light(whole,row(1.5));
          below+=light(whole,row(-1.5));
        }
        const last=4*((height-1)*width+x);
        top=Math.max(top,light(whole,last)-light(bare,last));
      }
      for (let y=Math.ceil(.5*height);y<lip;y++) for (let x=Math.ceil(side+.6*mm);x<width;x++) {
        area++;
        if (touched(4*(y*width+x))) beside++;
      }
      return {clock,close,columns:columns/width,match:columns ? above/below : 0,top,beside:beside/area};
    },
    seam(turn,zoom) {
      const width=gl.drawingBufferWidth,height=gl.drawingBufferHeight,mm=height/config.heightMm;
      const shoot=()=>{
        shown=true;
        if (!stage.frame({...config,seat:usual},usual,1,12,true,500,{inspect:zoom>0,angle:turn*Math.PI/180})) throw Error('No folded view');
        return frame(gl);
      };
      const without=(owner,part)=>{
        const restore=mute(owner,part),data=shoot();
        restore();
        return data;
      };
      shoot();
      const whole=shoot(),bare=without(root,parts.body),alone=without(stagedScene,({name})=>name!=='Supercell');
      const light=(data,i)=>data[i]+data[i+1]+data[i+2];
      let area=0,shows=0,stands=0;
      for (let y=Math.ceil(.5*height);y<.5*height+14*mm;y++) for (let x=Math.ceil(.9*width+.6*mm);x<width-6*mm;x++) {
        const i=4*(y*width+x);
        if (light(bare,i)>36 || light(alone,i)<60) continue;
        area++;
        shows+=light(whole,i)-light(bare,i);
        stands+=light(alone,i);
      }
      return {turn,zoom,area:area/mm**2,ratio:shows/stands};
    },
    dispose() {
      card.removeFromParent();
      card.geometry.dispose();
      card.material.dispose();
      page.close();
    },
  };
}

const roles={
  ground:{over:()=>false},
  airborne:{transparent:true,over:({rise,extent})=>rise>extent*sill/(extent+sill)},
  hero:{crosses:true,over:()=>true},
  standing:{crosses:true,level:0,over:({point})=>point.y>0},
};
const rises=[-130,-60,-30,-4,1,3,18,60,130];

function actor([role,{crosses=false,transparent=false,level}]) {
  const root=new Group(),material=new MeshBasicMaterial({color:0x00ff00,transparent,depthWrite:!transparent});
  const target=new Mesh(new PlaneGeometry(3200,3200),material);
  target.userData.crosses=crosses;
  root.add(target);
  return {role,target,rig:{kind:'skyline',root,phase:{ground:level}}};
}

export function apertureProbe() {
  const renderer=new WebGLRenderer({antialias:false});
  const gl=renderer.getContext(),width=1252,height=1780;
  renderer.setSize(width,height);
  renderer.setScissorTest(true);
  const size={width,height,bufferWidth:width,bufferHeight:height};
  const scene=new Scene(),glass=tabletop(),projection=createProjection(),cast=Object.entries(roles).map(actor);
  for(const {rig} of cast) scene.add(rig.root);
  const pixels=new Uint8Array(4*width*height),failures=[];
  const tally=Object.fromEntries(cast.map(({role})=>[role,{over:0,under:0}]));
  let samples=0,peak=0,chroma=0,outer=0;
  try {
    for(const [index,eye] of poses.entries()) for(const {role,target,rig} of cast) {
      const passes=projection.update({...size,config,eye});
      glass.update(scene,passes,config,size,rig,index,0);
      for(const other of cast) other.rig.root.visible=other.rig===rig;
      for(const pass of passes) {
        const {camera,rim}=pass,sign=pass.y?1:-1;
        const extent=-camera.matrixWorldInverse.elements[14];
        target.quaternion.copy(camera.quaternion);
        renderer.setViewport(0,pass.y,width,pass.height);
        renderer.setScissor(0,pass.y,width,pass.height);
        for(const rise of rises) {
          target.position.copy(camera.position).addScaledVector(camera.getWorldDirection(new Vector3()),extent-rise);
          renderer.render(scene,camera);
          gl.readPixels(0,0,width,height,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
          function compare(x,y,d) {
            const point=projection.cursor(x,y,target.position).clone(),place=point.clone().project(camera);
            const col=Math.floor((1+place.x)*width/2),row=pass.y+Math.floor((1+place.y)*pass.height/2);
            const rgb=pixels.subarray(4*(row*width+col),4*(row*width+col)+3);
            const drawn=rgb[1]===255,wanted=d<0 || roles[role].over({rise,extent,point});
            const picked=projection.pick(x,y,[target])?.object===target;
            if(drawn!==wanted || (d<0 || role==='airborne') && drawn!==picked) failures.push({index,role,sign,x,y,d,rise,drawn,picked});
            if(!drawn) {
              const high=Math.max(...rgb);
              peak=Math.max(peak,high);
              chroma=Math.max(chroma,high-Math.min(...rgb));
              if(d>=4) outer=Math.max(outer,high);
            }
            samples++;
            if(d>0) tally[role][drawn?'over':'under']++;
          }
          for(const side of [-1,1]) for(const d of [-6,.34,1.5,2.7,4,6]) {
            const x=side*(rim.x+d);
            compare(width*(.5+x/config.widthMm),height*(.5-sign*.3/config.heightMm),d);
            for(const angle of [0,Math.PI/4,Math.PI/2]) {
              const px=side*(rim.x-rim.w+(rim.w+d)*Math.cos(angle));
              const py=rim.z-rim.w+sign*rim.y+(rim.w+d)*Math.sin(angle);
              compare(width*(.5+px/config.widthMm),height*(.5-sign*(py-pass.farMm+config.heightMm/2)/config.heightMm),d);
            }
          }
        }
      }
    }
    if(gl.getError() || gl.isContextLost()) throw Error('GPU probe failed');
    return {samples,tally,peak,chroma,outer,failed:failures.length,failures:failures.slice(0,12)};
  } finally {
    for(const mesh of [...cast.map(({target})=>target),glass.mesh,glass.reference,...glass.overlays]) {
      mesh.geometry.dispose();
      mesh.material.dispose();
    }
    renderer.dispose();
    renderer.forceContextLoss();
  }
}
