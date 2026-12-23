import { exhibit, reel } from './samples.js';
import { openDevice } from './devices.js';

export const styles=['cinematic','sculpted','mechanical','holographic'];

export async function openStyles(kind,device='Duo',scale=1) {
  const {clock}=reel.scenes.find(scene=>scene.kind===kind);
  const chart=exhibit(kind),selected=chart.items[kind==='heat' ? 144 : 0].id;
  const view=openDevice(kind,device,scale,()=>{});
  const {page,config}=view,{stage,gl}=page,grid=config.grid;
  await page.ready(()=>view.show(clock,{delta:500}));
  function settle(close) {
    for (let i=0;i<12 && stage.inspected!==Number(close);i++) view.show(clock,{delta:500,inspect:close});
    if (stage.inspected!==Number(close)) throw Error('The camera has not arrived '+kind);
    view.show(clock,{inspect:close});
  }
  function draw({close=false,lines}={}) {
    config.grid=lines ?? grid;
    settle(close);
  }
  return {
    async dress(style,dark=true) {
      stage.set(chart,selected,style,dark,'entry');
      view.show(clock,{delta:500});
      await page.loaded();
    },
    wear(style,dark=true) {
      stage.set(chart,selected,style,dark,'style');
      do view.show(clock,{delta:500}); while (stage.changing);
    },
    draw,
    picture(options) {
      draw(options);
      return gl.canvas.toDataURL('image/png').slice(22);
    },
    pixels(options) {
      draw(options);
      const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
      gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
      return data;
    },
    exchange(from,to,[first,last]=[0,1],dark=true) {
      const steps=108,seen=[];
      stage.set(chart,selected,from,dark,'entry');
      view.show(clock,{delta:500});
      const stays=stage.set(chart,selected,to,dark,'style')===true;
      for (let i=0;i<=steps && i/steps<=last;i++) {
        view.show(clock,{t:stays ? 1 : i/steps,delta:1000/60});
        if (i/steps<first) continue;
        const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
        gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
        const mean=[0,0,0];
        for (let k=0;k<data.length;k+=4) for (let c=0;c<3;c++) mean[c]+=data[k+c];
        seen.push([...mean.map(sum=>4*sum/data.length),stage.dissolve]);
      }
      return seen;
    },
    get size() { return [gl.drawingBufferWidth,gl.drawingBufferHeight]; },
    close:()=>page.close(),
  };
}
