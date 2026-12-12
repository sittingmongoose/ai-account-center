import { scenery, scenerySet } from './scenery.js';
import * as THREE from 'three';

const tau = Math.PI*2;
const size = 256;
let pixels;

function randomSequence(seed) {
  return () => (seed = seed*16807%2147483647)/2147483647;
}

function spray() {
  if (pixels) return pixels;
  const random = randomSequence(7589);
  pixels = new Uint8Array(size*size*4);
  function blade(x,y,a,length,width,stem = false) {
    const c = Math.cos(a), s = Math.sin(a);
    const bend = stem ? 0 : random()*.6-.3;
    const shade = stem ? 42 : 94+random()*151;
    const lean = random()*.8-.4;
    const left = Math.floor(Math.min(x,x+c*length)-width*1.4);
    const right = Math.max(x,x+c*length)+width*1.4;
    const bottom = Math.floor(Math.min(y,y+s*length)-width*1.4);
    const top = Math.max(y,y+s*length)+width*1.4;
    for (let j = Math.max(0,bottom); j <= Math.min(size-1,top); j++) {
      for (let i = Math.max(0,left); i <= Math.min(size-1,right); i++) {
        const u = ((i-x)*c+(j-y)*s)/length;
        if (u < 0 || u > 1) continue;
        const v = ((j-y)*c-(i-x)*s)/width-bend*4*u*(1-u);
        const edge = Math.abs(v);
        if (!stem && edge > 4*u*(1-u)*(1.32-.75*u)*(.94+.06*Math.sin(51*u))) continue;
        if (stem && edge > 1-.4*u) continue;
        const vein = edge < .044 || Math.abs((6*u-1.73*edge)%1) < .063;
        const slope = Math.sign(v)*(.23+.31*edge);
        const k = 4*(j*size+i);
        pixels[k] = Math.min(255,shade*(.73+.26*u+(vein ? .23 : 0)));
        pixels[k+1] = 128+120*(lean*c-slope*s);
        pixels[k+2] = 128+120*(lean*s+slope*c);
        pixels[k+3] = 255;
      }
    }
  }
  blade(128,0,Math.PI/2,212,3.1,true);
  for (let i = 0; i < 5; i++) {
    for (const side of [-1,1]) {
      const y = 12+36*i+random()*17;
      const angle = Math.PI/2+side*(1.25-.106*i+random()*.2);
      const dx = Math.cos(angle), dy = Math.sin(angle);
      const length = 66+random()*12-3*i;
      blade(128,y,angle,length,1.7,true);
      for (let j = 0; j < 3; j++) {
        const t = (.27+.31*j)*length;
        blade(128+t*dx,y+t*dy,angle+side*[.79,-.94,-.19][j],48+random()*12,14+random()*7);
      }
    }
  }
  blade(128,188,1.51,65,19);
  return pixels;
}

function foliage(trees,lamps) {
  const base = [], vectors = [], widths = [], light = [], color = [];
  const random = randomSequence(1274);
  for (const {x,z,limbs} of trees) {
    const lamp = lamps.reduce((a,b) =>
      (a.x-x)**2+(a.z-z)**2 < (b.x-x)**2+(b.z-z)**2 ? a : b);
    const hue = random();
    for (const {tips,rank} of limbs) {
      for (const tip of tips) {
        const phase = random()*tau;
        for (let i = 0; i < 5; i++) {
          const yaw = phase+2.4*i;
          const pitch = -.71+i*.48+random()*.42;
          const c = Math.cos(yaw), s = Math.sin(yaw);
          const length = .55+random()*.37;
          const reach = length*Math.cos(pitch);
          const roll = random()*2.42-1.21;
          const across = length*.91*Math.cos(roll), tilt = .91*Math.sin(roll);
          base.push(...tip);
          vectors.push(c*reach,length*Math.sin(pitch),s*reach);
          widths.push(-s*across-c*tilt*length*Math.sin(pitch),tilt*reach,c*across-s*tilt*length*Math.sin(pitch));
          light.push(lamp.x,lamp.y,lamp.z);
          const value = (.47+.65*random())*(.7+.51*rank);
          color.push((.022+.034*hue)*value,(.081+.051*hue)*value,(.066-.034*hue)*value);
        }
      }
    }
  }
  return [base,vectors,widths,light,color].map(array => Float32Array.from(array));
}

