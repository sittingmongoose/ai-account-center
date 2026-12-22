import { routes, pilot, courseAt, earshot, passage } from './coast-clock.js';
import { shaderFloat } from './motion-phase.js';
import { inTheWay } from './frame-flight.js';
import { boatLane } from './boat-lane.js';

const farDepth=.1,masthead=9,sailEdges=[[[-4.5,1.7,1.1],[.5,8.2,1.1]],[[6.9,1.5,.2],[1,7.8,.8]]];

export const foam=`
  uniform vec4 cutters[${2*routes.length}];
  const float wakeEnd=22.;
  vec3 trail(vec3 water,vec2 route,vec2 dx,vec2 dy,float arc,float gap){
    vec3 eddy=textureGrad(northsea,route*.127+seconds*vec2(.18,.013),dx*.127,dy*.127).rgb-.5;
    vec3 rill=textureGrad(northsea,route*.45+vec2(seconds*.223,0.)+.18*eddy.xy,dx*.45,dy*.45).rgb-.5;
    float aft=max(.0,-route.x);
    float side=abs(route.y-arc*aft*aft+eddy.r*.83+rill.g*.27);
    float wake=side-.18*gap-.27+.16*eddy.x;
    float wave=exp(-abs(wake)*2.2)+.4*exp(-abs(wake+.77)*4.);
    float fromHull=smoothstep(0.,1.4,gap)*(1.-smoothstep(4.,wakeEnd,gap));
    float wash=wave*fromHull;
    float churn=exp(-abs(side-.22)*1.41)*smoothstep(8.7,10.3,gap)*(1.-smoothstep(11.,20.,gap));
    float foam=.24+.66*smoothstep(-.22,.23,eddy.b+.59*rill.b);
    float wavelet=.5+.5*cos(3.6*gap-seconds*4.77+eddy.b*4.);
    float mist=clamp((wash*(.78+.42*wavelet)+.84*churn)*foam,0.,1.);
    float heel=exp(-abs(side-1.06)*4.)*smoothstep(.44,2.9,gap)*(1.-smoothstep(8.,10.6,gap));
    float inside=1.-smoothstep(8.,11.,abs(route.y));
    mist*=inside;
    heel*=inside;
    vec3 surf=mix(vec3(.27,.67,.91),vec3(.9,.95,1.),daylight);
    vec3 flash=vec3(1.5,.5,.14)*(1.-daylight)*heel*max(.0,.43+2.*rill.g);
    return mix(water,mix(vec3(.008,.059,.081),surf,mist)+flash,clamp(mist+.48*heel,0.,.89));
  }
  vec3 backwash(vec3 water,vec2 point){
    vec2 dx=dFdx(point),dy=dFdy(point);
    for(int i=0;i<${2*routes.length};i+=2){
      vec4 along=cutters[i],across=cutters[i+1];
      vec2 route=vec2(dot(point,along.xy)+along.z,dot(point,across.xy)+across.z);
      float gap=5.75-route.x;
      if(gap>0.&&gap<wakeEnd&&abs(route.y)<11.){
        mat2 course=mat2(along.x,across.x,along.y,across.y);
        water=trail(water,route,course*dx,course*dy,along.w,gap);
      }
    }
    return water;
  }
`;

