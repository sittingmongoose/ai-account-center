import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { reflections } from './mirror.js';
import { artwork } from './artwork.js';

const turn = Math.PI * 2;
const { lerp, euclideanModulo } = THREE.MathUtils;

function alignment(dial) {
  if (!dial) return {
    length:68, depth:1.27, hour:i=>34+(i-11.5)*2.78,
    place:(s,y,d)=>[s-34,y,15.6+d],
  };
  const arc = [0], steps = 768;
  for (let k=1;k<=steps;k++) {
    const angle = turn*(k-.5)/steps;
    arc.push(arc[k-1]+turn/steps*Math.hypot(26*Math.cos(angle),10.4*Math.sin(angle)));
  }
  const length = arc[steps];
  function place(s,y,d) {
    const distance = euclideanModulo(s,length);
    let lo=0, hi=steps;
    while (hi-lo>1) {
      const mid=(hi+lo)>>1;
      if (arc[mid]<distance) lo=mid;
      else hi=mid;
    }
    const angle = turn*(lo+(distance-arc[lo])/(arc[hi]-arc[lo]))/steps;
    const x=Math.sin(angle), z=-Math.cos(angle);
    const scale=d/Math.hypot(10.4*x,26*z);
    return [26*x+10.4*x*scale,y,Math.max(2.4,12.8+10.4*z+26*z*scale)];
  }
  return {length,depth:1.35,hour:i=>arc[i*steps/24],place};
}

function batch() {
  const points=[], finish=[], index=[];
  function vertex(p,a,b,c,d) {
    const i=points.length/3;
    points.push(...p);
    finish.push(a,b,c,d);
    return i;
  }
  function bridge(start,n,closed=true) {
    for (let i=0;i<(closed?n:n-1);i++) {
      const a=start+i, b=start+(i+1)%n;
      index.push(a,b,a+n,b,b+n,a+n);
    }
  }
  function cap(center,n) {
    for (let j=0;j<n;j++) index.push(center-n+j,center-n+(j+1)%n,center);
  }
  function geometry() {
    const g=new THREE.BufferGeometry();
    g.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
    g.setAttribute('finish',new THREE.Float32BufferAttribute(finish,4));
    g.setIndex(index);
    g.computeVertexNormals();
    return g;
  }
  return {vertex,bridge,cap,geometry};
}

function courses(path,dial,random) {
  const {place,depth,length}=path;
  const stone=batch();
  const count=dial?58:34, pitch=length/count;
  const joints=Array.from({length:count},(_,i)=>{
    const s=pitch*(i+.33+(random()-.5)*.2);
    for (let j=0;j<24;j++) {
      const hour=path.hour(j);
      if (Math.abs(s-hour)<.27) return hour+(s>=hour ? .27 : -.27);
    }
    return s;
  });
  const lower=joints.map((s,i)=>lerp(s,joints[i+1]??joints[0]+length,.4+random()*.2));
  for (const [top,seams] of [[false,lower],[true,joints]]) {
    const ends=dial?[...seams,seams[0]+length]:[0,...seams.filter(x=>x<length-.7 && x>.7),length];
    for (let i=1;i<ends.length;i++) {
      const start=ends[i-1], end=ends[i], middle=(start+end)*.5;
      const tint=random(), base=top ? .567 : -.78, height=top?1.32:.585;
      const lip=depth-(top?0:.025)+(random()-.5)*.047;
      const bevel=.052+random()*.045;
      const chips=Array.from({length:10},()=>random()*.049);
      const rings=[[base,bevel,.22],[base+bevel,0,.78],[height-bevel,0,.9],[height,bevel,top?1:.28]];
      for (let k=0;k<rings.length;k++) {
        const [y,r,shade]=rings[k], w=(end-start)*.5-r-.009, d=lip-r;
        const corners=[[-w+bevel,d],[0,d],[w-bevel,d],[w,d-bevel],[w,-d+bevel],
          [w-bevel,-d],[0,-d],[-w+bevel,-d],[-w,-d+bevel],[-w,d-bevel]];
        let first;
        corners.forEach(([u,v],j)=>{
          const corner=u!==0;
          const dent=chips[j]*(corner?1:.32);
          const h=k===3?y:y+(random()-.5)*.037;
          const p=place(middle+u-Math.sign(u)*dent*.39,h,v-Math.sign(v)*dent);
          const id=stone.vertex(p,0,shade*(corner ? (k===3 ? .79 : .48) : 1),tint,top?1:0);
          if (!j) first=id;
        });
        if (k) stone.bridge(first-10,10);
      }
      stone.cap(stone.vertex(place(middle,height,0),0,top?1:.24,tint,top?1:0),10);
    }
  }
  return stone.geometry();
}

