import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { sunlight } from './cove-rainforest-map.js';
import { rainforest } from './cove-rainforest.js';
import { cascades } from './cove-cascades.js';

const { sin, cos, PI } = Math;

function batch() {
  const positions = [], traits = [], indices = [];
  function point(p, ...data) {
    traits.push(...data);
    return positions.push(...p)/3-1;
  }
  function quad(a,b,c,d) {
    indices.push(a,b,c,c,b,d);
  }
  function grid(columns,rows,sample) {
    for (let j=0;j<=rows;j++) {
      for (let i=0;i<=columns;i++) {
        const k=sample(i/columns,j/rows,i,j);
        if (i && j) quad(k-columns-2,k-columns-1,k-1,k);
      }
    }
  }
  function disc(columns,rows,sample) {
    const center=sample(0,0);
    for (let j=1;j<=rows;j++) {
      for (let i=0;i<columns;i++) {
        const k=sample(i/columns,j/rows);
        const next=k+(i===columns-1 ? 1-columns : 1);
        if (j===1) indices.push(center,next,k);
        else quad(k-columns,next-columns,k,next);
      }
    }
  }
  return {point,quad,grid,disc,indices,positions,traits};
}

function build(data,points=false) {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(data.positions,3));
  geometry.setAttribute('traits',new THREE.Float32BufferAttribute(data.traits,4));
  if (!points) {
    geometry.setIndex(data.indices);
    geometry.computeVertexNormals();
  }
  return geometry;
}

