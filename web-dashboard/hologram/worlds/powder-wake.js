import * as THREE from 'three';
import { cabinX, cabinZ } from './snow-clearing.js';
import { stationX, stationZ } from './lift-clock.js';

const { sin,cos,max,abs } = Math;

function crosses(x,z,dx,dz,rx,rz) {
  return abs(x+.5*dx)<rx+.5*abs(dx) && abs(z+.5*dz)<rz+.5*abs(dz)
    && abs(x*dz-z*dx)<rx*abs(dz)+rz*abs(dx);
}

export function rotorTracks(circuit,ground,random) {
  const positions=[], beds=[], bursts=[], arcs=[];
  const aircraft=new THREE.Vector3(), axis=new THREE.Vector3();
  const rate=22;
  for(let i=0;i<circuit.period*rate;i++) {
    const time=(i+.78*random())/rate;
    axis.setFromMatrixColumn(circuit.pose(time,aircraft),1);
    if (aircraft.z<14 || aircraft.y>24) continue;
    const height=aircraft.y-ground(aircraft.x,aircraft.z);
    const cx=aircraft.x-height*axis.x/axis.y, cz=aircraft.z-height*axis.z/axis.y;
    const phase=i*2.4+random()*.7;
    const radius=2.4+3.6*random();
    for(let j=0;j<5;j++) {
      const angle=phase+.34*(random()-.5);
      const u=cos(angle),v=sin(angle),reach=radius+.87*(random()-.5);
      const x=cx+u*reach,z=cz+v*reach;
      const y=ground(x,z),layer=ground(x,z,true),drop=aircraft.y-y;
      if (z<16 || drop>18 || drop<3.5 || layer<.066) continue;
      const dust=random(), flight=.52+.91*dust+.38*random();
      const speed=2.7+1.97*random();
      const dx=flight*(speed*(u-.31*v)+.82);
      const dz=flight*(speed*(v+.31*u)-.17);
      const floor=ground(x+dx,z+dz),cap=ground(x+dx,z+dz,true);
      if (abs(floor-y)>3.6 || cap<.04) continue;
      if (crosses(x-cabinX-1,z-cabinZ-.66,dx,dz,5.35,4.53)) continue;
      if (crosses(x-stationX-2.62,z-stationZ+.72,dx,dz,1.92,2.45)) continue;
      if (ground.ice.some(piece=>{
        const {u,v,width,reach}=piece;
        const sx=x-piece.x,sz=z-piece.z;
        return crosses(sx*u+sz*v,sz*u-sx*v,dx*u+dz*v,dz*u-dx*v,width*.5+.32,reach*1.51);
      })) continue;
      let lift=.27+.88*dust+.64*random();
      ground.traverse(x,z,dx,dz,t=>{
        if (t<1e-7 || t>1-1e-7) return;
        const px=x+dx*t,pz=z+dz*t;
        const obstruction=ground(px,pz)-y-(floor-y)*t;
        const burial=ground(px,pz,true)-layer-(cap-layer)*t;
        lift=max(lift,.08+(obstruction+max(0,burial))/(4*t*(1-t)));
      });
      if (lift>2.48) continue;
      positions.push(x,y,z);
      beds.push(x+dx,floor,z+dz,cap);
      bursts.push(time,drop*(.027+.012*random()),flight,dust);
      arcs.push(layer,lift,drop,random());
    }
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('bed',new THREE.Float32BufferAttribute(beds,4));
  geometry.setAttribute('burst',new THREE.Float32BufferAttribute(bursts,4));
  geometry.setAttribute('arc',new THREE.Float32BufferAttribute(arcs,4));
  geometry.setIndex(Array.from({length:positions.length/3},(_,i)=>i));
  return geometry;
}

export function rotorPowder(uniforms,geometry,period) {
  const pixels={value:1600};
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,pixels,period:{value:period}},
    transparent:true, depthWrite:false,
    vertexShader:`
      attribute vec4 bed,burst,arc;
      uniform float clock,period,buildup,reveal,pixels;
      uniform vec4 air[4];
      varying vec4 powder;
      void main(){
        float elapsed=mod(clock-burst.x-burst.y,period);
        float t=elapsed/burst.z;
        if (t>=1. || air[2].w<.5 || reveal<.64) {
          gl_Position=vec4(2.,2.,2.,1.);
          gl_PointSize=1.;
          powder=vec4(0.);
          return;
        }
        float dust=smoothstep(.25,.84,burst.w);
        float travel=t*(1.+.44*(1.-t));
        vec3 p=mix(position,bed.xyz,travel);
        p.y+=mix(arc.x,bed.w,travel)*buildup+arc.y*4.*travel*(1.-travel);
        float fall=arc.z+position.y*(1.-air[3].x)-arc.x*buildup*air[3].x-air[3].y;
        float pressure=1.-smoothstep(8.,18.,fall);
        float fade=smoothstep(0.,.12,t)*(1.-smoothstep(.29,1.,t));
        float load=(.61+.39*buildup)*smoothstep(.055,.34,arc.x);
        float alpha=load*fade*pressure*mix(.96,.42,dust)*smoothstep(.64,.94,reveal);
        vec3 toLight=vec3(p.x,p.y*air[3].x+air[3].y,p.z)-air[0].xyz
          -(3.108*air[1].xyz-.551*air[2].xyz)*air[0].w;
        float lamp=smoothstep(.89,.99,dot(normalize(toLight),.512*air[1].xyz-.859*air[2].xyz));
        powder=vec4(alpha,dust,arc.w+elapsed*.45,lamp);
        float width=mix(.22+.19*arc.w,(.84+.76*arc.w)*(.59+1.72*t),dust);
        vec4 view=modelViewMatrix*vec4(p,1.);
        gl_PointSize=clamp(.5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz)
          *width/max(1.,-view.z),1.3,64.);
        gl_Position=projectionMatrix*view;
      }
    `,
    fragmentShader:`
      varying vec4 powder;
      void main(){
        vec2 q=gl_PointCoord*2.-1.;
        float d=dot(q,q);
        float tuft=sin(5.*q.x+13.*powder.z)*sin(7.*q.y-4.*powder.z);
        float soft=1.-smoothstep(.22-.18*powder.y,1.,d+.135*d*tuft);
        vec3 ice=mix(vec3(1.91,1.65,1.39),vec3(.43,.68,1.16),smoothstep(-.51,.67,q.y+.32*q.x));
        ice+=powder.w*vec3(.84,.57,.2);
        gl_FragColor=vec4(ice,powder.x*soft*(.84+.16*tuft));
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `
  });
  const wake=new THREE.Points(geometry,material);
  const viewport=new THREE.Vector4();
  wake.onBeforeRender=renderer=>{pixels.value=renderer.getCurrentViewport(viewport).w;};
  wake.frustumCulled=false;
  const {burst}=geometry.attributes;
  const frames=new Uint8Array(period*8);
  for (let i=0;i<burst.count;i++) {
    const t=burst.getX(i)+burst.getY(i);
    const end=8*(t+burst.getZ(i));
    for (let slot=Math.floor(8*t);slot<=end;slot++) frames[slot%frames.length]=1;
  }
  function update(seconds) {
    const slot=Math.floor(8*seconds)%frames.length;
    wake.visible=uniforms.air.value[2].w>0 && frames[(slot+frames.length)%frames.length]===1;
  }
  update(0);
  return {mesh:wake,update};
}
