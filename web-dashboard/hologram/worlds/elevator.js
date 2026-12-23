import { readingWidthMm } from '../../../ios-app/Renderer/tabletop.js';

export const vertexShader = `
  attribute float surface;
  uniform float signRise;
  uniform vec3 mast,rail;
  varying vec3 p, n;
  varying float part;
  void main(){
    p = position;
    n = normal;
    part = surface;
    if (part>5.5) {
      float side=sign(p.x);
      if(mast.y>0.) {
        vec3 high=mast+side*rail;
        if(part==6.) {
          vec3 base=vec3(p.x*.78,27.47,0.);
          p=mix(base,high,step(25.,p.y))+vec3(p.x-side*2.1,0.,p.z-5.48)*1.72;
          n=normalize(n-.23*vec3(0.,dot(n.xz,high.xz-base.xz),0.));
        } else {
          vec3 foot=vec3(side*2.1*.78,27.47,0.), heel=foot+vec3(side*1.83,0.,0.);
          vec3 brace=mix(foot,high,.3333)-heel, m=vec3(n.x,n.z,-n.y);
          p=heel+brace*step(4.63,p.z)+vec3(p.x-side*2.1,0.,24.18-p.y)*1.72;
          n=normalize(m*brace.y-vec3(0.,dot(m.xz,brace.xz),0.));
        }
      } else if(part==6.) p.y += step(25.,p.y)*signRise;
      part = 2.;
    }
    gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.);
  }
`;

