import { defaults } from '../../../hologram/projection.js';
import { tabletop } from '../../../../ios-app/Renderer/tabletop.js';
import { openPage } from './locations.js';

export const devices={
  Duo:{css:[626,890],bars:[104,748],seat:{x:-5,y:395,z:406},behind:extent=>extent*40/(extent-40),
    config:{mode:'duo',widthMm:110.93,heightMm:157.72,angle:123.3,bendRadius:3.1*360/(56.7*Math.PI),headShare:.55,viewResponse:'window'}},
  Mac:{css:[960,624],bars:[21,624],controls:[61,560],seat:{x:0,y:0,z:550},behind:()=>0,
    config:{mode:'flat',window:true,widthMm:290.53,heightMm:188.93,angle:180,eyeY:0,eyeZ:550,headShare:.7}},
};

export const barsOf=(device,controls=false)=>controls && devices[device].controls || devices[device].bars;

export function openDevice(kind,device,scale,observe,controls) {
  const {css:[wide,tall],seat,config:shape}=devices[device],[top,bottom]=barsOf(device,controls);
  const config={...defaults,...shape,auto:true,tabletop:true,gentle:true,reference:'margin',seat};
  const glass=tabletop();
  const page=openPage(kind,`display:block;width:${wide*scale}px;height:${tall*scale}px`,(scene,passes,view,size,rig,...rest)=>{
    observe({scene,passes,rig});
    glass.update(scene,passes,view,size,rig,...rest);
  });
  const {stage,gl}=page,mount=gl.canvas.parentElement;
  mount.style.position='relative';
  mount.insertAdjacentHTML('beforeend',`<div class="hx-title" style="position:absolute;top:0;height:${top*scale}px"></div><div class="hx-dock" style="position:absolute;top:${bottom*scale}px;height:1px"></div>`);
  return {page,config,seat,
    show(clock,{t=1,delta=0,inspect=false}={}) {
      if (!stage.frame(config,seat,t,clock,true,delta,{inspect,angle:0})) throw Error('No view');
      if (page.failed || gl.getError() || gl.isContextLost()) throw Error('The scene failed');
    }};
}
