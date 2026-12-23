import * as THREE from 'three';
import { createWorld } from '../../hologram/stage.js';
import { defaults } from '../../hologram/projection.js';

export function until(t,thing,end) {
  const held=[thing,end];
  t.after(()=>{
    const [last,finish]=held.splice(0);
    finish(last);
  });
  return thing;
}

function plainLabel(text,w,h) {
  const mesh=new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()}));
  mesh.userData.text=text;
  return mesh;
}

export function foldedWorld(t,chart,chosen=0,finish='cinematic',dimensions={},around=()=>{},label=plainLabel,view={}) {
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:748};
  let scene,passes,bounds,rig,presented;
  const stage=createWorld({
    init(root){scene=root;},
    textures:{acquire:()=>null,dispose(){}},
    measure:()=>size,
    label,
    begin(_,views){passes=views;},
    surround(...asked){
      rig=asked[4];
      bounds=rig?.points;
      around(...asked);
    },
    draw(){},reflect(){},present(...asked){presented=asked;},dispose(){},
    ...view,
  });
  until(t,stage,made=>made.dispose());
  stage.resize();
  stage.set(chart,chart.items[chosen].id,finish,true,'entry');
  const config={...defaults,mode:'duo',auto:true,tabletop:true,...dimensions};
  function frame(eye,turn=0,opening=134.06,strip=0,seat=eye,clock=10,effects=true,spread=0) {
    const halfAngle=(180-opening)*Math.PI/360;
    Object.assign(config,{seat,stripMm:strip,angle:opening,bendRadius:3.1/halfAngle});
    stage.frame(config,eye,1,clock,effects,16,{angle:turn*Math.PI/180,spread});
    scene.updateMatrixWorld(true);
  }
  function display(point) {
    for (const pane of passes) {
      const v=point.clone().project(pane.camera);
      if(Math.abs(v.y)>1.000001) continue;
      if(!pane.arc) return [.5+.5*v.x,1-(pane.y+pane.height*(.5+.5*v.y))/size.bufferHeight];
      const [radius,bend,length,start,focus,lateral,distance,sign]=pane.arc;
      const target=start+.5*(1+sign*v.y)*(length-start);
      let pos=target,change=0;
      if(target<bend) {
        let lo=0,hi=bend;
        for(let j=0;j<22;j++) {
          pos=(lo+hi)*.5;
          const angle=(bend-pos)/radius;
          const flat=pos+radius*(angle-Math.sin(angle));
          const height=radius*(1-Math.cos(angle));
          change=height/(distance-height);
          if(flat+change*(flat-lateral)<target) lo=pos;
          else hi=pos;
        }
      }
      const x=.5+(v.x*pane.halfWidthMm/config.widthMm+focus*change*.5)/(1+change);
      const y=1-(pane.y+pane.height*(.5+.5*sign*(2*pos/length-1)))/size.bufferHeight;
      return [x,y];
    }
    throw new Error('Outside both panels at '+point.toArray().join(','));
  }
  return {stage,scene,frame,display,size,passes:()=>passes,bounds:()=>bounds,rig:()=>rig,presented:()=>presented};
}
