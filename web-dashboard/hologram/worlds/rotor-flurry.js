import * as THREE from 'three';

const flakes = 420;

function snow() {
  const quad = new THREE.PlaneGeometry(2, 2), geometry = new THREE.InstancedBufferGeometry();
  geometry.setIndex(quad.index);
  geometry.setAttribute('position', quad.attributes.position);
  const golden = [.7548777, .5698403, .8191725, .6710436];
  const seeds = Float32Array.from({ length: 4 * flakes }, (_, i) => (.5 + (1 + (i >> 2)) * golden[i & 3]) % 1);
  geometry.setAttribute('seed', new THREE.InstancedBufferAttribute(seeds, 4));
  geometry.instanceCount = flakes;
  return geometry;
}

const vertexShader = `
  attribute vec4 seed;
  uniform float time,strength,grain,beacon;
  uniform vec4 ledge;
  varying vec2 coord;
  varying vec4 powder;
  varying float edge;
  vec3 path(float t) {
    float age=fract(t/(1.7+1.9*seed.y)+seed.x),turn=6.2831853*seed.z+t*(.34+.4*seed.w);
    if (seed.x<.42) {
      float roll=6.2831853*age,core=.7+2.3*seed.w,reach=5.7+core*cos(roll);
      return vec3(reach*cos(turn),1.55+.74*core*sin(roll),reach*sin(turn));
    }
    if (seed.x<.76) {
      float reach=5.2*sqrt(seed.w)+(1.4+2.6*seed.y)*age,spin=turn+2.6*age*(2.-age);
      return vec3(reach*cos(spin),1.7-7.4*pow(age,1.35),reach*sin(spin));
    }
    float side=2.*seed.z-1.,blown=age*(2.-age);
    vec3 start=ledge.xyz+vec3(8.*side*(.3+.7*abs(side)),.8*(seed.w-.5),0.);
    return start+vec3((2.6*side+.5*sin(9.*seed.w))*blown,-(1.1+2.2*seed.w)*age-3.6*age*age,(1.2+3.4*seed.y)*blown);
  }
  void main() {
    float age=fract(time/(1.7+1.9*seed.y)+seed.x),side=2.*seed.z-1.;
    vec3 color=mix(vec3(.78,1.,1.36),vec3(1.95,1.5,1.08),pow(.5+.5*sin(time*3.1+61.*seed.x),6.));
    float size=.26+.74*seed.y*seed.y*seed.w,cover=.95;
    edge=.12;
    if (seed.x<.42) cover*=.62+.38*sin(6.2831853*age);
    else if (seed.x<.76) cover*=smoothstep(0.,.12,age)*(1.-smoothstep(.5,1.,age));
    else {
      cover*=ledge.w*smoothstep(0.,.08,age)*(1.-smoothstep(.45,1.,age))*(1.-.6*abs(side));
      color+=vec3(.8,.05,.02)*(beacon*exp(-14.*side*side));
      if (seed.y<.45) { size=2.+4.6*age; cover*=.13; edge=0.; }
    }
    vec4 view=modelViewMatrix*vec4(path(time),1.);
    vec2 flow=view.xy-(modelViewMatrix*vec4(path(time-.05),1.)).xy;
    float run=length(flow),grown=size*grain*length(modelMatrix[0].xyz);
    vec2 along=run>.0001 ? flow/run : vec2(1.,0.);
    view.xy+=along*(position.x*(grown+.5*run))+vec2(-along.y,along.x)*(position.y*grown);
    coord=position.xy;
    powder=vec4(color,cover*strength*(grown/(grown+.22*run)));
    gl_Position=projectionMatrix*view;
  }`;
const fragmentShader = `
  varying vec2 coord;
  varying vec4 powder;
  varying float edge;
  void main() {
    gl_FragColor=vec4(powder.rgb,powder.a*(1.-smoothstep(edge,1.,dot(coord,coord))));
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }`;

export function rotorFlurry() {
  const uniforms = { time: { value: 0 }, strength: { value: 0 }, grain: { value: 1 }, beacon: { value: 0 }, ledge: { value: new THREE.Vector4() } };
  const mesh = new THREE.Mesh(snow(), new THREE.ShaderMaterial({ uniforms, vertexShader, fragmentShader, transparent: true, depthWrite: false }));
  mesh.name = 'Rotor flurry';
  mesh.renderOrder = 38;
  mesh.frustumCulled = mesh.visible = false;
  mesh.userData.light = true;
  mesh.raycast = () => {};
  return { mesh, uniforms };
}
