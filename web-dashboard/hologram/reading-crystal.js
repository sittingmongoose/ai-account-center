import * as THREE from 'three';

const face=`
  varying vec2 p;
  uniform vec3 textBox;
  void main(){
    p=position.xy;
    vec3 q=position;
    q.y-=textBox.z;
    q.z-=.009*p.x*p.x+.006*p.y*p.y;
    gl_Position=projectionMatrix*modelViewMatrix*vec4(q,1.);
  }
`;

const surface=`
  varying vec2 p;
  uniform sampler2D image;
  uniform vec3 textBox, stone;
  uniform float focus, opacity, tilt, bearing, clockTime, motion, turn;
  float band(float x,float r,float aa) {
    return 1.-smoothstep(max(0.,r-aa),r+aa,abs(x));
  }
  void main(){
    vec2 a=abs(p), q=a-vec2(8.9,4.64);
    float d=1.51-length(max(q,0.))-min(0.,max(q.x,q.y));
    vec2 n=normalize(max(q,.0001))*sign(p);
    float aa=clamp(fwidth(d)*.55,.025,.44);
    float alpha=smoothstep(-aa,aa,d);
    vec2 uv=(p-vec2(0.,textBox.z))/textBox.xy+.5;
    vec4 type=texture2D(image,uv);
    if(min(uv.x,uv.y)<0.||max(uv.x,uv.y)>1.) type=vec4(0.);
    float t=motion*clockTime;
    float arc=.148*p.x+.063*p.y+1.3*bearing+.13*turn;
    float rail=.63*n.y-.38*n.x;
    float sky=.5+.5*sin(3.*arc+2.*tilt+2.11);
    float flare=exp(-19.*pow(abs(sin(1.13*arc-.28*tilt+.063*t)),2.));
    vec3 warm=vec3(.89,.452,.109);
    vec3 cool=vec3(.29,.65,.83);
    vec3 metal=mix(cool,warm,.18+.82*focus);
    vec3 accent=mix(stone,metal,.16);
    vec3 glass=vec3(.004,.011,.02)+accent*(.018+.038*sky+.085*exp(-d*1.32));
    float pane=smoothstep(.01,.14,p.y*.22-.06*p.x+.012*p.x*p.x+.4*tilt-.9);
    glass+=vec3(.072,.103,.125)*pane*(.2+.8*sky);
    glass+=accent*(.034+.066*flare)*exp(-2.3*abs(d-.97));
    vec3 frame=metal*(.39+.32*rail+.24*sky)+vec3(.27,.32,.38)*(.21+.41*rail+.43*sky);
    frame+=vec3(.53,.44,.28)*flare;
    vec3 ink=mix(frame,glass,smoothstep(.3-aa,.3+aa,d));
    ink*=1.-.48*band(d-.47,.075,aa);
    ink+=metal*(.51+.26*rail+.55*flare)*band(d-.1,.08,aa);
    ink+=metal*.32*band(d-.64,.024,aa);
    float corner=length((a-vec2(9.19,4.91))*vec2(.88,1.));
    ink+=metal*band(corner,.17,aa)*(.75+sky);
    float glint=1.-smoothstep(.04,.21,abs(arc-.25-.21*sin(t*.27)));
    ink+=glint*accent*.22*exp(-1.2*d);
    vec3 rgb=mix(ink,type.rgb*(.93+.15*focus),type.a);
    gl_FragColor=vec4(rgb,alpha*opacity*mix(.94,1.,max(type.a,focus)));
    #include <colorspace_fragment>
  }
`;

export function crystal(group,local,accent){
  const word=group.getObjectByName('Caption')??group.getObjectByName('Measurement');
  const {width,height}=word.geometry.parameters;
  const {map}=word.material;
  const tilt={value:0};
  const uniform={...local,tilt,stone:{value:new THREE.Color(accent)},image:{value:map},
    textBox:{value:new THREE.Vector3(width,height,word.position.y)}};
  word.material.dispose();
  word.material=new THREE.ShaderMaterial({
    vertexShader:face,fragmentShader:surface,uniforms:uniform,
    transparent:true,depthTest:false,depthWrite:false,toneMapped:false
  });
  word.material.map=map;
  word.geometry=new THREE.PlaneGeometry(21.5,12.9,12,4);
  word.frustumCulled=false;
  word.renderOrder=56;
  word.raycast=()=>{};
  return tilt;
}
