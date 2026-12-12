import * as THREE from 'three';
import { squallVolume } from '../../../hologram/worlds/squall-volume.js';
import { squallField } from '../../../hologram/worlds/squall-field.js';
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

window.weatherPixels = () => {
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
  material.vertexShader=`
    varying vec3 entry;
    uniform vec3 path;
    void main() {
      entry=path;
      gl_Position=vec4(position.xy,0.,1.);
    }`;
  const density=[[22.3669,82,10.3343],[17.38,82,21.56],[48.4,82,11.2]].map(path=>{
    material.uniforms.path={value:new THREE.Vector3(...path)};
    return [false,true].map(metal=>{
      material.defines=metal?{AAC_METAL:1}:{};
      material.needsUpdate=true;
      const alpha=Array.from(read(material,32).filter((x,i)=>i%4===3),x=>x/255);
      return [Math.min(...alpha),alpha.reduce((sum,x)=>sum+x,0)/alpha.length,Math.max(...alpha)];
    });
  });
  for (const resource of [field,shadow,profile,g,quad.geometry]) resource.dispose();
  const rgb=index=>Array.from(pair.slice(index*4,index*4+3));
  return {left:rgb(0),right:rgb(125),join:[rgb(62),rgb(63)],forward:[forward[0],forward[4]],density};
};

const query = window.matchMedia.bind(window);
const range = Object.assign(new EventTarget(), { matches: true });
window.matchMedia = type => type === '(dynamic-range: high)' ? range : query(type);
const configure = GPUCanvasContext.prototype.configure;
GPUCanvasContext.prototype.configure = function (options) {
  return configure.call(this, { ...options, usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
};

function linear(code) {
  return code <= 0.04045 ? code / 12.92 : ((code + 0.055) / 1.055) ** 2.4;
}

window.measure = async () => {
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
    async function frame(available, ticks, glow = 0, cinema = false) {
      for (let i = 0; i < ticks; i++) display.adapt(available, 100);
      const rows=cinema ? 57 : height;
      lens.begin(cinema ? width / 2 : width, rows, 1, width, height);
      renderer.clear();
      renderer.render(scene, camera);
      lens.present([{ camera, y: 0, height:rows }], 1, glow, 1, display.limit, cinema);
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
    const cinematic = await frame(2.2, 1, 0, true);
    const reduced = await frame(1.4, 1);
    brilliance.value = '0';
    brilliance.dispatchEvent(new Event('input'));
    const white = await frame(2.2, 1);
    buffer.destroy();
    return { vendor, architecture, isFallbackAdapter, format, mode: toneMapping.mode, alphaMode, colorSpace,
      visible: display.visible, half, full, bloom, reduced, white, cinematic };
  } finally {
    display.dispose();
    lens.dispose();
    geometry.dispose();
    scene.children.forEach(tile => tile.material.dispose());
    renderer.dispose();
  }
};
