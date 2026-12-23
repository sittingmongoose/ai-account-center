import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { gardens, banks } from './cove-tidepools.js';
import { artwork } from './artwork.js';
import { architecture } from './architecture.js';

const { sin, cos, PI } = Math;
const shared = `
  uniform float seconds, flare, flash, reveal, horizon;
  uniform vec3 eye;
  varying vec3 p, n;
  varying vec4 detail;
`;

function batch() {
  const positions = [], marks = [], indices = [], expansion = [];
  function point(x,y,z,...mark) {
    positions.push(x,y,z);
    marks.push(...mark);
    return positions.length/3-1;
  }
  function band(a,b,count) {
    for (let i=0;i<count;i++) {
      const j=(i+1)%count;
      indices.push(a+i,b+i,a+j,a+j,b+i,b+j);
    }
  }
  function cap(start,center,count) {
    for (let i=0;i<count;i++) indices.push(start+i,center,start+(i+1)%count);
  }
  function build(route) {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    geometry.setAttribute('mark',new THREE.Float32BufferAttribute(marks,4));
    if (route) {
      geometry.setAttribute('route',new THREE.Float32BufferAttribute(route,4));
    } else {
      geometry.setAttribute('expansion',new THREE.Float32BufferAttribute(expansion,2));
    }
    geometry.setIndex(indices);
    geometry.computeVertexNormals();
    return geometry;
  }
  return {point,band,cap,indices,build,expansion};
}

