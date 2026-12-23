import * as THREE from 'three';
import { instanceRange, layers } from './crossing.js';

const droplets = 3;
const density = 24000;

export const splashGround = `
  bool onGround() { return position.z>.5; }
  bool splashes(float level,bool landed) { return landed ? onGround()==(level<.05) : !onGround(); }
`;

export const eyeRoom = `
  float eyeRoom(vec3 view) { return smoothstep(.2,.45,length(view)/length(cameraPosition)); }
`;

export function columns({left,right,back,front},{stride=1,lean,reach,storeys}) {
  let seed = 90211;
  const random = () => (seed = seed*16807%2147483647)/2147483647;
  const [east,south] = lean.map(slope=>slope*reach);
  const crosses = (at,low,high,shift,storey) => {
    const foot = at+shift*storey, head = foot+shift;
    return Math.min(foot,head)<=high && Math.max(foot,head)>=low;
  };
  const cells = [], upwind = (edge,shift,side) => edge-side*Math.max(0,side*shift)*storeys;
  for (let x=Math.floor(upwind(left,east,1)); x<=upwind(right,east,-1); x+=stride) {
    for (let z=Math.floor(upwind(back,south,1)); z<=upwind(front,south,-1); z+=stride) {
      const cell = {x:x+Math.floor(random()*stride),z:z+Math.floor(random()*stride),rank:random()};
      cell.storeys = Array.from({length:storeys},(_,i)=>i)
        .filter(i=>crosses(cell.x,left,right,east,i) && crosses(cell.z,back,front,south,i));
      if (cell.storeys.length) cells.push(cell);
    }
  }
  return cells;
}

