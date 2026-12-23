import * as THREE from 'three';
import { evenSteps, squallVolume } from '../../../hologram/worlds/squall-volume.js';
import { squallField } from '../../../hologram/worlds/squall-field.js';
import { passage, wakePlacement, outbound } from '../../../hologram/worlds/port-current.js';
import { convoy, foam } from '../../../hologram/worlds/cutters.js';
import { shuttleLight } from '../../../hologram/worlds/port-channel.js';
import { skyPlate } from '../../../hologram/worlds/firmament.js';
import { optics } from '../../../hologram/optics.js';
import { displayHighlights } from '../../../hologram/highlights.js';

const patches = [
  [0, 0, 0, 0],
  [0.08, 0.04, 0.02, 0.5],
  [0.18, 0.18, 0.18, 1],
  [1, 1, 1, 1],
  [2, 2, 2, 1],
  [4, 4, 4, 1],
  [8, 4, 2, 0.83],
  [16, 16, 16, 1],
  [256, 256, 256, 1],
  [256, 128, 64, 0.83],
  [256, 256, 256, 0.89599609375],
  [256, 256, 256, 0.87646484375],
  [256, 256, 256, 0.8798828125],
  [256, 256, 256, 0.91162109375],
];
const height = 96;
const width = height * patches.length;
const canvas = document.querySelector('canvas');
const brilliance = document.querySelector('input[type=range]');
const hdrStatus = document.querySelector('span');
const renderer = new THREE.WebGLRenderer({ canvas, alpha: true, antialias: true, powerPreference: 'high-performance' });
renderer.setSize(width, height, false);
renderer.autoClear = false;
const lens = optics(renderer);
if (!lens) throw new Error('Half-float optics unavailable');
const scene = new THREE.Scene();
const camera = new THREE.OrthographicCamera(0, patches.length, 1, 0, 0, 2);
camera.position.z = 1;
const geometry = new THREE.PlaneGeometry();
patches.forEach(([r, g, b, opacity], index) => {
  const material = new THREE.MeshBasicMaterial({
    color: new THREE.Color(r, g, b), opacity, transparent: true, blending: THREE.NoBlending,
  });
  const tile = new THREE.Mesh(geometry, material);
  tile.position.set(index + 0.5, 0.5, 0);
  scene.add(tile);
});

