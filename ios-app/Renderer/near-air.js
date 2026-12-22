import * as THREE from 'three';
import { layers } from '../../web-dashboard/hologram/worlds/crossing.js';
import { hold } from './front-edge.js';

const motes=150,blizzard=250;
const farthestSeat=1.4;
const forms={disc:0,leaf:1,maple:2};
const reaches={share:.24,near:[12,115],far:[140,235]};
const lens=4.2;
const polish={shine:.62,flare:3.4,blur:.03,pool:.62};

const air={
  skyline:{gust:.3,accent:.36,
    main:{low:[.16,.27,.42],high:[.5,.6,.72],opacity:.6,glow:.5,size:[.35,.9],course:[-7,-17],sway:5},
    extra:{low:[1.,.36,.08],high:[.12,.62,.95],opacity:.62,glow:.8,size:[.85,2.],course:[-5,-11],sway:7}},
  columns:{gust:1.6,accent:.34,
    main:{low:[.62,.36,.1],high:[.98,.74,.33],opacity:.95,size:[1.5,3.6],slim:.09,course:[58,9],sway:9,spin:1.1},
    extra:{low:[.34,.2,.07],high:[.72,.5,.2],opacity:.95,size:[1.2,2.7],slim:.46,form:'leaf',course:[47,5],sway:12,spin:1.5}},
  ribbon:{gust:.6,accent:.3,count:blizzard,
    main:{low:[.6,.71,.92],high:[.94,.97,1.],opacity:.96,size:[.55,1.55],course:[-11,-25],sway:7},
    extra:{low:[.75,.85,1.],high:[1.,1.,1.],opacity:.9,glow:.4,size:[.24,.5],course:[-19,-15],sway:10}},
  ring:{gust:.5,accent:.3,
    main:{low:[1.,.17,.02],high:[1.,.47,.09],opacity:1.,glow:1.,size:[.4,1.15],course:[5,14],sway:9},
    extra:{low:[.045,.043,.045],high:[.2,.185,.175],opacity:.85,size:[.7,1.8],slim:.62,form:'leaf',course:[8,-11],sway:9,spin:.6}},
  stack:{gust:1.1,accent:.42,
    main:{low:[.7,.15,.03],high:[.96,.53,.07],opacity:.97,size:[1.3,2.7],slim:.5,form:'leaf',course:[-27,-9],sway:11,spin:.9},
    extra:{low:[.78,.4,.23],high:[1.,.7,.45],opacity:.8,size:[.25,.6],course:[-41,-3],sway:8}},
  beams:{gust:.6,accent:.24,
    main:{low:[1.,.46,.15],high:[.55,.78,.86],opacity:.75,glow:.6,size:[.4,1.2],course:[11,6],sway:7},
    extra:{low:[.62,.66,.7],high:[.95,.95,.93],opacity:.95,size:[1.5,2.6],slim:.34,form:'leaf',course:[8,-9],sway:14,spin:.55}},
  deck:{gust:.7,accent:.34,
    main:{low:[.6,.045,.018],high:[.92,.29,.03],opacity:.97,size:[1.6,3.],form:'maple',course:[-14,-17],sway:12,spin:.7},
    extra:{low:[1.,.4,.07],high:[1.,.63,.2],opacity:.9,glow:1.,size:[.3,.65],course:[4,6],sway:12}},
  heat:{gust:1.,accent:.32,
    main:{low:[.42,.6,.74],high:[.85,.95,1.],opacity:.8,glow:.15,size:[.35,1.05],course:[21,-9],sway:8},
    extra:{low:[.6,.85,1.],high:[1.,.9,.66],opacity:.7,glow:.7,size:[.3,.7],course:[13,4],sway:11}},
};

const row=({low,high,opacity,glow=0,size,slim=1,form='disc',course,sway,spin=0})=>
  [...low,opacity,...high,glow,...size,slim,forms[form],...course,sway,spin];