function mount(root,light,name,geometry,motion,pigment,bounce='') {
  geometry.boundingSphere = new THREE.Sphere(new THREE.Vector3(),geometry.attributes.route ? 68 : 94);
  const material = new THREE.ShaderMaterial({
    uniforms:{...light}, side:THREE.DoubleSide,
    vertexShader:shared+`
        attribute vec4 mark;
        ${motion}
        void main() {
          pose();
          vec2 swell=p.xz*vec2(2.5,3.8)+seconds*vec2(.96,-1.33);
          p.xz+=.017*(-p.y)*sin(swell+sin(swell.yx));
          gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
        }
      `,
    fragmentShader:shared+`
        ${pigment}
        void main() {
          vec3 view=normalize(eye-p);
          vec3 N=normalize(n);
          if(dot(N,view)<0.) N=-N;
          vec3 base=albedo();
          vec3 sun=normalize(vec3(-.28,.74,-.62));
          vec2 q=(p.xz-.45*p.y)*3.8+.42*N.xz;
          q+=sin(q.yx*.79+seconds*vec2(.74,-.63));
          float ray=sin(q.x+seconds*.67)+cos(q.y-seconds*.84)+.55*sin(1.34*(q.x+q.y));
          float net=1.-smoothstep(.03,.18+fwidth(ray)*.34,abs(ray));
          float sky=.48+.5*N.y;
          float beam=max(0.,dot(N,sun));
          float rim=1.-max(0.,dot(view,N));
          float gloss=pow(max(0.,dot(N,normalize(view+sun))),24.);
          vec3 lit=base*(vec3(.38,.65,.77)*sky+vec3(1.,.81,.52)*beam*(.64+.33*flare));
          lit+=vec3(1.,.79,.41)*(gloss*.27+rim*rim*beam*.175+net*sky*.103);
          lit+=base*net*sky*.71+flash*vec3(.18,.27,.41);
          float depth=clamp(-p.y*.48,0.,1.);
          float contact=1.-smoothstep(.67,1.,depth);
          lit*=mix(vec3(.86,.94,.99),vec3(.29,.67,.74),depth*depth)*(.19+.81*contact);
          ${bounce}
          lit+=vec3(.001,.026,.037)*depth;
          lit=mix(lit,vec3(.004,.094,.13),depth*(1.-max(0.,view.y))*.49);
          gl_FragColor=vec4(lit*reveal,1.);
          #include <tonemapping_fragment>
          #include <colorspace_fragment>
        }
      `
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.name=name;
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  root.add(mesh);
}

const current = `
  attribute vec2 expansion;
  void pose() {
    p=position;
    n=normal;
    if(horizon>.3) {
      p.xz+=expansion;
      if(dot(expansion,expansion)>0.) n.y*=1.74;
    }
    detail=mark;
    vec2 phase=seconds*vec2(1.63,1.27)+p.zx*1.7+p.y*2.;
    p.xz+=mark.w*sin(phase+sin(phase.yx*.58));
  }
`;
const polyps = `
  vec3 albedo() {
    vec3 q=p*vec3(19.,27.,23.);
    float pores=dot(sin(q),cos(q.yzx*.7));
    float grain=1.-smoothstep(1.,5.,length(fwidth(q)));
    float bud=smoothstep(.93,1.84,pores)*grain;
    vec3 color=detail.rgb*(.83+grain*.18*pores);
    return mix(color,vec3(.93,.58,.27),.36*bud);
  }
`;

const palette=[[1.35,.053,.12],[1.39,.47,.049],[.32,.062,.56],[.056,.54,.33],[1.27,.121,.34],[.79,.58,.081]];

function garden(mesh,x,z,index,random,bank) {
  const {point,band,cap}=mesh;
  const turn=(random()-.5)*.85;
  const mirror=index%2 ? -1 : 1;
  function vertex(u,h,v,rgb,value,sway=0) {
    const dx=mirror*(u*cos(turn)-v*sin(turn)), dz=v*cos(turn)+u*sin(turn);
    if(bank) mesh.expansion.push(bank[0]-x+.74*dx,bank[1]-z+.74*dz);
    else mesh.expansion.push(0,0);
    return point(x+dx,h-2.1,z+dz,rgb[0]*value,rgb[1]*value,rgb[2]*value,sway);
  }
  function mound(u,v,r,h) {
    const stone=[.061+random()*.062,.104,.069];
    let last;
    for (const [y,width,light] of [[-.065,1,.26],[h*.73,.89,.66],[h,.54,1.35]]) {
      let start;
      for(let i=0;i<6;i++) {
        const a=i*2*PI/6+.37*y, size=r*width*(.79+.28*random());
        const k=vertex(u+size*cos(a),y*(.84+random()*.19),v+.84*size*sin(a),stone,light*(.63+random()*.7));
        if(!i) start=k;
      }
      if(last!==undefined) band(last,start,6);
      last=start;
    }
    cap(last,vertex(u,h*1.04,v,stone,1.45),6);
  }
  const smoothGrowth=h=>Math.min(1,Math.max(0,h-.32));
  function stem(path,color,sway,sides=4) {
    let last;
    for(let j=0;j<path.length;j++) {
      const [u,h,v,r,light]=path[j];
      let start;
      for(let i=0;i<sides;i++) {
        const a=i*2*PI/sides;
        const k=vertex(u+r*cos(a),h,v+r*sin(a),color,light,sway*smoothGrowth(h));
        if(!i) start=k;
      }
      if(j) band(last,start,sides);
      last=start;
    }
    const [u,h,v,r,light]=path.at(-1);
    cap(last,vertex(u,h+r,v,color,light*1.3,sway*smoothGrowth(h+r)),sides);
  }

  function plate(u,v,h,width,color,a) {
    const center=vertex(u,h-.17,v,color,.29);
    let last;
    for(const t of [.81,1]) {
      let start;
      for(let i=0;i<12;i++) {
        const b=i*PI/6, r=width*t*(1+.14*sin(5*b+a)+.08*cos(3*b));
        const y=h+t*(.12*cos(b-a)-.095*sin(b)+.04*sin(6*b+a))-.15*(1-t);
        const k=vertex(u+r*cos(b),y,v+.81*r*sin(b),color,t===1?1.92:.68);
        if(!i) start=k;
      }
      if(last===undefined) cap(start,center,12);
      else band(last,start,12);
      last=start;
    }
  }
  if(bank) {
    mound(0,0,2.54,.97);
    mound(-1.61,.31,1.43,.69);
    mound(1.36,-.36,1.28,.84);
    for(let j=0;j<4;j++) {
      const a=j*2.4+index, u=1.24+.65*cos(a), v=.58*sin(a), h=.71+j*.136;
      const color=palette[(index+3)%6];
      stem([[u,-.02,v,.17,.19],[u,h-.115,v,.105,.57]],color,0,3);
      plate(u,v,h,.63+random()*.52,color,a);
    }
    const coral=palette[index%6];
    for(let j=0;j<8;j++) {
      const a=j*2.4, reach=.27+Math.sqrt(j/8)*.89;
      const dx=reach*cos(a), dz=reach*sin(a), u=dx-.66, h=1.83-reach*.36+random()*.17;
      stem([[-.66+.41*dx,.44,.36*dz,.18,.34],[u,h-.18,dz,.096,1.1],
        [u+.11*cos(a),h,dz+.12*sin(a),.06,1.79]],coral,.022,3);
      for(const side of [-1,1]) {
        stem([[u-.12*dx,h-.37,.87*dz,.076,.74],
          [u+.27*side*sin(a),h-.053,dz+.27*side*cos(a),.059,1.54]],coral,.024,3);
      }
    }
    return;
  }
  mound(0,0,1.12,.84);
  for(let i=0;i<7;i++) {
    const a=i*2*PI/7;
    mound(1.11*cos(a),.82*sin(a),.48+random()*.33,.38+random()*.29);
  }
  const fan=palette[[0,4,2,1,0,4][index]];
  let previous;
  for(let i=-4;i<=4;i++) {
    const d=i*.26, h=1.94-.42*d*d-random()*.13, v=-.36+.17*sin(i*1.4);
    stem([[0,.55,-.25,.107,.32],[d*.52,1.09,v,.062,.72],[d*.86,h-.22,v,.037,1],[d,h,v+.04,.022,1.7]],fan,.044);
    const web=[];
    for(const t of i===-4?[.32]:[.32,.81]) {
      const u=d*(.52+.34*t), y=1.09+(h-1.31)*t;
      const start=vertex(u,y-.023,v-.015,fan,.86,.044*smoothGrowth(y));
      vertex(u,y+.024,v-.015,fan,1.36,.044*smoothGrowth(y));
      vertex(u,y,v+.021,fan,1.07,.044*smoothGrowth(y));
      if(previous && (web.length===0||i%2===0)) band(previous[web.length],start,3);
      web.push(start);
    }
    previous=web;
    for(let j=0;j<2;j++) {
      const t=j*.38, u=d*(.52+.34*t), y=1.09+(h-1.31)*t, dir=j%2?1:-1;
      stem([[u,y,v,.036,.72],[u+dir*.13+d*.06,y+.11,v+.04*dir,.026,1.23],
        [u+dir*.16+d*.07,y+.19+random()*.07,v,.016,1.92]],fan,.044,3);
    }
  }
  for(const side of [-1,1]) {
    const color=palette[(index+(side<0?1:4))%6];
    const center=side*.85;
    for(let i=0;i<5;i++) {
      const a=i*2*PI/5, u=center+.34*cos(a), v=.2+.34*sin(a), h=.76+random()*.43;
      stem([[center,.19,.2,.11,.32],[u,h,v,.077,.98],[u+.05*cos(a),h+.21,v+.05*sin(a),.038,1.8]],color,.007);
      for(let j=-1;j<=1;j+=2) {
        const b=a+j*1.64;
        stem([[u,h-.065,v,.052,.83],[u+.15*cos(b),h+.078+random()*.16,v+.15*sin(b),.031,1.93]],color,.008,3);
      }
    }
  }
  for(let j=0;j<5;j++) {
    const a=j*2.4, u=.59*cos(a)-.25, v=.55+.37*sin(a), h=.47+j*.117;
    const width=.36+random()*.31, color=palette[(index+3+j%2*2)%6];
    stem([[u,-.02,v,.105,.21],[u,h-.115,v,.076,.51]],color,0,3);
    plate(u,v,h,width,color,a);
  }
  for(const side of [-1,1]) {
    const color=palette[(index+(side>0?2:5))%6];
    for(let j=0;j<7;j++) {
      const a=j*2.4, reach=.39*Math.sqrt(j/7), u=side*1.07, v=.72;
      const dx=reach*cos(a), dz=reach*sin(a), h=.85+random()*.155-reach*.48;
      stem([[u+dx*.35,-.024,v+dz*.35,.059,.26],[u+dx*.65,h-.2,v+dz*.65,.045,.8],
        [u+dx,h-.07,v+dz,.028,1.12],[u+dx+.035,h,v+dz,.05,2.15]],color,.084,3);
    }
  }
}

function colonies() {
  let seed=3277;
  const random=()=>((seed=Math.imul(1664525,seed)+1013904223>>>0)/4294967296);
  const reef=batch(), fish=batch();
  for(const [i,[x,z]] of gardens.entries()) {
    garden(reef,x,z,i,random);
  }
  for(const [x,z,u,v,color] of banks) {
    garden(reef,x,z,color,random,[u,v]);
  }
  return [reef.build(),fish.build(artwork.fish.populateSchools(fish,random))];
}

export function coveCorals(kit,light) {
  const get=scenerySet('corals',colonies);
  mount(kit.root,light,'Cove coral gardens',get(0),current,polyps);
  mount(kit.root,light,'Cove reef fish',get(1),artwork.fish.swim,artwork.fish.scales);
  artwork.spottedRay(architecture,kit,light,mount);
}
