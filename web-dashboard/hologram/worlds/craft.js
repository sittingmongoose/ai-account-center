import * as THREE from 'three';

const placing=new THREE.Matrix4(),spun=new THREE.Quaternion(),angles=new THREE.Euler(),spot=new THREE.Vector3(),stretch=new THREE.Vector3();
const linear=new THREE.Color(),still=[0,0,0,0],dense=[1,1];
const {PI,cos,exp,floor,sin}=Math;
export const ink=hex=>linear.set(hex).toArray();

export function dice(seed) {
  return ()=>(seed=seed*16807%2147483647)/2147483647;
}

export function lumps(seed) {
  const random=dice(seed),waves=Array.from({length:7},(_,i)=>({way:[random()-.5,random()-.5,random()-.5].map(v=>v*(3+1.7*i)),phase:random()*6.28,height:1/(1+.55*i)}));
  return ([x,y,z])=>waves.reduce((sum,{way,phase,height})=>sum+height*sin(way[0]*x+way[1]*y+way[2]*z+phase),0)/3.2;
}

export function loft(rings) {
  const around=rings[0].length,index=[];
  for (let i=1;i<rings.length;i++) for (let j=0;j<around;j++) {
    const a=(i-1)*around+j,b=(i-1)*around+(j+1)%around;
    index.push(a,a+around,b,b,a+around,b+around);
  }
  const shape=new THREE.BufferGeometry();
  shape.setAttribute('position',new THREE.Float32BufferAttribute(rings.flat(2),3));
  shape.setIndex(index);
  shape.computeVertexNormals();
  return shape;
}

export const ringOf=(k,around)=>floor(k/6/around)+Number([1,4,5].includes(k%6));
export const seamOf=(k,around)=>(floor(k/6)+Number([2,3,5].includes(k%6)))%around;
export const disc=(rings,around,at)=>loft(Array.from({length:rings+1},(_,i)=>Array.from({length:around},(_,j)=>at((i+.002)/rings,2*PI*j/around))));
export const falling=share=>share>=1 ? 0 : (1-share*share)**2*exp(-2.2*share*share);

export function foam(rings,squash,around=40,torn=()=>1) {
  const shape=loft(rings.map(([reach],i)=>Array.from({length:around},(_,j)=>{
    const a=2*PI*j/around,r=reach*(1+.05*sin(5*a+i)+.04*sin(9*a-2*i));
    return [r*cos(a),0,r*sin(a)*squash];
  })));
  return {shape,cover:(x,y,z,k)=>[0,rings[ringOf(k,around)][1]*torn(x,z)]};
}

export const panels=(around,paint)=>(x,y,z,k)=>paint(Math.floor(k/6/around),Math.floor(k/6)%around,x,y,z);

export function assemble(parts) {
  const position=[],normal=[],tint=[],veil=[],axle=[];
  for (const {shape,color='#ffffff',glow=0,gloss=0,at=[0,0,0],turn=[0,0,0],scale=[1,1,1],paint,cover=dense,spin,fly,grain=0} of parts) {
    const faces=shape.index ? shape.toNonIndexed() : shape;
    const base=[...ink(color),glow || -gloss],raw=faces.attributes.position,count=raw.count;
    if (grain>0) for (let i=0;i<count;i++) faces.attributes.normal.setXYZ(i,...spot.fromBufferAttribute(raw,i).normalize());
    const each=(own,rest)=>Array.from({length:count},(_,i)=>typeof own==='function' ? own(raw.getX(i),raw.getY(i),raw.getZ(i),i) : own ?? rest);
    const points=each(paint,base),veils=each(cover),moves=each(spin ?? fly,still),grains=each(grain);
    faces.applyMatrix4(placing.compose(spot.set(...at),spun.setFromEuler(angles.set(...turn)),stretch.set(...scale)));
    for (const value of faces.attributes.position.array) position.push(value);
    for (const value of faces.attributes.normal.array) normal.push(value);
    points.forEach((point,i)=>{
      tint.push(...point);
      veil.push(...veils[i],grains[i]);
      axle.push(...moves[i]);
    });
    faces.dispose();
    shape.dispose();
  }
  const geometry=new THREE.BufferGeometry();
  for (const [name,values,size] of [['position',position,3],['normal',normal,3],['tint',tint,4],['veil',veil,3],['axle',axle,4]])
    geometry.setAttribute(name,new THREE.Float32BufferAttribute(values,size));
  return geometry;
}

const open={held:'',thinned:''};
const smoky={held:`
  uniform vec4 smoke;
  uniform vec3 viewer,stem,rising;`,thinned:`
    vec3 from=viewer-stem,to=p-stem;
    float up=dot(to,zenith),high=dot(from,zenith);
    from-=rising*high;
    to-=rising*up;
    vec3 way=to-from;
    float far=length(way),past=dot(to,way)/far,broad=max(.3*smoke.x,smoke.x+smoke.y*mix(up,high,clamp(past/far,0.,1.)));
    film.y*=exp(-smoke.z*exp((past*past-dot(to,to))/(broad*broad))/(1.+exp(min(60.,-smoke.w*past/broad))));`};
