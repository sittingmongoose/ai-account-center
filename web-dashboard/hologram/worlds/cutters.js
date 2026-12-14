const routes=[[.284,64,.98,1,.0],[1.97,58,.78,1.22,.91],[3.29,70,.96,1.04,.22],[4.81,76,1.16,.81,.77]];

const course=`
  attribute vec4 voyage;
  uniform float seconds;
  uniform float horizon;
  vec4 sailing(vec3 p){
    float course=voyage.x+seconds*.019*voyage.w;
    vec2 tangent=vec2(cos(course),sin(course));
    p.xz=tangent*p.x+vec2(-tangent.y,tangent.x)*(p.z-voyage.y);
    vec4 world=modelMatrix*vec4(p,1.);
    if(horizon>.2){
      float d=max(.0,-world.z-28.);
      world.z+=d*d/(17.+d);
    }
    return projectionMatrix*viewMatrix*world;
  }
`;

export const foam=`
  uniform mat4 modelMatrix;
  uniform vec3 cutters[4];
  vec3 trail(vec3 water,vec2 route,vec2 dx,vec2 dy){
    vec3 eddy=textureGrad(northsea,route*.127+seconds*vec2(.18,.013),dx*.127,dy*.127).rgb-.5;
    vec3 rill=textureGrad(northsea,route*.45+vec2(seconds*.223,0.)+.18*eddy.xy,dx*.45,dy*.45).rgb-.5;
    float gap=max(.0,5.75-route.x);
    float side=abs(route.y-.0036*gap*gap+eddy.r*.83+rill.g*.27);
    float wake=side-.215*gap-.23+.16*eddy.x;
    float wave=exp(-abs(wake)*2.2)+.4*exp(-abs(wake+.77)*4.);
    float fromHull=smoothstep(0.,1.4,gap)*(1.-smoothstep(4.,22.,gap));
    float wash=wave*fromHull;
    float churn=exp(-abs(side-.22)*1.41)*smoothstep(8.7,10.3,gap)*(1.-smoothstep(11.,20.,gap));
    float foam=.24+.66*smoothstep(-.22,.23,eddy.b+.59*rill.b);
    float mist=clamp((wash+.84*churn)*foam,0.,1.);
    float heel=exp(-abs(side-1.06)*4.)*smoothstep(.44,2.9,gap)*(1.-smoothstep(8.,10.6,gap));
    vec3 surf=mix(vec3(.27,.67,.91),vec3(.9,.95,1.),daylight);
    vec3 flash=vec3(1.5,.5,.14)*(1.-daylight)*heel*max(.0,.43+2.*rill.g);
    return mix(water,mix(vec3(.008,.059,.081),surf,mist)+flash,clamp(mist+.48*heel,0.,.89));
  }
  vec3 backwash(vec3 water,vec2 point,vec2 along){
    vec2 dx=dFdx(point),dy=dFdy(point);
    if(horizon>.2){
      float behind=-28.-cameraPosition.z-waterRay.z;
      if(behind>=16.99) return water;
      if(behind>0.) point-=along*behind*behind/((17.-behind)*length(modelMatrix[0].xz));
    }
    float r2=dot(point,point);
    if(r2>46.*46.&&r2<93.*93.){
      for(int i=0;i<4;i++){
        vec3 d=cutters[i];
        vec2 route=vec2(dot(point,d.xy),point.y*d.x-point.x*d.y+d.z);
        if(abs(route.x+5.)<12.&&abs(route.y)<9.){
          mat2 course=mat2(d.x,-d.y,d.y,d.x);
          water=trail(water,route,course*dx,course*dy);
        }
      }
    }
    return water;
  }
`;

const sailVertex=`
  ${course}
  attribute vec2 paint;
  varying vec3 cloth,n;
  varying vec3 deck;
  void main(){
    float voyageTime=seconds*.019;
    float course=voyage.x+voyageTime*voyage.w;
    vec2 tangent=vec2(cos(course),sin(course));
    vec2 waterward=vec2(-tangent.y,tangent.x);
    vec3 local=position;
    float phase=voyage.x*9.+seconds*1.36;
    vec2 waves=sin(vec2(phase,phase*1.77+voyage.x));
    float canvas=step(1.99,paint.x)*step(paint.x,3.01);
    local.z+=canvas*(.026*local.y*waves.y+.037*sin(local.x*3.+phase*4.));
    local.x+=canvas*local.y*.009*cos(phase*.91);
    float heel=.104+.063*waves.x+.022*waves.y;
    float pitch=.045*waves.y-.031*waves.x;
    local.yz+=vec2(-local.z,local.y)*heel;
    local.xy+=vec2(-local.y,local.x)*pitch;
    vec3 p=local*voyage.z;
    p.y+=(.131*waves.x+.098*waves.y)+.088;
    n=normalMatrix*vec3(tangent.x*normal.x+waterward.x*normal.z,normal.y,tangent.y*normal.x+waterward.y*normal.z);
    cloth=vec3(paint.xy,course);
    deck=position;
    gl_Position=sailing(p);
  }
`;