const sailVertex=`
  attribute vec3 voyage;
  attribute vec2 paint;
  uniform float seconds,farHeight;
  uniform vec3 balance,lantern;
  uniform vec4 fleet[${routes.length}],overFrame;
  uniform vec2 opening;
  varying vec4 pane;
  varying vec2 beamRay;
  varying vec3 cloth,n;
  varying vec3 deck;
  void main(){
    vec4 berth=fleet[int(voyage.y)];
    vec2 tangent=vec2(cos(berth.z),sin(berth.z));
    vec2 waterward=vec2(-tangent.y,tangent.x);
    vec3 local=position;
    float phase=voyage.x*9.+seconds*1.36;
    vec2 waves=sin(vec2(phase,phase*1.77+voyage.x));
    float canvas=step(1.99,paint.x)*step(paint.x,3.01);
    local.z+=canvas*(.026*local.y*waves.y+.037*sin(local.x*3.+phase*4.));
    local.x+=canvas*local.y*.009*cos(phase*.91);
    bool flagship=voyage.z>1.5;
    if(paint.x>10.5){
      float u=(.86-local.x)/2.46;
      local.z+=u*(.57*sin(phase*4.6-7.*u)+.09*sin(phase*9.1-13.*u));
      local.y+=u*(.114*sin(phase*4.6-6.2*u)+.075*cos(phase*2.8));
    }
    float heel=.104+.063*waves.x+.022*waves.y;
    float pitch=.045*waves.y-.031*waves.x;
    if(flagship){
      heel=.095+.041*waves.x+.54*balance.z;
      pitch=.013*waves.y+balance.y;
    }
    vec3 face=normal;
    mat2 roll=mat2(cos(heel),sin(heel),-sin(heel),cos(heel));
    mat2 trim=mat2(cos(pitch),sin(pitch),-sin(pitch),cos(pitch));
    local.yz=roll*local.yz;
    local.xy=trim*local.xy;
    face.yz=roll*face.yz;
    face.xy=trim*face.xy;
    vec3 p=local*voyage.z;
    p.y+=flagship ? balance.x+.064 : .131*waves.x+.098*waves.y+.088;
    p.xz=berth.xy+tangent*p.x+waterward*p.z;
    p.y*=mix(1.,farHeight,berth.w);
    beamRay=p.xz-lantern.xz;
    n=normalMatrix*vec3(tangent.x*face.x+waterward.x*face.z,face.y,tangent.y*face.x+waterward.y*face.z);
    cloth=vec3(paint.xy,voyage.z);
    deck=position;
    vec4 world=modelMatrix*vec4(p,1.),center=modelMatrix*vec4(berth.x,0.,berth.y,1.);
    world.z=mix(world.z,center.z,${shaderFloat(1-farDepth)}*berth.w);
    gl_Position=projectionMatrix*viewMatrix*world;
    pane=vec4(gl_Position.xy/opening,gl_Position.w,overFrame[int(voyage.y)]);
  }
`;

