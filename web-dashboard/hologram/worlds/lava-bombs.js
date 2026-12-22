import * as THREE from 'three';
import { assemble, craft, dice, disc, falling, foam, ink, loft, lumps, ringOf } from './craft.js';
import { scenery } from './scenery.js';
import { visitor } from './frame-flight.js';

const {PI,atan2,cos,sin,sqrt,abs,min,max,pow,hypot,floor,exp}=Math;
const west=new THREE.Vector3(-.51,.43,-.74).normalize();
const waterline=0,tumble=[.36,.82,.44];
const pull=.62,fuse=.15,impact=3.1,launch=1.1,burst=2.3,flight=impact+burst,period=5.9,start=1-1.2/period,size=.075;
const channel={lift:.54,lands:[[-2.5,-32],[.5,-35]]},shallows={lift:.47,lands:[[26,26],[-28.5,24]]};
const hot=[1,.26,.022],amber=[1,.5,.085],gold=[1,.74,.27];

function cells(count,random) {
  const seeds=Array.from({length:count},(_,i)=>{
    const y=1-2*(i+.5)/count,a=2.39996*i,r=sqrt(1-y*y);
    return new THREE.Vector3(r*cos(a)+.34*(random()-.5),y+.34*(random()-.5),r*sin(a)+.34*(random()-.5)).normalize();
  });
  return seeds.map(seed=>{
    const u=new THREE.Vector3(abs(seed.y)<.9 ? 0 : 1,abs(seed.y)<.9 ? 1 : 0,0).cross(seed).normalize(),v=seed.clone().cross(u);
    let outline=[[-1.4,-1.4],[1.4,-1.4],[1.4,1.4],[-1.4,1.4]];
    for (const other of seeds) {
      if (other===seed) continue;
      const edge=seed.clone().sub(other),[c,a,b]=[edge.dot(seed),edge.dot(u),edge.dot(v)];
      const inside=([x,y])=>c+a*x+b*y;
      outline=outline.flatMap((from,i)=>{
        const to=outline[(i+1)%outline.length],p=inside(from),q=inside(to);
        const crossing=[from[0]+(to[0]-from[0])*p/(p-q),from[1]+(to[1]-from[1])*p/(p-q)];
        return p>=0 ? q>=0 ? [from] : [from,crossing] : q>=0 ? [crossing] : [];
      });
    }
    return {seed,u,v,outline};
  });
}

function bomb(at,size,seed,plates,rate) {
  const large=size>.6,grit=large ? .19 : .5,random=dice(seed),lump=lumps(seed*7+3),stone=lumps(seed*3+1);
  const mould=(way,height)=>{
    const swell=height*(1+.13*lump(way)),x=way[0]*swell*1.24,twist=.5*x;
    const y=way[1]*swell*(1-.1*x),z=way[2]*swell*(1-.1*x);
    return [x*size,(y*cos(twist)-z*sin(twist))*size,(y*sin(twist)+z*cos(twist))*size];
  };
  const crust=['#2b2224','#352a29','#231c20','#3d302b'].map(ink);
  const steps=large ? [[.965,.83],[.93,.93],[.875,1],[.7,1.035],[.44,1.05],[.2,1.06]] : [[.965,.83],[.925,.94],[.86,1.015],[.5,1.06]];
  const skins=cells(plates,random).map(({seed:middle,u,v,outline},n)=>{
    const rim=outline.flatMap((from,i)=>{
      const to=outline[(i+1)%outline.length],pieces=max(1,Math.round(hypot(to[0]-from[0],to[1]-from[1])/grit));
      return Array.from({length:pieces},(_,k)=>[from[0]+(to[0]-from[0])*k/pieces,from[1]+(to[1]-from[1])*k/pieces]);
    });
    const [cx,cy]=[0,1].map(k=>rim.reduce((sum,point)=>sum+point[k],0)/rim.length),lift=1+.05*(random()-.5);
    const rings=steps.map(([share,height],level)=>rim.map(([x,y])=>{
      const ragged=share*(1+(level<3 ? .055 : .1)*lump([x*9+n,y*9,level*.3])),a=cx+(x-cx)*ragged,b=cy+(y-cy)*ragged;
      const way=middle.clone().addScaledVector(u,a).addScaledVector(v,b).normalize().toArray();
      return mould(way,height*(level ? lift : 1)+(level>1 ? .055*stone(way.map(q=>q*5.3)) : 0));
    }));
    const tone=crust[n%crust.length];
    const skin=loft(rings);
    return {shape:skin.toNonIndexed(),tone,around:rim.length,cap:{middle:mould(middle.clone().addScaledVector(u,cx).addScaledVector(v,cy).normalize().toArray(),1.085*lift),ring:rings.at(-1)}};
  });
  const spin=[...at,rate];
  const plate=({shape,tone,around})=>{
    shape.computeVertexNormals();
    return {shape,at,spin,paint:(x,y,z,k)=>{
      const high=ringOf(k,around),ash=.8+.45*random();
      if (high===0) return [...hot,2.9];
      if (high===1) return [.62,.09,.012,.62];
      return [tone[0]*ash+(high===2 ? .05 : 0),tone[1]*ash+(high===2 ? .006 : 0),tone[2]*ash,-.14];
    }};
  };
  const lid=({tone,cap:{middle,ring}})=>{
    const points=ring.flatMap((point,i)=>[...point,...middle,...ring[(i+1)%ring.length]].map(Number)),shape=new THREE.BufferGeometry();
    shape.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
    shape.computeVertexNormals();
    return {shape,at,spin,paint:()=>{ const ash=.85+.4*random(); return [...tone.map(q=>q*ash),-.14]; }};
  };
  const heart=new THREE.IcosahedronGeometry(1,large ? 4 : 2),{position}=heart.attributes;
  for (let i=0;i<position.count;i++) position.setXYZ(i,...mould([position.getX(i),position.getY(i),position.getZ(i)],.87));
  const flow=lumps(seed+91);
  const core={shape:heart,at,spin,paint:(x,y,z)=>{
    const heat=.5+.5*flow([x/size*2.2,y/size*2.2,z/size*2.2]),a=heat<.5 ? hot : amber,b=heat<.5 ? amber : gold,t=heat<.5 ? 2*heat : 2*heat-1;
    return [...a.map((q,k)=>q+(b[k]-q)*t),2.3+1.5*heat];
  }};
  return [core,...skins.flatMap(skin=>[plate(skin),lid(skin)])];
}

