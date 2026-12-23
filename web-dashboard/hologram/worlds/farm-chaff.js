import * as THREE from 'three';
import { instanceRange, layers } from './crossing.js';
import { groundHeight } from './farm-relief.js';
import { fieldPerspective } from './farm-light.js';
import { funnelFoot, inflowTwist, streamline, streamPoint } from './farm-wind.js';

const straws = 360, ribbons = 40, core = 12;
const density = 82000;

function lanes() {
  let seed = 48271;
  const random = () => (seed = seed*16807%2147483647)/2147483647;
  const path = [], ground = [], trait = [];
  for (let i=0; i<straws+ribbons; i++) {
    const ribbon = i>=straws;
    const [reach,lane] = streamline(-78+158*random(),-8+84*random());
    path.push(reach,lane,(reach-core)/(ribbon ? 13+4*random() : 9.5+8*random()),random());
    for (let j=0; j<4; j++) ground.push(groundHeight(...streamPoint(reach+(core-reach)*j/3,lane)));
    trait.push(ribbon ? 1 : 0,ribbon ? .5+.9*random() : 1.1+8.4*random()**1.7,random(),random());
  }
  return Object.entries({path,ground,trait}).map(([name,values]) => [name,new THREE.InstancedBufferAttribute(new Float32Array(values),4)]);
}

export function chaff(uniforms,wind) {
  const corners = new THREE.Float32BufferAttribute([-1,-1,0,1,-1,0,-1,1,0,1,1,0],3), flight = lanes();
  const material = new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true,
    vertexShader:wind+fieldPerspective+`
      attribute vec4 path,ground,trait;
      varying vec2 film;
      varying vec4 tint;
      varying float ribbon;
      vec3 course(float u,float lift){
        float r=mix(path.x,${core.toFixed(1)},u),angle=path.y+${inflowTwist}*log(r);
        float k=3.*u;
        float floor_=k<1. ? mix(ground.x,ground.y,k) : k<2. ? mix(ground.y,ground.z,k-1.) : mix(ground.z,ground.w,k-2.);
        return vec3(${funnelFoot[0].toFixed(1)}+r*sin(angle),floor_+lift,${funnelFoot[1].toFixed(1)}+r*cos(angle));
      }
      void main(){
        ribbon=trait.x;
        film=position.xy;
        float u=fract(seconds/path.z+path.w),unit=length(modelViewMatrix[0].xyz);
        vec4 near=modelViewMatrix[3];
        float shown=smoothstep(0.,.07,u)*(1.-smoothstep(.9,1.,u));
        if(shown<=0. || (ribbon<.5 && trait.w>unit*unit/dot(near.xyz,near.xyz)*${density}.)){
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        float bob=seconds*(2.1+2.3*trait.z)+trait.w*40.;
        float lift=trait.y+(ribbon>.5 ? .22*sin(bob) : .7*sin(bob)+7.*smoothstep(.74,1.,u));
        vec3 at=course(u,lift),ahead=course(u+.02,lift);
        vec3 gust=windAt(at.xz,seconds);
        vec3 along=normalize(ahead-at);
        float size;
        if(ribbon<.5){
          along=normalize(along+vec3(.42*sin(bob*2.7),.5*cos(bob*3.4),.42*cos(bob*2.2)));
          size=.34+.36*trait.z;
        }else size=5.+4.*trait.z;
        vec3 tip=at+along*size,foot=at-along*size;
        vec4 front=modelViewMatrix*(vec4(tip,1.)+distanceShift(tip.xz)),back=modelViewMatrix*(vec4(foot,1.)+distanceShift(foot.xz));
        vec3 eye=front.xyz/front.w;
        float range=length(eye);
        float width=ribbon<.5 ? clamp((.085+.06*trait.w)*unit,range*.00018,range*.0005) : (.42+.3*trait.w)*unit;
        vec4 view=mix(back,front,film.y*.5+.5);
        view.xyz+=normalize(cross(eye,back.xyz/back.w-eye)+vec3(1e-5,0.,0.))*(film.x*width*view.w);
        float sun=sunbreak(at.xz,seconds)*shadow(at.xz,at.y);
        tint=ribbon<.5 ? vec4(mix(vec3(.62,.29,.06),vec3(1.9,1.13,.38),clamp(.24+.76*sun,0.,1.)),.96*shown)
          : vec4(mix(vec3(.38,.23,.12),vec3(.92,.57,.25),sun),(.1+.15*gust.z)*shown);
        tint.rgb+=vec3(.09,.15,.24)*stormLight(seconds);
        gl_Position=projectionMatrix*view;
      }
    `,
    fragmentShader:`
      uniform sampler2D grainMap;
      varying vec2 film;
      varying vec4 tint;
      varying float ribbon;
      void main(){
        float mask;
        if(ribbon<.5) mask=(1.-smoothstep(.62,1.,abs(film.x)))*(1.-smoothstep(.84,1.,abs(film.y)));
        else{
          float body=1.-film.x*film.x,ends=1.-film.y*film.y;
          mask=body*body*ends*(.35+.95*texture2D(grainMap,vec2(film.y*.021,film.x*.0043)+tint.a).r);
        }
        gl_FragColor=vec4(tint.rgb,tint.a*mask);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  function films(from,to,order) {
    const geometry = new THREE.InstancedBufferGeometry();
    geometry.setAttribute('position',corners);
    geometry.setIndex([0,1,2,2,1,3]);
    for (const [name,attribute] of flight) geometry.setAttribute(name,instanceRange(attribute,from,to));
    geometry.instanceCount = to-from;
    const mesh = new THREE.Mesh(geometry,material);
    mesh.frustumCulled = false;
    mesh.renderOrder = order;
    return mesh;
  }
  return {straw:films(0,straws,4),dust:films(straws,straws+ribbons,layers.dust)};
}
