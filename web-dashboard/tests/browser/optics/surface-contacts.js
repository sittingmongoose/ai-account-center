import * as THREE from 'three';
import { foldedWorld } from '../../fixtures/hologram-fold.mjs';
import { exhibit, reel } from './samples.js';
import { defaults } from '../../../hologram/projection.js';
import { openPage } from './locations.js';

export function footings(){
  const cleanup=[];
  const {scene,frame}=foldedWorld({after:f=>cleanup.push(f)},exhibit('heat'));
  const beacon=scene.getObjectByName('Lighthouse');
  const land=scene.getObjectByName('Weathered headland');
  const renderer=new THREE.WebGLRenderer({powerPreference:'high-performance'});
  const camera=new THREE.OrthographicCamera(-1,1,1,-1,-1,1);
  const source=beacon.geometry.attributes.position;
  const seat=new THREE.Vector3(-18,400,382),up=new THREE.Vector3(0,1,0);
  const width=256,height=Math.ceil(source.count/width);
  const geometry=beacon.geometry.clone().setIndex(null);
  geometry.setDrawRange(0,source.count);
  const target=new THREE.WebGLRenderTarget(width,height,{type:THREE.FloatType,depthBuffer:false});
  const material=new THREE.ShaderMaterial({
    uniforms:beacon.material.uniforms,
    vertexShader:beacon.material.vertexShader.replace(/void main\(\)(?![\s\S]*void main\(\))/, 'void projectBeacon()')+`
      varying vec4 landing;
      void main(){
        projectBeacon();
        landing=gl_Position;
        landing.z=-landing.z;
        vec2 pixel=vec2(gl_VertexID%${width},gl_VertexID/${width})+.5;
        gl_Position=vec4(pixel*2./vec2(${width}.,${height}.)-1.,0.,1.);
        gl_PointSize=1.;
      }
    `,
    fragmentShader:'varying vec4 landing; void main(){gl_FragColor=landing;}',
  });
  const points=new THREE.Points(geometry,material);
  points.matrixWorldAutoUpdate=points.frustumCulled=false;
  const pixels=new Float32Array(width*height*4);
  const plane=new THREE.Matrix4(),actual=new THREE.Vector3(),expected=new THREE.Vector3();
  const {position}=land.geometry.attributes,index=land.geometry.index;
  const shelf=[];
  for(let i=0;i<index.count;i+=3){
    const ids=[0,1,2].map(k=>index.getX(i+k));
    if(ids.every(j=>position.getY(j)===7))
      shelf.push(new THREE.Triangle(...ids.map(j=>new THREE.Vector3().fromBufferAttribute(position,j))));
  }
  let feet=0,missed=0,buried=0,drift=0,upper=0,tip=0;
  try{
    renderer.setClearColor(0,0);
    renderer.setRenderTarget(target);
    for(const angle of [105,135,150]) for(let yaw=0;yaw<360;yaw+=15){
      frame(seat,yaw,angle,0,seat,9);
      points.matrixWorld.copy(beacon.matrixWorld);
      renderer.render(points,camera);
      renderer.readRenderTargetPixels(target,0,0,width,height,pixels);
      plane.copy(beacon.parent.matrixWorld).invert();
      const rise=material.uniforms.extensionHeight.value;
      const rotor=material.uniforms.rotor.value,finish=geometry.attributes.finish;
      for(let i=0;i<source.count;i++) {
        if(pixels[i*4+3]!==1) throw Error('Missing lighthouse vertex '+i);
        actual.fromArray(pixels,i*4).applyMatrix4(plane);
        expected.fromBufferAttribute(source,i);
        if(expected.y===0){
          feet++;
          expected.multiply(beacon.scale).add(beacon.position);
          drift=Math.max(drift,actual.distanceTo(expected));
          land.worldToLocal(actual.applyMatrix4(beacon.parent.matrixWorld));
          if(!shelf.some(face=>face.containsPoint(actual)))missed++;
        } else if(actual.y<beacon.position.y-.0001) buried++;
        if(source.getY(i)>=4.76){
          upper++;
          expected.y+=rise;
          if(finish.getX(i)===5 && finish.getY(i)===1) expected.applyAxisAngle(up,-rotor);
          tip=Math.max(tip,actual.distanceTo(expected.applyMatrix4(beacon.matrix)));
        }
      }
    }
    return {feet,missed,buried,drift,upper,tip};
  } finally {
    geometry.dispose();
    material.dispose();
    target.dispose();
    renderer.dispose();
    for(const f of cleanup)f();
  }
}

