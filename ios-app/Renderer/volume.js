import * as THREE from 'three';
import { addsCover, chartClearance } from '../../web-dashboard/hologram/worlds/squall-volume.js';

export const smallStorm = {drawn:false};

const coversPremultiplied = {...addsCover, premultipliedAlpha:true, blendSrc:THREE.OneFactor};

const enlarge = ({declared,clearance,visibility}) => `${declared}
  uniform sampler2D planar;
  uniform vec3 atlasTransform;
  uniform vec4 atlasLimits;
  varying vec3 entry;
${clearance}
  void main() {
    float visibility = ${visibility};
    if (visibility<=0.) discard;
    vec2 uv = vec2(gl_FragCoord.x,gl_FragCoord.y)*atlasTransform.xy;
    uv.y += atlasTransform.z;
    vec2 size = vec2(textureSize(planar,0)), spot = uv*size-.5, part = fract(spot), first = spot-part;
    vec2 later = .25+.5*part, sooner = 1.-later;
    vec2 back = first-.5+(2.-part)/(3.-2.*part), ahead = first+1.5+part/(1.+2.*part);
    vec4 taps = clamp(vec4(back,ahead)/size.xyxy,atlasLimits.xyxy,atlasLimits.zwzw);
    vec4 light = sooner.y*(sooner.x*textureLod(planar,taps.xy,0.)+later.x*textureLod(planar,taps.zy,0.))
      +later.y*(sooner.x*textureLod(planar,taps.xw,0.)+later.x*textureLod(planar,taps.zw,0.));
    gl_FragColor = light*visibility;
  }
`;
const fragmentShader = enlarge({
  declared:'\n  uniform vec3 eye;\n  uniform float span;',
  clearance:`\n${chartClearance}\n`,
  visibility:'chartClearance(normalize(entry-eye))',
});

const placement = () => ({planar:{value:null}, atlasTransform:{value:new THREE.Vector3()}, atlasLimits:{value:new THREE.Vector4()}});

function place({atlasTransform,atlasLimits},{width,height,y},totalHeight) {
  const top = totalHeight-y-height;
  const halfTexel = .5/Math.ceil(width/2);
  const atlasHeight = Math.ceil(totalHeight/2)+1;
  const rows = Math.ceil(height/2);
  const first = top===0 ? 0 : atlasHeight-rows;
  const scale = rows/height/atlasHeight;
  atlasTransform.value.set(1/width,scale,first/atlasHeight-top*scale);
  atlasLimits.value.set(halfTexel,(first+.5)/atlasHeight,1-halfTexel,(first+rows-.5)/atlasHeight);
  return atlasHeight;
}

export function smallStormOver() {
  const uniforms = placement(), viewport = new THREE.Vector4();
  uniforms.planar.value = Object.assign(new THREE.Texture(),{isRenderTargetTexture:true});
  return {
    uniforms, fragmentShader:enlarge({declared:'',clearance:'',visibility:'1.'}), ...coversPremultiplied,
    follow:(renderer,totalHeight)=>place(uniforms,renderer.getCurrentViewport(viewport),totalHeight),
  };
}

const resolvers = new WeakMap();
const emptyChartSpan = -5.2;

export function stormResolver(node) {
  let mesh = resolvers.get(node);
  if (!mesh) {
    const { vertexShader, uniforms } = node.material;
    const material = new THREE.ShaderMaterial({
      vertexShader, fragmentShader, transparent:true, ...coversPremultiplied, depthWrite:false,
      uniforms:{
        eye:uniforms.eye, bank:uniforms.bank, enclosed:uniforms.enclosed, span:uniforms.span, towerHeight:uniforms.towerHeight, ...placement(),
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
  const mesh = stormResolver(node);
  mesh.material.uniforms.planar.value = planar;
  const atlasHeight = place(mesh.material.uniforms,viewport,totalHeight);
  const start = end-(layout.bytes>>2);
  for (const field of layout.uniforms) {
    if (field.name==='span') floats[start+(field.offset>>2)] = emptyChartSpan;
    if (field.name==='aacViewportHeight') floats[start+(field.offset>>2)] = atlasHeight;
  }
  return mesh;
}
