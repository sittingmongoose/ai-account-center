import * as THREE from 'three';
import { supportsHdr } from '../optics.js';

export const reflections = 2;

export const mirrorSampler = `
  vec4 mirrorTap(vec2 uv){
    #ifdef AAC_METAL
    uv.y=1.-uv.y;
    #endif
    return textureLod(planar,uv,0.);
  }
  vec4 mirrorImage(vec2 uv,vec2 spread){
    vec2 texel=1./vec2(textureSize(planar,0)),side=step(0.,spread)*2.-1.;
    vec2 rough=side*(max(abs(spread),texel)-.5*texel),core=side*vec2(.5,-.5)*texel;
    return .25*(mirrorTap(uv+rough)+mirrorTap(uv-rough)+mirrorTap(uv+core)+mirrorTap(uv-core));
  }
`;

export function mirrorCamera() {
  const camera = new THREE.PerspectiveCamera(44,1.6,.5,3000);
  camera.layers.set(reflections);
  const aim = new THREE.Vector3();
  const scale = new THREE.Vector3();
  return ({root, mirror}, viewer, texture) => {
    aim.setFromMatrixPosition(root.matrixWorld);
    scale.setFromMatrixScale(root.matrixWorld);
    camera.position.copy(viewer);
    camera.position.y = 2*aim.y-viewer.y;
    aim.y += 8*scale.y;
    camera.lookAt(aim);
    camera.fov = 360/Math.PI*Math.atan(44*scale.x/camera.position.distanceTo(aim));
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld(true);
    mirror.planar.value = texture;
    mirror.projector.value.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse);
    return camera;
  };
}

export function streetMirror(renderer, drawScene = renderer.render.bind(renderer)) {
  const reflect = mirrorCamera();
  let target;
  return {
    render(scene, rig, viewer, quality, mainCamera) {
      const width = quality < .86 ? 384 : 640;
      if (!target) {
        target = new THREE.WebGLRenderTarget(width,width*5/8,{
          type: supportsHdr(renderer) ? THREE.HalfFloatType : THREE.UnsignedByteType,
          generateMipmaps: false,
        });
      }
      if (width !== target.width) target.setSize(width,width*5/8);
      const camera = reflect(rig, viewer, target.texture);
      const output = renderer.getRenderTarget();
      const redraw = renderer.shadowMap.needsUpdate;
      const scissors = renderer.getScissorTest();
      try {
        renderer.shadowMap.needsUpdate = false;
        renderer.setScissorTest(false);
        renderer.setRenderTarget(target);
        renderer.clear();
        drawScene(scene, camera, mainCamera);
      } finally {
        renderer.shadowMap.needsUpdate = redraw;
        renderer.setRenderTarget(output);
        renderer.setScissorTest(scissors);
      }
    },
    dispose() { target?.dispose(); },
  };
}