export function pavement(){
  const cleanup=[];
  const {scene,frame,passes,size}=foldedWorld({after:f=>cleanup.push(f)},exhibit('skyline'));
  const shadows=scene.getObjectByName('Boulevard shadows');
  const renderer=new THREE.WebGLRenderer({powerPreference:'high-performance'});
  const width=size.bufferWidth,height=size.bufferHeight/2;
  const target=new THREE.WebGLRenderTarget(width,height);
  const pixels=new Uint8Array(width*height*4);
  const receiver=new THREE.Mesh(new THREE.PlaneGeometry(400,400).rotateX(-Math.PI/2),
    new THREE.MeshBasicMaterial({side:THREE.DoubleSide}));
  receiver.matrixWorldAutoUpdate=false;
  const sample=new THREE.Scene(),mask=shadows.clone();
  mask.matrixWorldAutoUpdate=false;
  sample.add(receiver,mask);
  function coverage(camera,y){
    receiver.matrixWorld.copy(mask.matrixWorld).multiply(new THREE.Matrix4().makeTranslation(0,y,0));
    renderer.render(sample,camera);
    renderer.readRenderTargetPixels(target,0,0,width,height,pixels);
    let count=0;
    for(let i=0;i<pixels.length;i+=4) if(pixels[i]<250) count++;
    return count;
  }
  let reference=0,visible=0,leaks=0,loss=0;
  const seat=new THREE.Vector3(0,260,350);
  try{
    renderer.setClearColor(0xffffff);
    renderer.setRenderTarget(target);
    for(const [i,p] of [[-90,180,240],[-90,420,240],[-90,420,490],[-90,180,490]].entries()){
      frame(new THREE.Vector3(...p),10,125,0,seat,i*4.5,i!==0);
      mask.matrixWorld.copy(shadows.matrixWorld);
      for(const {camera} of passes()){
        const below=coverage(camera,-.05),on=coverage(camera,0);
        reference+=below;
        visible+=on;
        loss+=Math.max(0,below-on);
        leaks+=coverage(camera,.02);
      }
    }
    return {reference,visible,loss,leaks};
  } finally {
    receiver.geometry.dispose();
    receiver.material.dispose();
    target.dispose();
    renderer.dispose();
    for(const f of cleanup)f();
  }
}

export async function sweep(name){
  const page=openPage(name,'display:block;width:1252px;height:1780px');
  const {stage,gl}=page;
  const {clock,turn}=reel.scenes.find(s=>s.kind===name);
  const seat={x:0,y:260,z:350};
  const view={...defaults,seat,auto:true,tabletop:true,mode:'duo',angle:125,bendRadius:3.1*360/55/Math.PI};
  const eyes=[[-90,180,240],[-90,300,240],[-90,420,240],[-90,420,365],[-90,420,490],[-90,300,490],[-90,180,490],[-90,180,365],[-90,180,240]];
  function draw([x,y,z],time){
    if(!stage.frame(view,{x,y,z},1,time,true,0,{angle:turn}))throw Error('frame');
  }
  try {
    await page.ready(()=>draw(eyes[0],clock));
    stage.resolution(1);
    const data=new Uint8Array(gl.drawingBufferWidth*gl.drawingBufferHeight*4);
    const p=new Uint32Array(data.buffer);
    const results=[];
    const read=()=>gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
    function changes(ref){
      let count=0;
      for(let i=0;i<p.length;i++) if(p[i]!==ref[i])count++;
      return count;
    }
    for(const enhanced of [false,true]){
      if(enhanced)Object.assign(view,{gentle:true,contactShading:true,paneShadows:true,midGlass:true,stripMm:6});
      draw(eyes[0],clock);read();
      const original=p.slice(),last=p.slice();
      draw(eyes[0],clock);read();
      const frozen=changes(original);
      let minimumChanged=p.length;
      for(const eye of eyes.slice(1)){
        draw(eye,clock);read();
        const changed=changes(last);
        minimumChanged=Math.min(minimumChanged,changed);
        last.set(p);
      }
      const returned=changes(original);
      draw(eyes[0],clock+.125);read();
      const moved=changes(original);
      if(gl.getError()||page.failed||gl.isContextLost())throw Error('GPU failure');
      results.push({enhanced,px:p.length,frozen,minimumChanged,returned,moved});
    }
    return results;
  } finally {page.close();}
}
