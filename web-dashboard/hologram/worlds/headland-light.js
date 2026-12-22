import { artwork } from './artwork.js';
import * as THREE from 'three';

function rasterize({ positions:p, indices, surfaces },data,w) {
  for (let i=0; i<indices.length; i+=3) {
    const a=3*indices[i], b=3*indices[i+1], c=3*indices[i+2];
    if (surfaces[a]===2 || surfaces[a]===5 || surfaces[a]===6) continue;
    const x=(p[a]+32)*8-.5, z=(p[a+2]+23)*8-.5;
    const bx=(p[b]-p[a])*8, bz=(p[b+2]-p[a+2])*8;
    const cx=(p[c]-p[a])*8, cz=(p[c+2]-p[a+2])*8;
    const det=bx*cz-bz*cx;
    if (Math.abs(det)<.00001) continue;
    const x0=Math.ceil(x+Math.min(0,bx,cx)), x1=Math.floor(x+Math.max(0,bx,cx));
    const z0=Math.ceil(z+Math.min(0,bz,cz)), z1=Math.floor(z+Math.max(0,bz,cz));
    for (let row=z0; row<=z1; row++) for (let col=x0; col<=x1; col++) {
      const u=((col-x)*cz-(row-z)*cx)/det, v=((row-z)*bx-(col-x)*bz)/det;
      if (u<0 || v<0 || u+v>1) continue;
      const y=(1-u-v)*p[a+1]+u*p[b+1]+v*p[c+1];
      const k=row*w+col;
      data[k]=Math.max(data[k],Math.round(y*8));
    }
  }
}

const w=384, h=224;

function relief(data) {
  const map=new THREE.DataTexture(data,w,h,THREE.RedFormat);
  map.minFilter=map.magFilter=THREE.LinearFilter;
  map.needsUpdate=true;
  return map;
}

export function shade(meshes) {
  const data=new Uint8Array(w*h);
  for (const mesh of meshes) rasterize(mesh,data,w);
  const c=Math.cos(1.13), s=Math.sin(1.13);
  for (let i=0; i<data.length; i++) {
    const x=(i%w+.5)/8-32, z=(Math.floor(i/w)+.5)/8-23;
    if ((x+5)**2+(z+9)**2<3.65**2) data[i]=216;
    const dx=x+15.875, dz=z+7.782;
    const gable=Math.abs(c*dx-s*dz);
    if (gable<2.57 && Math.abs(s*dx+c*dz)<4.41) data[i]=Math.round(102-6.7*gable);
  }
  return data;
}

export function headlandMaterial(kit,light,{lamps,lookout},shadeMap,noise) {
  const heights=relief(shadeMap);
  const strata=new THREE.Data3DTexture(noise,32,32,32);
  strata.wrapS=strata.wrapT=strata.wrapR=THREE.RepeatWrapping;
  strata.magFilter=THREE.LinearFilter;
  strata.minFilter=THREE.LinearMipmapLinearFilter;
  strata.generateMipmaps=true;
  strata.needsUpdate=true;
  kit.release(()=>{
    heights.dispose();
    strata.dispose();
  });
  return new THREE.ShaderMaterial({
    uniforms:{
      ...light, breeze:kit.phase.time,
      granite:{value:kit.textures?.acquire?.('strata') ?? null},
      graniteRelief:{value:kit.textures?.acquire?.('strata-relief') ?? null},
      heights:{value:heights}, strata:{value:strata},
      lanterns:{value:lamps}, lookout:{value:lookout},
    },
    side:THREE.DoubleSide, ...artwork.coast.headland,
  });
}


export function lanternGlow(light) {
  return new THREE.ShaderMaterial({
    uniforms:{daylight:light.daylight},
    transparent:true,depthWrite:false,blending:THREE.AdditiveBlending,
    vertexShader:`
      uniform float daylight;
      attribute vec3 finish;
      varying vec2 offset;
      void main() {
        if (daylight==1.) { gl_Position=vec4(2.,2.,2.,1.); return; }
        offset=finish.yz;
        vec4 center=modelViewMatrix*vec4(position-vec3(offset,0.),1.);
        float radius=length(modelViewMatrix[0].xyz);
        center.xyz+=vec3(offset,.23)*radius;
        gl_Position=projectionMatrix*center;
      }
    `,
    fragmentShader:`
      uniform float daylight;
      varying vec2 offset;
      void main() {
        float r=length(offset);
        float glow=(exp(-4.5*r)+1.7*exp(-13.*r))*(1.-smoothstep(.67,1.,r));
        gl_FragColor=vec4(vec3(1.72,.54,.071),glow*(1.-daylight));
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}
