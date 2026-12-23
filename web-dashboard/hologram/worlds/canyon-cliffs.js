import * as THREE from 'three';
import { escarpments } from './canyon-shelves.js';
import { artwork } from './artwork.js';

const { sin, cos, abs, hypot, PI } = Math;

export function sandstone(sequence,ground) {
  const { arch, rim, foothills } = artwork;
  const cliffSamples = Float32Array.from({length:8600},sequence);
  const finSampleStart = 5872;
  let sample = 0;
  const draw = ()=>cliffSamples[sample++%cliffSamples.length];
  const vertices = [], shades = [], indices = [];
  function ceiling(x,z) {
    return .302*hypot(Math.max(0,abs(x)-36),Math.max(0,abs(z)-14))-.04;
  }
  function point(x,y,z,shade) {
    const height = y<0 ? y-Math.max(0,hypot(x,z)-120) : Math.min(y,ceiling(x,z));
    vertices.push(x,height,z);
    const light = ground && height<9 ? THREE.MathUtils.smoothstep(height-ground(x,z),-.41,2.8) : 1;
    return shades.push(shade*(.57+.43*light))-1;
  }
  function join(a,b,n,reverse=false) {
    for (let i=0;i<n;i++) {
      const j = (i+1)%n;
      if (reverse) indices.push(a+i,a+j,b+i,b+i,a+j,b+j);
      else indices.push(a+i,b+i,a+j,a+j,b+i,b+j);
    }
  }
  function fin(x,z,rx,rz,h,yaw,taper) {
    const seed = 2*PI*draw(), sides = rx>5 ? 11 : 8;
    const c = cos(yaw), s = sin(yaw);
    const bed = ground?.(x,z) ?? 0;
    const neck = .39+.17*draw();
    const edge = Array.from({length:sides},(_,i)=>{
      const a = 2*PI*(i+.27*draw())/sides;
      const cut = draw()**3;
      const flute = 1+.15*sin(a*3+seed)+.074*cos(5*a-seed)-.31*cut;
      const crest = 1-.18*cut+.06*sin(a*3)+.08*cos(a+seed);
      return {u:cos(a),v:sin(a),cut,flute,crest};
    });
    const layers = [
      [0,2.17,.42],[.275,1.31,.71],[neck,.94,.99],[neck+.054,.64,.45],
      [.822,.55,.74],[.88,.66,.97],[1,.49,1],
    ];
    let last;
    for (const [t,w,ao] of layers) {
      const start = shades.length;
      for (const {u,v,cut,flute,crest} of edge) {
        const r = w*flute*(1+.14*(draw()-.5))*(1-t*t*taper);
        const dx = rx*(u*r+.24*t*sin(seed));
        const dz = rz*(v*r+.28*u*u*r+.17*t*cos(seed));
        point(x+c*dx-s*dz,t ? bed+(h*crest-bed)*t : -3,z+s*dx+c*dz,ao*(1-.52*cut));
      }
      if (last!==undefined) join(last,start,sides);
      last = start;
    }
    const top = point(x+c*rx*.24*sin(seed)-s*rz*.17*cos(seed),h*1.03,
      z+s*rx*.24*sin(seed)+c*rz*.17*cos(seed),1);
    for (let i=0;i<sides;i++) indices.push(top,last+(i+1)%sides,last+i);
  }
  arch(point,join,draw);
  arch(point,join,draw,true);
  rim(point,indices,draw);
  sample = finSampleStart;
  for (const outcrop of [
    [-80,-54,6,4,12,-.41,.24],[-75,-55,2,2.9,14,-.49,.4],
    [-44,-74,4.1,5,7,.45,.32],[-42,-70,2.3,2.8,9,.35,.54],
    [-59,-114,5.1,7.9,16.8,-.84,.17],[-53,-113,2.8,3.1,19,-.79,.39],
    [-49,-111,1.5,2.7,12.4,-.72,.46],[-42,-109,6,4,8,-.7,.32],
    [-21,-64,6,4,6.5,.23,.24],[-16,-63,1.9,3.4,8.9,.16,.39],
    [9,-77,7,4.8,11,.83,.31],[14,-70,2.6,4.3,13,.7,.47],
    [19,-71,2,3.4,9.6,.54,.18],[29,-66,6.3,4.2,8.4,.74,.38],
    [43,-48,8.2,5.8,9.6,.61,.23],[52,-43,3,6,7.7,-.35,.37],
    [87,8,8,13,9,.44,.2],[-83,-23,7.4,6,8,-.49,.45],[-76,30,6.4,11,10,.28,.28],
    [-44,60,5,6,11,.37,.23],[-37,60,2,4,12.4,.43,.57],
    [2,72,12.7,9,14,.47,.24],[16,68,6.6,4.9,9,.47,.11],
    [62,52,5.5,6,10.6,-.36,.44],[67,48,3,4,7.8,-.4,.28],
    [-65,-112,1.9,3.2,12.3,-.68,.43],[19,-88,4.7,5.6,19,.36,.16],
  ]) fin(...outcrop);
  foothills(point,indices);
  escarpments(point,indices,ceiling);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('shade',new THREE.Float32BufferAttribute(shades,1));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  compressStone(geometry,indices,8748);
  return geometry;
}
function compressStone(geometry,indices,limit) {
  const {position:{array:p,count:size},normal:{array:n},shade:{array:s}}=geometry.attributes;
  if(indices.length<=3*limit) return;
  const rim=Array.from({length:size},()=>[]);
  for(let t=0;t<indices.length;t+=3) {
    const a=indices[t],b=indices[t+1],c=indices[t+2];
    rim[a].push(b,c);
    rim[b].push(c,a);
    rim[c].push(a,b);
  }
  const ranked=[];
  for(let v=0;v<size;v++) {
    const ring=rim[v],i=3*v;
    const x=p[i],y=p[i+1],z=p[i+2];
    const radial=Math.hypot(x,z);
    const sky=(n[i]*x+n[i+2]*z)/radial;
    const front=Math.max(0,.33+.73*n[i+1]-sky);
    for(let dir=0;dir<ring.length;dir+=2) {
      const dest=ring[dir],j=3*dest;
      if((y<0)!==(p[j+1]<0)) continue;
      const dx=p[j]-x,dy=p[j+1]-y,dz=p[j+2]-z;
      const width=dx*dx+dy*dy+dz*dz;
      let shared=0,common=0,cost=0,area=0;
      for(let k=0;k<ring.length;k+=2) {
        const a=ring[k],b=ring[k+1];
        if(rim[dest].includes(a)) common++;
        const u=3*a,w=3*b;
        const ax=p[u]-x,ay=p[u+1]-y,az=p[u+2]-z;
        const bx=p[w]-x,by=p[w+1]-y,bz=p[w+2]-z;
        const nx=ay*bz-az*by,ny=az*bx-ax*bz,nz=ax*by-ay*bx;
        const norm=nx*nx+ny*ny+nz*nz;
        area+=Math.sqrt(norm);
        if(a===dest || b===dest) { shared++;continue; }
        const fx=nx+(by-ay)*dz-(bz-az)*dy;
        const fy=ny+(bz-az)*dx-(bx-ax)*dz;
        const fz=nz+(bx-ax)*dy-(by-ay)*dx;
        const projected=nx*fx+ny*fy+nz*fz;
        const size2=fx*fx+fy*fy+fz*fz;
        if(size2<=.000004 || projected<=0 || projected*projected<norm*size2*.35) {cost=Infinity;break;}
        const height=dx*nx+dy*ny+dz*nz;
        const turn=1.-projected/Math.sqrt(norm*size2);
        cost+=(height*height/norm+.18*width*turn)*Math.sqrt(norm);
      }
      if(!Number.isFinite(cost) || !shared || (y>=0 && (shared!==2 || common!==2))) continue;
      const light=(s[v]-s[dest])**2;
      const normal=1.-Math.min(1,n[i]*n[j]+n[i+1]*n[j+1]+n[i+2]*n[j+2]);
      const grade=cost+area*(.035*width+.55*normal+2.2*light);
      const range=(85/Math.max(12,radial))**2;
      ranked.push({v,dest,shared,error:grade*range*(.08+front*front)/shared});
    }
  }
  ranked.sort((a,b)=>a.error-b.error);
  const reductions=[],fixed=new Uint8Array(size);
  let faces=indices.length/3;
  for(const {v,dest,shared} of ranked) {
    if(faces<=limit) break;
    if(fixed[v]) continue;
    reductions[v]=dest;
    faces-=shared;
    fixed[v]=1;
    for(const id of rim[v]) fixed[id]=1;
  }
  const remap=new Uint16Array(size);
  let count=0;
  for(let i=0;i<size;i++) if(reductions[i]===undefined) remap[i]=count++;
  reductions.forEach((to,from)=>{remap[from]=remap[to]});
  for(const [key,attribute] of Object.entries(geometry.attributes)) {
    const {array,itemSize}=attribute;
    for(let i=0;i<size;i++) if(reductions[i]===undefined) {
      array.copyWithin(remap[i]*itemSize,i*itemSize,(i+1)*itemSize);
    }
    geometry.setAttribute(key,new THREE.Float32BufferAttribute(array.slice(0,itemSize*count),itemSize));
  }
  let end=0;
  for(let i=0;i<indices.length;i+=3) {
    const a=remap[indices[i]], b=remap[indices[i+1]], c=remap[indices[i+2]];
    if(a===b || b===c || c===a) continue;
    indices[end++]=a;indices[end++]=b;indices[end++]=c;
  }
  indices.length=end;
  geometry.setIndex(indices);
}
export const cliffFragment = `
  uniform mat4 modelMatrix;

  vec3 faceMap(vec3 q,vec3 weights) {
    return texture2D(photo,q.zy,-.4).rgb*weights.x+texture2D(photo,q.xz,-.4).rgb*weights.y
      +texture2D(photo,q.xy,-.4).rgb*weights.z;
  }
  void main() {
    vec3 dx = dFdx(p), dy = dFdy(p);
    vec3 area = cross(dx,dy);
    vec3 facet = normalize(area);
    vec3 nUnit = normalize(n);
    vec3 N = nUnit;
    vec3 weights = N*N;
    weights *= weights;
    weights /= dot(weights,vec3(1.));
    float radial = length(p.xz);
    float far = smoothstep(52.,96.,radial);
    float wash = noiseAt(.27*p.xz+.058*p.y);
    float vein = noiseAt(1.27*p.xz+.071*p.y+.34*wash);
    float bed = p.y+.45*wash+.119*vein+.51*sin(.129*p.x+.082*p.z)+.038*p.x;
    vec3 q = vec3(p.x,bed,p.z)*vec3(.063,.094,.063);
    vec3 pigment = albedo(faceMap(q,weights));
    vec3 bump = relief(q.zy).zyx*weights.x+relief(q.xz).xzy*weights.y+relief(q.xy)*weights.z;
    N = normalize(N+.92*(bump-N*dot(bump,N)));

    float along = dot(p.xz,vec2(.8,-.6))+.52*wash;
    float strata = noiseAt(vec2(along*.126,bed*2.76));
    float varnish = smoothstep(.62,.84,vein+.23*(wash-.5))*smoothstep(.14,.78,strata+.23);
    float joint = noiseAt(vec2(along*1.11+.48*vein,bed*.29));
    float split = 1.-smoothstep(.018,.036+.45*fwidth(joint),abs(joint-.47));
    split *= smoothstep(.48,.73,wash+.18*vein)*(1.-smoothstep(.13,.38,fwidth(joint)));
    float sweep = bed+.77*sin(.28*along+.21*bed+wash);
    float lamina = noiseAt(vec2(.26*along,5.7*sweep));
    float seam = noiseAt(vec2(.051*along,.59*bed+.24*wash));
    float shelf = smoothstep(.42,.68,seam+.12*(strata-.5));
    float lip = smoothstep(.42,.56,seam)-smoothstep(.56,.69,seam);
    float groove = smoothstep(.39,.51,joint)-smoothstep(.51,.65,joint);
    float course = abs(fract(bed*.33+.22*seam+.11*wash)-.5)+.45*abs(fract(bed*.74+.17*strata)-.5)-.36;
    float steep = 1.-smoothstep(.36,.84,abs(N.y));
    float stepLip = smoothstep(.05,.24,course)*steep;
    float overhang = smoothstep(.06,.25,-course)*steep;
    float carve = .19*vein+.17*wash+.071*strata+.023*lamina-.118*groove+.33*shelf+.14*stepLip-.16*overhang;
    vec3 gradient = dFdx(carve)*cross(dy,facet)+dFdy(carve)*cross(facet,dx);
    N = normalize(N-gradient/max(.00001,length(area)+.82*length(gradient))+vec3(0.,(.15*stepLip-.20*overhang)*(.45+.55*far),0.));
    float tier = fract(bed*.135+.14*abs(fract(.013*along)-.5)+.05*wash);
    float ochre = smoothstep(.18,.40,tier)-smoothstep(.58,.78,tier);
    float cream = (smoothstep(.76,.85,tier)-smoothstep(.88,.95,tier))*smoothstep(.26,.72,strata+.2*vein);
    float chalk = smoothstep(.62,.88,lamina+.23*vein)*smoothstep(.36,.74,strata);
    vec3 rock = mix(vec3(.56,.132,.075),vec3(.86,.305,.122),ochre*.68+.32*wash)+vec3(.22,.137,.081)*chalk+vec3(.26,.132,.048)*shelf+vec3(.24,.152,.092)*cream*(.38+.62*far);
    float grainDepth = .96+.48*(wash-.5)+.39*(strata-.5)+.35*(lamina-.5)+.37*(vein-.5);
    rock *= pigment*max(.19,grainDepth-.39*varnish-.49*split-.14*groove-.24*lip-.19*overhang*(.35+.65*far));
    rock = mix(rock,vec3(.78,.36,.175)*pigment*(.72+.34*strata),.52*far*(1.-smoothstep(.8,4.6,p.y+1.4*wash))*smoothstep(.26,.74,N.y+.22*(1.-ao)));

    float offset = .115+.24*smoothstep(40.,98.,radial);
    float facing = smoothstep(.1,.4,dot(nUnit,sun));
    float shade = mesaShade(p,wash);
    if (shade<1.) shade = max(shade,sceneShade(p+offset*nUnit,1.2-1.2*facing));
    if (shade<.8) shade = max(shade,hawkShade(receiver));
    if (shade<.72) shade = max(shade,passingShade(receiver));
    if (shade<1.) shade = max(shade,surveyShade(p).x);
    float exposure = 1.-shade;
    float nds = dot(N,sun);
    float direct = max(0.,nds)*facing*exposure;
    float sky = max(0.,N.y);
    vec3 view = normalize((cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix));
    float grazing = 1.-clamp(dot(nUnit,view),0.,1.);
    float sunAlign = smoothstep(-.38,.37,nds);
    float edge = grazing*grazing*grazing*sunAlign*exposure;
    float backSun = smoothstep(-.12,.85,dot(p.xz/max(radial,1.),vec2(-.84,-.54)));
    float browRim = grazing*grazing*smoothstep(2.4,11.5,p.y)*smoothstep(.12,.74,N.y+.42*stepLip)*(.35+.65*sunAlign)*(.32+.68*exposure);
    float bounce = max(0.,-N.y);
    vec3 light = vec3(.199,.215,.39)+sky*vec3(.36,.34,.46)+direct*vec3(3.16,1.96,.89)+vec3(.38,.158,.071)*bounce+vec3(.31,.147,.069)*max(0.,-N.x)*(.25+.75*ao)+vec3(.25,.112,.078)*max(0.,dot(N,vec3(.62,.14,.52)))*(.35+.65*far);
    float cavity = (.65+.35*smoothstep(.17,3.9,p.y))*ao*(.77+.23*exposure);
    vec3 rgb = (rock*light+vec3(.029,.009,.024))*cavity+vec3(1.36,.597,.197)*edge*ao*(.41+.76*wash);
    rgb += mix(vec3(1.12,.52,.22),vec3(1.68,.78,.28),backSun)*browRim*ao*(.28+.72*far);
    if (ao<0.) {
      float glint=pow(max(0.,dot(nUnit,normalize(sun+view))),20.)*exposure;
      rgb=vec3(.11,.07,.06)*(.84+.28*wash)*light*(-ao)+vec3(1.4,.8,.35)*(glint*.6+edge*.5);
    }
    float veil = mix(1.-smoothstep(2.,9.,p.y)*(.76-.39*clamp(ao,0.,1.)),.84*(1.-.42*smoothstep(4.,16.,p.y)*(.42+.58*clamp(ao,0.,1.))),smoothstep(78.,152.,radial));
    gl_FragColor = vec4(mix(rgb,desertAir(rgb,p),veil),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
