import { artwork } from './artwork.js';
import { scenery } from './scenery.js';
import * as THREE from 'three';
import { backdrop, skyPlate, skyWindow } from './firmament.js';
import { reefTexture } from './cove-tidepools.js';
import { k5Enabled } from '../k5.js';

const atmosphere=`
${skyPlate}
${skyWindow}
uniform float horizon;
float sunsetLongitude(float angle,float time) {
  float drift=.024*sin(time*.0204);
  return photoLongitude(.5+angle*(horizon>.3?2.4:.63)+drift);
}
vec3 atmosphereUV(vec3 d,float time) {
  float x,y,elevation;
  if(horizon>.3) {
    vec2 rear=skyAt(d);
    x=rear.x*.00254;
    elevation=.407+rear.y*.00815;
    y=(elevation-.29)*.34483;
  }else{
    x=atan(d.x,-d.z);
    y=asin(clamp(d.y,-1.,1.))+horizon;
    elevation=.093+y*1.54;
  }
  return vec3(sunsetLongitude(x,time),elevation,y);
}
vec3 atmosphereAt(vec3 uv,float lightning,sampler2D light,vec2 dx,vec2 dy) {
  float elevation=uv.y, y=uv.z;
  vec3 glow=textureGrad(light,uv.xy,dx,dy).rgb;
  vec3 sky=mix(vec3(1.6,.44,.133),glow*1.71,smoothstep(-.055,.227,elevation));
  return sky+vec3(.782,.74,1.2)*lightning*max(0.,.48-y);
}
`;

const echo=`
vec3 skyEcho(vec3 ray) {
  return ray-dot(ray.yz,skyAxis)*skyOffset*vec3(1.,-1.,1.);
}
`;

export function islandSunset(kit,{horizon,seconds,flash,sunset,skyOffset,skyAxis}) {
  kit.sky=new THREE.ShaderMaterial({
    uniforms:{horizon,seconds,flash,sunset,skyOffset,skyAxis},side:THREE.BackSide,depthWrite:false,
    vertexShader:`
${backdrop}
varying vec3 bearing;
void main(){
  bearing=skyRay(position);
  vec4 p=projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
  gl_Position=p.xyww;
}
`,
    fragmentShader:`
varying vec3 bearing;
${atmosphere}
uniform float seconds,flash;
uniform sampler2D sunset;
void main() {
  vec3 d=normalize(bearing);
  vec3 sky=atmosphereUV(d,seconds);
  gl_FragColor=vec4(atmosphereAt(sky,flash,sunset,dFdx(sky.xy),dFdy(sky.xy)),1.);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`,
  });
  kit.release(()=>kit.sky.dispose());
}

function lagoonFloor() {
  const geometry=new THREE.PlaneGeometry(100,100,62,60).rotateX(-Math.PI/2);
  const pos=geometry.attributes.position;
  const folded=pos.clone();
  const stretch=x=>x+Math.sign(x)*683*Math.pow(Math.abs(x)*.02,48);
  const basin=(x,z)=>1.97*(1-THREE.MathUtils.smoothstep(Math.hypot(x,z-4),6,16));
  for (let i=0;i<pos.count;i++) {
    const x=stretch(pos.getX(i)), z=stretch(pos.getZ(i));
    const coast=39.9-Math.min(9.,.011*x*x)+1.17*Math.sin(.26*x)+.53*Math.sin(.83*x+.37*z);
    const bank=THREE.MathUtils.smoothstep(z-coast,-8.7,3.2);
    const depth=-2.12+2.57*bank;
    pos.setXYZ(i,x,depth-basin(x,z),z);
    const u=2.83*x, v=1.86*z;
    folded.setXYZ(i,u,depth-basin(u,v),v);
  }
  geometry.setAttribute('foldedPlace',folded);
  geometry.deleteAttribute('normal');
  geometry.deleteAttribute('uv');
  return geometry;
}

function boundedFloor(source) {
  const { index, attributes: { position, foldedPlace } } = source;
  const bounds = new Float32Array(foldedPlace.count*4);
  for (let i=0; i<bounds.length; i+=4) bounds.set([Infinity,Infinity,-Infinity,-Infinity],i);
  for (let i=0; i<index.count; i+=3) {
    const a=index.getX(i), b=index.getX(i+1), c=index.getX(i+2);
    const ax=foldedPlace.getX(a), bx=foldedPlace.getX(b), cx=foldedPlace.getX(c);
    const az=foldedPlace.getZ(a), bz=foldedPlace.getZ(b), cz=foldedPlace.getZ(c);
    const left=Math.min(ax,bx,cx), right=Math.max(ax,bx,cx);
    const back=Math.min(az,bz,cz), front=Math.max(az,bz,cz);
    for (const vertex of [a,b,c]) {
      const off=vertex*4;
      bounds[off]=Math.min(bounds[off],left);
      bounds[off+1]=Math.min(bounds[off+1],back);
      bounds[off+2]=Math.max(bounds[off+2],right);
      bounds[off+3]=Math.max(bounds[off+3],front);
    }
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setIndex(index);
  geometry.setAttribute('position',position);
  geometry.setAttribute('foldedPlace',foldedPlace);
  geometry.setAttribute('foldedBounds',new THREE.BufferAttribute(bounds,4));
  return geometry;
}

export function lagoonWater(kit,light) {
  const sample=name=>({value:kit.textures?.acquire(name)??null});
  const bed=k5Enabled('COVEBED'), sea=k5Enabled('COVESEA');
  const uniforms={springs:{value:0},rise:{value:new THREE.Vector3(0,0,1)},...light,shoals:reefTexture(kit),caustic:sample('caustic'),northsea:sample('northsea'),stones:sample('basalt'),sediment:sample('arid')};
  const shelf=scenery('lagoon',lagoonFloor);
  const folded=shelf.attributes.foldedPlace;
  shelf.boundingSphere=new THREE.Sphere(new THREE.Vector3(),Math.hypot(folded.getX(0),folded.getZ(0),5));
  const floor=bed?boundedFloor(shelf):shelf;
  floor.boundingSphere=shelf.boundingSphere;
  const pane={value:new THREE.Vector2()};
  const bedUniforms=bed?{...uniforms,aacPaneSize:pane}:uniforms;
  const sandbed=new THREE.Mesh(floor,
    new THREE.ShaderMaterial({uniforms:bedUniforms,...(bed?artwork.lagoon.buriedShallows:artwork.lagoon.shallows)}));
  if(bed && !kit.vertexMotion) {
    const viewport=new THREE.Vector4();
    sandbed.onBeforeRender=renderer=>{
      renderer.getCurrentViewport(viewport);
      pane.value.set(viewport.z,viewport.w);
      sandbed.material.uniformsNeedUpdate=true;
    };
  }
  sandbed.name='Cove shallows';
  const water=new THREE.Mesh(floor,new THREE.ShaderMaterial({
    uniforms,transparent:true,depthWrite:false,...artwork.lagoon.surface(backdrop+echo+atmosphere,sea),
  }));
  water.renderOrder=-16;
  water.name='Cove surface';
  for (const mesh of [sandbed,water]) {
    mesh.userData.light=true;
    mesh.raycast=()=>{};
    kit.root.add(mesh);
  }
}