function vents(path,dial) {
  const slots=batch();
  for (let i=0;i<24;i++) {
    const side=dial && (i<6 || i>18)?-1:1;
    const d=side*(path.depth-.153);
    const s=path.hour(i);
    for (const [k,w,h,y] of [[0,.64,.16,1.303],[1,.59,.135,1.365],[2,.515,.088,1.368],[3,.49,.071,1.347]]) {
      let first;
      for (const [u,v] of [[-1,1],[1,1],[1,-1],[-1,-1]]) {
        const id=slots.vertex(path.place(s+u*w,y,d+h*v),2,k,u,i);
        if (u===-1 && v===1) first=id;
      }
      if (k) slots.bridge(first-4,4);
    }
    slots.cap(slots.vertex(path.place(s,1.347,d),2,3,0,i),4);
  }
  return slots.geometry();
}

function outcrops(dial,random) {
  const peaks=dial?[
    [-8.8,11.85,1.84,1.38,1.22],[-7.12,11.4,2.51,1.71,2.43],[-5.79,11.9,1.59,1.09,2.04],
    [-6.4,13.04,1.82,1.11,1.37],[-4.43,13.76,1.63,1.28,1.56],[-3,12.53,1.87,1.3,.92],
    [-1.03,11.79,2.25,1.43,1.72],[.88,11.08,2.34,1.71,2.49],[1.48,12.52,2.23,1.26,1.96],
    [3.55,12.36,2.11,1.33,1.36],[4.93,11.55,1.33,.86,1.12],[6.78,12.87,1.78,1.22,.84],
    [2.9,14.19,1.24,.81,.82],
  ]:[
    [-34.93,15.32,1.64,1.94,2.29],[-36.27,14.91,1.48,1.7,1.68],[-37.2,16.14,1.41,1.18,1.12],
    [-34.9,16.96,1.41,1.14,1.3],[-33.96,17.64,.85,1.01,.89],
    [34.95,15.81,1.83,1.83,1.79],[35.75,14.39,1.72,1.47,1.58],[37.2,15.36,1.64,1.45,1.32],
    [34.16,17.05,1.08,1.16,1.21],[36.68,17.11,1.53,1.11,1.12],
  ];
  const large=peaks.length;
  for (let j=0;j<26;j++) {
    const [x,z,w,d,h]=peaks[j%large];
    const a=turn*random(), r=.36+.64*random();
    let px=x+w*Math.cos(a);
    if (!dial) px=Math.sign(x)*Math.min(38.4,Math.max(34.2,Math.abs(px)));
    peaks.push([px,z+d*Math.sin(a),r,r*(.51+.54*random()),Math.min(.97,h*.47)*(.48+.67*random())]);
  }
  const rock=batch();
  const cut=n=>Math.sign(n)*Math.abs(n)**.74;
  peaks.forEach(([x,z,w,d,h],i)=>{
    const major=i<large;
    const angle=-.46+random()*.81, c=Math.cos(angle), s=Math.sin(angle);
    const tint=random(), rake=major ? .32+random()*.18 : .19;
    const n=major?16:9;
    const facets=Array.from({length:n},(_,j)=>[turn*(j+random()*.36)/n,.76+random()*.34,random()-.5]);
    const rings=major?[[-.68,1.16],[.04,1],[.29,.85],[.57,.72],[.76,.64],[.91,.47],[.975,.29]]:
      [[-.68,1.14],[.13,1],[.64,.8],[.93,.46]];
    function vertex(u,y,v,shade) {
      const px=x+w*(u*c-v*s), pz=z+d*(v*c+u*s);
      let occlusion=0;
      for (const [bx,bz,rx,rz,by] of peaks) {
        if (by<=y || bx===x && bz===z) continue;
        const distance=((px-bx)/rx)**2+((pz-bz)/rz)**2;
        occlusion+=Math.max(0,1-distance*.52)*Math.min(1,(by-y)/by);
      }
      return rock.vertex([px,y,pz],1,shade/(1+1.79*occlusion),tint,0);
    }
    rings.forEach(([t,r],k)=>{
      let first;
      facets.forEach(([a,scale,fault],j)=>{
        const width=r*scale*(.92+.16*random());
        const u=cut(Math.cos(a))*width+rake*t;
        const v=cut(Math.sin(a))*width-.14*t;
        const y=t<0?t:h*(t+(fault*.22+.084*(random()-.5))*Math.sin(Math.PI*t)+.084*v*t);
        const id=vertex(u,y,v,.66+.34*scale);
        if (!j) first=id;
      });
      if (k) rock.bridge(first-n,n);
    });
    rock.cap(vertex(rake,h,-.14,1),n);
  });
  return rock.geometry();
}