window.crease = gap => {
  const gl=renderer.getContext();
  const sourceWidth=113, rows=147, split=73, column=128;
  const outputWidth=256, outputHeight=256;
  renderer.setSize(outputWidth,outputHeight,false);
  const lower={camera,x:0,y:0,width:sourceWidth,height:split};
  const upper={camera,x:0,y:split+gap,width:sourceWidth,height:rows-split-gap};
  lens.begin(sourceWidth,rows,1,outputWidth,outputHeight);
  renderer.clear();
  for (const pass of [upper,lower]) {
    lens.region(pass);
    renderer.setClearColor(pass===upper?0x990000:0x000099,1);
    renderer.clear();
  }
  lens.present([upper,lower],1,0,.72);
  const pixels=new Uint8Array(outputHeight*4);
  gl.readPixels(column,0,1,outputHeight,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
  let mixed=0,empty=0,expected=0,missing=0;
  for (let i=0;i<outputHeight;i++) {
    const row=(i+.5)*rows/outputHeight;
    const [r,g,b,a]=pixels.slice(i*4,i*4+4);
    if (row>=split && row<split+gap) expected++;
    if (!a) empty++;
    if (row<split || row>=split+gap) {
      if ((row<split?b:r)<130 || a!==255) missing++;
      if ((row<split?r:b)>1 || g>1) mixed++;
    }
  }
  return {mixed,empty,expected,missing};
};

window.exhibitLight = gap => {
  const gl=renderer.getContext();
  renderer.setSize(256,256,false);
  function render(dissolve,old,split,defocus=0,retainField=false) {
    const w=split*2,rows=split*2+gap;
    const lower={camera,x:0,y:0,width:w,height:split};
    const upper={camera,x:0,y:split+gap,width:w,height:split};
    lens.begin(w,rows,1,256,256,dissolve,defocus,retainField);
    renderer.setClearColor(0,0);
    renderer.clear();
    for(const pass of [upper,lower]){
      lens.region(pass);
      renderer.setClearColor(old ? (pass===upper?0x990000:0x000099) : 0x009900,1);
      renderer.clear();
    }
    lens.present([upper,lower],1,0,.72);
    const pixels=new Uint8Array(1024);
    gl.readPixels(128,0,1,256,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    const sample=y=>Array.from(pixels.slice(4*y,4*y+4));
    let bleed=0;
    for(let y=0;y<256;y++){
      const [r,,b,a]=sample(y);
      const row=(y+.5)*rows/256;
      if(row<split ? r>1 : row>=split+gap ? b>1 : a>0) bleed++;
    }
    return {floor:sample(64),sky:sample(192),bleed};
  }
  const values=[render(-1,true,75),render(1,false,68),render(.5,false,68),render(0,false,68)];
  render(-1,true,68);
  values.push(render(0,false,68),render(.9,false,68));
  render(-1,true,75);
  const exit=render(.55,false,68,1);
  const cut=render(1,true,75,0,true);
  const again=render(.68,true,75,1);
  const second=render(1,false,68,0,true);
  return {values,exit,cut,again,second};
};

window.pavement = async ({source,depth,lanes}) => {
  const count=1024;
  const grain=await new THREE.TextureLoader().loadAsync(source);
  grain.wrapS=grain.wrapT=THREE.RepeatWrapping;
  const material=new THREE.ShaderMaterial({
    uniforms:{grain:{value:grain},lanes:{value:lanes.map(a=>new THREE.Vector3(...a))}},
    vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
    fragmentShader:`
      uniform vec3 lanes[4];
      ${depth}
      float wheelPair(vec2 center,vec2 travel,float age,float t) {
        vec2 p=center-travel*age;
        vec2 edge=normalize(vec2(-travel.y,travel.x))*track;
        return displaced(depthAt(p-edge,t-age))+displaced(depthAt(p+edge,t-age));
      }
      void main(){
        int i=int(gl_FragCoord.y);
        vec3 route=lanes[i/2];
        float s=gl_FragCoord.x/1024.;
        float t=1.+27.*fract(s*31.);
        float along=(s-.5)*(route.x==0. ? 66. : 103.);
        vec2 origin=route.x==0. ? vec2(route.z,along+6.) : vec2(along,route.z);
        vec2 center=origin+route.xy*(i%2==0 ? frontAxle : rearAxle);
        vec2 travel=route.xy*vec2(5.,3.5);
        gl_FragColor=vec4(.5*vec3(wheelPair(center,travel,0.,t),wheelPair(center,travel,.13,t),wheelPair(center,travel,.26,t)),1.);
      }
    `,
    blending:THREE.NoBlending,
  });
  const scene=new THREE.Scene();
  const plane=new THREE.PlaneGeometry(2,2);
  const quad=new THREE.Mesh(plane,material);
  quad.frustumCulled=false;
  scene.add(quad);
  renderer.setSize(count,8,false);
  renderer.setRenderTarget(null);
  renderer.render(scene,camera);
  const gl=renderer.getContext();
  const data=new Uint8Array(count*8*4);
  gl.readPixels(0,0,count,8,gl.RGBA,gl.UNSIGNED_BYTE,data);
  grain.dispose();
  material.dispose();
  plane.dispose();
  return Array.from(data);
};

window.weatherPixels = (targets=[.439,.098,.290]) => {
  const gl=renderer.getContext();
  const screen=new THREE.Scene();
  const quad=new THREE.Mesh(new THREE.PlaneGeometry(2,2),null);
  quad.frustumCulled=false;
  screen.add(quad);
  function read(material,width) {
    quad.material=material;
    material.blending=THREE.NoBlending;
    renderer.setSize(width,4,false);
    renderer.setClearColor(0,0);
    renderer.clear();
    renderer.render(screen,camera);
    const pixels=new Uint8Array(width*4);
    gl.readPixels(0,2,width,1,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    material.dispose();
    return pixels;
  }
  const track=read(new THREE.ShaderMaterial({
    vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
    fragmentShader:`
      float clock;
      ${passage}
      ${wakePlacement}
      void main(){
        float turn=.153+.06*sin(gl_FragCoord.x);
        vec2 axis=vec2(cos(turn),-sin(turn));
        mat2 frame=mat2(axis.x,-axis.y,axis.y,axis.x);
        vec2 anchor=vec2(11.5,36.7);
        vec4 localShip=vec4(${outbound});
        clock=(gl_FragCoord.x-.5)*.243;
        vec3 expected=current(localShip);
        vec2 center=anchor+(localShip.xy+expected.xz)*frame;
        WakePose vessel=wakePose(outboundShip,frame,anchor,current(outboundShip),vec2(0.),0.);
        vec2 heading=vec2(cos(localShip.z),sin(localShip.z));
        vec2 bow=center+vec2(dot(axis,heading),axis.y*heading.x-axis.x*heading.y)*15.*localShip.w;
        vec2 normal=vec2(1.,0.)*vessel.turn;
        vec2 predicted=vessel.center+vessel.motion.xz+normal*15.*vessel.scale;
        float error=length(predicted-bow)+abs(expected.y-vessel.motion.y);
        gl_FragColor=vec4(min(1.,error*16.),1.,0.,1.);
      }
    `,
  }),192);
  const wake=Array.from(track).every((v,i)=>v===[0,255,0,255][i%4]);
  const {wakes}=convoy(THREE,{
    phase:{time:{value:321},folded:true},root:new THREE.Group(),prepareView(){},
  });
  const wave=new THREE.DataTexture(new Uint8Array([128,128,164,255]),1,1);
  wave.needsUpdate=true;
  function wakeLine(fleet,slot,x,y){
    const crossing=read(new THREE.ShaderMaterial({
      uniforms:{northsea:{value:wave},cutters:{value:fleet},spot:{value:new THREE.Vector2(x,y)},lane:{value:slot}},
      vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
      fragmentShader:`
        uniform sampler2D northsea;
        uniform vec2 spot;
        uniform int lane;
        const float seconds=321.,daylight=1.;
        ${foam}
        void main(){
          vec2 point=spot+vec2((gl_FragCoord.x-8.)*.016,0.);
          vec3 water=backwash(vec3(0.),point);
          vec4 along=cutters[2*lane],across=cutters[2*lane+1];
          vec2 route=vec2(dot(point,along.xy)+along.z,dot(point,across.xy)+across.z);
          vec3 expected=trail(vec3(0.),route,vec2(.02,0.),vec2(0.,.02),along.w,max(0.,5.75-route.x));
          gl_FragColor=vec4(water.b,expected.b,0.,1.);
        }
      `,
    }),16);
    return Array.from({length:16},(_,i)=>[crossing[4*i],crossing[4*i+1]]);
  }
  const original=[ [.284,64,.98,1],[1.97,58,.78,1.22],[3.29,70,.96,1.04],[4.81,76,1.16,.81] ].flatMap(([phase,radius,size,rate])=>{
    const angle=phase+321*.019*rate,c=Math.cos(angle)/size,s=Math.sin(angle)/size;
    return [new THREE.Vector4(c,s,0,.5*size/radius),new THREE.Vector4(-s,c,radius/size,0)];
  });
  const wash=wakeLine(original,3,-21.315,70.431);
  const pilotWash=wakeLine(wakes,2,6.372,53.695);
  const sailWash=wakeLine(wakes,3,-21.7626,71.7575);
  const clearWater=wakeLine(wakes,3,-21.315,70.431);
  const both=Array.from({length:16},(_,i)=>{
    const x=6.372+(i-7.5)*.016,y=53.695;
    return wakes.filter((along,slot)=>{
      if(slot%2) return false;
      const across=wakes[slot+1];
      const gap=5.75-(x*along.x+y*along.y+along.z);
      return gap>0&&gap<22&&Math.abs(x*across.x+y*across.y+across.z)<11;
    }).length;
  });
  wave.dispose();
  const lanes=read(new THREE.ShaderMaterial({
    vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
    fragmentShader:`
      void main(){
        vec2 transfer=vec2(0.,9.74728);
        vec2 site=vec2(11.96988,-30.07570+(gl_FragCoord.x-.5)*.3675/31.);
        float shade=1.;
        vec3 amber=vec3(1.),glow=vec3(0.);
        ${shuttleLight}
        gl_FragColor=vec4(shade,glow.r,0.,1.);
      }
    `,
  }),32);
  const shadows=Array.from(lanes).filter((_,i)=>i%4===0);
  const image=new Uint8Array(64*4);
  for (let i=0;i<64;i++) image.set(i<12?[255,0,0,255]:i>51?[0,0,255,255]:[0,255,0,255],i*4);
  const plate=new THREE.DataTexture(image,64,1);
  plate.generateMipmaps=true;
  plate.minFilter=THREE.LinearMipmapLinearFilter;
  plate.needsUpdate=true;
  const pair=read(new THREE.ShaderMaterial({
    uniforms:{sky:{value:plate}},
    vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
    fragmentShader:`
      uniform sampler2D sky;
      ${skyPlate}
      void main(){
        float a=(gl_FragCoord.x-63.)*.012;
        vec3 uv=photoBearings(vec2(sin(a),cos(a)),.47,.72);
        gl_FragColor=vec4(photoSample(sky,uv,.5),1.);
      }`,
  }),126);
  plate.dispose();
  const stripes=new Uint8Array(2048);
  for (let x=1;x<stripes.length;x+=2) stripes[x]=255;
  const checker=new THREE.DataTexture(stripes,stripes.length,1,THREE.RedFormat);
  checker.generateMipmaps=true;
  checker.minFilter=THREE.LinearMipmapLinearFilter;
  checker.needsUpdate=true;
  const forward=read(new THREE.ShaderMaterial({
    uniforms:{sky:{value:checker}},
    vertexShader:'void main(){gl_Position=vec4(position.xy,0.,1.);}',
    fragmentShader:`
      uniform sampler2D sky;
      ${skyPlate}
      void main(){
        vec2 ray=vec2((gl_FragCoord.x-1.)*.0334,-.96492337);
        vec3 uv=photoBearings(ray,.47,.72);
        gl_FragColor=vec4(photoSample(sky,uv,.5),1.);
      }`,
  }),2);
  checker.dispose();
  const {field,shadow,profile,update}=squallField();
  update(8);
  const {geometry:g,material}=squallVolume({
    eye:{value:new THREE.Vector3(62.9466,341.71,189.8168)},span:{value:20.8},
    drift:{value:new THREE.Vector2(Math.cos(-2.56),Math.sin(-2.56))},
    field:{value:field},shadeMap:{value:shadow},profile:{value:profile},
    closeup:{value:0},seconds:{value:8},reveal:{value:1},
  });
  const baseFs=material.fragmentShader;
  const stepBlock=/#ifdef AAC_METAL[\s\S]*?#endif/;
  if (!stepBlock.test(baseFs) || !baseFs.includes(evenSteps)) {
    throw new Error('squallVolume shader missing expected step count or step offsets');
  }
  g.computeBoundingBox();
  const topY=g.boundingBox.max.y;
  const pos=g.attributes.position;
  let bx0=Infinity,bx1=-Infinity,bz0=Infinity,bz1=-Infinity;
  for (let i=0;i<pos.count;i++) {
    if (pos.getY(i)<.01) {
      const x=pos.getX(i),z=pos.getZ(i);
      if (x<bx0) bx0=x;
      if (x>bx1) bx1=x;
      if (z<bz0) bz0=z;
      if (z>bz1) bz1=z;
    }
  }
  const eyePos=material.uniforms.eye.value;
  const projFoot=(eyePos.y-topY)/eyePos.y;
  const projWaist=(eyePos.y-topY)/(eyePos.y-topY*.35);
  const cx=eyePos.x+((bx0+bx1)*.5-eyePos.x)*projFoot;
  const footZ=eyePos.z+((bz0+bz1)*.5-eyePos.z)*projFoot;
  const waistZ=eyePos.z+((bz0+bz1)*.5-eyePos.z)*projWaist;
  const rBot=Math.max(bx1-bx0,bz1-bz0)*.5;
  const spanX=rBot*2,minX=cx-spanX*.5,minZ=waistZ,spanZ=footZ+rBot*.15-waistZ,gridN=32;
  const refGrid=(steps,shift)=>{
    const refMat=new THREE.ShaderMaterial({
      uniforms:{...material.uniforms,spanBox:{value:new THREE.Vector4(minX,minZ,spanX,spanZ)},topY:{value:topY}},
      vertexShader:`
        varying vec3 entry;
        uniform vec4 spanBox;
        uniform float topY;
        void main() {
          vec2 uv=position.xy*.5+.5;
          entry=vec3(spanBox.x+uv.x*spanBox.z,topY,spanBox.y+uv.y*spanBox.w);
          gl_Position=vec4(position.xy,0.,1.);
        }`,
      fragmentShader:baseFs.replace(stepBlock,`const int steps = ${steps};`).replace(evenSteps,`float shift = ${shift};`),
      blending:THREE.NoBlending,
      transparent:true,
      depthWrite:false,
    });
    quad.material=refMat;
    renderer.setSize(gridN,gridN,false);
    renderer.setClearColor(0,0);
    renderer.clear();
    renderer.render(screen,camera);
    const pixels=new Uint8Array(gridN*gridN*4);
    gl.readPixels(0,0,gridN,gridN,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    refMat.dispose();
    return Array.from({length:gridN*gridN},(_,i)=>pixels[i*4+3]/255);
  };
  const settled=refGrid(96,'0.');
  const [,metalSteps,webSteps]=baseFs.match(stepBlock)[0].match(/steps = (\d+)[\s\S]*steps = (\d+)/).map(Number);
  const density=[metalSteps,webSteps].map(steps=>{
    const cell=['-.375','-.125','.125','.375'].map(shift=>refGrid(steps,shift));
    return {steps,opacities:targets.map(target=>{
      const errors=settled.flatMap((value,i)=>Math.abs(value-target)>.1 ? [] : cell.reduce((sum,grid)=>sum+grid[i],0)/4-value);
      const sizes=errors.map(Math.abs).sort((a,b)=>a-b);
      return {target,rays:errors.length,bias:errors.reduce((sum,x)=>sum+x,0)/errors.length,
        mean:sizes.reduce((sum,x)=>sum+x,0)/sizes.length,p95:sizes[Math.floor(.95*sizes.length)]};
    })};
  });
  for (const resource of [field,shadow,profile,g,quad.geometry]) resource.dispose();
  const rgb=index=>Array.from(pair.slice(index*4,index*4+3));
  return {wake,wash,pilotWash,sailWash,clearWater,both,shadows,left:rgb(0),right:rgb(125),join:[rgb(62),rgb(63)],forward:[forward[0],forward[4]],density};
};

const query = window.matchMedia.bind(window);
const range = Object.assign(new EventTarget(), { matches: true });
window.matchMedia = type => type === '(dynamic-range: high)' ? range : query(type);
if (window.GPUCanvasContext) {
  const configure = GPUCanvasContext.prototype.configure;
  GPUCanvasContext.prototype.configure = function (options) {
    return configure.call(this, { ...options, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
  };
}

function linear(code) {
  return code <= 0.04045 ? code / 12.92 : ((code + 0.055) / 1.055) ** 2.4;
}

window.measure = async () => {
  brilliance.value = '100';
  const { promise, resolve } = Promise.withResolvers();
  const display = displayHighlights({
    canvas, brilliance, hdrStatus, hdr: document.querySelector('input'), hdrOptions: document.querySelector('section'),
  }, resolve);
  try {
    display.resume(true);
    await promise;
    if (!display.active) throw new Error(hdrStatus.textContent);
    const context = document.querySelector('.hx-output').getContext('webgpu');
    const { device, format, toneMapping, alphaMode, colorSpace } = context.getConfiguration();
    const { vendor, architecture, isFallbackAdapter } = device.adapterInfo;
    const bytesPerRow = width * 8;
    const buffer = device.createBuffer({ size: bytesPerRow, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    async function frame(available, ticks, glow = 0, reduced = false) {
      for (let i = 0; i < ticks; i++) display.adapt(available, 100);
      const rows=reduced ? 57 : height;
      lens.begin(reduced ? width / 2 : width, rows, 1, width, height);
      renderer.clear();
      renderer.render(scene, camera);
      lens.present([{ camera, y: 0, height:rows }], 1, glow, 1, display.limit);
      display.present();
      const commands = device.createCommandEncoder();
      commands.copyTextureToBuffer({ texture: context.getCurrentTexture(), origin: [0, height / 2] },
        { buffer, bytesPerRow }, [width, 1]);
      device.queue.submit([commands.finish()]);
      if (!display.visible) lens.standardRange();
      await buffer.mapAsync(GPUMapMode.READ);
      const pixels = new Float16Array(buffer.getMappedRange());
      const samples = patches.map((_, index) => {
        const start = (index * height + height / 2) * 4;
        const [r, g, b, a] = pixels.slice(start, start + 4);
        return [...[r, g, b].map(code => a ? linear(code / a) : code), a];
      });
      buffer.unmap();
      return { limit: display.limit, samples };
    }
    const half = await frame(2.2, 3);
    const full = await frame(2.2, 3);
    const bloom = await frame(2.2, 1, 0.64);
    const enlarged = await frame(2.2, 1, 0, true);
    const reduced = await frame(1.4, 1);
    brilliance.value = '0';
    brilliance.dispatchEvent(new Event('input'));
    const white = await frame(2.2, 1);
    brilliance.value = '100';
    brilliance.dispatchEvent(new Event('input'));
    const limits = [];
    const caps = [3.495, 1600 / 203];
    const whites = [scene.children[8], scene.children[9]];
    const initial = whites.map(tile => tile.material.color.clone());
    for (const tile of whites) tile.material.color.setRGB(4096, 4096, 4096);
    for (const cap of caps) limits.push(await frame(cap, 6));
    whites.forEach((tile, i) => tile.material.color.copy(initial[i]));
    const drop = await frame(1, 1);
    buffer.destroy();
    return { vendor, architecture, isFallbackAdapter, format, mode: toneMapping.mode, alphaMode, colorSpace,
      visible: display.visible, half, full, bloom, reduced, white, enlarged, limits, drop };
  } finally {
    display.dispose();
    lens.dispose();
    geometry.dispose();
    scene.children.forEach(tile => tile.material.dispose());
    renderer.dispose();
  }
};

window.webglRange = () => {
  const gl=renderer.getContext();
  const row=new Uint8Array(width*4);
  function sample(){
    gl.readPixels(0,height/2,width,1,gl.RGBA,gl.UNSIGNED_BYTE,row);
    if(gl.getError()||gl.isContextLost())throw Error('Canvas transfer failed');
    return patches.map((_,i)=>Array.from(row.slice((i*height+height/2)*4,(i*height+height/2+1)*4)));
  }
  function render(limit){
    lens.begin(width,height,1,width,height);
    renderer.clear();
    renderer.render(scene,camera);
    lens.present([{camera,y:0,height}],1,0,1,limit);
    return sample();
  }
  for(const tile of scene.children.slice(8))tile.material.color.setRGB(4096,4096,4096);
  const sdr=render(0);
  const rows=[1,1.4,1.6,2.2,2.522,3.495,1600/203,1,3.495,1].map(limit=>{
    const data=render(limit);
    lens.standardRange();
    return {limit,data,fallback:sample()};
  });
  return {sdr,rows};
};
