import { shineOnFrame } from './frame-flight.js';
import { prepareLayout } from './scene-view.js';
import * as THREE from 'three';
import { reflections } from './mirror.js';
import { rackTurn } from '../choreography.js';
import { displayWindow } from '../eye.js';
import { artwork } from './artwork.js';
import { architecture } from './architecture.js';
import { pedestrians } from './pedestrians.js';
import { alley } from './alley.js';
import { festival } from './kyoto-court.js';
import { gustUmbrella } from './gust-umbrella.js';
import { signFactory } from './silk-sign.js';
import { glassAt, signNames } from './lettering.js';

const lamp = { width:20, height:24, cap:12.3, paper:9.8, foot:6.54, name:3.35, amount:-3.1, tassel:15, face:4.65, gap:1.9, y:18.9, edge:10 };
const posts = { side:42, clear:2, ring:Math.hypot(42,14), deepest:30, brace:7 };
const closest = .35;
const { smoothstep } = THREE.MathUtils;

function hanging(kit,stand,signs) {
  const spot = new THREE.Vector3(), upright = new THREE.Vector3(), slots = signs.map(({ slot }) => slot);
  const half = sizes => (i,apart) => i<apart ? 0 : (sizes[i]+sizes[i-apart])/2;
  function row(sizes,gaps,raised) {
    const beside = Math.max(.5,(1-raised**4)**.25), apart = half(sizes), xs = [0];
    for (let i=1;i<sizes.length;i++) xs.push(Math.max(xs[i-1]+beside*apart(i,1)*lamp.width+gaps[i],i>1 ? xs[i-2]+apart(i,2)*lamp.width+gaps[i] : 0));
    const left = Math.min(...xs.map((x,i) => x-sizes[i]*lamp.width/2)), right = Math.max(...xs.map((x,i) => x+sizes[i]*lamp.width/2));
    return { xs:xs.map(x => x-(left+right)/2),width:right-left };
  }
  function largest(plan) {
    let low = 0, high = 1;
    for (let i=0;i<9;i++) {
      const middle = (low+high)/2;
      if (plan(middle).fits) low = middle; else high = middle;
    }
    return plan(low);
  }
  function spread({ needed,base,gaps,room,above,storeys }) {
    const small = Math.min(...base), big = Math.max(...base), readable = needed.map(size => Math.max(size,small)), most = Math.max(...readable);
    function plan(ease,share) {
      const sizes = readable.map(size => Math.min(size,Math.max(small,share*most))).map((size,i) => size+ease*Math.max(0,base[i]-size));
      const rises = sizes.map(size => Math.max(0,size-big)*lamp.tassel), spare = sizes.map((size,i) => above-rises[i]-size*lamp.cap);
      const pairs = sizes.slice(1).map((size,i) => i%2 ? [sizes[i],size] : [size,sizes[i]]);
      const [free,close] = [([high,low]) => (high+low)/2*lamp.height,([high,low]) => high*lamp.paper+low*lamp.cap].map(rise => Math.max(0,...pairs.map(rise)));
      const storey = 1+close+ease*(free-close);
      const raised = Math.max(0,Math.min(storeys,...spare.filter((_,i) => i%2).map(space => space/storey)));
      const { xs,width } = row(sizes,gaps.map(gap => gap*(closest+ease*(1-closest))),raised);
      return { sizes,rises,xs,storey:raised*storey,fits:width<=room && sizes.every((size,i) => size<=base[i] || spare[i]>=0) };
    }
    const roomy = plan(1,1);
    if (roomy.fits) return roomy;
    return plan(0,1).fits ? largest(ease => plan(ease,1)) : largest(share => plan(0,share));
  }
  function standing({ places,boom,foot,u,v }) {
    const reach = (x,{ x:at,size }) => (size*(lamp.cap*u+lamp.face*v)+posts.clear)*Math.sqrt(Math.max(0,1-((x-Math.abs(at))/(size*lamp.width/2+posts.clear))**2));
    const footing = back => Math.min(posts.deepest,Math.max(foot,Math.min(boom+back,foot+5*back)));
    let post = posts.side, back = 0;
    for (let round=0;round<4;round++) {
      back = Math.max(...places.map(place => reach(post,place)));
      post = Math.min(posts.side,Math.sqrt(posts.ring**2-footing(back)**2));
    }
    return { post,back,foot:footing(back) };
  }
  return function arrange({ freed,boom,foot,elevation,tilt }) {
    const u = Math.sin(tilt), v = Math.cos(tilt), base = slots.map(({ scale }) => scale.x), big = Math.max(...base);
    const chosen = base.indexOf(big), closeup = kit.phase.closeup || 0;
    const gaps = base.map((_,i) => lamp.gap+(i===chosen || i===chosen+1 ? freed : 0));
    upright.set(0,v,-u).transformDirection(stand.matrix);
    const at = (x,rise,size,row) => glassAt(kit,spot.set(x,lamp.y+elevation+rise+size*(lamp.face*u+row*v),size*(lamp.face*v-row*u)-boom).applyMatrix4(stand.matrix),upright,size*(lamp.cap-row));
    const least = (x,rise,size) => {
      const [name,amount] = [lamp.name,lamp.amount].map(row => at(x,rise,size,row));
      return name && amount && (name.points<amount.points ? name : amount);
    };
    let places = slots.map(({ position },i) => ({ x:position.x,size:base[i],rise:0 })), hoist = 0;
    for (let round=0;round<3;round++) {
      const seen = places.map(({ x,size,rise }) => least(x,rise,size)), middle = at(0,0,0,0);
      if (!middle || seen.includes(null)) break;
      const needed = seen.map(({ least,points },i) => least/(points*signs[i].sign.userData.letters));
      const room = (middle.left+middle.right-2*lamp.edge/middle.points)/Math.max(.001,1-closeup);
      const highest = (middle.above-1+big*lamp.tassel)/(lamp.height+lamp.tassel+lamp.cap);
      const storeys = smoothstep(row(needed.map((size,i) => Math.max(size,base[i])),gaps,0).width/room,.9,1)*smoothstep(highest/big,.9,1);
      const { sizes,rises,xs,storey } = spread({ needed,base,gaps,room,above:middle.above,storeys }), centred = closeup*(slots[chosen].position.x-xs[chosen]);
      const spare = side => Math.max(0,...seen.map((glass,i) => sizes[i]*lamp.width/2+lamp.edge/glass.points-glass[side]-(side==='left' ? 1 : -1)*(xs[i]+centred-places[i].x)));
      const shift = (1-closeup)*(spare('left')-spare('right'));
      const lower = sizes.map((size,i) => Math.max(0,Math.min((size-base[i])*lamp.cap,(big-size)*lamp.foot)));
      places = xs.map((x,i) => ({ x:x+centred+shift,size:sizes[i],rise:(i%2 ? storey : 0)+rises[i]-lower[i] }));
      hoist = storey+Math.max(...rises)*(1+lamp.cap/lamp.tassel);
    }
    const [left,right] = [-1,1].map(side => Math.max(posts.side,...places.map(({ x }) => side*x+posts.clear)));
    return { places:places.map(({ x,size,rise },i) => ({ x,grow:size/base[i],lift:rise-hoist })),hoist,largest:Math.max(...places.map(({ size }) => size)),left,right,...standing({ places,boom,foot,u,v }) };
  };
}

