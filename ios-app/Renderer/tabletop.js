import * as THREE from 'three';

const divisions=14;
const bevelStart=.65;
const bevelEnd=7.5;
const slope=17;
const crown=2.4;
const tint={
  skyline:[.23,.43,.72],heat:[.14,.36,.65],columns:[.86,.45,.16],stack:[1.,.49,.22],
  beams:[.32,.57,.7],ribbon:[.52,.76,1],deck:[1,.32,.065],ring:[.27,.64,.65],
};

const vertexShader = `
  uniform vec4 panel,rim;
  uniform vec2 aacProjectionOffset;
  attribute vec2 arc;
  varying vec2 point;
  varying float rimDistance,incidence;
  void main() {
    float d=position.z;
    point=position.xy*(rim.xz-rim.w)+arc*(rim.w+d)+vec2(0.,rim.y);
    if(abs(position.y)>1.1) point=vec2(position.x*(rim.x+arc.x),position.y*.5*d);
    vec2 clip=vec2(point.x/panel.x,2.*(point.y-panel.y)/(panel.z-panel.y)-1.);
    float extent=-viewMatrix[3].z;
    vec2 delta=-viewMatrix[3].xy-point;
    incidence=dot(arc,delta)*inversesqrt(extent*extent+dot(delta,delta));
    float lift=panel.w+${slope}.0*(clamp(d,${bevelStart},${bevelEnd})-${bevelStart});
    float rise=extent*lift/(extent+lift);
    if(abs(position.y)>1.1) rise=-.05;
    vec4 plane=projectionMatrix*vec4(0.,0.,rise-extent,1.);
    gl_Position=vec4(clip+aacProjectionOffset,plane.z/plane.w,1.);
    rimDistance=abs(position.y)>1.1?1.75-d:d;
  }
`;

const fragmentShader = `
  uniform vec2 grid;
  uniform vec4 bounce,beam;
  varying vec2 point;
  varying float rimDistance,incidence;
  float etch(vec2 p,vec2 pixel) {
    vec2 h=abs(fract(p+.5)-.5)/pixel;
    float d=grid.y>1.5?length(h)*.47:min(h.x,h.y);
    return 1.-smoothstep(.26,.87,d);
  }
  void main() {
    float d=rimDistance;
    float edge=max(.032,fwidth(d));
    vec2 pixel=max(fwidth(point),vec2(.001));
    float glint=.5+.5*sin(.067*point.x+.035*point.y+1.27*incidence);
    float grain=sin(dot(point,vec2(26.3,-21.8)));
    vec3 light=bounce.rgb;
    if(bounce.w>0.) {
      vec2 r=point-beam.xy,axis=beam.zw-beam.xy;
      float s=clamp(dot(r,axis)/max(.001,dot(axis,axis)),0.,1.);
      vec2 offset=r-axis*s;
      float lamp=bounce.w*exp(-dot(offset,offset)*.019)*smoothstep(0.,.65,s);
      light+=vec3(.99,.87,.63)*(lamp*3.4);
    }
    vec3 gold=mix(vec3(.25,.104,.034),vec3(.81,.47,.17),glint*glint)+light*vec3(.24,.15,.075);
    float top=.29+.12*incidence;
    float lip=1.-smoothstep(.034,.107+edge,abs(d-top));
    float wire=1.-smoothstep(.013,.048+edge,abs(d-1.09));
    float facet=1.-smoothstep(.03,.25+edge,abs(d-.39));
    vec3 ink=vec3(.018,.025,.035)*exp(-d*.68);
    ink+=gold*(lip*.78+.31*wire+.18*facet+.15*exp(-4.*d)+.028*exp(-.49*d))*(.985+.015*grain);
    ink+=light*(.096*exp(-.48*d)+.215*exp(-10.*abs(d-.73+.1*incidence))*(.37+.63*glint));
    ink*=.64+.36*smoothstep(.026,.16,abs(d-.59));
    if (grid.y>.5) {
      vec2 uv=point/grid.x;
      ink+=vec3(.023,.044,.061)*(.53*etch(uv,pixel/grid.x)+.75*etch(uv*.25,pixel/(grid.x*4.)))*smoothstep(1.,1.6,d);
    }
    float fold=1.-smoothstep(.025,.06+pixel.y,abs(point.y));
    ink+=vec3(.11,.40,.57)*fold*.24;
    gl_FragColor=vec4(ink*(1.-smoothstep(2.5,7.,d)),1.);
  }
`;

function bezel() {
  const position=[],arc=[],index=[];
  const n=divisions;
  const border=[0,bevelStart,1.1,1.6,2,2.7,3.4,4.2,5,6,bevelEnd,90];
  for (let step=0;step<=4*(n+1);step++) {
    const corner=Math.floor(step/(n+1))%4;
    const angle=(corner+step%(n+1)/n)*Math.PI*.5;
    for (const [i,d] of border.entries()) {
      const v=position.length/3,b=v-border.length;
      position.push(corner===0||corner===3?1:-1,corner<=1?1:-1,d);
      arc.push(Math.cos(angle),Math.sin(angle));
      if (step&&i) index.push(b-1,b,v,v,v-1,b-1);
    }
  }
  for (const side of [-1,1]) for (const y of [-2,2]) for(const d of [0,1.75]) for(const x of [-1.4,1.9]) {
    const i=position.length/3;
    position.push(side,y,d);arc.push(x,0);
    if (d>0&&x>0) index.push(i-3,i-2,i,i,i-1,i-3);
  }
  const g=new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(position,3));
  g.setAttribute('arc',new THREE.Float32BufferAttribute(arc,2));
  g.setIndex(index);
  return g;
}