function saltwater(path,dial,random) {
  const {length,depth,place}=path;
  const water=batch(), jets=[];
  function rows(count,profile,sample) {
    profile.forEach((row,k)=>{
      let first;
      for (let j=0;j<=count;j++) {
        const id=sample(j/count,row,k);
        if (!j) first=id;
      }
      if (k) water.bridge(first-count-1,count+1,false);
    });
  }
  const apron=[[0,.38],[.24,.31],[.69,.22],[1.33,.13],[2.47,-.12]];
  for (const side of [-1,1]) {
    const start=dial && side>0 ? 18 : 0;
    const run=length-2*start;
    rows(Math.ceil(run*1.78),apron,(t,[offset,y])=>{
      const s=start+run*t;
      const lobe=.87+.28*Math.sin(1.35*s)+.14*Math.cos(3.61*s);
      const d=depth-.11+offset*lobe;
      return water.vertex(place(s,y*lobe,side*d),0,s,offset,side);
    });
  }
  const lip=[[-.54,1.333],[-.13,1.363],[.034,1.317],[.104,1.17],[.161,.88],[.21,.53],[.32,.17],[.52,-.24]];
  const streams=dial?26:20;
  for (let i=0;i<streams;i++) {
    const side=i<streams*.72?1:-1;
    const margin=dial && side>0?17:1.4;
    const offset=side>0?0:Math.ceil(streams*.72);
    const total=side>0?Math.ceil(streams*.72):streams-offset;
    const s=margin+(length-2*margin)*(i-offset+.28+random()*.49)/total;
    const width=.42+random()**1.6*1.14, phase=turn*random();
    const reach=.68+.63*random();
    rows(6,lip,(t,[d,y],row)=>{
      const u=2*t-1, drop=row/(lip.length-1);
      const spread=width*(1+drop*.23)*u;
      const fall=d>0?d*reach+.034*Math.cos(11*u+phase)*drop:d;
      const p=place(s+spread,y+drop*.078*Math.sin(6*u+phase),side*(depth+fall));
      return water.vertex(p,1,u,drop,phase);
    });
    const origin=place(s,.18,side*(depth+.39));
    jets.push({origin,power:1.94,width,phase});
  }
  const pools=dial?[[-6.65,12.02,4.05,2.23],[-3.43,13.35,2.79,1.35],[1.06,11.81,4.19,2.53],[5.21,12.91,2.93,1.62]]:
    [[-35.52,15.69,2.55,2.22],[35.61,15.62,2.73,2.25]];
  for (const [x,z,w,d] of pools) {
    rows(49,[[.55,.34],[.82,.46],[1,.37],[1.24,.22],[1.5,.13],[1.89,-.18]],(t,[r,y])=>{
      const a=turn*t;
      const scale=r*(1+.137*Math.cos(3*a+x)+.069*Math.sin(7*a+z));
      const p=[x+w*scale*Math.cos(a),y*(1+.34*Math.sin(6*a+x)),z+d*scale*Math.sin(a)];
      return water.vertex(p,0,t*17,(r-.62)*1.88,x);
    });
  }
  const collisions=dial?[[2.68,14.55,5.74,2.65],[-5.95,13.98,3.42,1.65],[7.1,13.53,2.89,1.36]]:
    [[-35.14,17.46,4.28,2.1],[36,17.33,3.78,1.9]];
  for (const [x,z,power,width] of collisions) {
    const phase=x===2.68?0:turn*random();
    jets.push({origin:[x,.29,z],power,width,phase});
    for (let i=0;i<6;i++) {
      const dx=width*(i-2.5)/4;
      const h=power**2/19.62*(.73+random()*.41)*(1-.59*Math.abs(dx)/width);
      const drift=(random()-.28)*.82;
      rows(4,[0,.17,.32,.5,.67,.78,.89,1],(t,f)=>{
        const u=t*2-1;
        const fan=dx+u*width*(.16+.12*f);
        const y=.12+h*(1-(1-f)**2)*(.84+.22*random());
        const p=[x+fan*(1-.29*f)+drift*f,y,z+.21*Math.sin(4*fan)+1.07*f-.26*f*f];
        return water.vertex(p,2,u,f,phase);
      });
    }
  }
  const drops=[], launch=[], velocity=[];
  for (const {origin,power,width,phase} of jets) {
    const count=power>2?Math.round(power*133):31;
    for (let j=0;j<count;j++) {
      const dx=random()-.5;
      drops.push(origin[0]+dx*width*1.36,origin[1]+random()*.13,origin[2]+random()*.46-.23);
      velocity.push((random()-.43)*power*.72-dx*.52,power*(.48+.74*random())*(1-.43*dx*dx),
        (random()-.29)*power*.52);
      launch.push(phase,random(),.018+.081*random()**3,power);
    }
  }
  const g=new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(drops,3));
  g.setAttribute('launch',new THREE.Float32BufferAttribute(launch,4));
  g.setAttribute('velocity',new THREE.Float32BufferAttribute(velocity,3));
  return {sheets:water.geometry(),drops:g};
}

