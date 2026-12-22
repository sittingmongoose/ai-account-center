import * as THREE from 'three';
import { scenery } from './scenery.js';
import { groundHeight } from './farm-relief.js';
import { fieldPerspective } from './farm-light.js';

const startX=-33.4, spacing=3.64, bays=7;
const railZ=x=>51.5+.114*(x+19);
const rolls = [
  [-38.1,24.8,.88,-.34], [-35.5,24.2,.97,-.41], [-32.7,25.2,1.04,-.42],
  [23.9,31.6,.9,.65], [24.8,34.7,.84,.57],
  [-15.9,43.5,1.16,-.83], [-12.9,44.2,1.23,-.72], [-10.1,46.4,1.08,-.86],
];

export function harvestGap(x,z) {
  const outside=Math.max(startX-x,x-startX-bays*spacing,0);
  let gap=Math.min(3,Math.hypot(outside,z-railZ(x))-.31);
  for(const [cx,cz,r] of rolls) {
    const u=x-cx, v=z-cz;
    if(Math.abs(u)<5 && Math.abs(v)<5) gap=Math.min(gap,Math.hypot(u,v)-1.36*r);
  }
  return THREE.MathUtils.smoothstep(gap,0,1.77);
}

function cast(rolls) {
  return rolls.map(([x,z,r])=>
    `    shade=min(shade,strawCast((p-vec2(${x},${z}))/${r}));`).join('\n');
}

export const harvestShade = `
  float strawCast(vec2 q) {
    float reach=clamp(dot(q,vec2(.396,.198)),0.,1.68);
    float face=length(q-reach*vec2(2.02,1.01));
    return (1.-.73*(1.-smoothstep(.46,1.53,length(q))))*(1.-.49*(1.-smoothstep(.91,1.74,face)));
  }
  float strawShadow(vec2 p) {
    float shade=1.;
    if (abs(p.x+32.5)<8.5 && abs(p.y-25.)<6.){
${cast(rolls.slice(0,3))}
    } else if (abs(p.x-25.)<5. && abs(p.y-33.)<6.){
${cast(rolls.slice(3,5))}
    } else if (abs(p.x+11.)<9. && abs(p.y-45.)<7.) {
${cast(rolls.slice(5))}
    }
    if(abs(p.x+19.)<15.5 && abs(p.y-51.5)<4.){
      float crossbar=p.y-51.5-.114*(p.x+19.);
      float reach=clamp(crossbar/.63,0.,1.42);
      float along=p.x-(${startX})-1.64*reach;
      float end=max(-along,along-${bays*spacing});
      float post=abs(fract(along/${spacing}+.5)-.5)*${spacing};
      float rail=min(abs(reach-.44),abs(reach-1.03));
      float slats=1.-smoothstep(.052,.35,min(post,rail));
      float penumbra=smoothstep(-.19,.03,crossbar)*(1.-smoothstep(.86,1.21,crossbar));
      float edge=1.-smoothstep(.04,.47,end);
      shade*=1.-edge*(.48*penumbra*slats+.22*(1.-smoothstep(.02,.57,abs(crossbar))));
    }
    return shade;
  }
`;

function trackBend(z) {
  return 17.6+6.8*Math.cos((z-9)*.094)-.391*(z-8)+1.14*Math.sin(.238*z);
}

