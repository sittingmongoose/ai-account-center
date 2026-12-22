import * as THREE from 'three';
import { boughMotion, accumulation } from './powder-wind.js';

export function powderGeometry(grove,tips,ground) {
  const {position,layerData,flex} = grove.attributes;
  const points = [], crowns = [], ends = [], bends = [], tipsFlex = [], beds = [], seeds = [];
  let state = 793;
  const random = () => (state = (Math.imul(state,1664525)+1013904223)>>>0)/4294967296;
  for (const [a,b] of tips) {
    const x = position.getX(b), y = position.getY(b), z = position.getZ(b);
    for (let i=0;i<6;i++) {
      const spread = .4+.12*i;
      const dx = (x-position.getX(a))*.94+.34+spread*random();
      const dz = (z-position.getZ(a))*.94-.17+spread*(random()-.5);
      const tx = x+dx, tz = z+dz;
      const base = ground(tx,tz), layer = ground(tx,tz,true);
      if (y<base+layer+.15) continue;
      points.push(position.getX(a),position.getY(a),position.getZ(a));
      crowns.push(layerData.getX(a),layerData.getX(b));
      ends.push(x,y,z);
      bends.push(flex.getX(a),flex.getY(a),flex.getZ(a),flex.getW(a));
      tipsFlex.push(flex.getY(b),flex.getZ(b));
      beds.push(tx,base,tz,layer);
      seeds.push(i/5,random());
    }
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  g.setAttribute('tip',new THREE.Float32BufferAttribute(ends,3));
  g.setAttribute('layers',new THREE.Float32BufferAttribute(crowns,2));
  g.setAttribute('flex',new THREE.Float32BufferAttribute(bends,4));
  g.setAttribute('tipFlex',new THREE.Float32BufferAttribute(tipsFlex,2));
  g.setAttribute('bed',new THREE.Float32BufferAttribute(beds,4));
  g.setAttribute('seed',new THREE.Float32BufferAttribute(seeds,2));
  g.setIndex(Array.from({length:points.length/3},(_,i)=>i));
  return g;
}

export function powderCloud(uniforms,geometry) {
  const pixels = {value:1600};
  const material = new THREE.ShaderMaterial({
    transparent:true, depthWrite:false, uniforms:{...uniforms,pixels},
    vertexShader:`
      uniform float pixels, clock, buildup, reveal;
      attribute vec3 tip;
      attribute vec4 bed, flex;
      attribute vec2 layers, tipFlex, seed;
      varying vec3 powder;
      ${boughMotion}
      void main() {
        float age = shedAge(clock,flex);
        float start = clock-age;
        float releaseTime = .31+.22*seed.y;
        float t = age-releaseTime;
        float amount = smoothstep(0.,2.,start)*reveal;
        if (age<=0. || t>2.6 || amount<=0.) {
          gl_Position = vec4(2.,2.,2.,1.);
          gl_PointSize = 1.;
          powder = vec3(0.);
          return;
        }
        float time = min(clock,start+releaseTime);
        float pack = min(time/${accumulation}.,1.);
        float shed = shedFraction(time,flex);
        vec3 a = bent(position,layers.x,flex,time,pack,shed);
        vec3 b = bent(tip,layers.y,vec4(flex.x,tipFlex,flex.w),time,pack,shed);
        vec3 p = mix(a,b,smoothstep(.02,releaseTime,age));
        vec3 floorPoint = bed.xyz+vec3(0.,bed.w*buildup,0.);
        float duration = sqrt(max(.01,b.y-floorPoint.y)*.204)*(1.+.33*seed.x);
        float fall = clamp(t/duration,0.,1.);
        p.xz = mix(p.xz,floorPoint.xz,fall);
        p.y = mix(p.y,floorPoint.y,fall*fall);
        float impact = max(0.,t-duration);
        float dust = smoothstep(.33,.87,seed.x);
        float width = (.33+.19*seed.y)*(.63+.37*pack);
        width *= mix(1.-.46*fall,.48+1.51*fall,dust)+impact*1.32;
        float opacity = amount*smoothstep(.0,.27,age)*(1.-smoothstep(.0,.54,impact));
        powder = vec3(opacity*mix(.96,.32,dust),dust,seed.y);
        vec4 view = modelViewMatrix*vec4(p,1.);
        gl_PointSize = clamp(.5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz)
          *width/max(1.,-view.z),1.4,48.);
        gl_Position = projectionMatrix*view;
      }
    `,
    fragmentShader:`
      varying vec3 powder;
      void main() {
        vec2 q = gl_PointCoord*2.-1.;
        float r = dot(q,q);
        float edge = .13*sin(q.x*9.+powder.z*43.)*cos(8.*q.y);
        float cover = 1.-smoothstep(.45*(1.-powder.y),1.,r+edge);
        vec3 color = mix(vec3(1.94,1.67,1.43),vec3(.44,.68,1.1),smoothstep(-.68,.69,q.y+.36*q.x));
        gl_FragColor = vec4(color,cover*powder.x);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `
  });
  const cloud = new THREE.Points(geometry,material);
  const viewport = new THREE.Vector4();
  cloud.onBeforeRender = renderer => {
    pixels.value = renderer.getCurrentViewport(viewport).w;
  };
  cloud.frustumCulled = false;
  return cloud;
}
