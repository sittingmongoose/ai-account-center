import * as THREE from 'three';
import { scenicDepth, scenicProfile } from './scenic-depth.js';
import { fairway } from './port-quay.js';
import { channelCentre, deckhouse, half, radius, straight, tugArc, tugTops } from './tug-clock.js';
import { shaderFloat } from './motion-phase.js';
import { frameFlight } from './frame-flight.js';

const followers = 10, soaring = 7;
const span = .76, wrist = .43;
const berth = span+.3, bob = [.9,.4], surge = .5;
const abaft = [...tugTops,deckhouse].map(([along,beam,top])=>`step(low,${shaderFloat(top+berth)})*${shaderFloat(beam-along+berth)}`).reduce((most,part)=>`max(${most},${part})`);

const trunk = [
  [-.42,.012,.01,.026],[-.3,.006,.034,.046],[-.15,-.006,.064,.072],[.01,-.014,.082,.084],[.14,-.008,.074,.074],
  [.23,.008,.054,.052],[.29,.022,.05,.046],[.35,.026,.043,.038],[.39,.022,.022,.018],[.45,.015,.012,.01],[.49,.002,.002,.003],
];
const planform = [
  [.05,.11,-.15],[.16,.13,-.135],[.29,.16,-.105],[wrist,.185,-.07],[.56,.15,-.1],[.69,.085,-.14],[.82,.005,-.185],[.92,-.075,-.205],[1,-.18,-.21],
];

function gull(count) {
  const position = [], normal = [], part = [], index = [];
  const sides = 8;
  for (const [i,[x,y,h,w]] of trunk.entries()) for (let j=0; j<sides; j++) {
    const a = j*Math.PI*2/sides, [bx,,bh] = trunk[Math.max(0,i-1)], [ax,,ah] = trunk[Math.min(trunk.length-1,i+1)];
    const n = new THREE.Vector3(-(ah-bh)/(ax-bx),Math.cos(a),Math.sin(a)).normalize();
    position.push(x,y+h*Math.cos(a),w*Math.sin(a));
    normal.push(...n);
    part.push(0,x);
    const k = (i-1)*sides, l = (j+1)%sides;
    if (i) index.push(k+j,k+sides+j,k+l,k+l,k+sides+j,k+sides+l);
  }
  function sheet(rows,columns,at,kind) {
    const start = position.length/3;
    for (let i=0; i<=rows; i++) for (let j=0; j<=columns; j++) {
      const {p,n,u} = at(i,j/columns);
      position.push(...p);
      normal.push(...n);
      part.push(kind,u);
      const k = start+i*(columns+1)+j;
      if (i && j) index.push(k-columns-2,k-1,k-columns-1,k-columns-1,k-1,k);
    }
  }
  sheet(2,4,(i,v)=>{
    const s = 2*v-1, out = i/2;
    return {p:[-.36-.21*out+.03*out*s*s,.008,s*(.04+.1*out)],n:[0,1,0],u:out};
  },1);
  for (const side of [-1,1]) sheet(planform.length-1,4,(i,v)=>{
    const [z,front,back] = planform[i], chord = front-back;
    const camber = .22*chord*v*(1-v)*4*(1-.7*z);
    return {p:[front-chord*v,.03+camber*.6,side*z],n:new THREE.Vector3(.5*(1-2*v)*(1-.7*z)*-1,1,0).normalize(),u:v};
  },2);
  const geometry = new THREE.InstancedBufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  geometry.setAttribute('normal',new THREE.Float32BufferAttribute(normal,3));
  geometry.setAttribute('part',new THREE.Float32BufferAttribute(part,2));
  geometry.setIndex(index);
  geometry.setAttribute('bird',new THREE.InstancedBufferAttribute(Float32Array.from({length:count},(_,i)=>i),1));
  geometry.instanceCount = count;
  return geometry;
}

