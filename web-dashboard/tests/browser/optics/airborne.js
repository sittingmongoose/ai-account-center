import { marginInset, windowOpening } from '../../../hologram/projection.js';
import { devices, openDevice } from './devices.js';

const strengths=[['vec4','tint',4],['vec4','vapor',4],['float','opacity',1]];
const squeeze=/gl_Position\.z\s*=\s*mix\(\s*gl_Position\.z\s*,\s*gl_Position\.w\b/g;
const outputs='#define varying out\n';
const seen=.02;
const glow=18;
const landed=({geometry:{attributes:{site}}},i)=>site?.itemSize===4 && site.getZ(i)>.5;

function opening(config) {
  if (config.window) return windowOpening(config);
  const inset=marginInset*config.widthMm;
  return {halfWidth:config.widthMm/2-inset,halfHeight:config.heightMm/2-inset};
}

function readVertices() {
  const {prototype}=WebGL2RenderingContext,{linkProgram,shaderSource}=prototype,layouts=new WeakMap();
  prototype.shaderSource=function(shader,source) {
    const kept=source.replace(squeeze,statement=>'unsqueezed=gl_Position.z;'+statement);
    if (kept!==source && !source.includes(outputs)) throw Error('Cannot follow the depth of this shader');
    return shaderSource.call(this,shader,kept===source ? source : kept.replace(outputs,outputs+'varying highp float unsqueezed;\n'));
  };
  prototype.linkProgram=function(program) {
    const source=this.getAttachedShaders(program).filter(shader=>this.getShaderParameter(shader,this.SHADER_TYPE)===this.VERTEX_SHADER)
      .map(shader=>this.getShaderSource(shader)).join('');
    const strength=strengths.find(([type,name])=>new RegExp(`(?:varying|out)\\s+${type}\\s+(?:\\w+,)*${name}\\b`).test(source));
    const dots=/\bgl_PointSize\s*=/.test(source),squeezed=source.includes('unsqueezed=');
    const extra=Number(dots)+(strength?.[2] ?? 0);
    this.transformFeedbackVaryings(program,['gl_Position',...dots ? ['gl_PointSize'] : [],...strength ? [strength[1]] : [],...squeezed ? ['unsqueezed'] : []],this.INTERLEAVED_ATTRIBS);
    layouts.set(program,{size:dots ? 4 : 0,alpha:strength ? 3+extra : 0,depth:squeezed ? 4+extra : 2,stride:4+extra+Number(squeezed)});
    return linkProgram.call(this,program);
  };
  function read(gl,vertices,instances) {
    const {depth,size,alpha,stride}=layouts.get(gl.getParameter(gl.CURRENT_PROGRAM)),values=new Float32Array(stride*vertices*instances);
    const buffer=gl.createBuffer(),feedback=gl.createTransformFeedback(),bound=gl.getParameter(gl.ARRAY_BUFFER_BINDING);
    gl.bindBuffer(gl.ARRAY_BUFFER,buffer);
    gl.bufferData(gl.ARRAY_BUFFER,values.byteLength,gl.STREAM_READ);
    gl.bindBuffer(gl.ARRAY_BUFFER,null);
    gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK,feedback);
    gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER,0,buffer);
    gl.enable(gl.RASTERIZER_DISCARD);
    gl.beginTransformFeedback(gl.POINTS);
    gl.drawArraysInstanced(gl.POINTS,0,vertices,instances);
    gl.endTransformFeedback();
    gl.disable(gl.RASTERIZER_DISCARD);
    gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER,0,null);
    gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK,null);
    gl.bindBuffer(gl.ARRAY_BUFFER,buffer);
    gl.getBufferSubData(gl.ARRAY_BUFFER,0,values);
    gl.bindBuffer(gl.ARRAY_BUFFER,bound);
    gl.deleteBuffer(buffer);
    gl.deleteTransformFeedback(feedback);
    return {values,depth,stride,size,alpha};
  }
  return {read,close:()=>{ Object.assign(prototype,{linkProgram,shaderSource}); }};
}

function onGlass({camera,halfWidthMm,nearMm,farMm,glassDistance,unitsPerMm=1},lower,[x,y,z,w]) {
  const lens=camera.projectionMatrix.elements,extent=glassDistance ?? -camera.matrixWorldInverse.elements[14];
  const distance=w*lens[14]/(z+lens[10]*w);
  const vertical=lower ? -farMm+(farMm-nearMm)*(y/w+1)/2 : nearMm+(farMm-nearMm)*(y/w+1)/2;
  return {x:x/w*halfWidthMm,y:vertical,depth:(extent-distance)/unitsPerMm,extent:extent/unitsPerMm};
}

function beforeTheLens(spots) {
  return spots.flatMap((spot,i)=>{
    const next=spots[(i+1)%spots.length],here=spot[2]+spot[3],there=next[2]+next[3];
    const crossing=here>0!==there>0 ? [spot.map((v,k)=>v+(next[k]-v)*here/(here-there))] : [];
    return here>0 ? [spot,...crossing] : crossing;
  });
}