export const fragmentShader = `
  varying vec3 p, n;
  varying float part;
  uniform vec3 eye, tint;
  uniform vec4 alloy;
  uniform float level, limit, known, cached, focused, time, seed, finish;
  float line(float x,float width,float aa){
    return 1.-smoothstep(width,width+aa,abs(x));
  }
  float sp(vec3 a,vec3 b,float k){
    return pow(max(0.,dot(a,b)),k);
  }
  vec3 env(vec3 r,vec3 s,vec3 g){
    return mix(vec3(.29,.157,.067),vec3(.125,.21,.32),smoothstep(-.35,.42,r.y))
      +g*sp(r,s,12.)*4.+vec3(.55,.67,.76)*sp(r,normalize(vec3(-.8,.2,.62)),8.);
  }
  vec4 cell(vec2 q){
    q.x+=.5*floor(q.y);
    vec3 h=fract(floor(q).xyx*vec3(.1031,.103,.0973));
    h+=dot(h,h.yzx+33.3);
    h=fract((h.xxy+h.yzz)*h.zyx);
    vec2 d=fract(q)-.5-(h.xy-.5)*.26, r=d*vec2(1.,1.35);
    return vec4(d,h.x,max(0.,1.-dot(r,r)*4.4));
  }
  void main(){
    float y=p.y-1., x=min(abs(p.x),abs(p.z));
    float angle=atan(p.x,p.z+.00001);
    vec2 sheet=vec2(angle*4.3+seed,p.y);
    float patina=noise(sheet*vec2(5.,.6));
    float speck=noise(sheet*27.);
    float seam=abs(fract(y/2.6+.5)-.5);
    float aa=max(.001,fwidth(p.y));
    float ax=max(.001,fwidth(x));
    float flute=sin(y*22.)*(1.-smoothstep(.062,.168,aa));
    vec3 Ns=normalize(n), N=part<.5?normalize(Ns+vec3(0.,.32*flute,0.)):Ns;
    vec3 V=normalize(eye-p), R=reflect(-V,N), sun=normalize(vec3(-.84,.44,-.56));
    float edge=pow(1.-clamp(dot(N,V),0.,1.),3.), lit=max(0.,dot(N,sun));
    vec3 gold=vec3(1.,.54,.19), sky=env(R,sun,gold);
    vec3 steel=(sky+gold*(lit*1.35+edge*.56))*(.76+.27*patina+.15*speck)*alloy.rgb;
    float rust=smoothstep(.65,.93,patina*.85+.2*speck+(.12+.24*alloy.w)*exp(-18.*seam));
    vec3 rgb=mix(steel,vec3(.18,.054,.018)*(1.+lit),rust*(.46+.68*alloy.w));
    if(part<.5){
      rgb*=.85+.12*flute-.32*line(seam,.009,aa*.32);
      rgb*=.61+.39*smoothstep(0.,1.5,min(y,23.3-y));
      float rivet=length(vec2(fract(sheet.x*2.)-.5,seam*5.));
      rgb+=vec3(.41)*line(rivet,.059,aa)*(1.-smoothstep(.06,.18,aa));
      if(finish==1.) rgb=mix(rgb,rgb.bgr*.52+gold*.17,.62);
      if(finish==2.) rgb*=vec3(.54,.64,.74);
      if(finish==3.) rgb=rgb*.32+vec3(.03,.49,.72)*(.21+line(seam,.015,aa*.27)+edge);
      if(y>=0. && y<=20.8){
        float pane=line(x,1.1,ax), frm=line(x,1.22,ax);
        float tick=abs(fract(y/1.04+.5)-.5);
        float major=line(abs(fract(y/5.2+.5)-.5),.012,aa*.17);
        float graduations=line(tick,.028,aa*.46)*step(1.23,x)*(1.-step(1.49+.36*major,x));
        rgb=mix(rgb,vec3(.98,.85,.61),graduations*.86);
        if(frm>.001){
        float sx=abs(p.x)<abs(p.z)?(p.z<0.?-p.x:p.x):(p.x<0.?p.z:-p.z), u=clamp(sx/1.1,-1.,1.), au=abs(u);
        vec3 Tw=vec3(Ns.z,0.,-Ns.x), key=vec3(-.82,.46,.34);
        rgb=mix(rgb,(vec3(.025)+sky*.24+gold*max(0.,dot(Ns+Tw*(u*.72),key))*.34)*(.32+.68*smoothstep(1.11,1.16,x)),frm);
        if(pane>.001){
        bool holo=finish==3., ov=limit>=0. && y>limit;
        float cap=.58+.42*smoothstep(0.,.45,min(y,20.8-y)), cv=u*.68, gz=sqrt(max(.08,1.-cv*cv)), px=max(ax,aa);
        float kf=1.-smoothstep(.28,.85,px*3.), ff=1.-smoothstep(.22,.68,px*7.5);
        vec4 wb=cell(vec2(sx*3.+seed,y*1.8));
        vec2 bd=wb.xy*(step(.72,wb.z)*wb.w*kf*1.5);
        vec3 Ng=normalize(Ns*gz+Tw*(cv+bd.x)+vec3(0.,bd.y,0.));
        float e1=1.-clamp(dot(Ng,V),0.,1.); e1*=e1;
        float fr=.045+.955*e1*e1, et=au*au*au;
        vec3 Rg=reflect(-V,Ng), H1=normalize(key+V), H2=normalize(sun+V);
        vec2 rf=-vec2(dot(V,Tw),V.y)/max(.24,dot(V,Ns));
        float ao=(1.-.46*et)*(1.-.44*smoothstep(.5,.8,-u*dot(Tw,key))), bands=smoothstep(.42,.56,fract((p.y+sx)*1.9));
        vec3 inner;
        if(known<.5 || level<=0. || y>level){
        float dl=dot(Ns-Tw*(clamp(u+rf.x*.38,-1.,1.)*.74),key);
        inner=(vec3(.008,.014,.022)*(1.+max(0.,-dl))+gold*max(0.,dl)*(.025+.02*speck))*cap*(1.-.45*et);
        if(known<.5) inner+=vec3(.14,.17,.21)*bands*(.55+.45*gz);
        else if(level>0.) inner*=.32+.68*smoothstep(0.,.55,y-level);
        }else{
        vec2 gp=vec2(sx,y)+rf*.12;
        float str=noise(gp*2.+seed);
        vec4 k1=cell(gp*vec2(3.,4.6)+seed*3.), k2=cell(gp*vec2(7.5,11.2)+seed*7.);
        float cr=mix(.8+.3*str,.26+.74*sqrt(k1.w),kf)*mix(1.,.68+.48*sqrt(k2.w),ff);
        vec3 Nk=normalize(Ns*gz+Tw*(u*.64+k1.x*kf*1.2+k2.x*ff*.5)+vec3(0.,k1.y*kf+k2.y*ff*.45,0.));
        float dk=dot(Nk,key), gw=smoothstep(-.45,.85,dk);
        vec3 hi=ov?vec3(1.28,.07,.014):holo?vec3(.05,.82,1.24):vec3(1.02,.66,.1)*(.78+.34*sqrt(max(tint,vec3(.02))));
        if(!ov && !holo && finish>.5) hi*=finish<1.5?vec3(1.06,.94,.8):vec3(.92,.97,1.06);
        vec3 alb=mix(hi*hi*.32,hi,.28+.72*mix(str,k1.z*.7+k2.z*.3,kf))*(.84+.3*str);
        inner=alb*(vec3(.14)+(holo?vec3(.4,.9,1.1):gold)*(max(0.,dk)*1.55+max(0.,dot(Nk,sun))*.55+gw*.45)+vec3(.125,.21,.32)*max(0.,-dk))*cr*ao*cap*(1.+.24*focused);
        vec2 j=(fract((k1.z+k2.z*ff)*vec2(17.,41.))-.5)*1.25;
        vec3 fk=normalize(Nk+Tw*j.x+vec3(0.,j.y,0.));
        inner+=(hi*1.55+.26)*(sp(fk,H1,44.)*1.7+sp(fk,H2,38.)*1.05)*(k1.w*kf+k2.w*ff*.85)*(.32+.68*gw)*(1.+.35*focused)*ao;
        if(cached>.5) inner=mix(inner,inner*.28+vec3(.09,.12,.16),bands*.86);
        inner+=(hi*(1.-smoothstep(0.,.42,level-y))*(.4+.6*gw)+(hi*1.7+.55)*line(level-y,.052,aa)*(1.+.28*focused))*(.5+.5*gz);
        }
        float dc=au-.86;
        vec3 glass=inner*mix(vec3(1.),vec3(.55,.67,.76),et*.7)*(1.-fr*.68)+env(Rg,key,gold)*(.06+.62*fr)*(.5+.5*smoothstep(.7,.92,au))
        +(.62+.38*gold)*(sp(Ng,H1,128.)*2.5+sp(Ng,H1,22.)*.36+sp(Ng,H2,84.)*1.25)*cap
        +vec3(.55,.67,.76)*exp(-260.*dc*dc)*(.22+.48*max(0.,dot(Ng,key)+.35));
        rgb=mix(rgb,glass,pane);
        }
        }
        if(limit>=0. && x<2.13 && (limit<20.8 || x>1.1)){
          float datum=line(y-limit,.048,aa*.6);
          rgb=mix(rgb,vec3(2.6,2.1,1.6),datum*(x>1.1?1.:.72));
        }
      }
    }else if(part<1.5) rgb=vec3(.33,.253,.16)*(.29+speck*.48+lit+patina*.3);
    else if(part<2.5) rgb*=.46;
    else if(part<3.5) {
      vec3 tile=mix(vec3(.027,.071,.093),vec3(.54,.082,.031),smoothstep(.28,.47,alloy.w));
      float rib=.5+.5*cos(32.*angle);
      float lip=1.-smoothstep(24.63,25.,p.y);
      rgb=mix(rgb*.51,tile*(lit+.54),.51+.22*patina)*(.78+.41*rib);
      rgb+=gold*(.055+.26*lip+.4*edge);
    }
    else if(part<4.5) rgb=gold*(.29+.94*lit+.25*speck);
    else rgb=vec3(4.,.12,.018)*(.46+.42*sin(time*4.+seed)+focused);
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function postPicking(body,{mast,rail,signRise}) {
  body.pickInputs=[mast.value,rail.value,signRise];
  const steel=Object.create(body);
  const cast=body.raycast;
  steel.geometry=Object.create(body.geometry);
  steel.geometry.boundingSphere=body.boundingSphere;
  steel.geometry.boundingBox=null;
  const {surface,position}=body.geometry.attributes;
  const brace=new mast.value.constructor();
  steel.getVertexPosition=(index,point)=>{
    point.fromBufferAttribute(position,index);
    const part=surface.getX(index);
    if (part<6) return point;
    const {x,y,z}=point;
    if (mast.value.y<=0) {
      if (part===6 && y>=25) point.y+=signRise.value;
      return point;
    }
    const side=Math.sign(x);
    if (part===6) {
      if (y>=25) point.copy(mast.value).addScaledVector(rail.value,side);
      else point.set(x*.78,27.47,0);
      point.x+=(x-side*2.1)*1.72;
      point.z+=(z-5.48)*1.72;
      return point;
    }
    point.set(side*(2.1*.78+1.83),27.47,0);
    if (z>=4.63) point.set(side*2.1*.78,27.47,0).lerp(brace.copy(mast.value).addScaledVector(rail.value,side),.3333);
    point.x+=(x-side*2.1)*1.72;
    point.z+=(24.18-y)*1.72;
    return point;
  };
  body.raycast=(caster,hits)=>{
    const start=hits.length;
    cast.call(steel,caster,hits);
    for (let i=start;i<hits.length;i++) hits[i].object=body;
  };
}

const swivelBar=.11;

const plate={wide:9.66,deck:5.26,across:9.87,rise:4.71};

function zigzag(across,rise,turn) {
  const aside=2*turn(rise/across), sideways=Math.min(1,aside), upward=Math.min(1,2-aside);
  const pace=Math.max(.5/Math.max(across,rise),Math.min((1-sideways)/(across*(3+sideways)),1/rise));
  return {pace,sideways,upward};
}

export function signRack(T,kit,count,sign,legible) {
  const {phase}=kit;
  const right=new T.Vector3(), up=new T.Vector3(), normal=new T.Vector3();
  const rotation=new T.Matrix4();
  const reach=5.2*Math.max(0,count-2);
  const center=new T.Vector3(),span=new T.Vector3(),storey=new T.Vector3();
  const seat=new T.Vector3(), fromRight=new T.Vector3(),fromNormal=new T.Vector3(),fromSpan=new T.Vector3(),fromCenter=new T.Vector3();
  const turn=ratio=>T.MathUtils.smoothstep(ratio,1.5,3);
  const early=(from,to,share)=>T.MathUtils.lerp(from,to,T.MathUtils.clamp(2*share-(Math.abs(to)<Math.abs(from)),0,1));
  let height=35,scale=1,wide=1,lift=0,aside=0;
  const wall=new T.Vector3(),floor=new T.Vector3(),steep=new T.Vector3(),corner=new T.Vector3();
  const boards=Array.from({length:count},(_,i)=>({along:10.4*i-5.2*(count-1),level:count>1 ? i%2-.5 : 0}));
  const placed=(target,{along,level})=>target.copy(center).addScaledVector(span,along).addScaledVector(storey,level);
  function fitGlass(){
    const {root}=kit;
    const passes=phase.passes;
    const eye=passes[0].camera.position;
    wall.setFromMatrixColumn(passes[0].camera.matrixWorld,2);
    floor.setFromMatrixColumn(passes[1].camera.matrixWorld,2);
    wall.divideScalar(eye.dot(wall));
    floor.divideScalar(eye.dot(floor));
    steep.setFromMatrixColumn(passes[0].camera.matrixWorld,1);
    const width=readingWidthMm(phase.config)*passes[0].unitsPerMm;
    const top=(passes[0].farMm-(phase.reservedTop||0)-1.2)*passes[0].unitsPerMm;
    let left=-Infinity,rightmost=Infinity,over=0;
    for(const board of boards) for(let j=0;j<4;j++){
      placed(corner,board)
        .addScaledVector(right,(j&1?.5:-.5)*plate.wide*scale)
        .addScaledVector(up,(j&2?2.25:-2.28)*scale*sign.tall).applyMatrix4(root.matrixWorld);
      const depth=Math.min(corner.dot(wall),corner.dot(floor));
      const room=.48*width*(1-depth);
      const shift=eye.x*depth-corner.x;
      left=Math.max(left,shift-room);
      rightmost=Math.min(rightmost,shift+room);
      const near=corner.dot(wall);
      over=Math.max(over,corner.dot(steep)-near*eye.dot(steep)-top*(1-near));
    }
    const x=T.MathUtils.clamp(0,left,rightmost);
    if(x || over){
      center.applyMatrix4(root.matrixWorld).addScaledVector(steep,-over);
      center.x+=x;
      root.worldToLocal(center);
    }
  }
  function onWall(pass){
    const {root}=kit;
    const {unitsPerMm}=pass;
    const width=readingWidthMm(phase.config)*unitsPerMm;
    const angle=-pass.camera.rotation.x;
    const c=Math.cos(angle),s=Math.sin(angle);
    const yaw=root.rotation.y;
    const a=Math.sin(yaw),b=Math.cos(yaw);
    right.set(b,0,a);
    up.set(s*a,c,-s*b);
    normal.crossVectors(right,up);
    const eye=pass.camera.position;
    const near=(pass.nearMm+1.2)*unitsPerMm,far=(pass.farMm-(phase.reservedTop||0)-1.2)*unitsPerMm;
    const zoom=root.matrixWorld.getMaxScaleOnAxis();
    const deck=plate.deck*sign.tall, {pace,sideways,upward}=zigzag(Math.abs(b),Math.abs(a),turn), pairs=+(count>1);
    const columns=1+(count-1)*pace*Math.abs(b)+pairs*sideways, rows=1+(count-1)*pace*Math.abs(a)+pairs*upward;
    corner.set(0,.5*(near+far)*c,-.5*(near+far)*s);
    const step=Math.min(Math.max(1.27,legible(root.worldToLocal(corner)))*zoom,.92*width/(10.4*columns),.97*(far-near)/(deck*rows));
    const dx=10.4*step*pace*b, dy=deck*step*pace*a;
    lift=Math.sign(b)*upward*(deck*step+Math.abs(dy));
    aside=-Math.sign(a)*sideways*(10.4*step+Math.abs(dx));
    const heights=boards.map(({along,level})=>along/10.4*dy+level*lift);
    const limit=.47*width-4.88*step-Math.max(...boards.map(({along,level})=>Math.abs(along/10.4*dx+level*aside)));
    center.set(-3,height+9/zoom,-2).applyMatrix4(root.matrixWorld);
    const distance=eye.y*s+eye.z*c;
    const focus=T.MathUtils.clamp((center.y*s+center.z*c)/distance,.001,.58);
    const forward=(5.2*(count-1)*Math.abs(a)+5.4)*zoom*c;
    const ridge=forward+((29.8*phase.towerHeight.value-height)*zoom-9)*s+.4*step;
    const depth=Math.min(.58,focus+Math.max(0,ridge)/distance);
    const u=T.MathUtils.clamp((center.x-focus*eye.x)/(1-focus),-limit,limit);
    const v=T.MathUtils.clamp(((center.y-focus*eye.y)*c-(center.z-focus*eye.z)*s)/(1-focus),
      near+.46*deck*step-Math.min(...heights),far-.46*deck*step-Math.max(...heights));
    center.set(u,v*c,-v*s).lerp(eye,depth);
    root.worldToLocal(center);
    span.copy(right).multiplyScalar(dx).addScaledVector(up,dy).multiplyScalar((1-depth)/(10.4*zoom));
    lift*=(1-depth)/zoom;
    aside*=(1-depth)/zoom;
    scale=step*(1-depth)/zoom;
  }
  kit.prepareView(eye=>{
    if(!phase.config?.tabletop || !phase.folded) return;
    seat.copy(eye);
    const tilt=eye.y/Math.max(1,Math.hypot(eye.x+3,eye.z+2));
    height=34+9*(1-T.MathUtils.smoothstep(tilt,.15,.66))+28*(phase.towerHeight.value-1);
    wide=1;
    for(const side of [-1,1]) wide=Math.max(wide,legible(corner.set(-3+5.2*side*(count-1),height,-2)));
    height+=2.28*(wide*sign.tall-1);
    const blend=phase.passes?.length===2 ? phase.config.stripMm>0 ? 1 : T.MathUtils.smootherstep(phase.closeup||0,0,.38) : 0;
    if(blend<1){
      normal.set(eye.x+3,eye.y-height,eye.z+2);
      const distance=normal.length();
      normal.normalize();
      right.set(normal.z,0,-normal.x).normalize();
      up.crossVectors(normal,right);
      const size=wide*(1+reach*Math.abs(normal.x)/distance), deck=.49*sign.tall*size;
      const {pace,sideways,upward}=zigzag(Math.abs(right.x)/(.969*size),Math.abs(up.x)/deck,turn), spacing=Math.max(1,pace)-1;
      span.set(1,0,0).addScaledVector(right,spacing*right.x).addScaledVector(up,spacing*up.x);
      lift=10.4*Math.sign(right.x)*upward*(deck+(1+spacing)*Math.abs(up.x));
      aside=-10.4*Math.sign(up.x)*sideways*(.969*size+(1+spacing)*Math.abs(right.x));
      center.set(-3,height,-2).addScaledVector(up,(count>1 ? .5*Math.abs(lift) : 0)+spacing*Math.abs(up.x)*5.2*(count-1));
      scale=wide;
    }
    if(blend===1) onWall(phase.passes[0]);
    else if(blend>0){
      const from={lift,aside};
      fromCenter.copy(center);
      fromRight.copy(right);
      fromNormal.copy(normal);
      fromSpan.copy(span);
      onWall(phase.passes[0]);
      right.lerp(fromRight,1-blend).normalize();
      normal.lerp(fromNormal,1-blend).normalize();
      up.crossVectors(normal,right).normalize();
      normal.crossVectors(right,up);
      center.lerp(fromCenter,1-blend);
      span.lerp(fromSpan,1-blend);
      lift=early(from.lift,lift,blend);
      aside=early(from.aside,aside,blend);
      scale=wide+blend*(scale-wide);
      const axis=fromRight.subVectors(seat,center);
      const depth=span.dot(normal)/Math.max(1,axis.dot(normal));
      const across=span.dot(right)-axis.dot(right)*depth, rise=span.dot(up)-axis.dot(up)*depth;
      for(const [i,one] of boards.entries()) for(const other of boards.slice(i+1)){
        const along=other.along-one.along, level=other.level-one.level;
        const room=Math.max(Math.abs(across*along+aside*level)/plate.across,Math.abs(rise*along+lift*level)/(plate.rise*sign.tall));
        scale=Math.min(scale,room/(1+reach*Math.abs(depth)));
      }
    }
    storey.copy(up).multiplyScalar(lift).addScaledVector(right,aside);
    if(blend<1 && phase.passes?.length===2) fitGlass();
    rotation.makeBasis(right,up,normal);
  });
  return (board,silo,uniforms,i)=>{
    board.quaternion.setFromRotationMatrix(rotation);
    board.scale.setScalar(scale);
    placed(board.position,boards[i]).sub(silo.position);
    if(phase.closeup>0){
      const delta=seat.y-board.position.y;
      const fraction=T.MathUtils.smootherstep(phase.closeup,0,.63);
      const odd=boards[i].level+.5, deck=height+.67*up.y*(lift*odd-Math.min(0,lift))+.18*Math.abs(aside)*odd;
      const ratio=1+fraction*(T.MathUtils.clamp((seat.y-deck)/Math.max(.01,delta),.2,3)-1);
      board.position.add(silo.position).sub(seat).multiplyScalar(ratio).add(seat).sub(silo.position);
      board.scale.multiplyScalar(ratio);
    }
    uniforms.mast.value.copy(board.position).addScaledVector(normal,-.112*board.scale.x)
      .addScaledVector(up,-(.63+1.59*T.MathUtils.smootherstep(phase.closeup||0,0,.38))*sign.tall*board.scale.x);
    uniforms.mast.value.y/=phase.towerHeight.value;
    const facing=2*T.MathUtils.smoothstep(right.x,-.5,.5)-1;
    uniforms.rail.value.set((1-Math.abs(facing))*swivelBar,0,0).addScaledVector(right,2.22*facing).multiplyScalar(board.scale.x);
  };
}
