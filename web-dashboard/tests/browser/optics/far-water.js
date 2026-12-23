import { openDevice } from './devices.js';

function without(nodes,draw) {
  const layers=nodes.map(node=>node.layers.mask);
  for (const node of nodes) node.layers.mask=0;
  try { return draw(); } finally { nodes.forEach((node,i)=>{ node.layers.mask=layers[i]; }); }
}

function peak(scores) {
  const best=scores.indexOf(Math.max(...scores)),[before,top,after]=[scores[best-1],scores[best],scores[best+1]];
  if (before===undefined || after===undefined) return null;
  return {at:best+(before-after)/(2*(before-2*top+after)),score:top};
}

function lights(gl,from,rows) {
  const width=gl.drawingBufferWidth,data=new Uint8Array(4*width*rows),light=new Float32Array(width*rows);
  gl.readPixels(0,from,width,rows,gl.RGBA,gl.UNSIGNED_BYTE,data);
  for (let i=0;i<light.length;i++) light[i]=data[i*4+3]<250 ? NaN : .3*data[i*4]+.59*data[i*4+1]+.11*data[i*4+2];
  return light;
}

function plateSizes(light,width,{water,white,level,window}) {
  const rows=light.length/width,arm=window>>1,flat=new Uint8Array(light.length),sizes=[];
  for (let row=arm;row<rows-arm;row++) for (let column=arm;column<width-arm;column++) {
    const at=row*width+column;
    if (!(light[at]>water && light[at]<white)) continue;
    let low=255,high=0;
    for (let y=-arm;y<=arm && high-low<=level;y++) for (let x=-arm;x<=arm;x++) {
      const value=light[at+y*width+x];
      low=Math.min(low,value); high=Math.max(high,value);
    }
    flat[at]=Number(high-low<=level);
  }
  for (let start=0;start<flat.length;start++) if (flat[start]) {
    const open=[start];
    let size=0;
    flat[start]=0;
    while (open.length) {
      const at=open.pop();
      size++;
      for (const next of [at-1,at+1,at-width,at+width]) if (flat[next]) { flat[next]=0; open.push(next); }
    }
    sizes.push(size);
  }
  return sizes;
}

export function waterView(device,scale=1) {
  let scene,root;
  const {page,config,show}=openDevice('heat',device,scale,seen=>{ ({scene}=seen); root=seen.rig?.root; });
  const {gl}=page;
  function water() {
    let sea;
    const others=[];
    root.traverse(node=>{ if (node.name==='Atlantic swell') sea=node; });
    if (!sea) throw Error('Missing the sea');
    scene.traverse(node=>{ if (node!==sea && node.material) others.push(node); });
    return others;
  }
  return {
    ready:()=>page.ready(()=>show(12,{delta:500})),
    async hour(column) {
      page.stage.set(page.readings,page.readings.items[144+column].id,'cinematic',true,'selection');
      show(12,{delta:500});
      await page.loaded();
    },
    drift({from,count,lag,pairs,bands,reach}) {
      const width=gl.drawingBufferWidth,height=gl.drawingBufferHeight,half=Math.floor(height/2),mm=config.heightMm/height;
      const others=water(),clocks=Array.from({length:count},(_,i)=>from+i*pairs);
      show(from,{delta:500});
      const take=clock=>without(others,()=>{
        show(clock);
        return lights(gl,height-half,half);
      });
      const shots=clocks.map(clock=>[take(clock),take(clock+lag)]),mean=new Float32Array(width*half);
      for (const pair of shots) for (const shot of pair) for (let i=0;i<mean.length;i++) mean[i]+=shot[i]/(2*count);
      const reachPx=Math.ceil(reach/mm);
      return bands.map(([low,high])=>{
        const top=half-Math.round(low/mm),bottom=half-Math.round(high/mm);
        let cover=0,power=0;
        for (let i=bottom*width;i<top*width;i++) if (mean[i]===mean[i]) { cover++; power+=(shots[0][0][i]-mean[i])**2; }
        const scores=Array.from({length:2*reachPx+1},(_,j)=>{
          const down=j-reachPx;
          let cross=0,first=0,second=0;
          for (const [before,after] of shots) for (let row=bottom;row<top;row++) {
            const to=row-down;
            if (to<0 || to>=half) continue;
            for (let column=0;column<width;column+=2) {
              const i=row*width+column,k=to*width+column,a=before[i]-mean[i],b=after[k]-mean[k];
              if (a!==a || b!==b) continue;
              cross+=a*b; first+=a*a; second+=b*b;
            }
          }
          return cross/Math.sqrt(first*second);
        });
        const found=peak(scores);
        return {low,high,cover:cover/((top-bottom)*width),power:Math.sqrt(power/cover),speed:found && (found.at-reachPx)*mm/lag,score:found?.score};
      });
    },
    sharpen(pixels) {
      page.stage.resolution(1);
      page.stage.resolution(pixels/page.stage.pixels[0]);
      return page.stage.pixels[0];
    },
    plates({clock,inspect,share,...patch}) {
      show(clock,{delta:500,inspect});
      const width=gl.drawingBufferWidth,rows=Math.round(share*gl.drawingBufferHeight),square=(config.widthMm/width)**2;
      const light=without(water(),()=>{ show(clock,{inspect}); return lights(gl,0,rows); });
      const sizes=plateSizes(light,width,patch);
      return {foam:light.reduce((sum,value)=>sum+Number(value>patch.water),0)/light.length,largest:sizes.reduce((most,size)=>Math.max(most,size),0)*square,all:sizes.reduce((sum,size)=>sum+size,0)*square};
    },
    close:page.close,
  };
}
