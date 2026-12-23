import { prepareLayout } from './scene-view.js';
import { wardFalloff, wardStart } from './city-depth.js';
import { shaderFloat } from './motion-phase.js';
import { scenicDepth, scenicProfile } from './scenic-depth.js';
import { markChanged } from './changed-range.js';
const bearings=128;
export const cityStride=bearings+3;

function heading(x,z) {
  return Math.round(Math.atan2(z,x)*(bearings/(2*Math.PI)))&(bearings-1);
}

export function cityFaces(geometry,sites) {
  const {index:{array},attributes:{position:p}}=geometry;
  const cuts=new Uint16Array(cityStride*sites.length/9);
  const order=new array.constructor(array);
  const bins=Array.from({length:cityStride},()=>[]);
  for(let i=0,n=0;i<sites.length;i+=9,n+=cityStride) {
    const start=sites[i+4], end=sites[i+5];
    for(let j=start;j<end;j+=3) {
      const a=array[j],b=array[j+1],c=array[j+2];
      const x=p.getX(b)-p.getX(a),y=p.getY(b)-p.getY(a),z=p.getZ(b)-p.getZ(a);
      const u=p.getX(c)-p.getX(a),v=p.getY(c)-p.getY(a),w=p.getZ(c)-p.getZ(a);
      const nx=y*w-z*v,ny=z*u-x*w,nz=x*v-y*u;
      const bin=nx===0&&nz===0 ? (ny>0?0:cityStride-1) : ny===0 ? 2+heading(nx,nz) : 1;
      bins[bin].push(a,b,c);
    }
    let offset=0;
    for(let j=0;j<cityStride;j++) {
      const bin=bins[j];
      cuts[n+j]=offset;
      if(!bin.length) continue;
      order.set(bin,start+offset);
      offset+=bin.length;
      bin.length=0;
    }
  }
  return [order,cuts];
}

export function cityBlock(x,z,eye,grow) {
  const dx=eye.x-x, dz=eye.z-z;
  const r=dx*dx+dz*dz;
  if(r<4096*grow*grow) return -1;
  return heading(dx,dz)+(r<16641*grow*grow?bearings:0);
}

function cityRange(_,scene,camera) {
  const {geometry}=this;
  const {roof,end,street}=geometry.userData;
  if (camera.layers.isEnabled(2)) geometry.setDrawRange(roof,end-roof);
  else geometry.setDrawRange(0,street);
}

export function drawCity(lots,mesh,order,cuts,overhead) {
  const {geometry}=mesh, target=geometry.index.array;
  let cursor=0;
  function section(start,end) {
    return end>start ? order.subarray(start,end) : null;
  }
  function emit(indices) {
    if(!indices) return;
    target.set(indices,cursor);
    cursor+=indices.length;
  }
  for(const lot of lots) if(lot.visible) {
    const b=lot.bin, walls=lot.walls, start=walls[0];
    let faces=lot.faces;
    if(!faces || faces.order!==order || faces.cuts!==cuts) {
      faces=lot.faces={
        order,cuts,
        roof:section(start,start+cuts[b+1]),
        trim:section(start+cuts[b+1],start+cuts[b+2]),
        base:section(start+cuts[b+cityStride-1],walls[1]),
        detail:section(walls[1],walls[2]),
        regular:section(start,walls[1]),
        complete:section(start,walls[2]),
      };
    }
    if(lot.heading<0) continue;
    emit(faces.roof);
    if(faces.heading===lot.heading) continue;
    faces.heading=lot.heading;
    const spread=lot.heading<bearings?34:36;
    const first=(lot.heading-spread)&(bearings-1), last=(lot.heading+spread)&(bearings-1);
    const wraps=first>last;
    faces.front=section(start+cuts[b+2+(wraps?0:first)],start+cuts[b+3+last]);
    faces.wrapped=wraps ? section(start+cuts[b+2+first],start+cuts[b+cityStride-1]) : null;
  }
  const roof=cursor;
  for(const lot of lots) if(lot.visible) {
    const faces=lot.faces;
    if(lot.heading<0) {
      emit(lot.inspect?faces.complete:faces.regular);
      continue;
    }
    emit(faces.trim);
    emit(faces.front);
    emit(faces.wrapped);
    if(lot.inspect) emit(faces.detail);
  }
  const street=cursor;
  for(const lot of lots) if(lot.visible && lot.heading>=0) emit(lot.faces.base);
  const visible=overhead?street:cursor;
  geometry.setDrawRange(0,visible);
  geometry.userData.roof=roof;
  geometry.userData.end=cursor;
  geometry.userData.street=visible;
  mesh.onBeforeRender=cityRange;
  markChanged(geometry.index,0,cursor);
}