const beside=(side,height,lead)=>[side,.766*height+.643*lead,.766*lead-.643*height];
const pack=[[[0,0,0],1,4177,42,1],[beside(-1.6,-1.25,.9),.4,917,16,-1.7],[beside(1.2,-1.3,-1.5),.33,5531,14,1.5],[beside(-2.2,.2,-.7),.22,2203,11,-2.2]];
const solid=()=>assemble(pack.flatMap(rock=>bomb(...rock)));

function heat() {
  const random=dice(8123);
  const tail=loft([[0,1.02],[-.7,1.0],[-1.6,.8],[-2.9,.5],[-4.4,.2],[-5.2,.02]].map(([x,r])=>Array.from({length:18},(_,j)=>[x,r*cos(2*PI*j/18),r*sin(2*PI*j/18)])));
  const sparks=Array.from({length:44},()=>{
    const a=random()*2*PI,r=.35+.75*random(),grain=.03+.045*random()*random();
    return {shape:new THREE.OctahedronGeometry(grain,0),grain,at:[-.2-.5*random(),r*cos(a),r*sin(a)],color:random()<.4 ? '#ffd08a' : '#ff8a35',glow:3.2,cover:[0,1],
      fly:[-3.4-3.6*random(),1.5*(random()-.5)*r,1.5*(random()-.5)*r,random()]};
  });
  return assemble([
    {shape:tail,color:'#ff4a10',glow:.55,cover:x=>[-2.2,min(1,max(0,-.35-x)/1.1)**2*pow(max(0,1+x/5.3),1.5)]},
    ...sparks,
  ]);
}

function halo() {
  return assemble([{shape:disc(7,30,(r,a)=>[r*cos(a),r*sin(a),0]),color:'#ff5a1c',glow:.6,cover:(x,y)=>[0,falling(hypot(x,y))]}]);
}

function sea() {
  const random=dice(3391);
  const drops=Array.from({length:60},(_,i)=>{
    const a=2*PI*i/60+.3*random(),r=.5+.4*random(),grain=.016+.034*random()*random(),out=.2+.75*random();
    return {shape:new THREE.OctahedronGeometry(grain,0),grain,at:[r*cos(a),.02,r*sin(a)],color:i%6 ? '#e6fbf7' : '#ffb070',glow:.95,fly:[out*cos(a),1.5+1.9*random(),out*sin(a),-.14*random()]};
  });
  const steam=Array.from({length:16},(_,i)=>{
    const a=2.4*i,r=.75*sqrt((i+.5)/16),grain=.42+.6*random();
    return {shape:new THREE.SphereGeometry(grain,7,4),grain,at:[r*cos(a),.1,r*sin(a)],color:i%3 ? '#ffe2d4' : '#ffab80',glow:.24,cover:[-1.6,1],fly:[.6*cos(a),2.2+2.2*random(),.6*sin(a),-.3*random()]};
  });
  const crown={...foam([[.55,0],[.95,.75],[1.2,.4],[1.6,0]],1,24),color:'#e2fff8',glow:.8,grain:()=>.001,fly:(x,y,z)=>[.8*x,1.9,.8*z,0]};
  return assemble([{shape:disc(7,26,(r,a)=>[r*sin(a),0,r*cos(a)]),color:'#ff6a22',glow:.62,cover:(x,y,z)=>[0,falling(hypot(x,z))]},crown,...drops,...steam]);
}