const sailFragment=`
  varying vec4 pane;
  varying vec3 cloth,n,deck;
  varying vec2 beamRay;
  uniform float daylight,twilight,sweepAngle,seconds;
  void main(){
    float shown=max(abs(pane.x),abs(pane.y))>pane.z ? pane.w : 1.;
    if(shown<.004) discard;
    float type=cloth.x;
    vec3 blue=vec3(.053,.116,.18);
    vec3 sunset=vec3(1.14,.48,.16);
    vec3 wood=vec3(.29,.115,.064);
    vec3 sun=mix(vec3(.38,.73,.97),vec3(1.04,1.,.86),daylight);
    sun=mix(sun,vec3(1.38,.72,.36),twilight*.72);
    float direct=abs(dot(normalize(n),normalize(vec3(-.56,.55,.69))));
    float beam=pow(max(.0,dot(normalize(beamRay),vec2(cos(sweepAngle),sin(sweepAngle)))),93.);
    float hero=step(1.5,cloth.z);
    vec3 base=type<.5?mix(blue,wood,.24):type<1.5?vec3(.83,.56,.28):wood;
    if(type>1.5 && type<3.5){
      float stripe=cloth.y;
      float seam=abs(fract(deck.y*1.81+deck.x*.17)-.5);
      float panel=.78+.155*smoothstep(.025,.128,seam);
      float back=smoothstep(.18,1.32,abs(deck.x));
      vec3 linen=mix(vec3(.95,.87,.68),vec3(.17,.41,.56),stripe);
      if(type>2.5) linen=mix(vec3(.94,.41,.19),vec3(.97,.77,.38),stripe);
      if(hero>.5){
        float edge=smoothstep(.1,.18,abs(deck.y-3.18));
        float band=smoothstep(.075,.115,abs(deck.y-4.35));
        linen=type<2.5 ? mix(vec3(1.,.88,.51),mix(vec3(1.,.335,.054),vec3(.86,.056,.009),edge),band) : vec3(.99,.89,.71);
        linen*=1.3+.34*abs(sin(deck.x*.53));
      }
      base=linen*panel*(.74+.32*back);
    }
    vec3 light=base*sun*(.17+.55*daylight+.31*direct)+base*sunset*(beam*.81+.35*exp(-abs(deck.y-1.68)*1.36));
    if(type>4.5) light=type<5.5?vec3(3.7,1.38,.275):type<6.5?vec3(.03,.96,.62):vec3(3.55,.065,.016);
    if(type>7.5){
      vec3 tint=type<8.5?vec3(1.,.15,.022):type<9.5?vec3(.11,.24,.28):type<10.5?vec3(1.,.31,.039):vec3(1.,.114,.018);
      light=tint*(.53+.39*direct+.3*daylight+beam*sunset);
    }
    if(hero>.5&&type>1.5&&type<3.5){
      float edge=1.-smoothstep(.05,.12,abs(deck.x-.81));
      light+=base*vec3(1.,.46,.13)*(.28+.39*edge)*(1.-daylight);
    }
    gl_FragColor=vec4(light*shown,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function flotilla(T) {
  const xyz=[], paint=[], indexes=[], path=[];
  for(const [berth,[heading,,scale,pace,shade]] of routes.entries()) {
    const pilot=scale>1.5,tender=!pilot&&pace>1.03;
    function put(point,kind,tone=shade) {
      xyz.push(...point);
      paint.push(kind,tone);
      path.push(heading,berth,scale);
      return xyz.length/3-1;
    }
    function join(a,b,c,d) {
      indexes.push(a,b,d,b,c,d);
    }
    function surface(width,height,kind,map,tone) {
      let prev;
      for(let j=0;j<=height;j++) {
        const row=[];
        for(let i=0;i<=width;i++) {
          const u=i/width,v=j/height;
          row.push(put(map(u,v),kind,tone?.(u,v)));
          if(i&&j) join(prev[i-1],prev[i],row[i],row[i-1]);
        }
        prev=row;
      }
    }
    function spar(a,b,r,kind=4) {
      const line=new T.Vector3().fromArray(b).sub(new T.Vector3().fromArray(a));
      const w=new T.Vector3().crossVectors(line,Math.abs(line.y)>Math.abs(line.z)?new T.Vector3(0,0,1):new T.Vector3(0,1,0)).normalize().multiplyScalar(r);
      const d=new T.Vector3().crossVectors(w,line).normalize().multiplyScalar(r);
      surface(5,1,kind,(u,v)=>{
        const angle=u*2*Math.PI;
        return new T.Vector3().fromArray(a).addScaledVector(line,v).addScaledVector(w,Math.cos(angle)).addScaledVector(d,Math.sin(angle)).toArray();
      });
    }
    function deck(u,rise,side) {
      const z=(.58+.64*Math.sin(u*Math.PI)-.58*u*u)*side;
      return [-4.8+10.2*u+rise*(.13+.65*u),rise+.27*Math.pow(2*u-1,2),z];
    }
    for(const side of [-1,1]) {
      surface(12,2,0,(u,v)=>deck(u,1.56*v-.89,side*(.48+.52*v)));
      surface(12,1,1,(u,v)=>deck(u,.67+.15*v,side));
      surface(9,1,4,(u,v)=>deck(u,.82,side*v));
      if(!pilot) for(let i=0;i<4;i++) {
        const x=-2.67+i*.62;
        surface(1,1,5,(u,v)=>[x+.4*u,1.06+.29*v,.641*side]);
      }
      surface(1,1,0,(u,v)=>[-3+2.75*u,.78+.71*v,.63*side]);
      if(!tender) spar([.86,7.85,0],[-1.14,.83,side*.97],.035);
      else {
        surface(1,1,1,(u,v)=>[-.87+3.15*u,.78+1.71*v,side*.98]);
        for(let j=0;j<4;j++) surface(1,1,5,(u,v)=>[-.74+j*.75+.55*u,1.73+.55*v,side*1.01]);
        spar([-3,.8,1.12*side],[.45,3.83,.03],.045);
        spar([2.67,.91,side*.97],[3.77,1.23,side*.91],.059);
      }
      spar([4.16,1.05,.65*side],[4.16,1.28,.65*side],.12,side>0?6:7);
    }
    if(pilot) {
      for(const side of [-1,1]){
        surface(16,1,8,(u,v)=>deck(u,.35+.24*v,side*1.008));
        surface(16,1,1,(u,v)=>deck(u,-.17+.07*v,side*.81));
        surface(10,1,4,(u,v)=>deck(u,.83+.05*v,side));
        for(let i=0;i<7;i++){
          const u=.04+i*.14;
          const foot=deck(u,.8,side);
          const rail=[foot[0],foot[1]+.52,foot[2]];
          spar(foot,rail,.029,1);
          if(i>0) {
            const last=deck(u-.14,.8,side);
            last[1]+=.52;
            spar(last,rail,.022,1);
          }
        }
        surface(2,1,9,(u,v)=>[-3.12+3.26*u,.84+.76*v,side*.76]);
        for(let i=0;i<4;i++)surface(1,1,5,(u,v)=>[-2.91+i*.76+.53*u,1.13+.32*v,side*.77]);
        surface(12,3,8,(u,v)=>{
          const a=u*Math.PI*2,b=v*Math.PI*2;
          const r=.315+.084*Math.cos(b);
          return [1.9+r*Math.cos(a),.97+r*Math.sin(a),side*(1.19+.084*Math.sin(b))];
        });
        for(const h of [3.52,5.91]) {
          spar([.73,h,0],[.73,h,side*.64],.036,1);
          spar([.73,h,side*.64],[.86,h+1.53,0],.017);
          spar([.73,h,side*.64],[-.53,1.19,side*1.02],.016);
        }
      }
      surface(1,1,1,(u,v)=>[-3.19+3.39*u,1.61,1.64*v-.82]);
      spar([5.35,1.05,0],[7.07,1.32,0],.078,4);
      spar([6.98,1.31,0],[.86,7.74,0],.022,1);
      surface(5,4,10,(u,v)=>[6.92-5.94*v-u*(1.35-1.34*v),1.32+6.23*v+.04*u,.22*Math.sin(Math.PI*u)*(1-v)]);
      surface(10,2,11,(u,v)=>[.86-2.46*u,8.02-.42*v-.22*u,.1*Math.sin(7*u)]);
    }
    if(!pilot) surface(1,1,1,(u,v)=>[-3.2+3.02*u,1.5,1.48*v-.74]);
    if(tender) {
      surface(1,1,0,(u,v)=>[-1.04+3.49*u,2.56,2.23*v-1.115]);
      for(const x of [-.87,2.28]) surface(1,1,4,(u,v)=>[x,.78+1.78*u,1.96*v-.98]);
      spar([.42,2.43,0],[.42,4.71,0],.117);
      spar([.42,4.45,0],[.42,4.85,0],.222,5);
      spar([-1.54,1.47,0],[-1.68,3.29,0],.46,4);
      spar([-1.685,3.19,0],[-1.71,3.54,0],.53,0);
      spar([.6,4.02,-1.84],[.6,4.02,1.84],.099);
      continue;
    }
    spar([.86,7.8,0],[5.78,1.02,0],.027);
    spar([.86,.73,0],[.86,8.42,0],.094);
    spar([.86,8.22,0],[.86,8.55,0],.159,5);
    spar([.86,1.83,0],[-4.72,1.96,.29],.083);
    surface(8,7,2,(u,v)=>[.74-u*(5.27-4.99*v),1.91+6.13*v+.17*u,.29*u+.93*Math.sin(Math.PI*u)*(1-.81*v)]);
    surface(7,6,3,(u,v)=>[5.44-4.22*v-u*(4.11-3.97*v),1.36+6.08*v+.46*u,.67*Math.sin(u*Math.PI)*(1-v)+.11*u]);
    if(!pilot) surface(3,1,7,(u,v)=>[.81-1.54*u,8.26-.46*v,.14*Math.sin(u*6.)]);
  }
  const geometry=new T.BufferGeometry();
  geometry.setAttribute('position',new T.Float32BufferAttribute(xyz,3));
  geometry.setAttribute('paint',new T.Float32BufferAttribute(paint,2));
  geometry.setAttribute('voyage',new T.Float32BufferAttribute(path,3));
  geometry.setIndex(indexes);
  geometry.computeVertexNormals();
  return geometry;
}

function ride(){
  const size=pilot[2];
  function sample(x,z,t){
    const tx=Math.sin(.101*x+.061*z+.145*t),tz=Math.sin(-.044*x+.126*z-.238*t);
    const ex=Math.sin(.172*x-.147*z+.49*t+tz),ez=Math.sin(.211*x+.088*z+.36*t+tx);
    const gx=Math.sin(.041*x+.061*z-.096*t+.48*ex),gz=Math.sin(-.076*x+.023*z+.133*t+.48*ez);
    const px=x+2.85*gx+1.66*tz,pz=z+2.85*gz+1.66*tx;
    const cx=2.42*tx+1.03*ex+1.21*gx,cz=2.42*tz+1.03*ez+1.21*gz;
    const tide=.5+.24*tx+.14*ez+.12*gz;
    const main=.515*Math.sin((.21*(px+cx/.972)-.978*(pz+cz/.972))*.392+1.94*t);
    const side=.278*Math.sin((-.374*(px+cx/1.187)-.927*(pz+cz/1.187))*.607+2.385*t);
    const cross=(.263-.094*tide)*Math.sin((-.823*(px+cx/1.365)+.568*(pz+cz/1.365))*.785+2.74*t);
    return ((.28+.71*tide)*(main+side)+cross)*.92;
  }
  return function float(sea,{x,y:z,z:course},seconds) {
    const c=Math.cos(course),s=Math.sin(course);
    const forward=sample(x+size*3.6*c,z+size*3.6*s,seconds);
    const aft=sample(x-size*3.6*c,z-size*3.6*s,seconds);
    const port=sample(x-size*s,z+size*c,seconds);
    const starboard=sample(x+size*s,z-size*c,seconds);
    sea.set((forward+aft+port+starboard)*.25,(forward-aft)/(size*7.2),(starboard-port)/(size*2));
  };
}

export function convoy({Vector3,Vector4},kit) {
  const fleet=routes.map(()=>new Vector4());
  const wakes=routes.flatMap(()=>[new Vector4(),new Vector4()]);
  const balance=new Vector3(),overFrame=new Vector4(1,1,1,1),foot=new Vector3(),head=new Vector3();
  const float=ride(),lane=boatLane(kit,routes.length),at={},center={};
  function steer() {
    const time=kit.phase.time.value;
    const e=kit.root.matrixWorld.elements;
    const scale=Math.hypot(e[0],e[2]),turn=Math.atan2(e[8],e[0]);
    const cos=Math.cos(turn),sin=Math.sin(turn);
    center.x=e[12];
    center.z=e[14];
    const turning=lane.settle(turn);
    for(const [i,route] of routes.entries()) {
      const [,radius,size]=route;
      if(turning) {
        const {x,z,course}=lane.sail(i,time,at),arc=lane.wakeBend(i,time,size,at),c=Math.cos(course)/size,s=Math.sin(course)/size;
        const aboard=([along,up,aside],out)=>out.set(x+size*size*(along*c-aside*s),up*size,z+size*size*(along*s+aside*c));
        fleet[i].set(x,z,course,0);
        overFrame.setComponent(i,Math.min(...sailEdges.map(([low,high])=>lane.overFrame(aboard(low,foot),aboard(high,head)))));
        wakes[2*i].set(c,s,-c*x-s*z,arc);
        wakes[2*i+1].set(-s,c,s*x-c*z,0);
      } else {
        overFrame.setComponent(i,1);
        passage(at,courseAt(time,route)-turn,radius*scale,center,kit.phase.folded);
        const dx=(at.x-e[12])/scale,dz=(at.z-e[14])/scale;
        const x=dx*cos-dz*sin,z=dx*sin+dz*cos,course=at.course+turn;
        fleet[i].set(x,z,course,at.far);
        const c=Math.cos(course),s=Math.sin(course);
        const squeeze=1/(1-(1-farDepth)*at.far)-1;
        const length=squeeze*Math.sin(at.course),beam=squeeze*Math.cos(at.course);
        const ux=(c-length*sin)/size,uz=(s+length*cos)/size;
        const vx=(-s-beam*sin)/size,vz=(c+beam*cos)/size;
        wakes[2*i].set(ux,uz,-ux*x-uz*z,.5*size/radius*(1-at.far));
        wakes[2*i+1].set(vx,vz,-vx*x-vz*z,0);
      }
      if(route===pilot) float(balance,fleet[i],time);
    }
  }
  steer();
  return {fleet,wakes,balance,overFrame,steer,lane};
}

const quarters=[-3,1,5],beam=2.4,moment=.8;
function courseOf(lane,berth) {
  const [,,size]=routes[berth],at={};
  return (from,to,take)=>{
    for (let time=from;;time=Math.min(to,time+moment)) {
      const {x,z,course}=lane.sail(berth,time,at),s=Math.sin(course),c=Math.cos(course);
      for (const ahead of quarters) take(x+ahead*size*c,z+ahead*size*s,beam*size,masthead*size);
      if (time>=to) return;
    }
  };
}

export function cutters(T,kit,light,mirror,{fleet,balance,overFrame,steer,lane}) {
  const sea={lantern:light.lantern,balance:{value:balance},fleet:{value:fleet},overFrame:{value:overFrame},opening:{value:lane.opening},farHeight:light.farHeight,daylight:light.daylight,seconds:light.seconds};
  const boats=new T.Mesh(T.scenery('cape/cutters',()=>flotilla(T)),new T.ShaderMaterial({
    uniforms:{...sea,twilight:light.twilight,sweepAngle:light.sweepAngle},
    side:T.DoubleSide,vertexShader:sailVertex,fragmentShader:sailFragment,
  }));
  boats.name='Island cutters';
  Object.assign(boats.userData,{light:true,crosses:true,roams:'sea'});
  boats.frustumCulled=false;
  boats.layers.enable(mirror);
  boats.raycast=()=>{};
  kit.root.add(boats);
  const helm=fleet[routes.indexOf(pilot)],hulls=routes.map(([,,size],berth)=>{
    const hull=new T.Group();
    hull.scale.setScalar(size);
    inTheWay(kit,hull,[[-3.4,.8,0,1.7],[5,.8,0,1.7]],[[0,1,0,2.6],[0,8,0,.8]]).lane=courseOf(lane,berth);
    return hull;
  });
  kit.prepareView?.(()=>{
    steer();
    fleet.forEach(({x,y,z},i)=>{
      hulls[i].position.set(x,0,y);
      hulls[i].rotation.y=-z;
    });
    kit.soundAt?.(2,boats,helm.x,balance.x+pilot[2],helm.y);
    const e=kit.root.matrixWorld.elements,turn=Math.atan2(e[8],e[0]);
    kit.phase.soundLevels[2]=T.MathUtils.clamp((helm.y*Math.cos(turn)-helm.x*Math.sin(turn))/earshot,-1,1);
  });
}