const flight = `
  vec2 wakeAt(float arc,float beside){
    float travel=mod(arc,${shaderFloat(2*half)}),home=step(${shaderFloat(half)},travel),side=1.-2.*home,along=travel-home*${shaderFloat(half)};
    float turn=max(0.,along-${shaderFloat(straight)})/${shaderFloat(radius)},reach=${shaderFloat(radius)}+beside;
    return vec2(${shaderFloat(channelCentre[0])}+side*(min(along,${shaderFloat(straight)})-${shaderFloat(straight/2)}+reach*sin(turn)),
      ${shaderFloat(channelCentre[1])}-side*reach*cos(turn));
  }
  vec3 flight(float i,float t){
    float a=golden(i+1.),b=golden(3.*i+2.);
    if(i<${followers}.){
      float sway=t*(.42+.2*a)+b*40.,reach=1.2+2.*b,level=3.6+9.6*a*b,low=level-${shaderFloat(bob[0]+bob[1])};
      float behind=max(2.2+7.5*a,${abaft}+reach+${shaderFloat(surge)})-reach*sin(sway)-${shaderFloat(surge)}*sin(2.7*sway);
      vec2 wake=wakeAt(t*${shaderFloat(tugArc(1)-tugArc(0))}+${shaderFloat(tugArc(0))}-behind,mix(1.4,${shaderFloat(fairway-berth)},a)*cos(.77*sway+i));
      return vec3(wake.x,level+${shaderFloat(bob[0])}*sin(.83*sway+i)+${shaderFloat(bob[1])}*sin(2.1*sway),wake.y);
    }
    float turn=t*(.21+.07*a)*(mod(i,2.)*2.-1.)+b*20.,reach=13.+15.*a;
    return vec3(-3.+26.*sin(i*2.4)+reach*cos(turn),17.+17.*b+2.*sin(turn*1.9),42.+12.*cos(i*1.7)+.55*reach*sin(turn));
  }
`;

