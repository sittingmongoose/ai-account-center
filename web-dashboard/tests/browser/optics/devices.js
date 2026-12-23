import { defaults } from '../../../hologram/projection.js';
import { tabletop } from '../../../../ios-app/Renderer/tabletop.js';
import { openPage } from './locations.js';

const upright={seat:{x:0,y:defaults.eyeY,z:defaults.eyeZ},behind:()=>0,config:{mode:'flat',tabletop:false,gentle:false,reference:undefined}};

export const devices={
  Duo:{css:[626,890],bars:[104,748],seat:{x:-5,y:395,z:406},behind:extent=>extent*40/(extent-40),
    config:{mode:'duo',widthMm:110.93,heightMm:157.72,angle:123.3,bendRadius:3.1*360/(56.7*Math.PI),headShare:.55,viewResponse:'window'}},
  Mac:{css:[960,624],bars:[21,624],controls:[61,560],seat:{x:0,y:0,z:550},behind:()=>0,
    config:{mode:'flat',window:true,widthMm:290.53,heightMm:188.93,angle:180,eyeY:0,eyeZ:550,headShare:.7}},
  Unfolded:{css:[626,890],bars:[104,748],...upright},
  Closed:{css:[466,678],bars:[104,536],...upright},
  Phone:{css:[402,874],bars:[116,732],...upright},
  Page:{css:[960,624],bars:[21,624],bare:true,...upright},
};

export const barsOf=(device,controls=false)=>controls && devices[device].controls || devices[device].bars;

export function openDevice(kind,device,scale,observe,controls) {
  const {css:[wide,tall],seat,bare,config:shape}=devices[device],[top,bottom]=barsOf(device,controls);
  const config={...defaults,auto:true,tabletop:true,gentle:true,reference:'margin',seat,...shape};
  if (!config.tabletop) delete config.seat;
  const glass=bare ? null : tabletop();
  const page=openPage(kind,`display:block;width:${wide*scale}px;height:${tall*scale}px`,glass ? (scene,passes,view,size,rig,...rest)=>{
    observe({scene,passes,rig});
    glass.update(scene,passes,view,size,rig,...rest);
  } : undefined);
  const {stage,gl}=page,mount=gl.canvas.parentElement;
  mount.style.position='relative';
  mount.insertAdjacentHTML('beforeend',`<div class="hx-top" style="position:absolute;top:0;height:${top*scale}px"></div><div class="hx-dock" style="position:absolute;top:${bottom*scale}px;height:1px"></div>`);
  return {page,config,seat,
    show(clock,{t=1,delta=0,inspect=false}={}) {
      if (!stage.frame(config,seat,t,clock,true,delta,{inspect,angle:0})) throw Error('No view');
      if (page.failed || gl.getError() || gl.isContextLost()) throw Error('The scene failed');
    }};
}
