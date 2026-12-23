import * as THREE from 'three';

const { sin,cos,PI } = Math;

function scree(draw,sides) {
  const vertices = [], indices = [], shades = [];
  const skew = draw()-.5;
  for (const [i,[y,r,shade]] of [[-.77,1,.31],[.21,1,.68],[.69,.68,1]].entries()) {
    for (let j=0;j<sides;j++) {
      const a = 2*PI*j/sides;
      const reach = r*(.81+.32*draw());
      vertices.push(reach*cos(a)+skew*y,y+.25*draw()-.13*cos(a),reach*sin(a)+y*.17);
      const b = shades.push(shade*(.79+.31*draw()))-1;
      const c = j===0 ? b+sides-1 : b-1;
      if (i) indices.push(c-sides,c,b-sides,b-sides,c,b);
    }
  }
  if (sides===5) {
    vertices.splice(0,3*sides,-skew,-2.3,-.17);
    shades.splice(0,sides,.18);
    indices.length=0;
    for (let i=1;i<=sides;i++) {
      const j=i%sides+1;
      indices.push(0,i,j,i,i+sides,j,j,i+sides,j+sides);
    }
    indices.push(6,10,9,6,9,7,7,9,8);
  } else {
    const center = shades.push(.97)-1;
    vertices.push(skew*.72,.88,.21);
    for (let j=0;j<sides;j++) indices.push(center,2*sides+(j+1)%sides,2*sides+j);
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('shade',new THREE.Float32BufferAttribute(shades,1));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

export function runnel(x) {
  return 8.17+.55*sin(.23*x);
}

export function arroyo(x) {
  return 21.7+2.7*sin(.139*x)+1.27*sin(.32*x+.56)+.077*x;
}

export function thicket(draw,ground) {
  const positions = [], indices = [], traits = [];
  const stone = [[],[]];
  function point(x,y,z,u,v,tone) {
    traits.push(u,v,tone);
    return positions.push(x,y,z)/3-1;
  }
  function footing(x,z,accept) {
    for(let ring=0;ring<=56;ring++) {
      const count=Math.max(1,6*ring);
      for(let step=0;step<count;step++) {
        const a=2*PI*step/count,dx=ring*.25*cos(a),dz=ring*.25*sin(a);
        if(accept(x+dx,z+dz,ground(x+dx,z+dz))) return;
      }
    }
    throw new Error('No exposed footing below the canyon sightline');
  }
  function visible(x,y,z) {
    return y+.002<.31*Math.hypot(Math.max(0,Math.abs(x)-36),Math.max(0,Math.abs(z)-14));
  }
  function placePlant(first,x,z,y) {
    footing(x,z,(a,b,h)=>{
      const dx=a-x,dy=h-y,dz=b-z;
      for(let i=first;i<positions.length;i+=3) {
        if(!visible(positions[i]+dx,positions[i+1]+dy,positions[i+2]+dz)) return false;
      }
      for(let i=first;i<positions.length;i+=3) {
        positions[i]+=dx;
        positions[i+1]+=dy;
        positions[i+2]+=dz;
      }
      return true;
    });
  }
  function stoneAt(x,z,size,large) {
    const height = size*(.36+.76*draw());
    const depth = size*(.56+.53*draw());
    const matrix = new THREE.Matrix4().makeRotationY(draw()*2*PI);
    matrix.scale(new THREE.Vector3(size,height,depth));
    matrix.setPosition(x,ground(x,z)-.073*height,z);
    stone[+large].push(matrix);
  }
  function saguaro(x,z,h,angle,arms) {
    const first=positions.length,base=ground(x,z),y=base-.077;
    function branch(turn,path) {
      const c = cos(turn), s = sin(turn);
      const sides = 10;
      for (let j=0;j<path.length;j++) {
        const [u,v,r] = path[j];
        const [u0,v0] = path[Math.max(0,j-1)];
        const [u1,v1] = path[Math.min(j+1,path.length-1)];
        const bend = Math.atan2(u1-u0,v1-v0);
        for (let i=0;i<=sides;i++) {
          const a = i*2*PI/sides;
          const radial = u+r*cos(a)*cos(bend), depth = r*sin(a);
          const k = point(x+h*(c*radial-s*depth),y+h*(v-r*cos(a)*sin(bend)),z+h*(s*radial+c*depth),i/sides,v,0);
          if (!i || !j) continue;
          const below = k-1-sides;
          indices.push(below-1,k-1,below);
          if (r>0) indices.push(below,k-1,k);
        }
      }
    }
    branch(angle,[[0,0,.043],[-.009,.21,.055],[.003,.54,.059],[0,.87,.052],
      [.004,.955,.046],[.004,.986,.032],[.004,1,0]]);
    for (let i=0;i<arms;i++) {
      const v = .25+.25*draw()+.073*i;
      const top = Math.min(.926,v+.17+.27*draw());
      const u = .122+.112*draw();
      branch(angle+i*2.68+.72*draw(),[[.009,v,.031],[u*.52,v+.016,.041],
        [u*.81,v+.048,.04],[u*.97,v+.091,.039],[u,top-.064,.041],
        [u+.007,top-.029,.034],[u+.009,top-.008,.022],[u+.009,top,0]]);
    }
    placePlant(first,x,z,base);
  }
  function yucca(x,z,h,spike) {
    const first=positions.length,base=ground(x,z),y=base-.063*h;
    const root = point(x,y,z,0,0,1);
    if (spike) {
      const stem = [], turn = x+z;
      const foot=point(x,y,z,0,0,4);
      for (let j=0;j<3;j++) {
        const a=turn+2*PI*j/3;
        stem.push(point(x+h*(.084+.042*cos(a)),y+1.26*h,z+.042*h*sin(a),0,.63,4));
      }
      const tip = point(x+.23*h,y+2.05*h,z-.08*h,0,1,4);
      for (let j=0;j<3;j++) {
        const a=stem[j],b=stem[(j+1)%3];
        indices.push(foot,a,b,b,a,tip);
      }
      for (let j=0;j<5;j++) {
        const a=turn+2*PI*j/5, s=.28-.027*j;
        const bud=point(x+h*(.15+s*cos(a)),y+h*(1.45+.12*j),z+h*(s*sin(a)-.05),1,1,4);
        const lip=point(x+h*(.15+s*cos(a+.54)),y+h*(1.35+.12*j),z+h*(s*sin(a+.54)-.05),1,.77,4);
        indices.push(stem[j%3],bud,lip,lip,bud,tip);
      }
    }
    for (let j=0;j<17;j++) {
      const a = 2.39996*j+.4*draw(), c = cos(a), s = sin(a);
      const rank = (j+.31*draw())/17;
      const r = h*(1.11-.92*rank)*(.68+.42*draw());
      const rise = (.53+.71*rank)*(.72+.37*draw())*h;
      const tip = .42*(1-rank)*h;
      function blade(t,side,width) {
        const w = h*(side*width+.1*t*t);
        return point(x+r*c*t-w*s,y+rise*t-tip*t*t*t,z+r*s*t+w*c,side,t,1+rank);
      }
      if (rank>.555) {
        const l=blade(.489,-1,.08), right=blade(.489,1,.08);
        indices.push(root,l,right,l,blade(1,0,0),right);
        continue;
      }
      const a0 = blade(.35,-1,.067), a1 = blade(.35,1,.067);
      const b0 = blade(.71,-1,.043), b1 = blade(.71,1,.043);
      indices.push(root,a0,a1,a0,b0,b1,a0,b1,a1,b0,blade(1,0,0),b1);
    }
    placePlant(first,x,z,base);
  }
  function tumbleweed(x,z,r) {
    const y = ground(x,z);
    for (let j=0;j<21;j++) {
      const a = j*2.4+.71*draw(), c = cos(a), s = sin(a);
      const reach = .49+.55*draw();
      const rise = .81+.95*draw();
      function twig(t,u,w) {
        const d = reach*(t+.27*sin(t*PI*1.49));
        const px=x+r*(d*c-u*s),pz=z+r*(d*s+u*c);
        const base=t<=0 ? Math.min(y,ground(px,pz)) : y;
        return point(px,base+r*(t*rise+w),pz,u,t,3);
      }
      let left = twig(-.041,-.027,0), right = twig(-.041,.027,0);
      for (let i=1;i<=4;i++) {
        const t = i/4, u = .18*sin(3*t+j);
        const l = twig(t,u-.024,.013), b = twig(t,u+.024,-.013);
        indices.push(left,right,l,right,b,l);
        for (const side of [-1,1]) indices.push(l,b,twig(t+.11,u+side*.32,.11*draw()));
        left=l;
        right=b;
      }
    }
  }
  for (const [x,z,height,arms] of [
    [-21,29,3.4,3],[25,32,3.9,2],[28,33,2.3,1],[-46,-12,2.6,2],
    [-34,-33,4.7,2],[-10,-28,3.2,1],[18,-30,3.8,3],[42,-25,2.8,2],
  ]) {
    saguaro(x,z,height,draw()-.72,arms);
    yucca(x+1.1,z+.41,.88);
    stoneAt(x-.61,z+.1,.67,true);
  }
  for (const [x,z,r] of [[-12,22.3,.66],[10,23.5,.5],[18,23.6,.77],[-25,-22,.78],[29,-27,.91]]) {
    tumbleweed(x,z,r);
  }
  for (let i=0;i<42;i++) {
    const x = (draw()-.5)*89;
    const z = i%3===0 ? -21-16*draw() : i%3===1 ? 23+13*draw() : arroyo(x)+(draw()-.5)*4;
    const size = .37+1.09*draw()**2;
    stoneAt(x,z,size,true);
    if (i%3!==1) yucca(x+size,z+.44,.52+.64*draw());
    for (let j=0;j<5;j++) {
      const sx=x+(draw()-.5)*7, sz=z+(draw()-.5)*2.7;
      stoneAt(sx,sz,size*(.082+.37*draw()**2),false);
    }
  }
  for (let i=0;i<76;i++) {
    const x = draw()*71-35.5;
    const z = runnel(x)+.72*(draw()-.5);
    const chip = draw();
    const scour = THREE.MathUtils.smoothstep(-ground(x,z),.55,1.24);
    stoneAt(x,z,.052+.108*chip**2+.37*scour*chip**5,false);
  }
  const rocks = stone.map((sites,i)=>({sites,shape:scree(draw,5+3*i)}));
  for (const [x,z,h,bloom] of [
    [-15,35,1.23,true],[-13.8,34.6,.68],[11,32.5,.87,true],[34.5,36,1.12],
    [-8.6,47.2,1.46,true],[-7.2,47.5,.82],[-6.4,47.1,.42],
    [31,54,1.16,true],[32.4,53.6,.71],[34.6,55,.46],
  ]) {
    yucca(x,z,h,bloom);
    if (z<37) {
      stoneAt(x+.66*h,z-.23,.47*h,false);
      stoneAt(x+1.63*h,z+.36,.26*h,false);
      stoneAt(x-1.32*h,z-.39,.19*h,false);
    }
  }
  const pointOnStone=new THREE.Vector3();
  for(const {sites,shape} of rocks) {
    const {position}=shape.attributes;
    for(const site of sites) {
      const m=site.elements;
      footing(m[12],m[14],(a,b,h)=>{
        site.setPosition(a,h-.073*m[5],b);
        for(let i=0;i<position.count;i++) {
          const {x,y,z}=pointOnStone.fromBufferAttribute(position,i).applyMatrix4(site);
          if(!visible(x,y,z) || Math.abs(x+y*.86/.46)>52 || Math.abs(z+y*.55/.46)>40) return false;
        }
        return true;
      });
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('trait',new THREE.Float32BufferAttribute(traits,3));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return {geometry,rocks};
}

export const brushVertex = `
  attribute vec3 trait;
  varying vec3 p,n,leaf;
  void main() {
    p = position;
    n = normal;
    leaf = trait;
    gl_Position = projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

export const brushFragment = `
  varying vec3 p,n,leaf;
  uniform sampler2D grain;
  void main() {
    vec3 N = normalize(n);
    float speck = texture2D(grain,(p.xz+p.y)*.12).r;
    float nds = dot(N,sun);
    float light = max(0.,nds);
    float bloom = 0.;
    vec3 color;
    if (leaf.z<.5) {
      float rib = 69.115*leaf.x;
      float relief = 1.-smoothstep(1.,4.,fwidth(rib));
      float ridge = .5+.5*cos(rib);
      float spine = pow(ridge,8.)*smoothstep(.42,.74,speck);
      color = mix(vec3(.072,.105,.039),vec3(.195,.277,.074),leaf.y);
      color *= 1.+(ridge-.5)*relief*.74;
      bloom = .72*spine*relief;
    } else if (leaf.z>3.5) {
      light = abs(nds);
      color = mix(vec3(.18,.124,.035),vec3(.975,.453,.133),leaf.x);
      bloom = leaf.x*(.36+.46*speck);
    } else {
      light = abs(nds);
      float tip = smoothstep(.31,1.,leaf.y);
      float margin = smoothstep(.65,.98,abs(leaf.x));
      float dry = smoothstep(.21,.94,tip*(2.-leaf.z)+.16*speck);
      color = leaf.z>2.5 ? vec3(.44,.193,.052)
        : mix(vec3(.095,.193,.111),vec3(.69,.389,.101),dry);
      color *= .84+.37*speck+.22*margin;
      bloom = tip*(.14+.23*speck+.27*margin);
    }
    float shade = mesaShade(p,.5);
    if (shade<1.) shade = max(shade,sceneShade(p+.14*sun,0.));
    if (shade<.8) shade = max(shade,hawkShade(p));
    if (shade<.72) shade = max(shade,passingShade(p));
    if (shade<1.) shade = max(shade,surveyShade(p).x);
    color *= (vec3(.38,.43,.59)+vec3(2.8,1.83,.85)*light*(1.-shade))*(.54+.46*smoothstep(0.,.39,leaf.y));
    color += vec3(1.,.56,.16)*bloom*(1.-shade);
    gl_FragColor = vec4(desertAir(color,p),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