export function raindrops({field,stride,lean,storeys,runoff=[],reach,rules,place,uniforms,finish}) {
  const falls = [
    ...columns(field,{stride,lean,reach,storeys}).map(cell=>({...cell,source:[0,0,0,0]})),
    ...runoff.map((p,i)=>({x:i%7*11+.5,z:Math.floor(i/7)*13+.5,rank:0,storeys:[0],source:[...p,1]})),
  ];
  const aloft = falls.flatMap(fall=>fall.storeys.map(storey=>[fall,-storey]));
  const landing = falls.filter(fall=>fall.storeys.includes(0)).flatMap(fall=>Array.from({length:droplets},(_,i)=>[fall,i+1]));
  const parts = [...aloft,...landing];
  const site = new THREE.InstancedBufferAttribute(new Float32Array(parts.flatMap(([{x,z,rank},part])=>[x,z,part,rank])),4);
  const spring = new THREE.InstancedBufferAttribute(new Float32Array(parts.flatMap(([{source}])=>source)),4);
  const material = new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true,
    vertexShader:`
      ${rules}
      ${splashGround}
      ${eyeRoom}
      attribute vec4 site;
      attribute vec4 spring;
      varying vec2 film;
      varying vec4 tint;
      varying float falling;
      void main(){
        float unit=length(modelViewMatrix[0].xyz);
        vec4 ground=modelViewMatrix*vec4(site.x*1.6,0.,site.y*1.6,1.);
        if(site.w>unit*unit/dot(ground.xyz,ground.xyz)*${density}.) {
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        vec3 seed=dropSeed(site.xy);
        float phase=dropPhase(site.xy),turn=fract(phase),storey=max(0.,-site.z);
        bool runs=spring.w>0.;
        falling=1.-step(.5,site.z);
        float visit=floor(phase)+falling*(1.+storey);
        film=position.xy;
        vec2 target=runs ? spring.xz : dropTarget(site.xy,visit);
        float level=dropLevel(target),opacity;
        if(!splashes(level,falling<.5)){
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        vec3 at;
        vec4 view;
        if(falling>0.){
          float swell=1.,span=1.7+1.5*seed.y;
          vec3 slant=vec3(0.,1.,0.);
          if(runs){
            float fall=max(0.,turn-.44)/.56;
            swell=mix(.35,1.,smoothstep(0.,.4,turn));
            span*=.17+.6*fall;
            at=vec3(target.x,mix(spring.y,level,fall*fall),target.y);
            opacity=.92*smoothstep(0.,.16,turn);
          }else{
            slant=dropSlant(target,seed.y);
            float pace=.88+.24*dropSeed(site.xy+visit*.83).x;
            at=vec3(target.x,level,target.y)+slant*((storey+1.-turn)*pace*${reach.toFixed(1)});
            opacity=(.66+.24*seed.z)*(storey<${(storeys-1).toFixed(1)} ? 1. : smoothstep(0.,.17,turn));
          }
          vec4 head=modelViewMatrix*${place('at')};
          vec3 from=head.xyz/head.w;
          float range=length(from),near=smoothstep(-42.,60.,(length(modelViewMatrix[3].xyz)-range)/unit);
          float natural=(.13+.06*seed.y)*mix(.72,1.34,near)*swell*unit;
          float radius=clamp(natural,range*.00018,range*mix(.0004,.00082,near));
          vec4 tail=modelViewMatrix*${place('at+normalize(slant)*(span*min(1.,1.5*radius/natural))')};
          opacity*=mix(.74,1.,near)*eyeRoom(from);
          view=mix(head,tail,film.y*.5+.5);
          view.xyz+=normalize(cross(from,tail.xyz/tail.w)+vec3(1e-5,0.,0.))*(film.x*radius*view.w);
        }else{
          float since=turn/dropRate(site.xy);
          vec3 toss=dropSeed(site.xy+vec2(site.z*7.31,visit*.37));
          float angle=2.0944*site.z+2.4*toss.x,rise=(5.8+4.2*toss.y)*since-21.*since*since,out_=(2.1+2.3*toss.z)*since;
          at=vec3(target.x+out_*cos(angle),level+.08+rise,target.y+out_*sin(angle));
          opacity=.74*(1.-smoothstep(.2,.38,since))*step(0.,rise);
          view=modelViewMatrix*${place('at')};
          view.xy+=film*(clamp((.055+.045*toss.x)*unit,0.,-view.z/view.w*.0004)*view.w);
        }
        if(opacity<=0.){
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        tint=vec4(dropLight(at),opacity);
        gl_Position=projectionMatrix*view;
        gl_Position.z=mix(gl_Position.z,gl_Position.w,dropCover(at));
      }
    `,
    fragmentShader:`
      varying vec2 film;
      varying vec4 tint;
      varying float falling;
      void main(){
        float mask,glint;
        if(falling>.5){
          float y=film.y*.5+.5,x=abs(film.x);
          float width=sqrt(smoothstep(0.,.15,y))*mix(1.,.2,smoothstep(.2,1.,y));
          glint=1.-smoothstep(.1,.72,length(vec2(film.x+.24,(y-.14)*6.)));
          mask=step(y,1.)*(1.-smoothstep(.45*width,max(.01,width),x))*(1.-.92*smoothstep(.2,1.,y))*(.46+.54*glint);
        }else{
          float r=length(film);
          mask=1.-smoothstep(.46,1.,r);
          glint=1.-smoothstep(0.,.6,r);
        }
        gl_FragColor=vec4(tint.rgb*(.94+1.35*glint),tint.a*mask);
        ${finish}
      }
    `,
  });
  function sheet(ground,from,order) {
    const geometry = new THREE.InstancedBufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute([-1.7321,-1,ground,1.7321,-1,ground,0,2,ground],3));
    geometry.setIndex([0,1,2]);
    geometry.setAttribute('site',instanceRange(site,from,parts.length));
    geometry.setAttribute('spring',instanceRange(spring,from,parts.length));
    geometry.instanceCount = parts.length-from;
    const mesh = new THREE.Mesh(geometry,material);
    mesh.frustumCulled = false;
    mesh.renderOrder = order;
    return mesh;
  }
  return {
    drops:sheet(0,0,5),
    splashes:sheet(1,aloft.length,layers.held),
  };
}