export const recession=`
  vec3 wardAt(vec3 point,vec2 ground) {
    vec2 axis=-normalize(vec2(modelMatrix[0].z,modelMatrix[2].z));
    float virtualDepth=max(.0,dot(ground,axis)-${wardStart}.);
    float flatten=1./(1.+${shaderFloat(wardFalloff)}*virtualDepth);
    point.xz=mix(${wardStart}.*axis,point.xz,flatten);
    point.y*=flatten;
    return point;
  }
  vec3 ward(vec3 point) {
    return wardAt(point,point.xz);
  }
  vec4 lotAnchor(vec2 ground) {
    return vec4(wardAt(vec3(ground.x,0.,ground.y),ground),1.);
  }
`;

function blocks(THREE){
  const positions=[],units=[],ids=[],indices=[],sites=[];
  let anchorX,anchorZ;
  let seed=4058;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  function solid(x,z,w,d,y,h,lot,type,slope=1){
    const a=w*.5,b=d*.5;
    const foot=[[-a,b],[a,b],[a,-b],[-a,-b]];
    const top=foot.map(([i,j])=>[i*slope,j*slope]);
    function face(side,points,width,height){
      const start=positions.length/3;
      for (let i=0;i<4;i++) {
        const [dx,dz]=points[i];
        positions.push(x+dx,y+(i>1||side===4?h:0),z+dz);
        units.push(i===1||i===2 ? width : 0,i>1 ? height : 0,width,height);
        ids.push(lot,side,type);
        sites.push(anchorX,anchorZ);
      }
      indices.push(start,start+1,start+2,start,start+2,start+3);
    }
    for (let i=0;i<4;i++) {
      const j=(i+1)%4;
      face(i,[foot[i],foot[j],top[j],top[i]],i%2?d:w,h);
    }
    face(4,top,w,d);
  }
  for(let i=-14;i<=14;i++) for(let j=-14;j<=14;j++){
    const x=i*11.5-3+random()*1.6,z=j*11.5+random()*1.8;
    const r=Math.hypot(x,z);
    if(r<116||r>174||random()<.083) continue;
    const w=7.1+random()*2.8,d=6.8+random()*3.2;
    const tower=random();
    const cluster=.57+.43*Math.pow(Math.abs(Math.sin(Math.atan2(z,x)*5+1.57)),3);
    const h=5.5+cluster*(19.3*tower*tower+3.7*random());
    const lot=Math.floor(random()*711);
    anchorX=x;
    anchorZ=z;
    solid(x,z,w,d,-.1,h+.1,lot,0);
    if(tower>.72){
      const n=lot%3,step=h*.115;
      solid(x,z,.83*w,.84*d,h,step,lot,1);
      solid(x,z,w*.62,d*.64,h+step,step,lot,2,n===0?.08:.91);
      if(n>0) solid(x+w*.1,z,.34,.34,h+step*2,3.4+random()*3.8,lot,3,.38);
    } else if(tower>.24) solid(x-w*.14,z+d*.16,w*.47,d*.51,h,1.45+random()*2.3,lot,2);
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('lot',new THREE.Float32BufferAttribute(ids,3));
  geometry.setAttribute('lotSite',new THREE.Float32BufferAttribute(sites,2));
  geometry.setAttribute('cell',new THREE.Float32BufferAttribute(units,4));
  geometry.setIndex(indices);
  return geometry;
}

export function borough(THREE,kit){
  const viewer=new THREE.Vector3(),reference=new THREE.Vector3();
  const material=new THREE.ShaderMaterial({
    uniforms:{...scenicDepth(kit),viewer:{value:viewer},seconds:kit.phase.time},
    vertexShader:`
      ${recession}
      ${scenicProfile}
      uniform vec3 viewer;
      attribute vec4 cell;
      attribute vec3 lot;
      attribute vec2 lotSite;
      varying vec3 id;
      varying vec4 surface;
      varying float distanceToCourt;
      void main(){
        vec3 point=position;
        float back=dot(-viewer.xz/max(.01,length(viewer.xz)),lotSite);
        point.y=mix(-1.,point.y,smoothstep(-12.,68.,back));
        id=lot;
        surface=cell;
        distanceToCourt=length(point.xz);
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(wardAt(point,lotSite),1.)+scenicOffset(lotAnchor(lotSite)));
      }
    `,
    fragmentShader:`
      uniform float seconds;
      varying vec3 id;
      varying vec4 surface;
      varying float distanceToCourt;
      float hash(vec2 p) {
        vec3 q=fract(p.xyx*vec3(.1731,.1967,.1181));
        q+=dot(q,q.yzx+31.73);
        return fract((q.x+q.y)*q.z);
      }
      void main(){
        float lot=floor(id.x+.5);
        float side=floor(id.y+.5);
        vec2 local=clamp(surface.xy,vec2(0.),surface.zw);
        vec2 edge=min(local,surface.zw-local);
        float r=hash(vec2(lot,.37));
        vec3 stone=mix(vec3(.056,.032,.029),vec3(.027,.056,.098),r);
        vec3 tint=mix(vec3(.74,.32,.075),vec3(.32,.46,.64),smoothstep(.62,.97,r));
        vec3 color;
        if (side>3.5) {
          color=stone*.82+vec3(.015,.025,.033);
          color*=.52+.69*smoothstep(.12,.3,min(edge.x,edge.y));
        } else {
          vec2 bays=max(vec2(1.),floor(surface.zw*vec2(.92,.71)+.5));
          vec2 p=local*bays/surface.zw;
          vec2 pixel=abs(fract(p)-.5);
          vec2 aa=min(vec2(.19),max(fwidth(p)*.37,vec2(.024)));
          vec2 outline=1.-smoothstep(vec2(.275,.324)-aa,vec2(.275,.324)+aa,pixel);
          float room=hash(floor(p)+vec2(lot,side*7.14));
          float floorGlow=hash(vec2(lot+.39,floor(p.y)));
          float windows=outline.x*outline.y;
          color=stone*(.32+.36*abs(cos(1.57*side+.157))+.18*pixel.y);
          color*=1.-.48*windows;
          color+=windows*tint*(.11+.58*room*room)*smoothstep(.82,1.22,room+.52*floorGlow);
          color+=vec3(.21,.091,.032)*exp(-3.3*local.y);
          color+=vec3(.058,.078,.119)*(1.-smoothstep(.1,.19,edge.x));
          if(id.z>.5) color+=tint*(.034+.43*exp(-12.*edge.y));
          if(id.z>2.5) color+=vec3(3.6,.049,.007)*step(.5,cos(seconds*3.+lot))*(1.-smoothstep(.19,.46,edge.y));
        }
        float fog=smoothstep(101.,185.,distanceToCourt);
        color=mix(color,vec3(.036,.047,.079),.294+.70*fog);
        gl_FragColor=vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh=new THREE.Mesh(THREE.scenery('city/borough',()=>blocks(THREE)),material);
  mesh.name='Outer boroughs';
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  kit.root.add(mesh);
  prepareLayout(kit,eye=>{
    const {folded,config,closeup}=kit.phase;
    const yaw=kit.root.rotation.y;
    if(folded && config?.tabletop) {
      viewer.set(-Math.sin(yaw),0,Math.cos(yaw));
      if(closeup) {
        const seat=config.seat;
        if(seat) eye=kit.root.worldToLocal(reference.set(seat.x??0,seat.y,seat.z));
        viewer.multiplyScalar(Math.hypot(eye.x,eye.z)).lerp(eye,closeup);
      }
    } else viewer.copy(eye);
  });
  return mesh.geometry;
}

export function skylineSigns(THREE) {
  const cards=[];
  const axis=new THREE.Vector3();
  let coordinate=0;
  function mount(group,connect,anchor) {
    const clip=new Float64Array(12);
    function bound(edge,side) {
      let delta=-Infinity;
      for(let j=0;j<12;j+=3) delta=Math.max(delta,side*(edge*clip[j+2]-clip[j+coordinate]));
      return side*delta;
    }
    function limit(delta,side) {
      let edge=-Infinity;
      for(let j=0;j<12;j+=3) edge=Math.max(edge,side*(clip[j+coordinate]+delta)/clip[j+2]);
      return side*edge;
    }
    const center=new THREE.Vector3();
    function extent(k,lo,hi) {
      const w=(clip[2]+clip[11])*.5;
      const c=(clip[k]+clip[k+9])*.5;
      let r=0;
      for(let j=0;j<12;j+=3) {
        const delta=clip[j+k]-c, z=clip[j+2]-w;
        r=Math.max(r,Math.abs(delta-lo*z),Math.abs(delta-hi*z));
      }
      return 2*r/w;
    }
    function fit(amount) {
      for(let k=0;k<3;k++) {
        const c=(clip[k]+clip[k+9])*.5;
        for(let j=k;j<12;j+=3) clip[j]=c+(clip[j]-c)*amount;
      }
      group.position.addScaledVector(center,1-amount);
      group.scale.setScalar(amount);
    }
    const card={group,connect,bound,limit,extent,fit,end:0};
    return (m,v,w,h)=>{
      center.copy(anchor).applyQuaternion(group.quaternion);
      const e=m.elements;
      for(let i=0;i<4;i++) {
        const x=v.x+(i&1?w:-w)*.5, y=v.y+(i&2?h:-h)*.5;
        const j=i*3;
        clip[j]=x*e[0]+y*e[4]+v.z*e[8]+e[12];
        clip[j+1]=x*e[1]+y*e[5]+v.z*e[9]+e[13];
        clip[j+2]=x*e[3]+y*e[7]+v.z*e[11]+e[15];
      }
      cards.push(card);
    };
  }
  function place(camera,root,component,direction,amount,low,high) {
    coordinate=component;
    const m=root.matrixWorld.elements;
    const e=camera.matrixWorldInverse.elements;
    const a=e[component],b=e[component+4],c=e[component+8];
    axis.set(a*m[0]+b*m[1]+c*m[2],a*m[4]+b*m[5]+c*m[6],a*m[8]+b*m[9]+c*m[10]);
    axis.multiplyScalar(1/(camera.projectionMatrix.elements[5*component]*axis.lengthSq()));
    const n=cards.length;
    let end=high;
    for(let i=n-1;i>=0;i--) {
      const card=cards[direction<0 ? n-1-i : i];
      card.end=card.bound(end,-1);
      end=card.limit(card.end,-1)-.019;
    }
    let start=low;
    for(let i=0;i<n;i++) {
      const card=cards[direction<0 ? n-1-i : i];
      const move=Math.min(card.end,Math.max(0,card.bound(start,1)));
      const shift=Math.min(card.bound(high,-1),Math.max(amount*move,card.bound(low,1)));
      card.group.position.addScaledVector(axis,shift);
      start=card.limit(move,1)+.019;
    }
  }
  function layout(phase,root) {
    if(!cards.length) return;
    const {camera,nearMm,farMm}=phase.passes[0];
    const facing=Math.cos(root.rotation.y);
    const turn=Math.abs(facing);
    const ease=t=>t>=1?1:t<=0?0:t*t*(3-2*t);
    const top=.979-2*(phase.reservedTop||0)/(farMm-nearMm);
    const across=ease(turn/.35), stack=ease((.77-turn)/.42);
    let width=0,height=0,widest=0,tallest=0;
    for(const card of cards) {
      const w=card.extent(0,-.979,.979),h=card.extent(1,-.913,top);
      width+=w;
      height+=h;
      widest=Math.max(widest,w);
      tallest=Math.max(tallest,h);
    }
    const gap=.019*(cards.length-1);
    const scale=Math.min(1,1.958/widest,(top+.913)/tallest,1+across*((1.958-gap)/width-1),1+stack*((top+.913-gap)/height-1));
    if(scale<1) for(const card of cards) card.fit(scale);
    place(camera,root,0,facing,across,-.979,.979);
    place(camera,root,1,Math.sin(root.rotation.y),stack,-.913,top);
    for(const card of cards) card.connect(true);
    cards.length=0;
  }
  return {mount,layout};
}

export function nameplate(THREE,aspect=1.8) {
  return new THREE.ShaderMaterial({
    transparent:true, depthTest:false, depthWrite:false,
    uniforms:{opacity:{value:0},aspect:{value:aspect}},
    vertexShader:`
      varying vec2 local;
      void main() {
        local=uv*2.-1.;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader:`
      varying vec2 local;
      uniform float opacity,aspect;
      void main() {
        vec2 q=abs(local)*vec2(aspect,1.)-vec2(aspect-.23,.77);
        float edge=length(max(q,vec2(0.)))+min(0.,max(q.x,q.y))-.205;
        float aa=max(.001,.6*fwidth(edge));
        float rim=1.-smoothstep(0.,aa+.016,abs(edge+.022));
        float glint=pow(.5+.5*cos(dot(local,vec2(4.,2.3))+.62),5.);
        vec3 enamel=mix(vec3(.001,.004,.013),vec3(.012,.035,.062),.5+.5*local.y);
        enamel+=vec3(.054,.112,.175)*glint*.18;
        vec3 metal=mix(vec3(.06,.16,.22),vec3(.85,.6,.31),clamp(.2+.7*glint+.25*local.y,0.,1.));
        gl_FragColor=vec4(mix(enamel,metal,rim),min(1.,opacity*1.12)*(1.-smoothstep(-aa,aa,edge)));
      }
    `,
  });
}

export const network=`
  vec3 marquee(vec2 p,vec4 tower,vec3 landing,float aa,vec2 rough) {
    vec2 r=p-tower.xy;
    r.x-=tower.w;
    float depth=r.y-landing.y;
    if(depth<-.32||depth>7.2||abs(r.x)>5.1) return vec3(0.);
    float t=depth/7.2;
    float x=abs(r.x+rough.x*.42*t);
    float spread=1.+.65*t;
    float bar=abs(x/spread-landing.z);
    float shade=smoothstep(.05,.1+aa,bar);
    float falloff=1.-smoothstep(.3,1.,t);
    float light=(1.-smoothstep(1.63,2.36,x/spread))*falloff*(.27+.73*shade);
    float seam=abs(x-.5*landing.x);
    float trim=1.-smoothstep(.01,.061+aa,seam);
    float line=abs(fract(r.y*1.66)-.5);
    float puddle=exp(-2.2*seam-.45*depth);
    float wash=(.63+rough.y)*puddle;
    float stepLight=trim*smoothstep(.07,.12+aa,line)*(.27+.48*wash);
    vec3 gold=vec3(1.,.47,.126);
    return gold*(light*(.31+.49*tower.z)+.49*wash+stepLight)*falloff*smoothstep(-.32,.06,depth);
  }

  vec3 blockLamps(vec2 street,float row,float t,vec2 rough) {
    float walk=abs(street.x);
    float side=step(0.,street.x);
    float curbside=abs(walk-1.05);
    float band=street.y/6.+row*.37;
    float bulb=abs(fract(band)-.5)*6.;
    vec3 tile=hash(vec2(row*2.+side,floor(band)));
    float receiver=smoothstep(.0,.36,walk)*(1.-smoothstep(2.15,3.12,walk))*(1.-smoothstep(2.36,3.,bulb));
    vec3 lamps=mix(vec3(.94,.34,.086),vec3(.23,.48,1.),step(.76,tile.b));
    float pool=exp(-1.03*bulb-1.75*curbside);
    float ripple=.41*rough.x+.13*sin(15.*street.x+t+rough.y);
    float glint=exp(-3.5*bulb-6.*abs(curbside+ripple))*(.035+.21*tile.g)*smoothstep(.3,.69,tile.x+rough.y);
    return lamps*(.058*pool*(.75+rough.y)*(.43+.92*tile.x)+glint)*receiver;
  }

  vec3 saloon(vec2 car,float paint,float filterSize){
    float rx=abs(car.x), ry=abs(car.y+.08);
    vec3 body=mix(vec3(.085,.206,.236),vec3(.374,.114,.044),smoothstep(.22,.25,paint));
    body=mix(body,vec3(.37,.422,.454),smoothstep(.5,.56,paint));
    body=mix(body,vec3(.36,.201,.043),smoothstep(.77,.8,paint));
    float f=clamp(filterSize,.035,.42);
    float glazing=(1.-smoothstep(.72-f,.72+f,ry))*(1.-smoothstep(.82-f,.82+f,rx+.26*max(0.,ry-.42)));
    float crown=(1.-smoothstep(.33-f,.33+f,ry))*(1.-smoothstep(.69-f,.69+f,rx));
    vec3 pane=mix(vec3(.009,.019,.041),vec3(.069,.104,.162),smoothstep(-.54,.61,car.y));
    vec3 enamel=body*(1.-.68*rx*rx)*(.54+.18*car.y);
    enamel=mix(enamel,pane,glazing);
    enamel=mix(enamel,body*(.91-.32*rx),crown);
    float bead=1.-smoothstep(.065,.105+f,abs(rx-.92));
    float edge=1.-smoothstep(.0,.076+f,abs(ry-.69));
    enamel+=vec3(.19,.165,.103)*(bead+.93*glazing*edge)*(.1/(.1+f));
    return max(enamel,vec3(0.));
  }

  vec4 blockCars(vec2 street,float row,float t,float speed,float footprint) {
    float lane=abs(street.x);
    float side=step(0.,street.x);
    float along=street.y+t*(1.-2.*side)*speed+row*2.63;
    float center=(fract(along*.058+.27*side)-.5)/.058;
    float gap=abs(lane-.46);
    float axle=center*(2.*side-1.);
    float beam=exp(-3.*abs(axle-.62));
    float tail=exp(-4.*abs(axle+.62));
    float f=min(.34,footprint);
    vec2 local=vec2((lane-.46)/.226,axle/.614);
    float roundoff=.07*smoothstep(.35,.64,abs(axle));
    float hull=(1.-smoothstep(.557-f,.633+f,abs(axle)))*(1.-smoothstep(.208-f,.244+f,gap+roundoff));
    float road=smoothstep(.0,.18,lane)*(1.-smoothstep(.89,1.22,lane));
    vec3 bulbs=(vec3(.67,.83,1.)*beam+vec3(1.,.045,.003)*tail*.67)*.34*exp(-5.1*gap);
    if(hull>.0){
      float coat=fract(floor(along*.058+.27*side)*.61803+row*.2121+.53*side);
      bulbs+=saloon(local,coat,footprint/.226)*hull*.74;
    }
    return vec4(bulbs,hull)*road*(1.-smoothstep(5.,8.,abs(center)));
  }

  vec2 streetCoverage(float district,float framing,float lane){
    float pavement=smoothstep(0.,.5,district);
    float traffic=smoothstep(.5,1.,district);
    return vec2(mix(district*framing,pavement,lane),traffic);
  }

  vec3 sideStreets(vec2 p,float t,vec2 rough,float footprint,vec3 surface,float district,float framing){
    vec2 offset=vec2(p.y/36.,(p.x+6.)/48.);
    vec2 block=(p+vec2(0.,3.4)+vec2(sin(offset.x*2.81),cos(offset.y*1.7))*2.3)/12.;
    vec2 row=floor(block+.5);
    vec2 curb=(block-row)*12.;
    float d=min(abs(curb.x),abs(curb.y));
    float lane=1.-smoothstep(.89,1.22,d);
    vec2 cover=streetCoverage(district,framing,lane);
    vec2 phase=abs(fract(block)-.5)*2.;
    float lot=hash(floor(block)).r-.5;
    float tile=1.+.52*lot*(1.-smoothstep(.57,.88,max(phase.x,phase.y)));
    vec3 road=mix(vec3(.035,.054,.085),vec3(.009,.016,.032),.31+.57*lane);
    road*=tile+.3*rough.y;
    if(d<3.12) {
      float edge=exp(-9.*abs(d-1.05));
      road+=vec3(.007,.003,.001)*edge;
      if(abs(curb.x)<3.12) road+=blockLamps(vec2(curb.x,p.y),row.x,t,rough);
      if(abs(curb.y)<3.12) road+=blockLamps(vec2(curb.y,p.x),row.y,t,rough);
    }
    if(lane>0.) {
      vec2 bands=abs(fract(p*2.2)-.5)*.45;
      float zebra=1.-smoothstep(.064,.076+footprint,mix(bands.x,bands.y,smoothstep(.89,1.22,abs(curb.y))));
      float corner=max(abs(curb.x),abs(curb.y));
      road+=vec3(.027,.036,.046)*zebra*lane*smoothstep(1.,1.35,corner)*(1.-smoothstep(1.7,1.91,corner));
      vec4 cars=vec4(0.);
      if(abs(curb.x)<1.22) cars+=blockCars(vec2(curb.x,p.y),row.x,t,3.4,footprint);
      if(abs(curb.y)<1.22) cars+=blockCars(vec2(curb.y,p.x),row.y,t,4.23,footprint);
      road=road*(1.-.92*min(1.,cars.a)*cover.y)+cars.rgb*(framing*cover.y);
    }
    return mix(surface,road,cover.x);
  }
`;

export const stormSky=`
  vec3 clouds(vec3 ray,float time,vec4 center,float rotation) {
    vec3 origin=cameraPosition-center.xyz;
    float radius=86.*center.w;
    vec2 direction=ray.xz/max(.0001,length(ray.xz));
    float d=(origin.z+radius)/max(.16,-direction.y);
    float horizon=atan(-origin.y,max(.01,d));
    float altitude=asin(clamp(ray.y,-1.,1.))-horizon;
    float bearing=atan(ray.x,-ray.z);
    float yaw=atan(sin(bearing+rotation),cos(bearing+rotation));
    float aspect=outlook>.6 ? 3.55 : 1.89;
    float h=.438+altitude*aspect;
    float base=clamp(h,.431,1.);
    float drift=.0053*sin(.16*time+6.*h)+.0016*cos(.35*time-h*4.);
    float longitude=.303+bearing*aspect*.40+.27*sin(yaw)+.11*(1.-cos(yaw));
    vec2 uv=vec2(longitude+drift,base);
    vec2 dx=dFdx(uv),dy=dFdy(uv);
    uv.x=fract(uv.x);
    vec3 sky=textureGrad(panorama,uv,dx,dy).rgb;
    float blend=1.-smoothstep(.0,.064,min(uv.x,1.-uv.x));
    if(blend>.0) {
      vec3 left=textureGrad(panorama,vec2(.998-.41*min(uv.x,1.-uv.x),base),dx,dy).rgb;
      vec3 right=textureGrad(panorama,vec2(.002+.41*min(uv.x,1.-uv.x),base),dx,dy).rgb;
      sky=mix(sky,(left+right)*.5,blend);
    }
    float t=mod(time+2.1,17.9);
    sky*=vec3(1.16,1.45,1.96)+sky*1.18+2.08*exp(-10.*abs(t-6.))+.77*exp(-13.*abs(t-6.24));
    sky=mix(sky,vec3(.009,.017,.031),smoothstep(.925,1.1,h));
    float glow=exp(-5.*abs(h-.44)-.87*abs(sin(3.*yaw+.83)));
    return mix(vec3(.045,.058,.091),sky,smoothstep(.431,.61,h))+vec3(.092,.029,.009)*glow;
  }
`;