function thrown({phase},bay,mouth) {
  const from=new THREE.Vector3(),to=new THREE.Vector3();
  let throwing=NaN,scale=1,air=1,gravity=1,heading=0;
  const since=part=>max(-fuse,part*flight-impact+air);
  function aim(turn,across) {
    const {lift,lands}=phase.closeup>.9 ? shallows : channel,[x,z]=lands[(turn%lands.length+lands.length)%lands.length];
    throwing=turn;
    scale=size*across;
    gravity=pull*across;
    air=sqrt(8*lift/pull);
    from.set(mouth.x,waterline,mouth.z+scale);
    to.set(x,waterline,z);
    heading=atan2(to.z-from.z,from.x-to.x);
  }
  return {
    from,since,
    get air() { return air; },
    get scale() { return scale; },
    get heading() { return heading; },
    settle({across}) {
      const turn=floor(phase.time.value/period+start);
      if (turn!==throwing) aim(turn,across);
    },
    along(part,out) {
      const seconds=since(part),landing=gravity*air/2,sunk=seconds>air ? 2*scale*(1-exp(-landing*(seconds-air)/(2*scale))) : 0;
      out.lerpVectors(from,to,(min(seconds,air)+sunk/landing)/air);
      out.y=waterline+(sunk ? -sunk : gravity*seconds*(air-seconds)/2);
      return out.applyMatrix4(bay.matrix);
    },
  };
}

export function lavaBombs(kit,bay,mouth) {
  const light={sun:west.toArray(),key:[1.5,.92,.5],sky:[.2,.19,.4],ground:[.34,.13,.07],axis:new THREE.Vector3(...tumble).normalize().toArray()};
  const under=new THREE.Vector3(),behind=new THREE.Vector3(),inverse=new THREE.Matrix4(),aim=new THREE.Quaternion(),reach=new THREE.Vector3(),forth=new THREE.Vector3(1,0,0),level=new THREE.Quaternion(),front=new THREE.Vector3(0,0,1),seat=new THREE.Vector3();
  const path=thrown(kit,bay,mouth),{smoothstep}=THREE.MathUtils;
  let trail,glow,glare;
  function build() {
    const rock=craft('Lava bombs',scenery('lava/bombs',solid),light);
    trail=craft('Lava bomb heat',scenery('lava/heat',heat),light,{clear:true});
    glare=craft('Lava light on the lagoon',scenery('lava/sea',sea),light,{clear:true});
    glow=craft('Lava bomb halo',scenery('lava/halo',halo),light,{clear:true});
    for (const part of [trail,glow,glare]) part.matrixAutoUpdate=false;
    glare.renderOrder=-15;
    rock.add(trail,glow,glare);
    return rock;
  }
  visitor(kit,build,{path,period,share:flight/period,start,size,sun:west,
    lamp:{at:[0,0,0],color:[1,.33,.07],level:(seconds,part)=>{
      const age=path.since(part);
      return (2.5+.3*sin(5.1*seconds)+.2*sin(8.7*seconds))*smoothstep(age,-fuse,.2)*(1-smoothstep(age-path.air,0,.25));
    }},
    steer(node,{part,seconds}) {
      const {uniforms}=node.material,age=path.since(part);
      node.scale.setScalar(path.scale);
      uniforms.turn.value=2.4*seconds;
      uniforms.apart.value=-.8*pow(sin(PI/2*smoothstep(age/path.air,.02,.7)),1.4);
      uniforms.glow.value=1+.12*sin(3.1*seconds)+.08*sin(7.3*seconds);
      node.rotation.set(0,path.heading+.4*part,0);
    },
    attend(node,{part,along,seconds,toward}) {
      const scale=node.scale.x,age=path.since(part),risen=smoothstep(age,-fuse,.2)**2;
      inverse.copy(node.matrix).invert();
      behind.subVectors(along(min(1,part+.004),behind),along(max(0,part-.004),under)).normalize();
      trail.matrix.compose(node.position,aim.setFromUnitVectors(forth,behind),reach.setScalar(scale)).premultiply(inverse);
      trail.material.uniforms.spray.value.set(seconds/1.7,1,.5,1);
      aim.setFromUnitVectors(front,toward(node.position,seat));
      glow.matrix.compose(under.copy(node.position).addScaledVector(seat,-.35*scale),aim,reach.setScalar(2.9*scale)).premultiply(inverse);
      glow.material.uniforms.glow.value=trail.material.uniforms.glow.value=node.material.uniforms.glow.value*risen*max(0,min(1,(node.position.y-waterline)/scale+.6));
      const leaving=age<launch,splash=leaving ? age+fuse : age-path.air,lasts=leaving ? launch+fuse : 2;
      const height=max(0,node.position.y-waterline),wide=splash<0 ? 9+.55*height : 1.1*scale;
      (leaving ? under.copy(path.from).applyMatrix4(bay.matrix) : under.copy(node.position)).y=waterline+.05;
      glare.matrix.compose(under,level,reach.set(wide,wide,splash<0 ? 1.25*wide : wide)).premultiply(inverse);
      glare.material.uniforms.glow.value=splash<0 ? risen/(1+.012*height*height) : min(1,risen)*max(0,1-splash/lasts);
      glare.material.uniforms.spray.value.set(splash/lasts,1,1.9,0);
      for (const part of [trail,glow,glare]) part.updateMatrixWorld(true);
    }});
}
