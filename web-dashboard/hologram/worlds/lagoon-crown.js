export const crownVertex=`
  attribute vec4 joint;
  uniform vec3 rise;
  varying vec3 stone;
  varying vec4 detail;
  void main(){
    vec3 p=position;
    p.y=mix(-1.,p.y,smoothstep(0.,1.4,rise.x));
    p.y+=joint.x*(rise.x-p.z*rise.y);
    p.z+=joint.x*(p.z*(rise.z-1.)-position.y*rise.y);
    detail=joint;
    stone=p;
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const crownFragment=`
  uniform vec3 visitor;
  uniform float seconds,flare,flash;
  varying vec3 stone;
  varying vec4 detail;
  void main(){
    vec3 view=normalize(visitor-stone);
    vec3 n=normalize(cross(dFdx(stone),dFdy(stone)));
    if(dot(n,view)<0.) n=-n;
    mediump vec3 r=reflect(-view,n);
    mediump float amber=max(0.,dot(n,vec3(-.27,.63,-.73)));
    mediump float sun=pow(max(0.,dot(r,vec3(-.22,.57,-.792))),14.);
    mediump float blue=max(0.,dot(n,vec3(.86,.27,.42)));
    mediump float shade=.29+.71*smoothstep(.06,2.5,stone.y);
    mediump float band=smoothstep(.25,.33,abs(fract(detail.w+.5)-.5));
    mediump float glint=pow(1.-clamp(dot(n,view),0.,1.),3.);
    mediump float mist=sin(1.7*stone.x+.73*stone.z+seconds*.81)
                     +sin(2.49*stone.y-.84*stone.z+seconds*1.6);
    mediump float lace=smoothstep(1.08,1.79,mist)*exp(-.31*abs(stone.y));
    mediump float striation=sin(stone.y*7.42+.63*stone.x+1.7*stone.z);
    mediump vec3 basalt=vec3(.027,.034,.046)*(.9+.29*striation+.52*detail.z);
    basalt+=vec3(.17,.038,.022)*amber*flare+vec3(.014,.062,.085)*blue;
    basalt+=vec3(.16,.33,.28)*lace+vec3(.064,.17,.2)*glint;
    mediump vec3 metal=vec3(.087,.044,.022)+vec3(.56,.23,.058)*(amber+.21*blue)
                +vec3(.018,.105,.146)*smoothstep(.22,.77,-r.y);
    metal+=vec3(.85,.34,.07)*(pow(abs(r.y),14.)+.042*band+.41*glint);
    mediump float gold=clamp(detail.y,0.,1.);
    mediump vec3 c=mix(basalt,metal,gold);
    c+=vec3(2.6,.87,.29)*(sun*(.033+.65*gold)+max(0.,detail.y-1.)*.62*flare);
    c+=vec3(.012,.21,.25)*max(0.,-detail.y)*(.91+.22*mist);
    gl_FragColor=vec4(c*shade+flash*vec3(.08,.12,.23),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function frieze(T) {
  const positions=[],joints=[],faces=[];
  const tau=Math.PI*2;
  function loop(count,wrap,place) {
    let from;
    return (h,lift,metal,span,seed)=>{
      const start=positions.length/3;
      for(let j=0;j<=count;j++){
        const [x,z]=place(j/count,span);
        positions.push(x,h,z);
        joints.push(lift,metal,seed,j*wrap/count);
        if(j&&from!==undefined) {
          const a=start+j,b=from+j;
          faces.push(b-1,a-1,a,b-1,a,b);
        }
      }
      from=start;
    };
  }
  const ring=loop(112,112,(f,r)=>[Math.sin(tau*f)*r,-Math.cos(tau*f)*r]);
  for(const [r,y,g] of [[13,-.46,.98],[13,-.99,.79],[13.27,-1.16,1.23],
    [13.48,-1.42,.88],[13.77,-1.55,.34],[19.89,-1.55,.11],[20.16,-1.27,1.08],[20.75,-1.27,.47],
    [21.17,-1.06,1],[21.34,-.91,1.26],[21.28,-.68,1],[21.09,-.43,.86]]) ring(y,1,g,r,.55);
  for(let i=0;i<8;i++){
    const a=tau*(i+.5)/8,x=17.55*Math.sin(a),z=-17.55*Math.cos(a);
    const shaft=loop(8,8,(f,r)=>[x+r*Math.sin(tau*f+a),z-r*Math.cos(tau*f+a)]);
    for(const [h,t,r,g] of [[-.65,0,3.55,.11],[.44,0,3.56,.1],[.64,0,3.22,.83],
      [.86,0,2.82,.14],[1.54,0,2.65,.17],[1.55,0,2.19,.99],[1.84,0,2.17,.95],
      [1.87,0,1.83,.13],[1.5,.16,1.12,.13],[1.24,.25,1.23,1.05],[1.08,.31,1.06,.11],[-1.,.71,.98,.1],[-.44,.72,1.2,.91],[-.21,.74,1.09,1.11],[-3.1,.92,1.27,.14],[-3.13,1,1.8,.98],
      [-2.84,1,1.84,1.2],[-2.78,1,2.25,.17],[-2.15,1,2.37,.17],[-2,1,2.71,.86],[-1.24,1,2.89,1.04]]){
      shaft(h,t,g,r,(i*7%9)/9);
    }
    for (const side of [-1,1]) {
      let angle;
      const rib=loop(6,6,(f,r)=>[17.6*Math.sin(angle)+r*Math.sin(f*tau),-17.6*Math.cos(angle)+r*Math.cos(f*tau)]);
      for(const [d,t,r,c] of [[.056,0,.55,1],[.081,.18,.36,.77],[.083,.44,.32,.74],[.134,.636,.36,.23],
         [.22,.78,.4,.23],[.33,.858,.52,.27],[.4,.889,.61,.92],[.4,.9,.62,1.1]]) {
        angle=a+side*d;
        rib(.93,t,r,c,.59);
      }
      const inlay=loop(5,5,(f,r)=>[17.61*Math.sin(angle)+r*Math.sin(f*tau),-17.61*Math.cos(angle)+r*Math.cos(f*tau)]);
      for (const [d,t] of [[.107,.53],[.166,.68],[.285,.77],[.37,.79],[.406,.893]]) {
        angle=a+side*d;
        inlay(.93,t,.094,1.31,.64);
      }
    }
    for(let j=0;j<5;j++){
      const b=a+(j-2)*.096;
      const r=20.04+(i*3+j*7)%5*.47;
      const h=.34+((i*13+3*j)%7)*.36;
      const rock=loop(6,6,(f,d)=>[r*Math.sin(b)+d*Math.sin(f*tau+i),-r*Math.cos(b)+d*Math.cos(f*tau+i)]);
      rock(-.85,0,0,1.44,.42);
      rock(h*.76,0,0,1.3,.53);
      rock(h,0,.13,1.1,.36);
      rock(h,0,.08,.01,.67);
    }
  }
  const g=new T.BufferGeometry();
  g.setAttribute('position',new T.Float32BufferAttribute(positions,3));
  g.setAttribute('joint',new T.Float32BufferAttribute(joints,4));
  g.setIndex(faces);
  return g;
}

export function crown(T,kit,reading,light) {
  const axis=new T.Vector3();
  const revert=reading.quaternion.clone();
  const {root,phase}=kit;
  const rise={value:new T.Vector3(0,0,1)};
  const visitor={value:new T.Vector3()};
  const frame=new T.Mesh(T.scenery('lagoon/terraces',()=>frieze(T)),new T.ShaderMaterial({
    side:T.DoubleSide, vertexShader:crownVertex,fragmentShader:crownFragment,
    uniforms:{rise,visitor,seconds:light.seconds,flare:light.flare,flash:light.flash},
  }));
  frame.name='Basalt springs';
  frame.visible=false;
  frame.frustumCulled=false;
  frame.userData.light=true;
  frame.raycast=()=>{};
  frame.layers.enable(2);
  root.add(frame);
  const center=new T.Vector3(),across=new T.Vector3(),above=new T.Vector3();
  const corner=new T.Vector3();
  phase.fitSigns=arrange;
  function arrange(face,right,up,panels) {
    const pass=phase.passes?.[0];
    if (!pass || !phase.config?.tabletop || !phase.folded) return 1;
    const {camera:{position:eye},unitsPerMm}=pass;
    const m=reading.matrixWorld;
    center.copy(face).applyMatrix4(m);
    across.copy(right).add(face).applyMatrix4(m).sub(center);
    above.copy(up).add(face).applyMatrix4(m).sub(center);
    const theta=(phase.config.angle-90)*Math.PI/180;
    const s=Math.sin(theta), c=Math.cos(theta);
    const edge=phase.config.widthMm*.462*unitsPerMm;
    const floor=(phase.floorExtent*phase.scale.value-2)*unitsPerMm;
    const wall=(pass.farMm-(phase.reservedTop||0)-3)*unitsPerMm;
    const depth=eye.y*s+eye.z*c;
    const k=v=>(v.y*s+v.z*c)/depth;
    const h=v=>v.y*c-v.z*s;
    const rear=wall-h(eye),near=floor-eye.z;
    const u=center.y/eye.y,v=k(center);
    let fit=1;
    function bound(start,end) {
      if(end>0) fit=Math.min(fit,Math.max(.1,-start/(end-start)));
    }
    for(const p of panels) if(p.z>0) {
      for (let i=0;i<4;i++) {
        const x=p.x+((i&1)?p.z:-p.z), y=p.y+((i&2)?p.w:-p.w);
        corner.copy(center).addScaledVector(across,x).addScaledVector(above,y);
        const a=corner.y/eye.y,b=k(corner);
        bound(center.z-floor+near*u,corner.z-floor+near*a);
        bound(h(center)-wall+rear*v,h(corner)-wall+rear*b);
        const sign=corner.x-Math.min(a,b)*eye.x>0?1:-1;
        const reach=edge-sign*eye.x;
        const left=sign*center.x-edge, right=sign*corner.x-edge;
        if (right+Math.min(a,b)*reach>0) {
          if (reach>0) {
            const floorRatio=(left+u*reach)/((left-right)+(u-a)*reach);
            const wallRatio=(left+v*reach)/((left-right)+(v-b)*reach);
            fit=Math.min(fit,Math.max(floorRatio,wallRatio));
          } else {
            bound(left+u*reach,right+a*reach);
            bound(left+v*reach,right+b*reach);
          }
        }
      }
    }
    return fit;
  }
  const populated=!!reading.getObjectByName('Caldera');
  let progress=1;
  kit.animate(t=>{progress=t;});
  const ease=x=>{const f=Math.max(0,Math.min(1,x));return f*f*(3-2*f);};
  const height={value:0};
  const circle={value:new T.Vector3(0,1,0)};
  const seated=new T.Vector3(),centre=new T.Vector3(),plan=new T.Vector3(),rest=new T.Vector3();
  const vertical=new T.Vector3(0,1,0);
  const tilt=.135,contact=.25,orbitSteps=96,rimSteps=24,footingSpacing=1.5,stepWindow=256,roundingSlack=1e-9;
  const pose=new T.Matrix4(),tipped=new T.Quaternion(),size=new T.Vector3(),posed=pose.elements;
  const seatAt=new T.Vector3(),composedAt=new T.Vector3(),sweepFrom=new T.Vector3(),sweepTo=new T.Vector3(),phaseFrom=new T.Vector3(),phaseTo=new T.Vector3(),probe=new T.Vector3();
  const reachCorners=[0,1,2,3].map(()=>new T.Vector3());
  const facing=new T.Vector3(),sideways=new T.Vector3(),upright=new T.Vector3(),orbit=new T.Vector2(),unpose=new T.Matrix4();
  const panels=[0,1,2].map(()=>new T.Vector4());
  const rimCount=2*rimSteps, rim=new Float64Array(3*rimCount), values=[], weights=new Float64Array(stepWindow), sectors=[], sectorSize=8;
  let shape=null, footing=new Float64Array(0), footingScale=NaN, footingSize=0, starts=new Float64Array(0), reaches=new Int8Array(0);
  let low=Infinity, farthest=0, unit=false, water=0, seatX=0, seatY=0, seatZ=0, midX=0, midY=0, midZ=0;
  let ground=null, most=1, lowest=0, varyPull=true, fixedValue=0, tolerance=0, witness=-1, marchWitness=-1, settleWitness=-1, weighed=-1, open=new Uint8Array(0), live=new Uint8Array(0), far=new Uint8Array(0), boxes=new Float64Array(0);
  function terraceProfile() {
    const {position,joint}=frame.geometry.attributes;
    let footing=0,base=0,crest=0,arches=0;
    for(let i=0;i<position.count;i++) {
      const reach=Math.hypot(position.getX(i),position.getZ(i));
      if(joint.getX(i)) arches=Math.max(arches,reach);
      else {
        footing=Math.max(footing,reach);
        base=Math.min(base,position.getY(i));
        crest=Math.max(crest,position.getY(i));
      }
    }
    return Float64Array.of(footing,base,crest,arches);
  }
  const profile=T.optionalScenery('lagoon/terrace-profile',terraceProfile,()=>undefined);
  if (profile!==undefined && (!(profile instanceof Float64Array) || profile.length!==4 || !profile.every(Number.isFinite) ||
      !(profile[0]>0 && profile[1]<=0 && profile[2]>0 && profile[3]>0))) {
    throw Error('Invalid terrace contact profile');
  }
  function outline() {
    const low=new T.Vector3(Infinity,Infinity,Infinity),high=new T.Vector3(-Infinity,-Infinity,-Infinity);
    const chain=new T.Matrix4(),corner=new T.Vector3();
    reading.traverse(node=>{
      if(!node.isMesh||node.material.depthTest===false||!node.geometry?.attributes?.position) return;
      T.measureBounds(node.geometry);
      chain.identity();
      for(let at=node;at&&at!==reading;at=at.parent) {
        if(at.matrixAutoUpdate) at.updateMatrix();
        chain.premultiply(at.matrix);
      }
      const {min,max}=node.geometry.boundingBox;
      for(let k=0;k<8;k++) {
        corner.set(k&1?max.x:min.x,k&2?max.y:min.y,k&4?max.z:min.z).applyMatrix4(chain);
        low.min(corner);
        high.max(corner);
      }
    });
    const [footing,base,crest,arches]=profile??terraceProfile();
    return {rim:Math.max(-low.x,high.x,-low.z,high.z),low:low.y,high:high.y,footing,base,crest,arches};
  }
  function extend(x,y,z,slot) {
    let px=posed[0]*x+posed[4]*y+posed[8]*z+posed[12], py=posed[1]*x+posed[5]*y+posed[9]*z+posed[13], pz=posed[2]*x+posed[6]*y+posed[10]*z+posed[14];
    if(!(unit&&(x-x)+(y-y)+(z-z)===0)) {
      const w=1/(posed[3]*x+posed[7]*y+posed[11]*z+posed[15]);
      px*=w;
      py*=w;
      pz*=w;
    }
    if(!(py>low)) low=Math.min(low,py);
    const dx=px-seatX,dy=py-seatY,dz=pz-seatZ,distance=dx*dx+dy*dy+dz*dz;
    if(!(distance<farthest)) farthest=Math.max(farthest,distance);
    if(slot>=0) {
      rim[slot]=px;
      rim[slot+1]=py;
      rim[slot+2]=pz;
    }
  }
  function corners(face,px,py,hw,hh) {
    const fx=face.x,fy=face.y,fz=face.z,sx=sideways.x,sy=sideways.y,sz=sideways.z,ux=upright.x,uy=upright.y,uz=upright.z;
    for(let k=0;k<4;k++) {
      const a=px+(k&1?1:-1)*hw, b=py+(k&2?1:-1)*hh;
      extend(fx+sx*a+ux*b,fy+sy*a+uy*b,fz+sz*a+uz*b,-1);
    }
  }
  function footings(scale) {
    if(Object.is(scale,footingScale)) return;
    footingScale=scale;
    const ring=Math.ceil(2*Math.PI*shape.footing*scale/footingSpacing);
    footing=new Float64Array(Math.max(0,16*ring)||0);
    footingSize=0;
    let n=0;
    for(let k=0;k<ring;k++) {
      const a=k*2*Math.PI/ring;
      for(const [radius,rise,depth] of [[shape.footing,0,shape.base],[shape.footing,0,shape.crest],[shape.arches,.5,0],[shape.arches,1,0]]) {
        footing[n++]=Math.cos(a)*radius*scale;
        footing[n++]=Math.sin(a)*radius*scale;
        footing[n++]=rise;
        footing[n++]=depth*scale;
      }
    }
    for(let k=0;k<n;k++) footingSize=Math.max(footingSize,Math.abs(footing[k]));
    sectors.length=rimSectors;
    for(let type=0;type<4;type++) for(let k0=0;k0<ring;k0+=sectorSize) {
      const members=[];
      let s0lo=Infinity,s0hi=-Infinity,s1lo=Infinity,s1hi=-Infinity;
      for(let k=k0;k<Math.min(ring,k0+sectorSize);k++) {
        const q=16*k+4*type;
        members.push(rimCount+4*k+type);
        s0lo=Math.min(s0lo,footing[q]);
        s0hi=Math.max(s0hi,footing[q]);
        s1lo=Math.min(s1lo,footing[q+1]);
        s1hi=Math.max(s1hi,footing[q+1]);
      }
      sectors.push({members,range:[s0lo,s0hi,s1lo,s1hi,footing[4*type+2],footing[4*type+3]]});
    }
  }
  for(let side=0;side<2;side++) for(let k0=0;k0<rimSteps;k0+=sectorSize) {
    const members=[];
    for(let k=k0;k<Math.min(rimSteps,k0+sectorSize);k++) members.push(2*k+side);
    sectors.push({members,range:new Float64Array(6)});
  }
  const rimSectors=sectors.length;
  function rimRanges() {
    for(let g=0;g<rimSectors;g++) {
      const {members,range}=sectors[g];
      for(let axis=0;axis<3;axis++) {
        let lo=Infinity,hi=-Infinity;
        for(const s of members) {
          lo=Math.min(lo,rim[3*s+axis]);
          hi=Math.max(hi,rim[3*s+axis]);
        }
        range[2*axis]=lo;
        range[2*axis+1]=hi;
      }
    }
  }
  function sectorBox(g,count,at) {
    const range=sectors[g].range, rimmed=g<rimSectors;
    let xlo=Infinity,xhi=-Infinity,ylo=Infinity,yhi=-Infinity,zlo=Infinity,zhi=-Infinity;
    for(let v=0;v<4;v++) {
      const late=v&1?count-1:0, pull=varyPull?values[late]:fixedValue, drop=varyPull?0:values[late], a=v>>1;
      const x=rimmed?(range[a]-seatX)*pull+seatX:(midX-seatX)*pull+seatX+range[a]*pull;
      const y=rimmed?(range[2+a]-seatY)*pull+seatY-drop:water+range[4]*((midY-seatY)*pull+seatY-drop-water)+range[5]*pull;
      const z=rimmed?(range[4+a]-seatZ)*pull+seatZ:(midZ-seatZ)*pull+seatZ+range[2+a]*pull;
      xlo=Math.min(xlo,x);
      xhi=Math.max(xhi,x);
      ylo=Math.min(ylo,y);
      yhi=Math.max(yhi,y);
      zlo=Math.min(zlo,z);
      zhi=Math.max(zhi,z);
    }
    boxes[at]=xlo;
    boxes[at+1]=xhi;
    boxes[at+2]=ylo;
    boxes[at+3]=yhi;
    boxes[at+4]=zlo;
    boxes[at+5]=zhi;
  }
  function screen(count) {
    const fields=ground.fields, n=fields.length, total=sectors.length;
    if(open.length<total*n) open=new Uint8Array(total*n);
    if(live.length<total) live=new Uint8Array(total);
    if(boxes.length<6*total) boxes=new Float64Array(6*total);
    if(far.length<n) far=new Uint8Array(n);
    let xlo=Infinity,xhi=-Infinity,ylo=Infinity,yhi=-Infinity,zlo=Infinity,zhi=-Infinity;
    for(let g=0;g<total;g++) {
      sectorBox(g,count,6*g);
      xlo=Math.min(xlo,boxes[6*g]);
      xhi=Math.max(xhi,boxes[6*g+1]);
      ylo=Math.min(ylo,boxes[6*g+2]);
      yhi=Math.max(yhi,boxes[6*g+3]);
      zlo=Math.min(zlo,boxes[6*g+4]);
      zhi=Math.max(zhi,boxes[6*g+5]);
    }
    for(let f=0;f<n;f++) far[f]=fields[f].outside(xlo,xhi,ylo,yhi,zlo,zhi,contact,tolerance)?1:0;
    for(let g=0;g<total;g++) {
      const at=6*g;
      live[g]=0;
      for(let f=0;f<n;f++) {
        open[g*n+f]=far[f]||fields[f].clearOf(boxes[at],boxes[at+1],boxes[at+2],boxes[at+3],boxes[at+4],boxes[at+5],contact,tolerance)?0:1;
        live[g]|=open[g*n+f];
      }
    }
  }
  function spotAt(s,pull,drop,out) {
    if(s<rimCount) {
      const k=3*s;
      out.x=(rim[k]-seatX)*pull+seatX;
      out.y=(rim[k+1]-seatY)*pull+seatY-drop;
      out.z=(rim[k+2]-seatZ)*pull+seatZ;
      return out;
    }
    const k=4*(s-rimCount), y=(midY-seatY)*pull+seatY-drop;
    out.x=(midX-seatX)*pull+seatX+footing[k]*pull;
    out.y=water+footing[k+2]*(y-water)+footing[k+3]*pull;
    out.z=(midZ-seatZ)*pull+seatZ+footing[k+1]*pull;
    return out;
  }
  function startGap(s) {
    if(starts[s]===starts[s]) return starts[s];
    spotAt(s,1,0,probe);
    return starts[s]=ground.touches(probe,0)?-1:ground.touches(probe,contact)?0:contact;
  }
  function reachable(s) {
    if(reaches[s]>=0) return reaches[s]===1;
    for(let k=0;k<4;k++) spotAt(s,k<2?1:most,k&1?lowest:0,reachCorners[k]);
    reaches[s]=ground.near(reachCorners,contact)?1:0;
    return reaches[s]===1;
  }
  function margin(pull,drop) {
    let size=Math.max(footingSize,Math.abs(seatX),Math.abs(seatY),Math.abs(seatZ),Math.abs(midX),Math.abs(midY),Math.abs(midZ),Math.abs(water));
    for(let k=0;k<rim.length;k++) size=Math.max(size,Math.abs(rim[k]));
    return roundingSlack*((1+4*size)*(1+Math.abs(pull))+Math.abs(drop));
  }
  function stepAt(s,k,out) {
    return varyPull?spotAt(s,values[k],0,out):spotAt(s,fixedValue,values[k],out);
  }
  function weigh(count) {
    if(count===weighed) return;
    weighed=count;
    const span=values[count-1]-values[0];
    for(let k=0;k<count;k++) weights[k]=span?(values[k]-values[0])/span:0;
  }
  function clearAt(row,count,gap) {
    const fields=ground.fields;
    for(let f=0;f<fields.length;f++) if((row<0||open[row+f])&&fields[f].sweep(sweepFrom,sweepTo,weights,0,count,gap,tolerance)<count) return false;
    return true;
  }
  function contactOf(s,row,count,pull0,drop0,pull1,drop1,bounded) {
    const fields=ground.fields, n=fields.length;
    weigh(count);
    stepAt(s,0,sweepFrom);
    stepAt(s,count-1,sweepTo);
    if(clearAt(row,count,contact)) return count;
    const gap=startGap(s);
    if(gap<0||gap<contact&&clearAt(row,count,gap)||!reachable(s)) return count;
    spotAt(s,pull0,drop0,phaseFrom);
    spotAt(s,pull1,drop1,phaseTo);
    let best=count;
    for(const field of bounded?ground.reaching(phaseFrom,phaseTo,gap):ground.reaching(null,null,gap)) {
      if(row>=0&&!open[row+fields.indexOf(field)]) continue;
      for(let k=field.sweep(sweepFrom,sweepTo,weights,0,best,gap,tolerance);k<best;k=field.sweep(sweepFrom,sweepTo,weights,k+1,best,gap,tolerance)) {
        if(field.touches(stepAt(s,k,probe),gap)) {
          best=k;
          break;
        }
      }
    }
    return best;
  }
  function search(start,end,increment,pull0,drop0,pull1,drop1,bounded,lead) {
    const total=rimCount+footing.length/4, n=ground.fields.length;
    let value=start;
    while(value<end) {
      values.length=0;
      weighed=-1;
      for(let next=value;next<end&&values.length<stepWindow;) {
        next=Math.min(end,next+increment);
        values.push(next);
      }
      let first=values.length, found=-1;
      if(lead>=0&&lead<total) {
        const hit=contactOf(lead,-1,first,pull0,drop0,pull1,drop1,bounded);
        if(hit<first) {
          first=hit;
          found=lead;
        }
      }
      if(first>0) screen(first);
      for(let g=0;g<sectors.length&&first>0;g++) if(live[g]) for(const s of sectors[g].members) {
        if(s===lead) continue;
        const hit=contactOf(s,g*n,first,pull0,drop0,pull1,drop1,bounded);
        if(hit<first) {
          first=hit;
          found=s;
        }
        if(!first) break;
      }
      if(first<values.length) {
        witness=found;
        return first?values[first-1]:value;
      }
      value=values[values.length-1];
    }
    witness=lead;
    return value;
  }
  function settle(solid,seat,composed,scale,yaw,layout,sizes) {
    shape??=outline();
    ground=solid;
    water=root.matrixWorld.elements[13];
    low=Infinity;
    farthest=0;
    seatX=seat.x;
    seatY=seat.y;
    seatZ=seat.z;
    const {angles,face,frame:orient,separate,margin:spacing}=layout;
    const count=angles.length;
    tipped.setFromAxisAngle(axis.set(Math.cos(yaw),0,Math.sin(yaw)),tilt);
    pose.compose(composed,tipped,size.setScalar(scale)).premultiply(root.matrixWorld);
    unpose.copy(pose).invert();
    unit=posed[3]===0&&posed[7]===0&&posed[11]===0&&posed[15]===1;
    facing.set(0,seat.y,seat.z).applyMatrix4(unpose).sub(face).normalize();
    orient(facing,sideways,upright,orbit);
    if(sizes[0]>0) corners(face,0,0,sizes[0]+spacing,sizes[1]+spacing);
    if(facing.y>.21&&count) for(let k=0;k<orbitSteps;k++) {
      const heading=k*2*Math.PI/orbitSteps;
      for(let i=0;i<count;i++) {
        const angle=angles[i]+heading;
        panels[i+1].set(orbit.x*Math.sin(angle),orbit.y*Math.cos(angle),sizes[2*i+2],sizes[2*i+3]);
      }
      if(count===2) separate(panels[1],panels[2]);
      for(let i=1;i<=count;i++) if(panels[i].z>0) corners(face,panels[i].x,panels[i].y,panels[i].z+spacing,panels[i].w+spacing);
    }
    for(let k=0;k<rimSteps;k++) {
      const a=k*2*Math.PI/rimSteps,c=Math.cos(a)*shape.rim,z=Math.sin(a)*shape.rim;
      extend(c,shape.low,z,6*k);
      extend(c,shape.high,z,6*k+3);
    }
    rimRanges();
    const middle=composedAt.copy(composed).applyMatrix4(root.matrixWorld);
    midX=middle.x;
    midY=middle.y;
    midZ=middle.z;
    footings(scale);
    starts=new Float64Array(rimCount+footing.length/4).fill(NaN);
    reaches=new Int8Array(rimCount+footing.length/4).fill(-1);
    most=Math.max(1,low<seat.y?(seat.y-water-contact)/(seat.y-low):Infinity);
    lowest=Math.max(0,middle.y-water);
    ground.place();
    const step=contact/Math.max(Math.sqrt(farthest),middle.distanceTo(seat)+shape.footing*scale);
    varyPull=true;
    fixedValue=0;
    tolerance=margin(most,0);
    const pull=search(1,most,step,1,0,most,0,Number.isFinite(most),marchWitness);
    marchWitness=witness;
    const deepest=Math.min((midY-seatY)*pull+seatY-water-(middle.y-water)/2,(low-seat.y)*pull+seat.y-water-contact);
    let drop=0;
    if(deepest>0) {
      varyPull=false;
      fixedValue=pull;
      tolerance=margin(pull,deepest);
      drop=search(0,deepest,contact,pull,0,pull,deepest,true,settleWitness);
      settleWitness=witness;
    }
    return {pull,drop};
  }
  const same=(a,b)=>Math.abs(a-b)<=1e-9*Math.max(1,Math.abs(a));
  const solved={key:[],layout:null,pull:1,drop:0};
  function placement(ground,yaw,full) {
    const layout=phase.signLayout;
    if(!layout) return {pull:1,drop:0};
    const config=phase.config;
    const seat=seatAt.set(config?.seat?.x??config?.eyeX??0,config?.seat?.y||config?.eyeY||260,config?.seat?.z??config?.eyeZ??350);
    const sizes=layout.measure(phase.folded);
    const key=[seat.x,seat.y,seat.z,full,Math.hypot(reading.position.x,reading.position.z),reading.scale.x,ground?.version,...layout.face.toArray(),...sizes];
    if(layout!==solved.layout||key.length!==solved.key.length||!key.every((v,i)=>same(v,solved.key[i]))) {
      solved.key=key;
      solved.layout=layout;
      Object.assign(solved,ground?settle(ground,seat,composedAt.set(reading.position.x,full,reading.position.z),reading.scale.x,yaw,layout,sizes):{pull:1,drop:0});
    }
    return solved;
  }
  return {height,rise,circle,move(eye,local,ground){
    const amount=populated&&phase.config?.tabletop&&phase.folded?
      ease((progress-.14)/.69)*(1-ease(phase.closeup||0)):0;
    const yaw=root.rotation.y;
    const theta=tilt*amount;
    const config=phase.config;
    const seatY=config?.seat?.y||config?.eyeY||260;
    const half=(config?.widthMm||110.93)*.471;
    const headroom=(half/(phase.scale?.value||1)-29.4)*seatY/(115+half)-5.8;
    const full=Math.min(25.8,Math.max(6.8,headroom))*reading.scale.y;
    root.updateWorldMatrix(true,false);
    const {pull,drop}=amount>0?placement(ground,yaw,full):{pull:1,drop:0};
    root.worldToLocal(seated.set(config?.seat?.x??config?.eyeX??0,seatY,config?.seat?.z??config?.eyeZ??350));
    rest.copy(reading.position);
    centre.copy(rest).setY(full).sub(seated).multiplyScalar(pull).add(seated);
    centre.y-=drop;
    const along=Math.min(1,amount*full/(centre.y-rest.y));
    centre.sub(rest).multiplyScalar(along).add(rest);
    reading.scale.multiplyScalar(1+along*(pull-1));
    const h=centre.y/reading.scale.y;
    frame.visible=h>.01;
    height.value=amount;
    frame.rotation.y=-yaw;
    frame.position.copy(centre).setY(rest.y);
    frame.scale.copy(reading.scale);
    plan.copy(centre).applyAxisAngle(vertical,yaw);
    circle.value.set(plan.z,reading.scale.x,plan.x);
    rise.value.set(h,Math.sin(theta),Math.cos(theta));
    reading.quaternion.setFromAxisAngle(axis.set(Math.cos(yaw),0,Math.sin(yaw)),theta);
    reading.position.copy(centre);
    local.copy(eye).sub(reading.position).divideScalar(reading.scale.x);
    if(frame.visible) {
      visitor.value.copy(eye).sub(frame.position).divideScalar(frame.scale.x).applyAxisAngle(vertical,yaw);
      local.applyQuaternion(revert.copy(reading.quaternion).invert());
    }
  }};
}