const vertexShader=({held,thinned})=>`
  attribute vec4 tint,axle;
  attribute vec3 veil;
  uniform vec4 flex,spray;
  uniform vec3 zenith,axis;
  uniform float turn,apart,recede;${held}
  varying vec4 paint;
  varying vec3 norm,sight;
  varying vec2 film;
  void main() {
    vec3 p=position,n=normal;
    paint=tint;
    film=veil.xy;
    if(veil.z>0.) {
      float age=spray.x+axle.w;
      age=spray.w>0. ? fract(age) : age;
      float live=(1.-age*age)*smoothstep(.07,.14,age)*(1.-smoothstep(.86,.93,age));
      film.y*=live*live;
      p+=axle.xyz*(spray.y*age)-zenith*(spray.z*age*age)-n*(veil.z*(1.-live));
    } else {
      float a=turn*axle.w,c=cos(a),s=sin(a);
      p-=axle.xyz;
      p=axle.xyz*apart+p*c+cross(axis,p)*s+axis*(dot(axis,p)*(1.-c));
      n=n*c+cross(axis,n)*s+axis*(dot(axis,n)*(1.-c));
    }
    float free=clamp(.55-p.x,0.,2.),wave=flex.z*p.x+flex.w;
    float slope=-2.*flex.x*p.x+flex.y*(flex.z*free*cos(wave)-step(p.x,.55)*sin(wave));
    p.y+=flex.y*free*sin(wave)-flex.x*p.x*p.x;
    n.x-=slope*n.y;${thinned}
    vec4 view=modelViewMatrix*vec4(p,1.);
    norm=n;
    sight=-view.xyz*mat3(modelViewMatrix);
    gl_Position=projectionMatrix*view;
    gl_Position.z=mix(gl_Position.z,gl_Position.w,recede);
  }`;
const fragmentShader=`
  uniform vec3 sun,zenith,key,sky,ground;
  uniform float glow;
  varying vec4 paint;
  varying vec3 norm,sight;
  varying vec2 film;
  void main() {
    vec3 n=normalize(norm),eye=normalize(sight);
    float facing=dot(n,eye);
    n*=facing<0. ? -1. : 1.;
    float rim=max(0.,1.-abs(facing));
    float dome=.5+.5*dot(n,zenith),shine=pow(max(0.,dot(n,normalize(sun+eye))),34.);
    vec3 rgb=paint.rgb*(key*max(0.,dot(n,sun))+mix(ground,sky,dome));
    rgb+=sky*(.55*dome*pow(rim,3.))+key*(.22*shine);
    float body=max(0.,film.x);
    rgb*=body;
    float wet=max(0.,-paint.a);
    if(wet>0.) {
      vec3 back=reflect(-eye,n);
      float up=dot(back,zenith);
      vec3 around=mix(ground*(1.6+1.4*exp(-22.*(up+.06)*(up+.06))),sky*(1.1+1.5*max(0.,up)),smoothstep(-.12,.3,up));
      rgb+=wet*(around*(.1+.9*pow(rim,4.))+key*(3.2*pow(max(0.,dot(back,sun)),160.)));
    }
    rgb+=paint.rgb*(max(0.,paint.a)*glow*(film.x<0. ? pow(abs(facing),-film.x) : 1.));
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
    gl_FragColor=vec4(gl_FragColor.rgb*film.y,body*film.y);
  }`;

export const unlit={sun:[0,1,0],key:[0,0,0],sky:[0,0,0],ground:[0,0,0]};

export function craft(name,geometry,{sun,key,sky,ground,axis=[0,1,0]},{clear=false,depthWrite=!clear,inSmoke=false,uniforms}={}) {
  const color=values=>({value:new THREE.Vector3(...values)});
  uniforms??={sun:color(sun),zenith:color([0,1,0]),key:color(key),sky:color(sky),ground:color(ground),glow:{value:1},
    axis:color(axis),turn:{value:0},apart:{value:1},recede:{value:0},flex:{value:new THREE.Vector4()},spray:{value:new THREE.Vector4()},
    ...inSmoke && {smoke:{value:new THREE.Vector4()},viewer:color([0,0,1]),stem:color([0,0,0]),rising:color([0,1,0])}};
  const mesh=new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader:vertexShader(inSmoke ? smoky : open),fragmentShader,side:THREE.DoubleSide,
    transparent:clear,premultipliedAlpha:clear,depthWrite,forceSinglePass:true}));
  mesh.name=name;
  return mesh;
}
