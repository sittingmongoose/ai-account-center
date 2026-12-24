import * as THREE from 'three';
import { roofAtlas } from './kyoto-contact.js';
import { scenery } from './scenery.js';
import { courtLight, coveredLight, gardenLight, pavingLight } from './kyoto-light.js';
import { downpour, strike } from './kyoto-rain.js';
import { parasolRibs, parasols, ribEnd } from './kyoto-site.js';

const stone=0,cedar=1,lacquer=2,bronze=3,paper=4,kawara=5,curtain=6,iris=7,wagasa=8;

function garden(light,field){
  const positions=[],finish=[],coordinates=[],indices=[];
  function face(material,points,tone=1){
    const first=positions.length/3;
    const length=p=>Math.hypot(...p.map((n,i)=>n-points[0][i]));
    const w=length(points[1]),h=length(points.at(-1));
    for(const [i,p] of points.entries()){
      positions.push(...p);
      finish.push(material,w,h,tone);
      coordinates.push(+(i===1||i===2),+(i>1));
      if(i>1) indices.push(first,first+i-1,first+i);
    }
    if(material!==curtain&&material!==iris){
      light.solid(points);
      field.solid(points);
    }
  }
  const corners=(x0,x1,z0,z1,y)=>[[x0,y,z0],[x1,y,z0],[x1,y,z1],[x0,y,z1]];
  const rim=(x,z,w,d,y)=>corners(x-w,x+w,z-d,z+d,y);
  function sides(kind,lo,hi,tone,neighbors){
    for(let i=0;i<lo.length;i++){
      const k=(i+1)%lo.length;
      if(neighbors?.some(s=>s.contains(hi[i])&&s.contains(hi[k])))continue;
      face(kind,[lo[i],lo[k],hi[k],hi[i]],tone);
    }
  }
  function box(kind,x0,x1,z0,z1,bottom,top,tone=1,soffit=false,cap=true){
    if(bottom===0)field.contact(x0,x1,z0,z1);
    if(kind===paper)field.paper(x0,x1,z0,z1);
    const hi=corners(x0,x1,z0,z1,top),lo=corners(x0,x1,z0,z1,bottom);
    sides(kind,lo,hi,tone);
    if(cap)face(kind,hi,tone);
    if(soffit)face(kind,lo,tone);
  }
  const foundations=[];
  function footing(x0,x1,z0,z1,h,tone=1){
    const hi=corners(x0,x1,z0,z1,h),lo=corners(x0,x1,z0,z1,0);
    const contains=([x,y,z])=>x>=x0&&x<=x1&&z>=z0&&z<=z1&&y<=h;
    foundations.push({lo,hi,contains,tone});
    field.contact(x0,x1,z0,z1);
    face(stone,hi,tone);
  }
  function post(kind,x,z,lo,hi,r,tone,cap=false){
    box(kind,x-r,x+r,z-r,z+r,lo,hi,tone,false,cap);
  }
  function lantern(x,z,y,r){
    const course=(kind,b,t,w)=>post(kind,x,z,y+b,y+t,r*w,1,kind===stone||kind===cedar);
    course(stone,0,.64,1.23);
    course(cedar,.64,.97,1.15);
    course(paper,.97,3.72,1);
    course(lacquer,3.72,3.89,1);
    const ring=(w,h)=>rim(x,z,r*w,r*w,y+h);
    const edge=ring(1.52,3.89),tip=ring(.47,4.83);
    sides(kawara,edge,tip,1);
    face(cedar,edge);
    face(bronze,tip);
    post(bronze,x,z,y+4.83,y+5.32,r*.21,1,true);
  }
  function canopy(x0,x1,z0,z1,h,pitch,sign){
    const z=(z0+z1)*.5;
    const span=(z1-z0)*.5;
    const ridge=(x,t)=>[x,h+pitch*(1-Math.abs(t))**2,z+span*t];
    for(let i=-2;i<2;i++){
      const a=i*.5,b=a+.5;
      const panel=[ridge(x0,a),ridge(x1,a),ridge(x1,b),ridge(x0,b)];
      face(kawara,panel,.92);
      for(const x of [x0,x1]) {
        const p=ridge(x,a),q=ridge(x,b);
        face(cedar,[[x,h-.34,p[2]],[x,h-.34,q[2]],q,p]);
      }
    }
    face(cedar,[[x0,h-.34,z0],[x1,h-.34,z0],[x1,h-.34,z1],[x0,h-.34,z1]]);
    for(const edge of [z0,z1]) face(bronze,[[x0,h-.34,edge],[x1,h-.34,edge],[x1,h,edge],[x0,h,edge]]);
    box(bronze,x0-.39,x1+.39,z-.23,z+.23,h+pitch-.33,h+pitch+.22,1,true);
    for(const rail of [z0+1.5,z1-1.5])box(lacquer,x0+.32,x1-.32,rail-.42,rail+.42,h-1.13,h-.34,.9,true,false);
    const width=(x1-x0-2)/9;
    for(let i=0;i<9;i++){
      const left=x0+1+i*width,right=left+width-.083;
      const end=h-2.28+.24*Math.cos(i*Math.PI*.5);
      face(curtain,[[left,h-.98,z1-1.33],[right,h-.98,z1-1.33],[right,end,z1-1.02],[left,end-.08,z1-1.02]],sign);
    }
  }
  function fan(x,y,z,hand){
    for(let i=0;i<6;i++){
      const a=i*2.4,r=.9+1.22*(i%3)/2;
      const w=.32,tip=y+1.8+.83*Math.sin(i*5);
      const s=Math.sin(a),c=Math.cos(a);
      const base=[x,y,z],l=[x+s*r*.48-w*c,y+1,z+c*r*.48+w*s];
      const right=[x+s*r*.48+w*c,y+1,z+c*r*.48-w*s];
      const peak=[x+s*r,tip,z+c*r];
      face(iris,[base,l,peak,right],hand*(.62+.38*i/8));
    }
  }
  function parasol(shape){
    const [x,z,,h,tone,base]=shape;
    post(cedar,x,z,base,h+.46,.22,1,true);
    for(let i=0;i<parasolRibs;i++)face(wagasa,[[x,h,z],ribEnd(shape,i),ribEnd(shape,i+1)],tone);
  }
  function crossing(){
    const course=(z,y)=>[[-7.5,y,z],[5.5,y,z]];
    const cross=(z,y,end,h,tone=1)=>face(stone,[...course(z,y),...course(end,h).reverse()],tone);
    const wing=(a,b,h)=>{
      for(const x of [-7.5,5.5])face(stone,[[x,0,a],[x,0,b],[x,h,b],[x,h,a]]);
    };
    const steps=[[8,0],[9.5,1.5],[11,3],[12.5,4.5],[14,6],[16,7.25]];
    for(let i=1;i<steps.length;i++){
      const [a,lo]=steps[i-1],[b,hi]=steps[i];
      cross(a,lo,a,hi,.79);
      cross(a,hi,b,hi,.89+.17*(i%2));
      wing(a,b,hi);
    }
    cross(16,0,16,3);
    cross(22,0,22,3);
    cross(22,7.25,26,7.25,.85);
    cross(26,0,26,7.25);
    wing(22,26,7.25);
    field.contact(-7.5,5.5,8,16);
    field.contact(-7.5,5.5,22,26);
    const sections=[[16,7.25,3],[17,7.68,5.15],[19,7.88,6],[21,7.68,5.15],[22,7.25,3]];
    for(let i=1;i<sections.length;i++){
      const [a,ya,ha]=sections[i-1],[b,yb,hb]=sections[i];
      const lower=[...course(a,ha),...course(b,hb).reverse()];
      const top=[...course(a,ya),...course(b,yb).reverse()];
      face(stone,lower,.63);
      face(stone,top,1.34);
      for(const j of [1,3]){
        const k=(j+1)%4;
        face(stone,[lower[j],lower[k],top[k],top[j]],.96);
      }
    }
    for(const x of [-7,5]){
      for(const z of [15,23]){
        post(lacquer,x,z,7.25,10,.36);
        const peak=[x,10.68,z],c=.36;
        const corners=[[x-c,10,z-c],[x+c,10,z-c],[x+c,10,z+c],[x-c,10,z+c]];
        for(let j=0;j<4;j++)face(bronze,[corners[j],corners[(j+1)%4],peak]);
      }
      box(lacquer,x-.19,x+.19,14.5,23.5,9.21,9.58,1,true);
    }
    footing(-7.5,5,26,31.5,6.5,1.13);
    footing(-7,4.5,31.5,35,7.5,.93);
    footing(-5.5,4,35,37.5,6.25,1.16);
    footing(-5.46,3.75,37.5,39.5,5.75);
    lantern(-2.4,33.25,7.5,1.34);
    fan(1.86,7.5,33.7,1);
    fan(-5.8,6.5,29,-1);
  }
  crossing();
  footing(-32.5,-29.5,-21,-17,6.5,.92);
  footing(-35,-30.5,-17,-2.5,7.5,.83);
  footing(-36,-30.5,-2.5,2,7,1.14);
  footing(-30.5,-24,-1.5,2,3.25,.98);
  footing(-36,-23.5,2,8,7.5,.84);
  footing(-36,-24,8,13,7,1.21);
  footing(-32,-23.5,13,21,5);
  footing(-29,-23.5,21,26,7.75,.91);
  lantern(-32.5,4.5,7.5,1.26);
  fan(-26.5,7.5,3.5,-1);
  const shop=11.65,gate=11.75;
  box(paper,-30,-24.5,14,20,6.62,shop-.34,1.21);
  box(cedar,-30.5,-24,13.7,20.35,5,6.33,.82);
  box(cedar,-30.5,-23.7,13.5,20.5,6.33,6.62,1.3,true);
  for(const z of [14,20]){
    for(const x of [-30,-24.5])post(cedar,x,z,5,shop-1.13,.33,.59);
    post(lacquer,-15.5,z,0,shop-1.13,.37);
  }
  canopy(-32,-14.5,12.5,21.5,shop,1.05,-1);
  footing(23,34,-16,-10,6.5);
  footing(22.5,36,-10,-5,7.5,.8);
  footing(22,36,-5,4.5,6.25,1.14);
  footing(22,35,4.5,10,7.25,.92);
  footing(22.5,33.5,10,16,6.75,1.21);
  footing(22,31,16,21,5.75);
  footing(22,28,21,25,6.75,.84);
  footing(22,25.5,25,29.5,7.5,1.15);
  footing(22,23,29.5,31.5,6);
  lantern(29.5,-7.5,7.5,1.4);
  fan(24,7.5,26.5,-1);
  fan(32,7.25,7.5,1);
  fan(25,6.25,-2,-1);
  footing(12.5,15,6,16,6.75,.8);
  for(const z of [7,13.5]){
    post(lacquer,26.5,z,z<10?7.25:6.75,gate-1.13,.41);
    post(lacquer,13.5,z,6.75,gate-1.13,.41);
  }
  canopy(12,28,5.5,15,gate,1.23,1);
  footing(-16.65,-14.5,27,35.2,6.25,.78);
  footing(12.65,14.75,28,36.25,6.5,.81);
  parasols.forEach(parasol);
  footing(-1.14,-.56,-6.45,-5.15,5.63,.86);
  footing(-1.14,-.56,-5.15,1.5,2.5,1.21);
  fan(-.85,2.5,.33,-1);
  const top=(w,d,y)=>rim(-.85,-5.8,w,d,y);
  face(cedar,top(4,.74,5.63));
  box(paper,-4.85,3.15,-6.54,-5.06,5.63,6.68,.97,false,false);
  const eave=top(6.7,1.04,6.68),crest=top(4.46,.17,7.4);
  face(cedar,eave);
  sides(kawara,eave,crest,1);
  face(bronze,crest);
  for(const block of foundations){
    sides(stone,block.lo,block.hi,block.tone,foundations.filter(other=>other!==block));
  }
  const g=new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  g.setAttribute('finish',new THREE.Float32BufferAttribute(finish,4));
  g.setAttribute('uv',new THREE.Float32BufferAttribute(coordinates,2));
  g.setIndex(indices);
  return g;
}

