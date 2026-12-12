import * as THREE from 'three';
import { scenery } from './scenery.js';

function aerostat() {
  const positions = [], panels = [], indices = [];
  function lathe(part,count,profile,x=0,z=0) {
    let last;
    for (const [y,r] of profile) {
      const start = positions.length/3;
      for (let i=0;i<=count;i++) {
        const a = i%count*2*Math.PI/count+Math.PI/4;
        const radius = part===0 ? r*(i%3 ? 1 : .967) : r;
        positions.push(x+radius*Math.cos(a),y,z+radius*Math.sin(a));
        panels.push(part,i/count);
        if (last!==undefined && i) {
          indices.push(last+i-1,start+i-1,last+i,last+i,start+i-1,start+i);
        }
      }
      last = start;
    }
  }
  lathe(0,36,[[-6.6,.94],[-5.72,1.22],[-4.1,2.57],[-2.1,4.05],[-.6,4.78],
    [.7,5.01],[2.1,4.89],[3.47,4.37],[4.66,3.35],[5.45,2.08],[5.83,.84],[5.9,.02]]);
  lathe(1,4,[[-9.58,.04],[-9.58,.967],[-8.46,1.09],[-8.4,1.18],[-8.24,1.18],[-8.24,.97],[-8.71,.96]]);
  for (const x of [-.64,.64]) for (const z of [-.64,.64]) {
    lathe(2,4,[[-8.36,.065],[-6.47,.058]],x,z);
  }
  lathe(3,8,[[-7.91,.12],[-7.56,.247],[-7.14,.184],[-6.01,.031]]);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('panel',new THREE.Float32BufferAttribute(panels,2));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

const vertexShader = `
  attribute vec2 panel;
  uniform float time,variant;
  varying vec3 p,n,eye;
  varying vec2 fabric;
  varying float fire;
  void main() {
    p = position;
    n = normal;
    fabric = panel;
    float phase = time*.81+variant*4.4;
    fire = smoothstep(.44,.96,cos(phase))*(.93+.07*sin(time*24.));
    if (panel.x>2.5) {
      p.y = -7.91+(p.y+7.91)*(.22+.78*fire);
      p.x += .076*sin(time*15.+p.y);
    }
    vec4 v = modelViewMatrix*vec4(p,1.);
    eye = -v.xyz*mat3(modelViewMatrix);
    gl_Position = projectionMatrix*v;
  }
`;

const fragmentShader = `
  uniform float variant;
  varying vec3 p,n,eye;
  varying vec2 fabric;
  varying float fire;
  void main() {
    float gore = fabric.y*12.;
    float seam = abs(fract(gore)-.5);
    float aa = max(.001,fwidth(gore)*.5);
    vec3 N = normalize(n);
    vec3 L = normalize(vec3(-.86,.46,-.55));
    float key = max(0.,dot(N,L));
    float rim = pow(1.-clamp(dot(N,normalize(eye)),0.,1.),2.4);
    vec3 light = vec3(.396,.389,.536)+vec3(2.11,1.46,.69)*key;
    vec3 scarlet = mix(vec3(.921,.058,.016),vec3(.043,.196,.314),variant);
    vec3 wheat = vec3(1.17,.837,.464);
    float stripe = mod(floor(gore),3.);
    vec3 silk = stripe<.5 ? scarlet : stripe<1.5 ? wheat : vec3(1.08,.381,.028);
    float braid = abs(abs(p.y+.76)-2.79);
    silk = mix(silk,vec3(.087,.042,.077),1.-smoothstep(.16,.24,braid));
    silk = mix(silk,wheat,1.-smoothstep(.038,.124,abs(braid-.31)));
    silk = mix(silk,vec3(.137,.034,.025),1.-smoothstep(-5.9,-5.73,p.y));
    silk *= 1.-.28*seam-.33*smoothstep(.46-aa,.5+aa,seam);
    vec3 color = silk*light;
    color += vec3(1.17,.55,.139)*(rim*(.18+key)+.29*max(0.,-dot(N,L)));
    color += vec3(3.6,1.37,.19)*fire*exp(-.72*abs(p.y+5.94));
    if (fabric.x>.5) {
      float cane = .89+.11*sin(24.*p.y);
      color = vec3(.357,.163,.049)*cane*light;
      if (p.y>-8.46 || fabric.x>1.5) color = vec3(.061,.026,.036)*light;
      if (fabric.x>2.5) color = vec3(1.,.365,.048)*(.65+fire*6.);
    }
    gl_FragColor = vec4(mix(color,vec3(.98,.483,.248),.089+.114*variant),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export const balloonShade = `
  uniform vec4 aerostats[2];
  float penumbra(vec3 p,vec4 balloon) {
    vec3 delta = balloon.xyz-p;
    vec3 axis = delta-sun*dot(delta,sun);
    float d = dot(axis,axis);
    return .53*(1.-smoothstep(4.,66.,d/max(.01,balloon.w*balloon.w)))*step(.01,balloon.w);
  }
  float passingShade(vec3 p) {
    return max(penumbra(p,aerostats[0]),penumbra(p,aerostats[1]));
  }
`;

export function balloons(kit,foreshorten) {
  const geometry = scenery('aerostat',aerostat);
  const paths = [[-17,31.5,-95,1],[.6,37,-124,.57]];
  const aerostats = paths.map(([x,y,z,size],variant)=>{
    const surface = new THREE.ShaderMaterial({
      uniforms:{time:kit.phase.time,variant:{value:variant}},
      vertexShader,fragmentShader,side:THREE.DoubleSide,
    });
    const craft = new THREE.Mesh(geometry,surface);
    craft.name = variant ? 'Far balloon' : 'Sunrise balloon';
    craft.userData.light = true;
    craft.raycast = ()=>{};
    craft.scale.setScalar(size);
    kit.root.add(craft);
    const center = new THREE.Vector4(x,y,z,size);
    let depth = z;
    kit.tick(time=>{
      const t = kit.phase.enabled===false ? 0 : time;
      const drift = t*(.049+.012*variant);
      center.x = x+(variant ? 5 : 7)*Math.sin(drift);
      center.y = y+1.39*Math.sin(.208*t+variant*2)+.59*Math.sin(.05*t);
      center.z = depth = z+2.4*Math.sin(drift*1.7);
      craft.position.set(center.x,center.y,center.z);
    });
    kit.prepareView?.(eye=>{
      const shift = variant ? 13+82*foreshorten.value : 43*foreshorten.value;
      craft.position.z = center.z = depth+(kit.phase.folded ? shift : 0);
      const behind = -(center.x*eye.x+center.z*eye.z)/Math.max(1,Math.hypot(eye.x,eye.z));
      craft.visible = behind>50;
      center.w = craft.visible ? size : 0;
    });
    return center;
  });
  return {value:aerostats};
}