export function tabletop() {
  const panel=new THREE.Vector4(),rim=new THREE.Vector4(),grid=new THREE.Vector2();
  const bounce=new THREE.Vector4(),beam=new THREE.Vector4(),start=new THREE.Vector3(),end=new THREE.Vector3();
  const a=new THREE.Vector3(),b=new THREE.Vector3();
  const along=v=>panel.y+(panel.z-panel.y)*.5*(1+v);
  const mat=new THREE.ShaderMaterial({vertexShader,fragmentShader,side:THREE.DoubleSide,
    uniforms:{panel:{value:panel},rim:{value:rim},grid:{value:grid},bounce:{value:bounce},beam:{value:beam}}});
  const mesh=new THREE.Mesh(bezel(),mat);
  mesh.frustumCulled=false;
  mesh.name='Folded stage';
  mesh.renderOrder=-100;
  mesh.raycast=()=>{};
  mesh.visible=false;
  let upper,topWidth,floorWidth,back,floor,gap,front;
  mesh.onBeforeRender=(_,scene,camera)=>{
    if (camera===upper) panel.set(topWidth,gap,back,crown);
    else panel.set(floorWidth,-floor,-front,crown);
    if (bounce.w>0) {
      a.copy(start).project(camera);
      b.copy(end).project(camera);
      beam.set(a.x*panel.x,along(a.y),b.x*panel.x,along(b.y));
    }
  };
  function frameDepth(pass,x,y) {
    const {rim,nearMm,farMm,halfWidthMm}=pass;
    const vertical=pass.y>0?nearMm+(farMm-nearMm)*(y+1)*.5:-farMm+(farMm-nearMm)*(y+1)*.5;
    const dx=Math.abs(x)*halfWidthMm-rim.x+rim.w;
    const dy=Math.abs(vertical-rim.y)-rim.z+rim.w;
    let distance=Math.max(dx,dy);
    if(dx>0 && dy>0) {
      const step=Math.PI/(2*divisions);
      const angle=(Math.floor(Math.atan2(dy,dx)/step)+.5)*step;
      distance=(dx*Math.cos(angle)+dy*Math.sin(angle))/Math.cos(.5*step);
    }
    const extent=-pass.camera.matrixWorldInverse.elements[14];
    if(distance<rim.w) return dx>=rim.w-1.4 && Math.abs(vertical)<=1.75 ? extent+.05 : Infinity;
    const lift=crown+slope*(THREE.MathUtils.clamp(distance-rim.w,bevelStart,bevelEnd)-bevelStart);
    return extent*extent/(extent+lift);
  }
  function illuminate(phase,kind) {
    const sky=tint[kind]??tint.skyline;
    bounce.set(sky[0],sky[1],sky[2],0);
    beam.set(0,0,0,0);
    if(phase?.beam) {
      const shaft=phase.beam,light=shaft.material.uniforms;
      bounce.lerp(day,light.daylight.value);
      bounce.x+=.65*light.twilight.value;
      if(shaft.visible) {
        bounce.w=light.intensity.value*(1-light.daylight.value);
        start.setFromMatrixPosition(shaft.matrixWorld);
        end.set(52,0,0).applyMatrix4(shaft.matrixWorld);
      }
    } else if(phase?.eruption) {
      const {flash,flare,reveal}=phase.eruption;
      bounce.x+=(.28+.48*flare.value)*reveal.value;
      bounce.y+=.11*flare.value;
      bounce.addScaledVector(charge,flash.value);
    }
  }
  const day=new THREE.Vector4(.75,.87,.97,0),charge=new THREE.Vector4(.63,.87,1.5,0);
  function update(scene,passes,config,size,rig,detail,spread) {
    const leave=Math.max(detail,spread);
    mesh.visible=!!rig&&passes.length===2&&!!config.tabletop&&leave<1;
    for (const pass of passes) {
      pass.frameDepth=mesh.visible?frameDepth:null;
      pass.rim=rim;
    }
    if (!mesh.visible) return;
    if (!mesh.parent) scene.add(mesh);
    upper=passes[0].camera;
    illuminate(rig.phase,rig.kind);
    const half=config.widthMm/2;
    topWidth=passes[0].halfWidthMm ?? half;
    floorWidth=passes[1].halfWidthMm ?? half;
    back=passes[0].farMm ?? config.heightMm*config.hinge;
    floor=passes[1].farMm ?? config.heightMm-back;
    gap=passes[0].nearMm ?? (config.stripMm||0)/2;
    front=passes[1].nearMm ?? gap;
    const port=rig.kind==='beams';
    const side=Math.min(port?3.2:7.2,half*.132);
    const top=back-Math.min(port?3.3:6,back*.106);
    const bottom=floor-Math.min(port?2.25:8,floor*.12);
    const expand=leave*22;
    rim.set(half-side+expand,(top-bottom)/2,(top+bottom)/2+expand,Math.min(6,half*.11));
    grid.set(24*config.widthMm/size.width,config.grid==='off'?0:config.grid==='dots'?2:1);
  }
  return {mesh,update};
}