const lamplight=`
  uniform vec4 lights[5];
  vec4 lamplight(vec3 site){
    vec4 beam=vec4(0.);
    for(int i=0;i<5;i++){
      vec4 l=lights[i];
      vec3 d=vec3(l.x,l.w,l.y)-site;
      float weight=1./(1.+.0028*dot(d,d));
      beam+=vec4(d,1.)*(l.z*weight*weight);
    }
    return beam;
  }
`;

export function festival({add,perspective,uniforms,light,depth,finish,lamps}){
  const field=gardenLight();
  uniforms.court.value=field.map;
  const geometry=scenery('kyoto/garden',()=>garden(light,field));
  const roofs=roofAtlas(geometry,curtain,iris);
  uniforms.roofs.value=roofs;
  const material=new THREE.ShaderMaterial({
    uniforms:{...uniforms,...lamps},
    side:THREE.DoubleSide,
    vertexShader:perspective+`
      attribute vec4 finish;
      varying vec3 p;
      varying vec4 site;
      varying vec2 q;
      flat varying vec4 surface;
      varying vec4 beam;
      uniform float clock;
      ${lamplight}
      void main(){
        p=position;
        q=uv;
        surface=finish;
        if(finish.x==${curtain}.||finish.x==${iris}.){
          float gust=sin(.86*clock+.06*p.x+.08*p.z);
          float flick=sin(2.45*clock+.34*p.x+.27*p.z);
          if(finish.x==${curtain}.){
            float lift=.18*gust+.07*flick;
            float drop=finish.z*q.y;
            p.z+=drop*sin(lift);
            p.y+=drop*(1.-cos(lift));
            p.x+=q.y*(.054*gust+.026*flick);
          }else{
            float tip=.5*(q.x+q.y);
            p.xz+=vec2(.88,.38)*(.31*gust+.12*flick*tip)*tip;
            p.y-=tip*tip*.065*gust*gust;
          }
        }
        site=street(p);
        beam=lamplight(site.xyz/site.w);
        gl_Position=projectionMatrix*modelViewMatrix*site;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p;
      varying vec4 site;
      varying vec2 q;
      flat varying vec4 surface;
      varying vec4 beam;
      uniform vec3 viewer,glow;
      uniform float clock;
      ${pavingLight}
      ${courtLight}
      ${coveredLight}
      ${downpour}
      ${strike}
      float line(float x,float width,float pixel){
        return 1.-smoothstep(width,width+pixel,abs(x));
      }
      float strips(float x,float width){
        float pixel=fwidth(x);
        float stroke=line(fract(x+.5)-.5,width,min(.26,.6*pixel)+.001);
        return mix(stroke,width*2.,smoothstep(.36,.93,pixel));
      }
      float blossom(vec2 d,float aa){
        float r=length(d);
        vec2 u=d/max(.0001,r);
        float c=u.x*u.x;
        float petals=u.x*(16.*c*c-20.*c+5.);
        float petal=smoothstep(.18,.21+aa,r)*(1.-smoothstep(.58+.23*petals,.64+.23*petals+aa,r));
        return max(petal,max(line(r,.095,aa),line(r-.95,.026,aa)));
      }
      void main(){
        vec3 viewSite=site.xyz/site.w;
        vec3 eye=normalize(viewer-viewSite);
        vec3 n=normalize(cross(dFdx(viewSite),dFdy(viewSite)));
        if(dot(n,eye)<0.)n=-n;
        vec3 sun=vec3(-.42,.81,.4),lamp=normalize(beam.xyz+vec3(.002,.01,0.));
        vec4 bank=texture2D(court,courtUV(p.xz));
        float sky=coveredSky(p,courtSky(p,1.)),pool=bank.a;
        float direct=max(0.,dot(n,sun)),lampSide=max(0.,dot(lamp,n));
        float light=beam.w/(1.+.52*beam.w);
        float top=max(0.,n.y),rim=1.-abs(dot(eye,n));
        float kind=surface.x,tone=surface.w;
        vec2 size=surface.yz;
        vec2 edge=min(q,1.-q)*size;
        float border=min(edge.x,edge.y),aa=clamp(.38*length(fwidth(p)),.009,.43);
        vec2 uv=q*size;
        vec2 pos=p.xz+p.y*vec2(.58,.81);
        vec4 dust=fleck(pos*4.8)-.5;
        vec4 patina=fleck(pos*.81+.34*dust.rg)-.5;
        float grainy=1.+.32*dust.r+.16*patina.b;
        vec3 golden=vec3(1.,.47,.115),moon=vec3(.55,.78,1.22);
        vec3 fill=vec3(.14,.18,.27)+moon*(.12*top+sky*direct*.74);
        fill+=glow*(light*(.18+.68*lampSide)+pool*.61);
        float wet=1.,spec=.17,facet=.34;
        vec3 base,emission=vec3(0.);
        if(kind==${stone}.){
          vec2 block=uv+.083*dust.xy+.094*patina.zy;
          float row=floor(block.y/2.33);
          vec2 courses=vec2(block.x/3.9+.49*row,block.y/2.33);
          if(top>.6)courses=vec2(block.x/4.3+.24*tone,block.y/3.8);
          vec3 slab=noiseAt(floor(courses)+tone*9.5);
          vec2 gap=(.5-abs(fract(courses)-.5))*vec2(4.,top>.6?3.8:2.33);
          float joint=min(border,min(gap.x,gap.y));
          float bevel=1.-smoothstep(.04,.23+aa,joint);
          float seam=1.-smoothstep(.002,.068+aa,joint);
          float peat=(1.-smoothstep(.22,2.,p.y))+.65*bevel+.56*patina.b+.35*dust.r;
          float moss=smoothstep(.59,1.29,peat);
          vec3 rock=mix(vec3(.056,.095,.145),vec3(.268,.253,.213),slab.x);
          base=mix(rock,vec3(.057,.114,.033),moss)*(tone*grainy*(.86+.61*patina.g+.18*slab.y));
          base*=1.-.82*seam;
          base+=vec3(.178,.227,.289)*bevel*(1.-seam)*(.5+.42*slab.z);
          wet=smoothstep(-.27,.29,patina.r+.47*dust.g+.26*(slab.b-.5)+.16*bevel);
          facet=.14+.47*wet+.28*bevel;
          spec=.14+.29*wet;
        }else if(kind==${cedar}.||kind==${lacquer}.||kind==${bronze}.){
          vec2 axis=size.x>size.y?uv:uv.yx;
          float grain=sin(axis.y*33.+2.1*patina.x+1.42*sin(1.45*axis.x+axis.y));
          float join=line(border,.024,aa);
          base=vec3(.268,.096,.041)*(.87+.13*grain+.42*patina.y)*tone;
          if(kind==${lacquer}.)base=vec3(.57,.054,.019)*(.99+.07*grain+.13*dust.g);
          if(kind==${bronze}.){
            base=mix(vec3(.84,.41,.092),vec3(.038,.15,.139),smoothstep(.16,.48,patina.b+.39*dust.g));
            spec=.74;
            emission=golden*(.06+.16*join+.11*rim*rim);
          }
          base*=1.-.41*join;
        }else if(kind==${paper}.){
          vec2 bars=max(vec2(3.),floor(size*1.16+.5))*q;
          float lattice=max(strips(bars.x,.045),strips(bars.y,.038));
          vec2 d=(q-.5)*1.64;
          float core=1./(1.+2.4*dot(d,d));
          float crest=blossom(d*1.74,aa);
          float frame=max(lattice,line(border,.112,aa));
          float ember=.92+.041*sin(2.8*clock+.43*p.x)+.022*sin(5.9*clock+.27*p.z);
          base=vec3(.086,.027,.012);
          emission=mix(golden,glow,.54)*(.52+1.15*core)*tone*ember*grainy*(1.-.92*frame)*(1.-.36*crest);
          spec=.03;
        }else if(kind==${kawara}.){
          float ridges=uv.x*1.48;
          float scale=cos(ridges*6.283);
          float cap=strips(ridges,.115),overlap=strips(uv.y*1.62,.046);
          base=mix(vec3(.032,.063,.115),vec3(.196,.294,.36),.29+.25*scale+.4*cap)*grainy;
          base*=tone*(1.-.63*overlap);
          emission=moon*(.048+.037*scale)*cap*(.42+.58*sky);
          spec=.32;
          facet=.16+.44*cap;
        }else if(kind==${curtain}.){
          float crest=blossom((q-.5)*size*1.72,aa);
          float stitch=line(edge.y-.135,.012,aa);
          float fold=cos(9.6*q.x+2.*q.y+.18*patina.y);
          base=mix(vec3(.027,.077,.185),vec3(.51,.027,.057),step(0.,tone));
          base=mix(base,vec3(.97,.71,.32),max(crest,stitch))*(.92+.145*fold);
          emission=base*vec3(.33,.18,.084)*(.4+.6*q.y);
          spec=.035;
        }else if(kind==${iris}.){
          float vein=line(q.x-q.y,.036,.035+aa);
          float tip=.5*(q.x+q.y);
          vec3 dye=tone<0.?vec3(.094,.327,.185):vec3(.48,.167,.053);
          base=dye*abs(tone)*(.54+tip+.61*vein);
          emission=base*tip*.22;
          spec=.42;
        }else{
          float r=q.x,t=q.y/max(.001,r);
          float rib=line(min(t,1.-t)*r,.012,.011+.19*aa);
          float band=max(line(r-.32,.019,.11*aa),line(r-.85,.058,.11*aa));
          float fillet=max(line(r-.735,.008,.11*aa),line(r-.958,.012,.11*aa));
          float crest=blossom(vec2((t-.5)*2.34,(r-.545)*10.),aa);
          base=tone<0.?vec3(.026,.226,.234):vec3(.74,.054,.034);
          base=mix(base,vec3(.112,.032,.03),band);
          base=mix(base,vec3(.98,.661,.234),max(crest,fillet))*(1.-.79*rib);
          base*=.8+.31*sin(3.14159*t);
          emission=base*vec3(.54,.29,.206)*(.34+.66*r)*(1.-rib);
          spec=.14;
        }
        vec2 slope=.09*patina.xy+.081*dust.zw;
        if(top>.62&&kind!=${iris}.&&bank.r*15.9375<p.y+.4){
          vec4 hit=strike(p.xz*.46,clock,mix(.34,.68,wet),aa*.46,wet,1.);
          slope+=.18*hit.xy;
          emission+=(moon*.26+glow*light*.32)*(hit.z+.58*hit.w);
        }
        vec3 normal=normalize(n+vec3(slope.x,0.,slope.y)*facet);
        vec2 sheen=max(vec2(0.),vec2(dot(normal,normalize(eye+sun)),dot(normal,normalize(eye+lamp))));
        sheen*=sheen;sheen*=sheen;sheen*=sheen;sheen*=sheen;
        vec3 c=base*fill+emission;
        c+=spec*(moon*(sky*sheen.x+.31*rim*rim)+glow*light*sheen.y);
        c*=.58+.42*smoothstep(0.,.68,p.y);
        gl_FragColor=vec4(c,1.);
        ${finish}
      }
    `,
  });
  material.addEventListener('dispose',()=>{
    roofs.dispose();
    field.map.dispose();
  });
  const mesh=new THREE.Mesh(geometry,material);
  mesh.frustumCulled=false;
  add('Festival bridge garden',mesh,true);
  return {
    uniforms:{lights:lamps.lights,glow:lamps.glow,court:uniforms.court},
    vertex:`
      ${lamplight}
      ${courtLight}
      uniform vec3 glow;
      vec3 streetLight(vec3 p,vec3 n){
        vec4 point=street(p);
        vec4 beam=lamplight(point.xyz/point.w);
        float angle=max(0.,dot(n,normalize(beam.xyz+vec3(.001,.01,0.))));
        float lantern=(.19+.72*angle)*beam.w/(1.+.52*beam.w);
        float shop=textureLod(court,courtUV(p.xz),0.).a;
        return vec3(.63+.37*courtSky(p,1.))+glow*(lantern+.68*shop);
      }
    `,
  };
}
