import * as THREE from 'three';

export function drift({name,count,lanes={},uniforms,move,paint,density}) {
  let state = 71933;
  const random = () => (state = state*16807%2147483647)/2147483647;
  const geometry = new THREE.InstancedBufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute([-1,-1,0,1,-1,0,-1,1,0,1,1,0],3));
  geometry.setIndex([0,1,2,2,1,3]);
  geometry.setAttribute('seed',new THREE.InstancedBufferAttribute(Float32Array.from({length:count*4},random),4));
  geometry.setAttribute('rank',new THREE.InstancedBufferAttribute(Float32Array.from({length:count},(_,i)=>i/count),1));
  for (const [key,values] of Object.entries(lanes)) {
    geometry.setAttribute(key,new THREE.InstancedBufferAttribute(new Float32Array(values),4));
  }
  geometry.instanceCount = count;
  const mesh = new THREE.Mesh(geometry,new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true,
    vertexShader:`
      struct Mote { vec3 at; vec3 reach; float size; vec4 tint; vec4 pose; };
      attribute vec4 seed;
      attribute float rank;
      varying vec2 film;
      varying vec4 tint,pose;
      vec3 chance(vec2 p){
        vec3 a=fract(p.xyx*vec3(.1031,.103,.0973));
        a+=dot(a,a.yzx+33.33);
        return fract((a.xxy+a.yzz)*a.zyx);
      }
      ${move}
      void main(){
        float unit=length(modelViewMatrix[0].xyz);
        vec3 stage=modelViewMatrix[3].xyz;
        float room=clamp((unit*unit/dot(stage,stage)*${density.toFixed(1)}-rank)*9.,0.,1.);
        Mote mote=launch();
        film=position.xy;
        pose=mote.pose;
        vec4 view=modelViewMatrix*vec4(mote.at,1.);
        float range=length(view.xyz),natural=mote.size*unit;
        float radius=clamp(natural,range*.00022,range*.0052);
        tint=vec4(mote.tint.rgb,mote.tint.a*room*min(1.,natural/radius));
        if(tint.a<=0.){
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        vec3 ray=view.xyz/range;
        vec3 way=(modelViewMatrix*vec4(mote.reach+vec3(0.,1e-5,0.),0.)).xyz;
        way-=ray*dot(way,ray);
        float along=length(way);
        vec3 axis=way/along;
        view.xyz+=cross(axis,ray)*(film.x*radius)+axis*(film.y*(radius+along));
        gl_Position=projectionMatrix*view;
      }
    `,
    fragmentShader:`
      varying vec2 film;
      varying vec4 tint,pose;
      ${paint}
      void main(){
        gl_FragColor=surface();
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  }));
  mesh.name = name;
  mesh.frustumCulled = false;
  mesh.userData.light = mesh.userData.unlit = true;
  mesh.raycast = () => {};
  mesh.renderOrder = 6;
  return mesh;
}

export const tumbling = `
  vec2 turned(vec2 film){
    vec2 q=vec2(pose.x*film.x+pose.y*film.y,pose.x*film.y-pose.y*film.x);
    return vec2(q.x/pose.z,q.y);
  }
`;