function masonry(dial) {
  const path=alignment(dial);
  let seed=944628;
  const random=()=>(seed=(Math.imul(seed,1664525)+1013904223)>>>0)/4294967296;
  const data=new Uint8Array(32**3*4);
  for (let i=0;i<data.length;i++) data[i]=random()*256;
  return {
    data, wall:courses(path,dial,random), grates:vents(path,dial), islands:outcrops(dial,random),
    ...saltwater(path,dial,random),
  };
}

export function seawall(kit,light,mode) {
  const { stoneVertex, stoneFragment, surfVertex, surfFragment, sprayVertex, sprayFragment } = artwork.seawall;
  if (mode!=='day' && mode!=='dial') return;
  const dial=mode==='dial';
  const part=scenerySet('seawall-'+mode,()=>masonry(dial));
  const relief=new THREE.Data3DTexture(part('data'),32,32,32);
  relief.wrapS=relief.wrapT=relief.wrapR=THREE.RepeatWrapping;
  relief.magFilter=THREE.LinearFilter;
  relief.minFilter=THREE.LinearMipmapLinearFilter;
  relief.generateMipmaps=relief.needsUpdate=true;
  kit.release(()=>relief.dispose());
  const uniforms={
    ...light, litStone:light.litStone??{value:new THREE.Vector2(999,999)},
    relief:{value:relief}, rise:{value:1}, pulse:{value:new THREE.Vector2(1,0)}, pixels:{value:1200},
  };
  const surfaces=[];
  function add(name,geometry,vertexShader,fragmentShader,order=0,Type=THREE.Mesh) {
    const material=new THREE.ShaderMaterial({
      uniforms, vertexShader, fragmentShader, defines:{DIAL:Number(dial)},
      side:THREE.DoubleSide, transparent:order>0, depthWrite:order===0, forceSinglePass:true,
    });
    const mesh=new Type(geometry,material);
    mesh.name=name;
    mesh.raycast=()=>{};
    mesh.userData.light=mesh.userData.unlit=true;
    if (!order) mesh.layers.enable(reflections);
    mesh.renderOrder=order;
    kit.root.add(mesh);
    surfaces.push(mesh);
    return mesh;
  }
  add('Basalt seawall',part('wall'),stoneVertex,stoneFragment);
  add('Hour vents',part('grates'),stoneVertex,stoneFragment);
  add(dial?'Reef':'Breakwater boulders',part('islands'),stoneVertex,stoneFragment);
  add('Overwash',part('sheets'),surfVertex,surfFragment,5);
  const spray=add('Reef spray',part('drops'),sprayVertex,sprayFragment,6,THREE.Points);
  const viewport=new THREE.Vector4();
  spray.frustumCulled=false;
  spray.onBeforeRender=renderer=>{ uniforms.pixels.value=renderer.getCurrentViewport(viewport).w; };
  kit.animate(t=>{
    uniforms.rise.value=THREE.MathUtils.smootherstep(t,0,.41);
    for (const mesh of surfaces) mesh.visible=uniforms.rise.value>0;
  });
  kit.tick(s=>{ uniforms.pulse.value.set(Math.cos(1.87*s),Math.sin(1.87*s)); });
}
