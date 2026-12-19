const crownVertex=`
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
  phase.fitSigns=(face,right,up,panels)=>{
    const eye=phase.passes?.[0]?.camera.position;
    if (!eye || !phase.config?.tabletop || !phase.folded) return 1;
    const m=reading.matrixWorld;
    center.copy(face).applyMatrix4(m);
    across.copy(right).add(face).applyMatrix4(m).sub(center);
    above.copy(up).add(face).applyMatrix4(m).sub(center);
    const theta=(phase.config.angle-90)*Math.PI/180;
    const s=Math.sin(theta), c=Math.cos(theta);
    const edge=phase.config.widthMm*.462;
    const floor=phase.floorExtent*phase.scale.value-2;
    const wall=phase.passes[0].farMm-(phase.reservedTop||0)-3;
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
  };
  const populated=!!reading.getObjectByName('Caldera');
  let progress=1;
  kit.animate(t=>{progress=t;});
  const ease=x=>{const f=Math.max(0,Math.min(1,x));return f*f*(3-2*f);};
  const height={value:0};
  return {height,rise,move(eye,local){
    const amount=populated&&phase.config?.tabletop&&phase.folded?
      ease((progress-.14)/.69)*(1-ease(phase.closeup||0)):0;
    const yaw=root.rotation.y;
    const theta=.135*amount;
    const seat=phase.config?.seat?.y||phase.config?.eyeY||260;
    const half=(phase.config?.widthMm||110.93)*.471;
    const headroom=(half/(phase.scale?.value||1)-29.4)*seat/(115+half)-5.8;
    const h=Math.min(25.8,Math.max(6.8,headroom))*amount;
    frame.visible=h>.01;
    height.value=amount;
    frame.rotation.y=-yaw;
    frame.position.copy(reading.position);
    frame.scale.copy(reading.scale);
    rise.value.set(h,Math.sin(theta),Math.cos(theta));
    reading.quaternion.setFromAxisAngle(axis.set(Math.cos(yaw),0,Math.sin(yaw)),theta);
    reading.position.y=h*reading.scale.y;
    local.copy(eye).sub(reading.position).divideScalar(reading.scale.x);
    if(frame.visible) {
      visitor.value.copy(eye).sub(frame.position).divideScalar(frame.scale.x).applyAxisAngle(axis.set(0,1,0),yaw);
      local.applyQuaternion(revert.copy(reading.quaternion).invert());
    }
  }};
}