function mount(kit,light,name,geometry,shader,maps={},transparent=false,points=false) {
  const shared = `
    uniform float seconds, flare, flash, reveal;
    uniform vec3 eye;
    varying vec3 p, n;
    varying vec4 mark;
    ${transparent ? '' : 'varying float sunlit;'}
  `;
  const material = new THREE.ShaderMaterial({
    uniforms:{...light,...maps}, side:THREE.DoubleSide, transparent, depthWrite:!transparent,
    forceSinglePass:true,
    vertexShader: shared+`
      attribute vec4 traits;
      ${transparent ? '' : 'attribute float sunlight;'}
      void main(){
        p=position;
        mark=traits;
        ${transparent ? '' : 'sunlit=sunlight;'}
        n=normal;
        ${shader.motion ?? ''}
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
      }`,
    fragmentShader: shared+shader.declarations+`
      void main(){
        vec3 view=normalize(eye-p);
        vec3 sun=normalize(vec3(-.51,.43,-.74));
        vec3 fire=vec3(1.,.29,.063)*(.72+.55*flare);
        ${shader.shade}
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  });
  const object=points ? new THREE.Points(geometry,material) : new THREE.Mesh(geometry,material);
  object.name=name;
  object.userData.light=true;
  object.raycast=()=>{};
  kit.root.add(object);
}

const limestone = {
  declarations:'uniform sampler2D lichen, relief;',
  shade:`
    vec3 face=normalize(cross(dFdx(p),dFdy(p)));
    vec3 N=normalize(mix(face,normalize(n)*sign(dot(face,n)),.46));
    vec3 w=N*N;
    w*=w;
    w/=w.x+w.y+w.z;
    vec3 q=p*vec3(.32,.137,.32);
    q.y+=.035*sin(p.x*1.6+p.z*.7);
    vec3 seams=texture2D(lichen,vec2(p.x*.071+p.z*.044,p.y*.064)).rgb;
    vec3 rock=texture2D(lichen,q.zy).rgb*w.x+texture2D(lichen,q.xz).rgb*w.y+texture2D(lichen,q.xy).rgb*w.z;
    vec2 a=texture2D(relief,q.zy).rg-.5;
    vec2 b=texture2D(relief,q.xz).rg-.5;
    vec2 c=texture2D(relief,q.xy).rg-.5;
    N=normalize(N+1.42*(vec3(0.,a.y,a.x)*w.x+vec3(b.x,0.,b.y)*w.y+vec3(c,0.)*w.z));
    float light=max(0.,dot(sun,N));
    float wet=1.-smoothstep(.18,1.26,p.y+.09*sin(seconds*2.+p.x));
    float slope=max(0.,N.y);
    float grove=mark.x+.34*slope+1.9*(rock.g-rock.r)+.97*(seams.g-.37);
    float moss=smoothstep(.28,.74,grove);
    float fissure=smoothstep(.23,.51,rock.r*.64+.36*seams.r);
    float grain=(.19+2.69*rock.g*rock.g)*(.34+.92*fissure);
    float gap=smoothstep(.04,.83,sunlit);
    float damp=max(wet,mark.z);
    float sky=.27+.73*slope;
    float rim=1.-clamp(dot(view,N),0.,1.);
    vec3 stone=mix(vec3(.22,.144,.115),vec3(.042,.116,.009),moss);
    vec3 color=stone*grain*mark.y*(vec3(.132,.215,.33)+vec3(.12,.17,.21)*sky);
    color*=1.-.52*damp;
    float bounce=max(0.,dot(N,normalize(vec3(-p.x,5.-p.y,-31.-p.z))));
    float pool=.16+.84*gap;
    color+=stone*grain*vec3(2.36,1.82,.83)*light*pool;
    color+=fire*(.036+.18*pool)*bounce*bounce*mark.y*fissure;
    color+=vec3(.005,.034,.038)*wet*(.45+.55*sky);
    float sheen=max(0.,dot(normalize(sun+view),N));
    color+=vec3(1.32,.76,.32)*pow(sheen,32.)*(.22+1.6*damp)*pool;
    color+=vec3(.082,.134,.19)*mark.z*(rim*rim+.35*slope)*fissure;
    if(mark.w>.5){
      float edge=1.-smoothstep(.03,.29,p.y+.036*sin(3.*p.x+seconds*1.8));
      float ripple=sin(p.x*6.+p.z*4.+rock.g*5.);
      color=mix(vec3(1.28,.855,.42),vec3(.59,.32,.145),wet*.78);
      color*=mark.y*(.48+.44*gap)*(.82+.29*rock.r+.028*ripple);
      color+=vec3(.31,.56,.59)*edge;
    }
    color+=vec3(.21,.29,.48)*flash*(.055+.56*sky*pool+.55*rim*rim)*grain;
    color=mix(color,vec3(.134,.084,.097),.12*smoothstep(23.,46.,-p.z));
    gl_FragColor=vec4(color*reveal,1.);
  `,
};

function shelf(x,tier) {
  const bend=x-25;
  const contour=.47*sin(1.14*x+tier)+.19*cos(2.33*x-.7*tier);
  const depth=-27+.35*bend+.92*sin(.67*x+tier*.47)+contour*.5;
  const crown=15.4+.49*bend+1.03*sin(.78*x)+contour;
  const rise=[0,.24+.083*sin(.83*x),.62+.091*cos(.89*x),1][tier];
  const ledge=[8.5,5.6+.59*sin(.67*x),2.8+.42*cos(x),0][tier];
  const bank=Math.min(1,(x-16.8)/3.1,(36.8-x)/5.3);
  return [x,crown*rise*bank,depth+ledge];
}

function spillway(stone,plants,random) {
  const rows=[[0,-1.4,1.1],[0,.04,0],[1,-1.25,-.61],[1,0,0],[1,.03,-1.55],
    [2,-1.75,-.74],[2,-.45,.03],[2,0,0],[2,.06,-1.64],[3,-2.3,-1.17],
    [3,-.46,-.09],[3,0,0],[3,-.16,-2.5],[3,-1.3,-5],[3,-4,-8],[0,-2,-13]];
  stone.grid(54,rows.length-1,(u,v,i,j)=>{
    const [tier,dy,dz]=rows[j];
    const x=16.8+20*u;
    const [,y,z]=shelf(x,tier);
    const lip=j===3 || j===7 || j===11;
    const rough=lip ? .08 : .47;
    const p=[x,y+dy+rough*(random()-.5),z+dz+rough*(random()-.5)];
    if (j===13 && x>18.7 && x<34 && random()<.62) {
      plants.crown(p,Math.min(x-16.65,1.3+random()*1.74),false);
    }
    const runoff=j<13 ? Math.max(0,Math.min(1,(x-19)/2,(32-x)/2))*(.69+.21*sin(2*x+tier)) : 0;
    return stone.point(p,lip ? .65 : .42*random(),lip ? .52 : .57+.48*random(),runoff,0);
  });
}

function crag(stone,plants,random,cx,cz,height,rx,rz,lean,palm,sides=16) {
  const phase=random()*PI*2;
  const ledge=.26+.38*random();
  const rings=[[-.24,1.12],[.12,1.06],[ledge-.09,.85],[ledge,.92],[ledge+.08,.74],
    [.76,.68],[.89,.69],[.96,.55],[1,.28]];
  for (let j=0;j<rings.length;j++) {
    const [t,r]=rings[j];
    for (let i=0;i<sides;i++) {
      const a=2*PI*i/sides+phase+.13*t;
      const lobe=.12*sin(3*a+phase)+.083*cos(5*a+.9*t)+.05*sin(a*7+phase);
      const radius=r*(1+lobe+.16*(random()-.5));
      const x=cx+lean*t+rx*radius*cos(a);
      const z=cz+rz*radius*sin(a)+.53*t*cos(phase);
      const fold=.074*cos(2*a+phase)+.066*sin(a*3+1.7*t)+.06*(random()-.5);
      const y=height*(t+fold*(1-.84*t**4));
      const p=[x,y,z];
      const lip=j===3 || j===7;
      if ((j===2 || j===5) && sin(a)>.22 && z< -10 && Math.abs(x)>23 &&
        (x<0 || x>31) && (i+j)%2===0) {
        plants.ledges.push([p,Math.min(2.74,rx*.41)*(1+.16*sin(a+phase))]);
      }
      if (Math.abs(x)>18.6 && z< -10 && (lip || j===6 || j===1) && sin(a)>-.44) {
        const chance=lip ? .74 : .34;
        if (random()<chance) plants.crown(p,(.96+1.6*random())*(j===1 ? .71:1),lip && sin(a)>.08);
      }
      const k=stone.point(p,lip || j===8 ? .82 : .56*random(),(j===4 ? .47:.61)+.48*random(),0,0);
      const next=k+(i===sides-1 ? 1-sides:1);
      if (j) stone.quad(k-sides,k,next-sides,next);
    }
  }
  const peak=[cx+lean,height,cz+.53*cos(phase)];
  const center=stone.point(peak,1,.79,0,0);
  for (let i=0;i<sides;i++) stone.indices.push(center,center-sides+(i+1)%sides,center-sides+i);
  plants.crown(peak,Math.min(Math.abs(peak[0])-16.6,2.6),false);
  if (palm) plants.palm(peak,palm,-Math.sign(cx)*.24*palm);
}

function headlands(stone,plants,random) {
  for (const site of [
    [-20.8,-36,6.1,3.4,5.3,-.83],[-24.2,-32,11.5,5.3,6.4,1.2,5.6],
    [-27.3,-31,15.9,5.6,7.4,-.73],[-32.1,-25.3,19.8,6.9,7.8,-.53,6.8],
    [-40,-28.4,17.6,7.9,8.7,2.2],[-47,-24,20.9,8.7,8.9,-.65],
    [-54,-20,15.3,7.4,7.1,-.81],[-22.9,-26,7.1,3.9,4.6,.86],
    [-28.2,-21,10.3,4.6,5.3,1.4,5.6],[-36.8,-18.9,14.4,6.5,6.3,1.6],
    [-43,-15.1,8.4,6.3,5.7,-.63],[-30.5,-15.8,5.9,4.6,4.1,-.82],
    [20.5,-35,8,3.3,4.8,.77],[22.3,-30.7,13.4,4.4,4.9,1.1],
    [33.9,-25.3,20.6,5.1,6.8,.27,3.7],[40.5,-23,21.7,7.2,7.4,-1.1],
    [47.5,-24.4,19.1,8.2,9.3,1.76],[54,-19,15,7.2,7.6,-.41],
    [34.9,-18.6,11.4,4.1,5.4,1.2,4.4],[40,-16.7,9.9,5.2,5.3,.62],
  ]) crag(stone,plants,random,...site);
}

function canopy(plants,random,stands) {
  for (const [x,y,z,size,count] of stands) {
    for (let i=0;i<count;i++) {
      const a=i*2.4, r=size*.32*Math.sqrt(i);
      plants.crown([x+r*cos(a),y-.36*r,z+r*sin(a)],size*(1-.071*i+.21*random()),false);
    }
  }
}

function beach(stone,plants,side,random) {
  const left=side<0;
  function coast(t,r) {
    const bow=sin(PI*t);
    const x=34-15*t-(left ? 3.2:1.6)*bow+1.23*sin(3.7*PI*t)+r*8;
    const z=-7-24*t+(left ? 2.3:1.4)*sin(2*PI*t)-r*3.4;
    return [side*x,z];
  }
  stone.grid(40,6,(t,r)=>{
    const [x,z]=coast(t,r);
    const y=(.92+.14*cos(z*1.2)+.21*sin(x))*sin(PI*t)**.45*(1-Math.exp(-6*r))-.17;
    const cut=left ? 0 : 1.85*Math.max(0,1-((z+20)/6)**2);
    return stone.point([x,y-cut,z],0,1-.51*r*r,0,1);
  });
  for (let i=0;i<49;i++) {
    const t=random(), r=.13+.87*random();
    const [x,z]=coast(t,r);
    if (!left && z< -14 && z> -26) continue;
    const size=.22+1.59*r*random();
    const y=.29+size*(.33+random()*.64);
    for (let j=0;j<3;j++) {
      for (let k=0;k<6;k++) {
        const a=k*PI/3+i;
        const radius=size*[1.24,.91,.45][j]*(.8+.34*random());
        const h=[-.7,y*.65,y][j];
        const m=stone.point([x+radius*cos(a),h+.19*size*random(),z+.81*radius*sin(a)],r*.65,.84,0,0);
        const next=m+(k===5 ? -5:1);
        if (j) stone.quad(m-6,m,next-6,next);
        if (j===2 && k>0 && k<5) stone.indices.push(m-k,m,next);
      }
    }
    if (r>.47) plants.crown([x,y-.21,z],.54+size*.79,false);
  }
}

function waterfallMist(mist,random) {
  const {positions,traits}=mist;
  for (let i=0;i<positions.length/3;i++) {
    const offset=i*4;
    if (traits[offset+1]<.61) continue;
    const x=positions[i*3], y=positions[i*3+1];
    const wind=.39+.52*sin(x*1.42+y*.49);
    traits[offset]=wind+.56*traits[offset];
    positions[i*3+2]+=.66*random();
  }
  for (const [tier,center,width] of [[2,23.04,1.29],[2,28.91,.88],[1,22.1,.86],[1,26.48,1.1]]) {
    for (let i=0;i<24;i++) {
      const x=center+width*(random()-.5);
      const [,y,z]=shelf(x,tier);
      mist.point([x,y+.23+.31*random(),z+.62+random()*.85],
        .63+random()*1.28,.67+random()*.32,random(),.43+.16*random());
    }
  }
}

export function coveCliffs(kit,light) {
  let seed=89329;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  const stone=batch(), forest=batch(), water=batch(), mist=batch();
  const plants=rainforest(forest,random,kit);
  let falls;
  const get=scenerySet('cliffs',()=>{
    headlands(stone,plants,random);
    spillway(stone,plants,random);
    for (const side of [-1,1]) beach(stone,plants,side,random);
    for (const [x,z,h,lean] of [[-28,-13,7.8,2.6],[-29.8,-12,5.3,-.7],[-24,-20,5.8,1.7],
      [-23,-24,3.3,.86],[31,-12,6.4,-2],[19.8,-24,4.7,-.61],[18.98,-25,3.2,.78]]) {
      plants.palm([x,0,z],h,lean);
    }
    stone.disc(30,6,(u,t)=>{
      const a=u*2*PI, r=t*(1+.11*sin(a*3));
      return stone.point([19.65+2.48*r*cos(a),.94-1.34*t*t,-25+5.64*r*sin(a)],0,.57+.52*t,0,1);
    });
    for (let i=0;i<23;i++) {
      const a=2.4*i;
      plants.crown([19.6+.88*cos(a),.52,-25.8+2.18*sin(a)],.66+random()*.91,false);
    }
    for (const [tier,sites] of [[3,[19.5,20.2,22,25.43,27.55,29.56,30.97,31.5]],
      [2,[19.26,21.57,24.83,27.45,29.64,31.16]],[1,[18.94,24.59,27.55,29.73,31.4]]]) {
      for (const x of sites) {
        const [px,y,z]=shelf(x,tier);
        plants.crown([px,y,z],.77+.61*random(),true);
        plants.crown([px,y,z-.67],.92+.67*random(),false);
      }
    }
    falls=cascades(water,mist,random,shelf);
    canopy(plants,random,[
      [-27.8,15.7,-31,3.2,3],[-32.6,19.6,-25,3.9,4],[-37.8,17.4,-28,5.5,5],
      [-47.6,20.6,-24,5.8,7],[-54.8,15.1,-20,4.3,4],[-35.2,14.2,-19,3.9,3],
      [34.2,20.4,-25.4,2.9,3],[39.4,21.5,-23,5.4,6],[49.2,18.9,-24.4,4.3,5],
      [53.6,14.8,-19,4.2,3],
    ]);
    crag(stone,plants,random,-62,-18.3,18.3,11,7.3,1.4,0,10);
    crag(stone,plants,random,63,-18,16.2,12,7.2,-1.7,0,10);
    canopy(plants,random,[[-60.6,18.1,-18.3,5.1,7],[61.3,16,-18,6.3,8]]);
    plants.understory();
    waterfallMist(mist,random);
    const cliffs=build(stone), jungle=build(forest);
    sunlight(cliffs,jungle);
    return [cliffs,jungle,build(water),build(mist,true)];
  });
  const map=name=>({value:kit.textures?.acquire?.(name) ?? null});
  mount(kit,light,'Cove limestone and sand',get(0),limestone,{lichen:map('lichen'),relief:map('lichen-relief')});
  mount(kit,light,'Cove rainforest',get(1),plants.shader,plants.maps);
  if (!falls) {
    const skip=()=>{};
    falls=cascades({grid:skip,disc:skip},{point:skip},random,shelf);
  }
  mount(kit,light,'Cove stepped waterfalls',get(2),falls.water,{waves:map('northsea')},true);
  mount(kit,light,'Cove waterfall spray',get(3),falls.mist,{},true,true);
}