const sailFragment=`
  varying vec3 cloth,n,deck;
  uniform float daylight,twilight,sweepAngle,seconds;
  void main(){
    float type=cloth.x;
    vec3 blue=vec3(.053,.116,.18);
    vec3 sunset=vec3(1.14,.48,.16);
    vec3 wood=vec3(.29,.115,.064);
    vec3 sun=mix(vec3(.38,.73,.97),vec3(1.04,1.,.86),daylight);
    sun=mix(sun,vec3(1.38,.72,.36),twilight*.72);
    float direct=abs(dot(normalize(n),normalize(vec3(-.56,.55,.69))));
    float beam=pow(max(.0,cos(cloth.z+sweepAngle+1.57)),93.);
    vec3 base=type<.5?mix(blue,wood,.24):type<1.5?vec3(.83,.56,.28):wood;
    if(type>1.5 && type<3.5){
      float stripe=cloth.y;
      float seam=abs(fract(deck.y*1.81+deck.x*.17)-.5);
      float panel=.78+.155*smoothstep(.025,.128,seam);
      float back=smoothstep(.18,1.32,abs(deck.x));
      vec3 linen=mix(vec3(.95,.87,.68),vec3(.17,.41,.56),stripe);
      if(type>2.5) linen=mix(vec3(.94,.41,.19),vec3(.97,.77,.38),stripe);
      base=linen*panel*(.74+.32*back);
    }
    vec3 light=base*sun*(.17+.55*daylight+.31*direct)+base*sunset*(beam*.81+.35*exp(-abs(deck.y-1.68)*1.36));
    if(type>4.5) light=type<5.5?vec3(3.7,1.38,.275):type<6.5?vec3(.03,.96,.62):vec3(3.55,.065,.016);
    gl_FragColor=vec4(light,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function flotilla(T) {
  const xyz=[], paint=[], indexes=[], path=[];
  for(const [heading,radius,scale,pace,shade] of routes) {
    const tender=pace>1.03;
    function put(point,kind,tone=shade) {
      xyz.push(...point);
      paint.push(kind,tone);
      path.push(heading,radius,scale,pace);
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
      for(let i=0;i<4;i++) {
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
    surface(1,1,1,(u,v)=>[-3.2+3.02*u,1.5,1.48*v-.74]);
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
    surface(3,1,7,(u,v)=>[.81-1.54*u,8.26-.46*v,.14*Math.sin(u*6.)]);
  }
  const geometry=new T.BufferGeometry();
  geometry.setAttribute('position',new T.Float32BufferAttribute(xyz,3));
  geometry.setAttribute('paint',new T.Float32BufferAttribute(paint,2));
  geometry.setAttribute('voyage',new T.Float32BufferAttribute(path,4));
  geometry.setIndex(indexes);
  geometry.computeVertexNormals();
  return geometry;
}

export function cutters(T,kit,light,mirror) {
  const sea={daylight:light.daylight,seconds:light.seconds,horizon:light.horizon};
  const boats=new T.Mesh(T.scenery('cape/cutters',()=>flotilla(T)),new T.ShaderMaterial({
    uniforms:{...sea,twilight:light.twilight,sweepAngle:light.sweepAngle},
    side:T.DoubleSide,vertexShader:sailVertex,fragmentShader:sailFragment,
  }));
  boats.name='Island cutters';
  boats.frustumCulled=false;
  boats.userData.light=true;
  boats.layers.enable(mirror);
  boats.raycast=()=>{};
  kit.root.add(boats);
}

export function backwash(Vector,kit) {
  const lanes=routes.map(()=>new Vector());
  function navigate(time){
    for(let i=0;i<routes.length;i++){
      const [phase,radius,size,rate]=routes[i];
      const a=phase+time*.019*rate;
      lanes[i].set(Math.cos(a)/size,Math.sin(a)/size,radius/size);
    }
  }
  navigate(0);
  kit.tick?.(navigate);
  return lanes;
}
