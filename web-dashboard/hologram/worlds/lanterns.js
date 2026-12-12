import * as THREE from 'three';
import { alley } from './alley.js';
import { signFactory } from './silk-sign.js';

function rigging(root,count) {
  const spans = 24;
  const geometry = new THREE.CylinderGeometry(.13,.13,1,8);
  const material = new THREE.ShaderMaterial({
    vertexShader:`
      varying vec2 thread;
      varying vec3 face;
      void main(){
        thread=vec2(uv.x,uv.y*length(instanceMatrix[1].xyz));
        face=normalize(mat3(modelViewMatrix)*mat3(instanceMatrix)*normal);
        gl_Position=projectionMatrix*modelViewMatrix*instanceMatrix*vec4(position,1.);
      }
    `,
    fragmentShader:`
      varying vec2 thread;
      varying vec3 face;
      void main(){
        float twist=18.85*thread.x+10.77*thread.y;
        float braid=.82+.18*cos(twist)+.056*cos(3.*twist);
        float sky=smoothstep(-.6,1.,face.y);
        vec3 hemp=mix(vec3(.068,.024,.012),vec3(.29,.165,.08),sky);
        hemp+=vec3(.077,.034,.009)*max(0.,-face.y);
        gl_FragColor=vec4(hemp*braid,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const ropes = new THREE.InstancedMesh(geometry,material,count*2+spans);
  ropes.name = 'Braided hemp';
  ropes.userData.light = true;
  ropes.frustumCulled = false;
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
  const anchor = (p,x) => p.set(x,34.7+.00076*x*x,0);
  const a = new THREE.Vector3(), b = new THREE.Vector3();
  const step = 84/spans;
  for (let i=0;i<spans;i++) {
    const x = -42+step*i;
    connect(2*count+i,anchor(a,x),anchor(b,x+step),1.84);
  }
  return (i,x,top) => {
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
  const lights = Array.from({length:5},() => new THREE.Vector3());
  alley(kit,lights);
  if (!count) return;
  const connect = rigging(kit.root,count);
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
    kit.root.add(slot);
    return { slot,sign };
  });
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
  function place() {
    signs.forEach(({slot,sign},i) => {
      const wave = Math.sin(clock*.86+i*1.73);
      const rise = THREE.MathUtils.smootherstep(reveal,.05*i,.76+.05*i);
      sign.rotation.set(-tilt,.011*wave+(back ? Math.PI : 0),.017*wave,'YXZ');
      sign.scale.setScalar(.34+.66*rise);
      sign.position.y = 6*(1-rise);
      const size = slot.scale.x*sign.scale.x;
      top.set(0,12,0).applyQuaternion(sign.quaternion).multiplyScalar(size).add(slot.position);
      top.y += sign.position.y*slot.scale.y;
      connect(i,slot.position.x,top);
      const ignition = .48+.52*rise;
      sign.children[0].material.uniforms.heat.value = ignition*(.61+.14*slot.scale.x);
      lights[i].set(slot.position.x,1.4,ignition*(.39+1.16*slot.scale.x)*size);
    });
  }
  kit.follow(place);
  kit.animate(t => { reveal=t; place(); });
  kit.tick(seconds => { clock=seconds; place(); });
  kit.prepareView(eye => {
    back = eye.z < 0;
    tilt = THREE.MathUtils.clamp(Math.atan2(eye.y-19,Math.hypot(eye.x,eye.z)),0,.59);
    place();
  });
  place();
}