function sprays(arbor,lamps) {
  const get = scenerySet('avenue',() => foliage(arbor(),lamps));
  const shape = new THREE.InstancedBufferGeometry();
  const points = [], indices = [];
  for (let j = 0; j <= 2; j++) {
    for (let i = 0; i <= 2; i++) {
      const x = i*.5-.5, y = j*.5;
      const k = points.length/3;
      points.push(x,y,.28*y-.42*y*y-.39*x*x);
      if (j && i) indices.push(k-4,k-1,k,k-4,k,k-3);
    }
  }
  shape.setIndex(indices);
  shape.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  for (const [i,key] of ['basePoint','span','across','lamp','pigment'].entries()) {
    shape.setAttribute(key,new THREE.InstancedBufferAttribute(get(i),3));
  }
  shape.instanceCount = shape.attributes.basePoint.count;
  return shape;
}

export function canopy(kit,arbor,lamps) {
  const leaves = new THREE.DataTexture(scenery('avenue-leaves',spray),size,size);
  leaves.magFilter = THREE.LinearFilter;
  leaves.minFilter = THREE.LinearMipmapLinearFilter;
  leaves.generateMipmaps = true;
  leaves.needsUpdate = true;
  const material = new THREE.ShaderMaterial({
    side:THREE.DoubleSide,forceSinglePass:true,
    uniforms:{leaves:{value:leaves},clock:kit.phase.time},
    vertexShader:`
      attribute vec3 basePoint, span, across, lamp, pigment;
      varying vec3 axis, tangent, ink, illumination, eye;
      varying vec2 coord;
      uniform float clock;
      void main() {
        coord = position.xy+vec2(.5,0.);
        vec3 up = normalize(cross(span,across));
        vec3 p = basePoint+span*position.y+across*position.x+up*position.z*length(span);
        float wave = sin(clock*1.74+p.z+p.x*.73)+.4*sin(clock*3.27+3.6*p.x+p.y);
        p.xz += vec2(.053,.017)*wave*position.y;
        p.y += .015*sin(5.21*clock+4.9*p.z)*position.y;
        vec4 view = modelViewMatrix*vec4(p,1.);
        eye = -view.xyz;
        axis = normalMatrix*(normalize(span)+up*(.28-.84*position.y));
        tangent = normalMatrix*(normalize(across)-up*.78*position.x);
        vec3 offset = lamp-p;
        illumination = normalize(mat3(modelViewMatrix)*offset)*min(1.,3./(.8+dot(offset,offset)));
        ink = pigment;
        gl_Position = projectionMatrix*view;
      }
    `,
    fragmentShader:`
      uniform sampler2D leaves;
      varying vec3 axis, tangent, ink, illumination, eye;
      varying vec2 coord;
      void main() {
        vec4 leaf = texture2D(leaves,coord);
        if (leaf.a < .31) discard;
        vec3 detail = leaf.rgb/leaf.a;
        vec2 slope = detail.gb*2.-1.;
        vec3 t = normalize(tangent), a = normalize(axis);
        vec3 n = normalize(cross(a,t)+slope.x*t+slope.y*a);
        vec3 v = normalize(eye);
        if (dot(n,v)<0.) n = -n;
        vec3 r = reflect(-v,n);
        vec3 moon = vec3(-.43,.8,.417);
        float wet = pow(max(0.,dot(r,moon)),21.);
        float rim = pow(1.-clamp(dot(v,n),0.,1.),3.);
        float beam = abs(dot(n,illumination))+.23*length(illumination);
        float shine = pow(max(0.,dot(r,normalize(illumination))),16.)*length(illumination);
        vec3 color = ink*detail.r*(.51+.83*abs(dot(n,moon)));
        color += vec3(.19,.28,.37)*(wet*.57+rim*.17);
        color += vec3(.34,.184,.044)*(detail.r*beam+shine*1.7);
        gl_FragColor = vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  material.addEventListener('dispose',() => leaves.dispose());
  const mesh = new THREE.Mesh(sprays(arbor,lamps),material);
  mesh.name = 'Rain soaked crowns';
  mesh.userData.light = true;
  mesh.raycast = () => {};
  mesh.frustumCulled = false;
  kit.root.add(mesh);
  kit.animate(t => {
    mesh.visible = t > 0;
    mesh.scale.y = Math.max(.001,t);
  });
}