function harvestGeometry() {
  const positions=[], samples=[], indices=[];
  function vertex(x,y,z,u,v,w,id) {
    positions.push(x,y,z);
    samples.push(u,v,w,id);
    return positions.length/3-1;
  }
  function strip(i,j) {
    indices.push(i,j,i+1,j,j+1,i+1);
  }
  const sides=12;
  for(const [cx,cz,r,a] of rolls) {
    const cs=Math.cos(a), sn=Math.sin(a);
    const rise=groundHeight(cx+cs*r,cz+sn*r)-groundHeight(cx-cs*r,cz-sn*r);
    const axis=new THREE.Vector3(cs,rise/(2*r),sn).normalize();
    const lateral=new THREE.Vector3(-sn,0,cs);
    const up=new THREE.Vector3().crossVectors(lateral,axis);
    const first=positions.length/3;
    let floor=-Infinity;
    function point(d,u,v){
      const pos=new THREE.Vector3(cx,0,cz);
      pos.addScaledVector(axis,d*r).addScaledVector(lateral,u*r).addScaledVector(up,v*r);
      floor=Math.max(floor,groundHeight(pos.x,pos.z)-pos.y);
      return pos;
    }
    for(const [d,rim] of [[-1.09,.88],[-.98,1],[.98,1],[1.09,.88]]) {
      for(let k=0;k<=sides;k++) {
        const angle=k*2*Math.PI/sides;
        const u=rim*Math.sin(angle), v=-rim*Math.cos(angle);
        const {x,y,z}=point(d,u,v);
        vertex(x,y,z,d,u,v,1);
      }
    }
    point(0,0,-1);
    for(let j=0;j<3;j++) {
      const start=first+j*(sides+1);
      for(let i=start;i<start+sides;i++) strip(i,i+sides+1);
    }
    for(const [sign,row] of [[-1,0],[1,3]]) {
      const {x,y,z}=point(sign*1.09,0,0);
      const center=vertex(x,y,z,sign,0,0,2);
      const base=first+row*(sides+1);
      for(let k=0;k<=sides;k++) {
        const index=(base+k)*3, sample=(base+k)*4;
        const next=vertex(positions[index],positions[index+1],positions[index+2],sign,samples[sample+1],samples[sample+2],2);
        if(k) indices.push(center,next-1,next);
      }
    }
    for(let i=3*first+1;i<positions.length;i+=3) positions[i]+=floor-.067;
  }
  function timber(a,b,width,depth,kind) {
    const origin=positions.length/3;
    const along=new THREE.Vector3().subVectors(b,a).normalize();
    const side=new THREE.Vector3(-.114,0,1).normalize();
    const across=new THREE.Vector3().crossVectors(side,along).normalize();
    for(const [end,p] of [a,b].entries())for(const [u,v] of [[-1,-1],[1,-1],[1,1],[-1,1]]) {
      const point=p.clone().addScaledVector(across,u*width).addScaledVector(side,v*depth);
      vertex(point.x,point.y,point.z,end,u,v,kind);
    }
    for(let j=0;j<4;j++) {
      const i=origin+j, next=origin+(j+1)%4;
      indices.push(i,next,i+4,next,next+4,i+4);
    }
    for(const i of [origin,origin+4]) indices.push(i,i+1,i+2,i+2,i+3,i);
  }
  let last;
  for(let i=0;i<=bays;i++){
    const x=startX+i*spacing, z=railZ(x);
    const floor=groundHeight(x,z);
    const at=h=>new THREE.Vector3(x,floor+h,z);
    const height=1.39+.124*Math.cos(3.24*i);
    timber(at(-.17),at(height),.137,.138,5);
    if(last) {
      for(const y of [.44,1.03]) timber(last(y),at(y),.094,.087,6);
      if(i===bays||i===1) timber(last(i===1?.22:1.12),at(i===1?1.12:.22),.073,.055,7);
    }
    last=at;
  }
  const section=[[-1.83,-.19],[-1.52,.18],[-1.18,.06],[-.96,-.1],[-.6,.19],[0,.31],[.58,.17],[.91,-.12],[1.18,.086],[1.49,.2],[1.82,-.18]];
  let prev;
  for(let j=0;j<=47;j++) {
    const z=12+j*1.15;
    const mid=trackBend(z);
    const taper=THREE.MathUtils.smoothstep(j,0,5)*(1-THREE.MathUtils.smoothstep(j,41,47));
    const start=positions.length/3;
    for(const [offset,h] of section) {
      const x=mid+offset+.041*Math.sin(4.3*z+offset);
      const y=groundHeight(x,z)+taper*(h+.042*Math.sin(2.56*z+.85*offset))-.22*(1-taper);
      vertex(x,y,z,offset,z,h,3);
    }
    if(j) for(let i=0;i<section.length-1;i++) strip(prev+i,start+i);
    prev=start;
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('sheaf',new THREE.Float32BufferAttribute(samples,4));
  geometry.setIndex(indices);
  return geometry;
}

export function harvest(uniforms,wind) {
  const geometry=scenery('harvest',harvestGeometry);
  const material=new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,
    vertexShader:wind+fieldPerspective+`
      attribute vec4 sheaf;
      varying vec4 detail;
      varying vec3 field;
      varying float glow;
      void main(){
        detail=sheaf;
        field=position;
        glow=sunbreak(position.xz,seconds)*shadow(position.xz,position.y)+.62*stormLight(seconds);
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(position,1.)+distanceShift(position.xz));
      }
    `,
    fragmentShader:`
      uniform sampler2D grainMap;
      varying vec4 detail;
      varying vec3 field;
      varying float glow;
      void main(){
        vec3 normal=normalize(cross(dFdx(field),dFdy(field)));
        float key=max(dot(normal,vec3(-.79,.51,-.34)),0.);
        vec2 seed=field.xz+field.y*vec2(.863,.173);
        float flake=texture2D(grainMap,seed*.041).r;
        vec3 color;
        if(detail.w>4.5){
          float knots=texture2D(grainMap,vec2(detail.x*.035,(detail.y+.56*detail.z)*.179)+.026*field.xz).r;
          float fiber=.54*knots+.46*flake;
          float nail=length(vec2(min(detail.x,1.-detail.x)*3.6-.24,detail.y*.12));
          float buried=smoothstep(.03,.47,detail.x);
          float cap=smoothstep(.71,.75,detail.x);
          if(detail.w<5.5){
            color=mix(vec3(.085,.032,.016),vec3(.46,.202,.09),buried);
            color=mix(color,vec3(.97,.812,.59),cap);
          } else {
            color=detail.w<6.5 ? vec3(.64,.425,.237) : vec3(.57,.082,.032);
            color=mix(vec3(.078,.075,.066),color,smoothstep(.025,.052,nail));
          }
          color*=.38+fiber;
        } else if(detail.w>2.5){
          float turf=smoothstep(1.08,1.52,abs(detail.x))+.45*(1.-smoothstep(.28,.84,abs(detail.x)));
          float ridge=smoothstep(.1,.29,detail.z);
          color=mix(vec3(.32,.139,.046),vec3(.64,.348,.086),ridge);
          color=mix(color,vec3(.293,.238,.064),turf*.76);
          color*=.49+.65*flake+.18*texture2D(grainMap,seed*.128).r;
        } else {
          float end=step(1.5,detail.w);
          float a=atan(detail.y,detail.z+.0001);
          float radius=length(detail.yz);
          float fiber=mix(detail.x*6.+7.*detail.y+flake,20.*radius-a*.159, end);
          float twist=.5+.5*sin(6.2831853*fiber)*(1.-smoothstep(.14,.86,fwidth(fiber)));
          float rope=(1.-end)*(1.-smoothstep(.015,.046,abs(abs(detail.x)-.57)));
          float groove=1.-smoothstep(.02,.137,radius);
          color=mix(vec3(.282,.099,.018),vec3(1.18,.665,.174),.29+.31*flake+.21*twist+.08*end);
          color*=1.-.47*groove;
          color=mix(color,vec3(.056,.092,.047),rope);
          color*=.56+.44*smoothstep(-1.,.35,detail.z);
        }
        color*=vec3(.31,.33,.42)+glow*key*vec3(1.42,1.07,.72);
        gl_FragColor=vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh=new THREE.Mesh(geometry,material);
  mesh.frustumCulled=false;
  return mesh;
}