function flock(kit,{name,count,uniforms,follows,route,placed,light}) {
  const mesh = new THREE.Mesh(gull(count),new THREE.ShaderMaterial({
    uniforms:{...uniforms,seconds:kit.phase.time},side:THREE.DoubleSide,
    vertexShader:`
      uniform float seconds;
      float golden(float i){ return fract(i*.61803399); }
      ${route}
      attribute vec2 part;
      varying vec3 p,n;
      varying vec2 region;
      vec2 swing(vec2 v,float a){ float c=cos(a),s=sin(a); return vec2(c*v.x-s*v.y,s*v.x+c*v.y); }
      void main(){
        vec3 before,spot,after;
        float size=route(before,spot,after);
        vec3 run=after-before;
        float ground=max(1e-3,length(run.xz)),climb=run.y/ground;
        vec2 came=spot.xz-before.xz,goes=after.xz-spot.xz;
        float turning=(goes.x*came.y-goes.y*came.x)*4./(ground*ground);
        float follows=step(bird,${follows}.-.5);
        float effort=clamp(mix(.1,.5,follows)+1.6*climb+.35*sin(seconds*.9+bird*2.1),.04,1.);
        float beat=seconds*mix(9.,13.+3.*golden(bird+5.),follows)+bird*1.9;
        float yawing=-atan(run.z,run.x),rolling=clamp(-turning*2.2,-.9,.9),pitching=atan(climb)*.6;
        p=position;
        n=normal;
        region=part;
        vec3 at=position;
        if(part.x>1.5){
          float side=sign(position.z),z=abs(position.z);
          float lift=.2+effort*.62*sin(beat),fold=-.3+effort*.5*sin(beat-1.05);
          vec2 q=vec2(min(z,${wrist}),position.y);
          q=swing(q-vec2(.05,0.),lift)+vec2(.05,0.);
          float hand=max(0.,z-${wrist});
          q+=swing(vec2(hand,0.),lift+fold*smoothstep(0.,.1,hand));
          at=vec3(position.x-.1*hand*effort*(1.+cos(beat)),q.y,side*q.x);
          n.yz=swing(vec2(0.,1.),lift+fold*step(.0001,hand)).yx*vec2(1.,side);
          n=normalize(vec3(normal.x,n.y,n.z));
        }
        float cb=cos(rolling),sb=sin(rolling),cp=cos(pitching),sp=sin(pitching),cy=cos(yawing),sy=sin(yawing);
        mat3 bank=mat3(1.,0.,0.,0.,cb,sb,0.,-sb,cb),pitch=mat3(cp,sp,0.,-sp,cp,0.,0.,0.,1.),yaw=mat3(cy,0.,-sy,0.,1.,0.,sy,0.,cy);
        mat3 frame=yaw*pitch*bank;
        n=frame*n;
        vec4 point=vec4(spot+frame*at*size,1.);
        gl_Position=projectionMatrix*(modelViewMatrix*${placed});
      }
    `,
    fragmentShader:`
      ${light}
      varying vec3 p,n;
      varying vec2 region;
      void main(){
        vec3 normal=normalize(gl_FrontFacing ? n : -n);
        float span_=abs(p.z),tone=1.;
        vec3 color=vec3(.93,.92,.9);
        if(region.x>1.5){
          float upper=step(0.,normal.y);
          float hand=smoothstep(.74,.8,span_+.24*(region.y-.5));
          float trail=smoothstep(.82,.9,region.y);
          color=mix(vec3(.86,.87,.9),mix(vec3(.42,.47,.55),vec3(.93),trail),upper);
          color=mix(color,vec3(.035,.035,.045),hand*mix(.8,1.,upper));
          color=mix(color,vec3(.95),hand*(1.-smoothstep(.02,.05,length(vec2(span_-.93,(region.y-.45)*.18)))));
          float quill=abs(fract(span_*17.+region.y*.6)-.5);
          tone=1.-.2*smoothstep(.36,.5,quill)*smoothstep(.35,.7,region.y);
        }else if(region.x<.5){
          float bill=smoothstep(.383,.39,p.x);
          color=mix(color,mix(vec3(.95,.55,.06),vec3(.8,.09,.03),smoothstep(.012,.006,abs(p.x-.455))*step(p.y,.01)),bill);
          color=mix(color,vec3(.02),1.-smoothstep(.006,.011,length(vec2(p.x-.335,p.y-.038))));
          color=mix(color,vec3(.5,.55,.62),smoothstep(.03,.06,p.y)*smoothstep(.2,.06,p.x)*smoothstep(-.34,-.2,p.x));
        }
        float key=dot(normal,sun),through=region.x>.5 ? .55*max(0.,-key) : 0.;
        gl_FragColor=vec4(color*tone*glow(max(0.,key)+through,.5+.5*normal.y),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  mesh.name = name;
  mesh.frustumCulled = false;
  Object.assign(mesh.userData,{light:true,crosses:true,roams:'air'});
  mesh.raycast = ()=>{};
  kit.root.add(mesh);
}

const portDawn = `
  const vec3 sun=vec3(.17,.42,-.89);
  vec3 glow(float key,float upward){ return vec3(2.3,1.36,.76)*key+mix(vec3(.1,.17,.23),vec3(.46,.55,.72),upward); }
`;

export const frameLoops = [
  {at:[-.03,.55],swing:.98,sweep:.3,lead:.55,depth:.27,pace:.25,start:0,size:.046},
  {at:[.03,.74],swing:.95,sweep:.24,lead:.45,depth:.2,pace:-.23,start:1.9,size:.038},
  {at:[0,.42],swing:1,sweep:.34,lead:.7,depth:.32,pace:-.28,start:3.3,size:.05},
  {at:[-.04,.66],swing:.96,sweep:.36,lead:.5,depth:.3,pace:.22,start:4.4,size:.042},
  {at:[.04,.34],swing:.97,sweep:.2,lead:.65,depth:.2,pace:.26,start:5.2,size:.046},
];

function frameBirds(kit) {
  const birds = frameFlight(kit,frameLoops);
  return {
    count:birds.length,uniforms:{passage:{value:birds.flatMap(({route})=>route)}},
    route:`
      uniform vec4 passage[${3*birds.length}];
      float around(float i,out vec3 before,out vec3 spot,out vec3 after){
        int k=3*int(i+.5);
        before=passage[k].xyz;
        spot=passage[k+1].xyz;
        after=passage[k+2].xyz;
        return passage[k+1].w;
      }
    `,
  };
}

export function gulls(kit) {
  const guests = frameBirds(kit), port = followers+soaring;
  flock(kit,{
    name:'Harbor gulls',count:port+guests.count,follows:followers,uniforms:{...scenicDepth(kit),...guests.uniforms},light:portDawn,
    placed:`(bird<${port}.-.5 ? scenicPoint(point) : point)`,
    route:`
      ${scenicProfile}
      ${flight}
      ${guests.route}
      attribute float bird;
      float route(out vec3 before,out vec3 spot,out vec3 after){
        if(bird>${port}.-.5) return around(bird-${port}.,before,spot,after);
        before=flight(bird,seconds-.12);
        spot=flight(bird,seconds);
        after=flight(bird,seconds+.12);
        return ${span.toFixed(2)};
      }
    `,
  });
}

export function frameGulls(kit,{light,uniforms}) {
  const guests = frameBirds(kit);
  flock(kit,{
    name:'Gulls around the frame',count:guests.count,follows:0,light,placed:'point',uniforms:{...uniforms,...guests.uniforms},
    route:`
      ${guests.route}
      attribute float bird;
      float route(out vec3 before,out vec3 spot,out vec3 after){ return around(bird,before,spot,after); }
    `,
  });
}