const launch=`
  attribute vec4 seed,place;
  uniform vec4 species[8];
  uniform vec3 habit,frame,eye;
  uniform float time,sill;
  varying vec2 film,spot;
  varying vec4 tint,pose,make;
  void main() {
    int kind=seed.x<habit.x ? 4 : 0;
    vec4 low=species[kind],high=species[kind+1],body=species[kind+2],course=species[kind+3];
    float ahead=seed.y<${reaches.share} ? mix(${reaches.far.map(v=>v.toFixed(1))},seed.y/${reaches.share}) : mix(${reaches.near.map(v=>v.toFixed(1))},(seed.y-${reaches.share})/${(1-reaches.share).toFixed(2)});
    vec2 room=frame.xy*(1.-ahead/(frame.z*${farthestSeat}))+3.*body.y+4.;
    vec2 beat=place.zw*6.2832;
    float pace=.7+.6*place.z;
    vec2 travel=course.xy*pace*(time+habit.y*sin(time*.43+beat.x*.2));
    travel+=course.z*vec2(sin(time*(.31+.27*place.w)+beat.x)+.4*sin(time*.93+beat.y),.55*sin(time*(.39+.21*place.z)+beat.y));
    vec2 middle=eye.xy*ahead/eye.z;
    vec2 within=fract(place.xy+(travel-middle)/(2.*room))*2.-1.;
    float size=mix(body.x,body.y,seed.z*seed.z)*mix(1.,1.7,smoothstep(100.,220.,ahead));
    float blur=max(.22,lens*ahead/frame.z);
    float rise=ahead+7.*sin(time*.23+beat.y);`;
const draw=(settle='')=>`
    float reach=size+.5*blur,wide=(size*body.z+.5*blur)/reach;
    float turn=beat.x+course.w*time*(.5+place.w),flip=beat.y+course.w*time*(.8+.7*place.z);
    pose=vec4(cos(turn),sin(turn),wide*mix(1.,max(.24,abs(cos(flip))),step(.001,course.w)),.62+.38*cos(flip+turn));
    if(course.w==0.) pose.xyw=vec3(1.,0.,1.);
    float flicker=mix(1.,.72+.28*sin(time*(1.7+2.3*place.w)+beat.x),high.w);
    vec2 margin=1.-smoothstep(.92,1.,abs(within));
    tint=vec4(mix(low.xyz,high.xyz,smoothstep(.3,.7,seed.w)),low.w*habit.z*flicker*margin.x*margin.y);
    tint.w*=sqrt(size*size*body.z/(reach*reach*wide))*smoothstep(90.,170.,eye.z-rise);
    make=vec4(clamp(blur/(reach*pose.z),body.w<.5 ? .62 : .08,1.),high.w,body.w,reach);
    film=position.xy;
    vec2 heart=within*room+middle;
    vec3 at=vec3(heart+film*reach,rise);
    spot=eye.xy+(at.xy-eye.xy)*eye.z/(eye.z-at.z);
    float below=smoothstep(-1.,1.,sill-eye.y-(heart.y-eye.y)*eye.z/(eye.z-rise));
    at=mix(at,eye,below*${(hold+.01).toFixed(2)});
    ${settle}gl_Position=projectionMatrix*(modelViewMatrix*vec4(at,1.));
    if(tint.w<=.004) gl_Position=vec4(2.,2.,2.,1.);
  }`;
const flight=launch.replaceAll('lens',lens.toFixed(1))+draw();
const mirrored='\n  uniform vec4 opening;'+launch.replaceAll('lens',lens.toFixed(1))+`
    blur+=mix(${polish.blur},${polish.pool},high.w)*rise;
    rise=-rise;`+draw(`at=mix(vec3(spot,0.),eye,mix(.002,.5,step(eye.y+(heart.y-reach-eye.y)*eye.z/(eye.z-rise),opening.w)));
    `);

const paint=`
  varying vec2 film,spot;
  varying vec4 tint,pose,make;
  vec4 surface() {
    vec2 q=vec2(pose.x*film.x+pose.y*film.y,pose.x*film.y-pose.y*film.x);
    float across=q.x/pose.z,d=length(vec2(across,q.y)),shade=1.;
    if(make.z>.5 && make.z<1.5) {
      d=max(abs(across)/max(.04,1.-q.y*q.y),abs(q.y));
      shade=.82+.3*smoothstep(.02,.16,abs(across));
    } else if(make.z>1.5) {
      float angle=atan(across,q.y);
      d*=1./(.36+.64*pow(abs(cos(2.5*angle)),.7)*(.8+.2*cos(angle)));
      shade=.8+.34*smoothstep(0.,.3,abs(sin(2.5*angle)));
    }
    float cover=1.-smoothstep(1.-make.x,1.,d);
    vec3 color=tint.rgb*mix(pose.w*shade,1.+1.6*smoothstep(.75,.0,d),make.y);
    gl_FragColor=vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
    float alpha=cover*tint.a;
    return vec4(gl_FragColor.rgb*alpha,alpha*(1.-.85*make.y));
  }`;
