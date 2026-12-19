import * as THREE from 'three';
import { chartClearance } from '../../web-dashboard/hologram/worlds/squall-volume.js';

const fragmentShader = `
  uniform vec3 eye;
  uniform float span;
  uniform sampler2D planar;
  uniform vec3 atlasTransform;
  uniform vec4 atlasLimits;
  varying vec3 entry;

${chartClearance}

  void main() {
    float visibility = chartClearance(normalize(entry-eye));
    if (visibility<=0.) discard;
    vec2 uv = vec2(gl_FragCoord.x,gl_FragCoord.y)*atlasTransform.xy;
    uv.y += atlasTransform.z;
    vec2 blend = vec2(.35,.31)/vec2(textureSize(planar,0));
    vec4 a = textureLod(planar,clamp(uv-blend,atlasLimits.xy,atlasLimits.zw),0.);
    vec4 b = textureLod(planar,clamp(uv+blend,atlasLimits.xy,atlasLimits.zw),0.);
    gl_FragColor = (a+b)*(.5*visibility);
  }
`;

const resolvers = new WeakMap();
const emptyChartSpan = -5.2;

export function stormResolver(node) {
  let mesh = resolvers.get(node);
  if (!mesh) {
    const { vertexShader, uniforms } = node.material;
    const material = new THREE.ShaderMaterial({
      vertexShader, fragmentShader, transparent:true, premultipliedAlpha:true, depthWrite:false,
      uniforms:{
        eye:uniforms.eye, bank:uniforms.bank, enclosed:uniforms.enclosed, span:uniforms.span, towerHeight:uniforms.towerHeight, planar:{value:null},
        atlasTransform:{value:new THREE.Vector3()}, atlasLimits:{value:new THREE.Vector4()},
      },
    });
    mesh = new THREE.Mesh(node.geometry,material);
    mesh.name = node.name;
    resolvers.set(node,mesh);
  }
  mesh.material.side=node.material.side;
  mesh.matrixWorld.copy(node.matrixWorld);
  return mesh;
}

export function resolveStorm(node, planar, viewport, totalHeight, layout, floats, end) {
  const {width,height,y} = viewport;
  const top = totalHeight-y-height;
  const halfTexel = .5/Math.ceil(width/2);
  const atlasHeight = Math.ceil(totalHeight/2)+1;
  const rows = Math.ceil(height/2);
  const first = top===0 ? 0 : atlasHeight-rows;
  const scale = rows/height/atlasHeight;
  const mesh = stormResolver(node);
  const uniforms = mesh.material.uniforms;
  uniforms.planar.value = planar;
  uniforms.atlasTransform.value.set(1/width,scale,first/atlasHeight-top*scale);
  uniforms.atlasLimits.value.set(halfTexel,(first+.5)/atlasHeight,1-halfTexel,(first+rows-.5)/atlasHeight);
  const start = end-(layout.bytes>>2);
  for (const field of layout.uniforms) {
    if (field.name==='span') floats[start+(field.offset>>2)] = emptyChartSpan;
    if (field.name==='aacViewportHeight') floats[start+(field.offset>>2)] = atlasHeight;
  }
  return mesh;
}
