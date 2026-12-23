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
  const ropes = new THREE.InstancedMesh(geometry,material,count*2+spans+14);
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
  let height,extension,foot;
  const anchor = (p,x) => p.set(x,height+34.7+.00076*x*x,-extension);
  const a = new THREE.Vector3(), b = new THREE.Vector3();
  const step = 84/spans;
  return (i,x,top,h,reach,base) => {
    if (h!==height || extension!==reach || foot!==base) {
      foot=base;
      extension=reach;
      height=h;
      let k=count*2;
      for (let j=0;j<spans;j++) {
        const start=-42+step*j;
        connect(k++,anchor(a,start),anchor(b,start+step),1.84);
      }
      const cap=height+36;
      for (const p of [-42,42]) {
        const depthAt=y=>-foot-(extension-foot)*Math.min(1,y/cap);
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
    anchor(a,x);
    connect(i,a,top,1.08);
    b.copy(a);
    a.x-=.43;
    b.x+=.43;
    connect(count+i,a,b,3.16);
  };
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
  const connect = rigging(stand,count,street.depth);
  const makeSign = signFactory(kit);
  const big = [0,1.17,1.16,1.13,1.06,1][count];
  const small = [0,0,.89,.86,.73,.54][count];
  const span = 20*(big+(count-1)*small)+1.9*(count-1);
  kit.lanternSpan = span;
  const signs = items.map((item,i) => {
    const slot = new THREE.Group();
    slot.userData.motionId = 'lantern:'+item.id;
    const sign = makeSign(item,i);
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
      slot.position.set(left+10*scale,18.9+(i%2 ? .86 : -.46),0);
      left += 20*scale+1.9;
    });
  }
  select(kit.selected);
  kit.onSelection?.(select);
  const top = new THREE.Vector3();
  let clock = 0, reveal = 1, tilt = .31, back = false;
  let tabletop=false, setback=0, turn=0;
  const outward=new THREE.Vector3(), upright=new THREE.Matrix4();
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
  function clearance(pane,opening) {
    const {y,z}=pane.camera.position;
    const m=kit.root.matrixWorld.elements;
    const scale=m[5];
    const base=m[14]/scale;
    const sunken=m[13]/scale+elevation();
    const a=Math.cos(opening),b=Math.sin(opening);
    const u=Math.sin(tilt),v=Math.cos(tilt);
    const end=6.54*big;
    const rim=4.65*big;
    const low=18.44+sunken+rim*u-end*v;
    const line=(pane.nearMm+1.2)*pane.unitsPerMm;
    const depth=(low*(z+line*b)-line*(z*a+y*b)/scale)/(y-line*a);
    return Math.max(0,base+end*u+rim*v+.28-depth);
  }
  function place() {
    const hoist=elevation();
    const c=Math.cos(stand.rotation.y),s=Math.sin(stand.rotation.y);
    const boom=setback;
    supports.set(c,s,boom,36+hoist);
    signs.forEach(({slot,sign},i) => {
      const wind=clock*1.31+i*.43;
      const flutter=Math.sin(2.23*clock+.72*i);
      const strength=(1-Math.exp(-clock*2.6))*(1-.51*THREE.MathUtils.smoothstep(Math.abs(slot.position.x),15,27));
      const swing=strength*(.032*Math.sin(wind)+.013*flutter-.006);
      const twist=strength*(.023*Math.sin(wind-.81)+.013*Math.sin(clock*1.87-i*.36));
      const rise = THREE.MathUtils.smootherstep(reveal,.05*i,.76+.05*i);
      const arm=34.7+.00076*slot.position.x**2-slot.position.y-6*(1-rise)*slot.scale.y;
      const drift=arm*Math.sin(swing);
      const toward=facing(i)+(back ? Math.PI : 0);
      sign.rotation.set(-tilt,twist+toward,swing*Math.cos(toward),'YXZ');
      sign.scale.setScalar(.34+.66*rise);
      sign.position.x=drift/slot.scale.x;
      sign.position.y=6*(1-rise)+(hoist+arm*(1-Math.cos(swing)))/slot.scale.y;
      sign.position.z = -boom/slot.scale.z;
      const size = slot.scale.x*sign.scale.x;
      top.set(0,12,0).applyQuaternion(sign.quaternion).multiplyScalar(size).add(slot.position);
      top.x+=drift;
      top.y += sign.position.y*slot.scale.y;
      top.z-=boom;
      connect(i,slot.position.x,top,hoist,boom,sockets.value);
      const ignition=(.48+.52*rise)*(1+.026*Math.sin(2.8*clock+i*2.74)+.012*Math.sin(5.9*clock+i*2.74));
      sign.children[0].material.uniforms.heat.value = ignition*(.61+.14*slot.scale.x);
      lamps[i].level=ignition*(.39+1.16*slot.scale.x)*size;
      const x=slot.position.x+drift;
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
    stand.rotation.y=windowed ? rackTurn(kit.phase.swing,config,kit.phase.closeup) : tabletop ? rackTurn(yaw,config) : 0;
    turn=windowed ? towardGlass(pane) : 0;
    back = !tabletop && !windowed && eye.z < 0;
    tilt = tabletop ? THREE.MathUtils.clamp(.58*Math.atan(slope),.23,.69-.245*overhead)
      : THREE.MathUtils.clamp(Math.atan2(eye.y-19,Math.hypot(eye.x,eye.z)),0,.59);
    setback=split && kit.phase.passes?.length===2 ? clearance(kit.phase.passes[0],opening) : 0-(kit.phase.heroStep ?? 0);
    sockets.value=split ? 14 : setback;
    place();
  });
  place();
}