function rigging(root,count,depth) {
  const spans = 18;
  const geometry = new THREE.CylinderGeometry(.13,.13,1,6,1,true);
  const material = new THREE.ShaderMaterial({
    side:THREE.DoubleSide,
    vertexShader:`
      varying vec3 thread;
      varying vec3 face;
      void main(){
        thread=vec3(uv.x,uv.y*length(instanceMatrix[1].xyz),length(instanceMatrix[0].xyz));
        vec3 around=mat3(instanceMatrix)*vec3(normal.z,0.,-normal.x);
        face=normalize(mat3(modelViewMatrix)*cross(around,instanceMatrix[1].xyz));
        gl_Position=projectionMatrix*modelViewMatrix*instanceMatrix*vec4(position,1.);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 thread;
      varying vec3 face;
      void main(){
        float twist=18.85*thread.x+10.77*thread.y;
        float braid=.82+.18*cos(twist)+.056*cos(3.*twist);
        float sky=smoothstep(-.6,1.,face.y);
        vec3 hemp=mix(vec3(.068,.024,.012),vec3(.29,.165,.08),sky);
        hemp+=vec3(.077,.034,.009)*max(0.,-face.y);
        vec3 c=hemp*braid;
        if(thread.z>4.){
          float rad=thread.x*6.283185;
          float grain=sin(14.*rad+.51*sin(thread.y)+.33*sin(8.*rad));
          vec3 n=normalize(face);
          float rim=pow(max(0.,dot(n,vec3(.58,.18,.78))),14.);
          float skyRim=pow(max(0.,dot(n,vec3(-.83,.27,.48))),19.);
          vec3 post=vec3(.26,.049,.012)*(.93+.07*grain);
          vec3 inlay=thread.z>7. ? vec3(.054,.087,.131) : vec3(.7,.38,.091);
          c=(thread.z>5. ? inlay:post)*(.32+.61*sky+.28*face.z);
          float rings=1.-smoothstep(.03,.08+fwidth(thread.y)*.3,abs(fract(thread.y*.82)-.5));
          float finish=thread.z>5. ? 1. : .38;
          c*=1.-finish*rings*.39;
          c+=vec3(.97,.64,.27)*(.09+1.67*rim)*(.75+.25*grain);
          c+=finish*(.32*vec3(.42,.61,.93)*skyRim+.38*vec3(.91,.38,.11)*pow(max(0.,-n.x),4.));
        }
        gl_FragColor=vec4(c,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const ropes = new THREE.InstancedMesh(geometry,material,count*2+spans+18);
  ropes.name = 'Braided hemp';
  ropes.userData.light = ropes.userData.crosses = true;
  ropes.frustumCulled = false;
  ropes.layers.enable(reflections);
  ropes.raycast = () => {};
  root.add(ropes);
  const axis = new THREE.Vector3(0,1,0), v = new THREE.Vector3(), link = new THREE.Object3D();
  function connect(i,a,b,radius) {
    v.subVectors(b,a);
    link.scale.set(radius,v.length(),radius);
    link.position.lerpVectors(a,b,.5);
    link.quaternion.setFromUnitVectors(axis,v.normalize());
    link.updateMatrix();
    ropes.setMatrixAt(i,link.matrix);
    ropes.instanceMatrix.needsUpdate = true;
  }
  let held={};
  const anchor = (p,x) => p.set(x,held.hoist+34.7+.00076*(posts.side*x/(x<0 ? held.left : held.right))**2,-held.boom);
  const a = new THREE.Vector3(), b = new THREE.Vector3();
  function raise(stands) {
    if (Object.keys(stands).every(key => stands[key]===held[key])) return;
    held=stands;
    const { boom,left,right,post:beside,back,foot }=held, cap=held.hoist+36-held.drop, step=(left+right)/spans;
    let k=count*2;
    for (let j=0;j<spans;j++) {
      const start=-left+step*j;
      connect(k++,anchor(a,start),anchor(b,start+step),1.84);
    }
    const depthAt=y=>-foot-(boom+back-foot)*Math.min(1,y/cap);
    for (const [s,end] of [[-1,left],[1,right]]) {
      connect(k++,a.set(s*beside,cap,-boom-back),anchor(b,s*end),4.2);
      const brace=Math.min(posts.brace,a.distanceTo(b)/2);
      b.sub(a).setLength(brace).add(a);
      connect(k++,a.set(s*beside,cap-brace,depthAt(cap-brace)),b,4.2);
    }
    for (const p of [-beside,beside]) {
      function post(low,high,radius) {
        const near=depthAt(low),far=depthAt(high);
        link.matrix.set(radius,0,0,p, 0,high-low,0,(high+low)/2, 0,far-near,radius,(near+far)/2, 0,0,0,1);
        ropes.setMatrixAt(k++,link.matrix);
      }
      post(0,cap,4.7);
      post(0,1.44,9.34);
      post(1.44,1.9,6.92);
      post(2.28,2.53,5.36);
      post(cap-2.13,cap-1.68,5.78);
      post(cap-.4,cap+.55,6.8);
      post(cap+.55,cap+1,5.3);
    }
  }
  function hang(i,x,top) {
    anchor(a,x);
    connect(i,a,top,1.08);
    b.copy(a);
    a.x-=.43;
    b.x+=.43;
    connect(count+i,a,b,3.16);
  }
  return { raise,hang };
}

export function lanterns(kit) {
  const items = kit.exhibit.items;
  const count = items.length;
  const lights = Array.from({length:5},() => new THREE.Vector4());
  const supports=kit.phase.supports=new THREE.Vector4();
  const sockets=kit.phase.sockets={value:0};
  const street=alley(kit,lights);
  const illumination=festival(street);
  kit.root.getObjectByName('Festival bridge garden').userData.crosses=true;
  kit.root.getObjectByName('Rain polished flagstones').userData.floods=true;
  artwork.neighborhood(architecture,kit,{...street,scenery:architecture.scenery});
  for (const name of ['Rain polished flagstones','Mist over Higashiyama']) kit.root.getObjectByName(name).userData.beneath=true;
  pedestrians(kit,false,{...street,illumination});
  gustUmbrella(kit);
  if (!count) return;
  const stand = new THREE.Group();
  kit.root.add(stand);
  const rope = rigging(stand,count,street.depth);
  const makeSign = signFactory(kit), names = signNames(kit.exhibit);
  const big = [0,1.17,1.16,1.13,1.06,1][count];
  const small = [0,0,.89,.86,.73,.54][count];
  const span = lamp.width*(big+(count-1)*small)+lamp.gap*(count-1);
  kit.lanternSpan = span;
  const signs = items.map((item,i) => {
    const slot = new THREE.Group();
    slot.userData.motionId = 'lantern:'+item.id;
    const sign = makeSign(item,i,names[i].title);
    slot.add(sign);
    stand.add(slot);
    return { slot,sign };
  });
  const lamps = signs.map(({sign})=>({node:sign,color:[1,.5,.16],level:0}));
  shineOnFrame(kit.phase,...lamps);
  function select(id) {
    let left = -span/2;
    const index = Math.max(0,items.findIndex(item=>item.id===id));
    signs.forEach(({slot},i)=>{
      const scale = i === index ? big : small;
      slot.scale.setScalar(scale);
      slot.position.set(left+lamp.width/2*scale,lamp.y+(i%2 ? .86 : -.46),0);
      left += lamp.width*scale+lamp.gap;
    });
  }
  select(kit.selected);
  kit.onSelection?.(select);
  const top = new THREE.Vector3();
  const arrange = hanging(kit,stand,signs);
  let clock = 0, reveal = 1, tilt = .31;
  let row = arrange({ freed:0,boom:0,foot:0,elevation:0,tilt });
  let tabletop=false, setback=0, turn=0;
  const outward=new THREE.Vector3(), upright=new THREE.Matrix4(), sight=new THREE.Vector3(0,0,1);
  const covered=i=>turn<0 ? i>0 : i<count-1;
  const facing=i=>turn-(covered(i) ? .45*Math.asin(Math.sin(turn)) : 0);
  function towardGlass({camera}) {
    stand.updateMatrix();
    outward.set(0,0,1).applyQuaternion(camera.quaternion).transformDirection(upright.multiplyMatrices(kit.root.matrixWorld,stand.matrix).invert());
    return Math.atan2(outward.x,outward.z);
  }
  function elevation() {
    return tabletop ? (29*THREE.MathUtils.smootherstep(reveal,.05,.89)-13)*(1-(kit.phase.closeup||0)) : 0;
  }
  function clearance(pane,opening,size) {
    const {y,z}=pane.camera.position;
    const m=kit.root.matrixWorld.elements;
    const scale=m[5];
    const base=m[14]/scale;
    const sunken=m[13]/scale+elevation()+(size-big)*lamp.tassel;
    const a=Math.cos(opening),b=Math.sin(opening);
    const u=Math.sin(tilt),v=Math.cos(tilt);
    const end=lamp.foot*size;
    const rim=lamp.face*size;
    const low=18.44+sunken+rim*u-end*v;
    const line=(pane.nearMm+1.2)*pane.unitsPerMm;
    const depth=(low*(z+line*b)-line*(z*a+y*b)/scale)/(y-line*a);
    return Math.max(0,base+end*u+rim*v+.28-depth);
  }
  function place() {
    const { places,left,right,post,back,foot }=row, hoist=elevation()+row.hoist;
    const c=Math.cos(stand.rotation.y),s=Math.sin(stand.rotation.y);
    const boom=setback,closer=post/posts.side,drop=back*(sight.y-36-hoist)/(sight.x*s+sight.z*c+boom);
    supports.set(c*closer,s*closer,(boom+back)/closer,36+hoist-drop);
    sockets.value=foot/closer;
    rope.raise({ hoist,boom,left,right,post,back,drop,foot });
    signs.forEach(({slot,sign},i) => {
      const {x:along,grow,lift}=places[i];
      const wind=clock*1.31+i*.43;
      const flutter=Math.sin(2.23*clock+.72*i);
      const strength=(1-Math.exp(-clock*2.6))*(1-.51*THREE.MathUtils.smoothstep(Math.abs(slot.position.x),15,27));
      const swing=strength*(.032*Math.sin(wind)+.013*flutter-.006);
      const twist=strength*(.023*Math.sin(wind-.81)+.013*Math.sin(clock*1.87-i*.36));
      const rise = THREE.MathUtils.smootherstep(reveal,.05*i,.76+.05*i);
      const arm=34.7+.00076*slot.position.x**2-slot.position.y-6*(1-rise)*slot.scale.y;
      const drift=arm*Math.sin(swing);
      const toward=facing(i);
      sign.rotation.set(-tilt,twist+toward,swing*Math.cos(toward),'YXZ');
      sign.scale.setScalar((.34+.66*rise)*grow);
      sign.position.x=(along-slot.position.x+drift)/slot.scale.x;
      sign.position.y=6*(1-rise)+(hoist+lift+arm*(1-Math.cos(swing)))/slot.scale.y;
      sign.position.z = -boom/slot.scale.z;
      const size = slot.scale.x*sign.scale.x;
      top.set(0,12,0).applyQuaternion(sign.quaternion).multiplyScalar(size).add(slot.position);
      top.x+=sign.position.x*slot.scale.x;
      top.y += sign.position.y*slot.scale.y;
      top.z-=boom;
      rope.hang(i,along,top);
      const ignition=(.48+.52*rise)*(1+.026*Math.sin(2.8*clock+i*2.74)+.012*Math.sin(5.9*clock+i*2.74));
      sign.children[0].material.uniforms.heat.value = ignition*(.61+.14*slot.scale.x);
      lamps[i].level=ignition*(.39+1.16*slot.scale.x)*size;
      const x=along+drift;
      lights[i].set(x*c+(1.4-boom)*s,(1.4-boom)*c-x*s,lamps[i].level,slot.position.y+sign.position.y*slot.scale.y);
    });
  }
  kit.follow(place);
  kit.animate(t => { reveal=t; place(); });
  kit.tick(seconds => { clock=seconds; });
  prepareLayout(kit,eye => {
    const {folded,config}=kit.phase;
    tabletop=folded && config?.tabletop;
    const yaw=kit.root.rotation.y;
    const slope=tabletop ? (config.seat?.y??config.eyeY??260)/(config.seat?.z??config.eyeZ??350) : 0;
    const split=tabletop && config.stripMm>0;
    const opening=split ? (config.angle-90)*Math.PI/180 : 0;
    const overhead=split ? THREE.MathUtils.smoothstep(slope,2.4,5.5)*Math.cos(opening) : 0;
    const [pane]=kit.phase.passes ?? [];
    const windowed=pane && displayWindow(config);
    sight.copy(eye);
    stand.rotation.y=windowed ? rackTurn(kit.phase.swing,config,kit.phase.closeup) : rackTurn(yaw,config);
    turn=windowed ? towardGlass(pane) : 0;
    tilt = tabletop ? THREE.MathUtils.clamp(.58*Math.atan(slope),.23,.69-.245*overhead)
      : THREE.MathUtils.clamp(Math.atan2(eye.y-19,Math.hypot(eye.x,eye.z)),0,.59);
    stand.updateMatrix();
    const freed=windowed ? 2.4*(kit.phase.closeup||0) : 0, creased=split && kit.phase.passes?.length===2;
    const hang=boom=>arrange({ freed,boom,foot:split ? 14 : boom,elevation:elevation(),tilt });
    setback=creased ? clearance(pane,opening,big) : 0-(kit.phase.heroStep ?? 0);
    row=hang(setback);
    if (creased && row.largest>big) row=hang(setback=Math.max(setback,clearance(pane,opening,row.largest)));
    place();
  });
  place();
}