function grown(mask,width,height,reach) {
  const wide=new Uint8Array(mask.length),out=new Uint8Array(mask.length);
  for (let row=0;row<height;row++) for (let column=0,last=-Infinity,next=-Infinity;column<width;column++) {
    const at=row*width+column;
    if (mask[at]) last=column;
    if (next<column) for (next=column;next<width && !mask[row*width+next];) next++;
    wide[at]=Number(column-last<=reach || next-column<=reach);
  }
  for (let column=0;column<width;column++) for (let row=0,last=-Infinity,next=-Infinity;row<height;row++) {
    const at=row*width+column;
    if (wide[at]) last=row;
    if (next<row) for (next=row;next<height && !wide[next*width+column];) next++;
    out[at]=Number(row-last<=reach || next-row<=reach);
  }
  return out;
}

export function airView(kind,device,scale=1) {
  const {behind}=devices[device],vertices=readVertices();
  let scene,root,passes;
  const {page,config,show}=openDevice(kind,device,scale,seen=>{ ({scene,passes}=seen); root=seen.rig?.root; });
  const {gl}=page;
  const inner=opening(config),half={x:config.widthMm/2,y:config.heightMm/2};
  const render=(clock,close,delta=0)=>show(clock,{inspect:close,delta});
  function settle(clock,close) {
    render(clock,close,500);
    render(clock,close);
  }
  function named(names) {
    const found=[];
    root.traverse(node=>{ if (node.material && names.includes(node.name)) found.push(node); });
    if (!names.every(name=>found.some(node=>node.name===name))) throw Error('Missing '+names+' in '+kind);
    return found;
  }
  function shapes(nodes,clock,close,visit) {
    const hooks=nodes.map(node=>node.onAfterRender);
    for (const [i,node] of nodes.entries()) node.onAfterRender=function(renderer,staged,camera,geometry,...rest) {
      hooks[i].call(this,renderer,staged,camera,geometry,...rest);
      const lower=passes.findIndex(pass=>pass.camera===camera),pass=passes[lower];
      if (!pass) return;
      const each=geometry.attributes.position.count;
      const count=node.isInstancedMesh ? node.count : geometry.isInstancedBufferGeometry ? geometry.instanceCount : 1;
      visit({node,pass,lower:lower>0,each,count,index:node.isPoints ? null : geometry.index?.array,range:geometry.drawRange,...vertices.read(gl,each,count)});
    };
    try { render(clock,close); } finally { nodes.forEach((node,i)=>{ node.onAfterRender=hooks[i]; }); }
  }
  function particles(node,clock,close,visit) {
    shapes([node],clock,close,({pass,lower,each,count,values,depth,stride,alpha})=>{
      for (let i=0;i<count;i++) {
        if (landed(node,i)) continue;
        const start=i*each*stride,z=values[start+depth],w=values[start+3];
        let x=0,y=0,strength=alpha ? 0 : 1;
        for (let k=0;k<each;k++) {
          x+=values[start+k*stride]/each;
          y+=values[start+k*stride+1]/each;
          if (alpha) strength=Math.max(strength,values[start+k*stride+alpha]);
        }
        if (w<=0 || strength<seen || Math.abs(x)>w || Math.abs(y)>w || Math.abs(z)>w) continue;
        visit(onGlass(pass,lower,[x,y,z,w]));
      }
    });
  }
  function drawn(nodes,clock,close,accept) {
    const width=gl.drawingBufferWidth,height=gl.drawingBufferHeight,mask=new Uint8Array(width*height);
    const fill=(x0,y0,x1,y1,low,high)=>{
      const left=Math.max(0,Math.floor(x0)-2),right=Math.min(width-1,Math.ceil(x1)+2);
      for (let row=Math.max(low,Math.floor(y0)-2);row<=Math.min(high,Math.ceil(y1)+2);row++) if (left<=right) mask.fill(1,row*width+left,row*width+right+1);
    };
    shapes(nodes,clock,close,({pass,lower,each,count,index,range,node,values,depth:raw,stride,size})=>{
      const total=index ? index.length : each,first=range.start,last=Math.min(total,range.start+range.count),step=node.isPoints ? 1 : 3;
      const fold=Math.floor(height/2),[low,high]=lower ? [0,fold] : passes.length===2 ? [fold-1,height-1] : [0,height-1];
      for (let i=0;i<count;i++) for (let t=first;t+step<=last;t+=step) {
        let x0=Infinity,y0=Infinity,x1=-Infinity,y1=-Infinity,near=-Infinity,rear=Infinity,far=0;
        const spots=Array.from({length:step},(_,k)=>{
          const at=(i*each+(index ? index[t+k] : t+k))*stride;
          return [values[at],values[at+1],values[at+raw],values[at+3],size && node.isPoints ? values[at+size]/2 : 0];
        });
        for (const [x,y,z,w,reach] of beforeTheLens(spots)) {
          const {x:across,y:up,depth,extent}=onGlass(pass,lower,[x,y,z,w]),column=(across/half.x+1)/2*width,row=(up/half.y+1)/2*height;
          far=behind(extent);
          near=Math.max(near,depth);
          rear=Math.min(rear,depth);
          x0=Math.min(x0,column-reach); x1=Math.max(x1,column+reach); y0=Math.min(y0,row-reach); y1=Math.max(y1,row+reach);
        }
        if (accept({node,near,rear,far})) fill(x0,y0,x1,y1,low,high);
      }
    });
    return mask;
  }
  const inFront=(nodes,clock,close)=>drawn(nodes,clock,close,({node,near,far})=>node.userData.crosses || near>=-far);
  function pixels(clock,close) {
    render(clock,close);
    const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
    gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
    return data;
  }
  function without(nodes,draw) {
    const layers=nodes.map(node=>node.layers.mask);
    for (const node of nodes) node.layers.mask=0;
    try { return draw(); } finally { nodes.forEach((node,i)=>{ node.layers.mask=layers[i]; }); }
  }
  return {
    ready:()=>page.ready(()=>render(12,false,500)),
    coverage(name,close,clocks,[columns,rows]) {
      const [node]=named([name]);
      const cells=Array(rows*columns).fill(0),border={left:0,right:0,top:0,bottom:0};
      settle(clocks[0],close);
      for (const clock of clocks) particles(node,clock,close,({x,y,depth,extent})=>{
        if (Math.abs(x)<inner.halfWidth && Math.abs(y)<inner.halfHeight) {
          const column=Math.floor((x/inner.halfWidth+1)/2*columns),row=Math.floor((1-y/inner.halfHeight)/2*rows);
          cells[row*columns+column]++;
        } else if (depth>-behind(extent)) {
          if (Math.abs(x)>=inner.halfWidth) border[x<0 ? 'left' : 'right']++;
          if (Math.abs(y)>=inner.halfHeight) border[y<0 ? 'bottom' : 'top']++;
        }
      });
      return {cells:cells.map(count=>count/clocks.length),border};
    },
    besideTheLand(names,close,clocks) {
      const nodes=named(names),width=gl.drawingBufferWidth,height=gl.drawingBufferHeight,lip=1.2;
      const edge=scene.getObjectByName('Glass shoreline');
      let open=0,shown=0;
      settle(clocks[0],close);
      for (const clock of clocks) {
        render(clock,close);
        const before=drawn(nodes,clock,close,({rear})=>rear>=1),behind=drawn(nodes,clock,close,({rear})=>rear<1);
        const seen=[false,true].map(depthWrite=>{
          edge.traverse(({material})=>{ material.depthWrite=depthWrite; });
          return {whole:pixels(clock,close),bare:without(nodes,()=>pixels(clock,close))};
        });
        for (let row=Math.ceil(height/2);row<height;row++) for (let column=0;column<width;column++) {
          const at=row*width+column,x=((column+.5)/width*2-1)*half.x,y=((row+.5)/height*2-1)*half.y;
          if (Math.abs(x)<=inner.halfWidth+lip || y>inner.halfHeight || !before[at] || behind[at]) continue;
          const [free,kept]=seen.map(({whole,bare})=>[0,1,2].some(i=>Math.abs(whole[4*at+i]-bare[4*at+i])>8));
          open+=Number(free);
          shown+=Number(free && kept);
        }
      }
      return {open,shown};
    },
    border(names,close,clocks) {
      const nodes=named(names),width=gl.drawingBufferWidth,height=gl.drawingBufferHeight;
      let stray=0;
      const lip=1.2,sums={left:0,right:0,top:0,bottom:0},painted={...sums};
      settle(clocks[0],close);
      for (const clock of clocks) {
        render(clock,close);
        const whole=pixels(clock,close),bare=without(nodes,()=>pixels(clock,close)),allowed=grown(inFront(nodes,clock,close),width,height,glow);
        const here={left:0,right:0,top:0,bottom:0};
        for (let row=0,i=0;row<height;row++) for (let column=0;column<width;column++,i+=4) {
          const x=((column+.5)/width*2-1)*half.x,y=((row+.5)/height*2-1)*half.y;
          const side=Math.abs(x)>inner.halfWidth+lip,end=Math.abs(y)>inner.halfHeight+lip;
          if (!side && !end || Math.max(Math.abs(whole[i]-bare[i]),Math.abs(whole[i+1]-bare[i+1]),Math.abs(whole[i+2]-bare[i+2]))<=8) continue;
          if (!allowed[row*width+column]) stray++;
          if (end) here[y<0 ? 'bottom' : 'top']++;
          if (side) here[x<0 ? 'left' : 'right']++;
        }
        for (const edge of Object.keys(sums)) {
          sums[edge]+=here[edge];
          painted[edge]+=Number(here[edge]>0);
        }
      }
      return {pixels:sums,painted,stray,frames:clocks.length};
    },
    close() {
      vertices.close();
      page.close();
    },
  };
}