const seen=`${paint}
  void main() { gl_FragColor=surface(); }`;
const reflected=apron=>`${paint}
  uniform vec4 opening;
  void main() {
    vec2 q=abs(spot)-opening.xy+opening.z;
    float outside=length(max(q,0.))+min(max(q.x,q.y),0.)-opening.z-${apron.reach}*smoothstep(0.,${apron.shoulder}.,opening.w-spot.y);
    gl_FragColor=surface()*(mix(${polish.shine},${polish.flare},make.y)*smoothstep(0.,1.2,outside));
  }`;

function cloud() {
  const geometry=new THREE.InstancedBufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute([-1,-1,0,1,-1,0,-1,1,0,1,1,0],3));
  geometry.setIndex([0,1,2,2,1,3]);
  const spread=steps=>Float32Array.from({length:4*blizzard},(_,i)=>(.5+(Math.floor(i/4)+1)*steps[i%4])%1);
  geometry.setAttribute('seed',new THREE.InstancedBufferAttribute(spread([.4142135624,.6180339887,.3247179572,.7320508076]),4));
  geometry.setAttribute('place',new THREE.InstancedBufferAttribute(spread([.7548776662,.569840291,.2360679775,.8541019662]),4));
  geometry.instanceCount=motes;
  return geometry;
}

export function nearAir(apron) {
  const geometry=cloud(),inverse=new THREE.Matrix4();
  const uniforms={species:{value:new Float32Array(32)},habit:{value:new THREE.Vector3()},frame:{value:new THREE.Vector3()},eye:{value:new THREE.Vector3()},time:{value:0},sill:{value:0},opening:{value:new THREE.Vector4()}};
  const layer=(name,renderOrder,vertexShader,fragmentShader)=>{
    const mesh=new THREE.Mesh(geometry,new THREE.ShaderMaterial({uniforms,vertexShader,fragmentShader,transparent:true,premultipliedAlpha:true,depthWrite:false,side:THREE.DoubleSide,forceSinglePass:true}));
    mesh.name=name;
    mesh.renderOrder=renderOrder;
    mesh.frustumCulled=mesh.matrixAutoUpdate=mesh.visible=false;
    mesh.raycast=()=>{};
    return mesh;
  };
  const meshes=[
    layer('Air reflected in the frame',layers.sheen,mirrored,reflected(apron)),
    layer('Air before the glass',layers.air,flight,seen),
  ];
  let shown;
  function update(pass,glass,rig,rim,shore,strength,front) {
    const habit=air[rig.kind];
    const visible=!!habit && !!rig.phase?.enabled && strength>0;
    for (const mesh of meshes) mesh.visible=visible;
    if (!visible) return;
    if (shown!==habit) {
      shown=habit;
      uniforms.species.value.set([...row(habit.main),...row(habit.extra)]);
      geometry.instanceCount=habit.count ?? motes;
    }
    for (const mesh of meshes) {
      mesh.matrix.copy(glass);
      mesh.matrixWorld.copy(glass);
    }
    uniforms.habit.value.set(habit.accent,habit.gust,strength);
    uniforms.frame.value.set(pass.halfWidthMm,pass.farMm,pass.seatDepth/pass.unitsPerMm);
    uniforms.eye.value.copy(pass.camera.position).applyMatrix4(inverse.copy(glass).invert());
    uniforms.opening.value.set(rim.x,rim.z,rim.w,shore);
    const {y,z}=uniforms.eye.value;
    uniforms.sill.value=front ? y+(front.y-y)*z/(z-front.z) : -1e4;
    uniforms.time.value=rig.phase.time.value;
  }
  return {meshes,update};
}
