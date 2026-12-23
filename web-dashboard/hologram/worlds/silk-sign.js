import * as THREE from 'three';
import { reflections } from './mirror.js';
import { readingText } from '../guides.js';

const finishes = {
  cinematic: [0xffbd68,0x5b130c,0xf2ae48,36],
  sculpted: [0xffe1af,0x17605c,0xac7648,14],
  mechanical: [0xff9a40,0x303945,0xf2c281,24],
  holographic: [0x89faff,0x162060,0x58ceff,48],
};

function shell(style) {
  const positions = [], parts = [], indices = [];
  function band(part, rings, segments=16) {
    const count = style === 'mechanical' ? 12 : segments;
    let last;
    for (const [y,w,d] of rings) {
      const start = parts.length;
      for (let i = 0; i < count; i++) {
        const a = 2*Math.PI*i/count;
        const x = Math.cos(a), z = Math.sin(a);
        positions.push(w*x,y,d*Math.sign(z)*Math.sqrt(Math.abs(z)));
        parts.push(part);
        if (last !== undefined) {
          const j = (i+1)%count;
          indices.push(last+i,start+i,last+j);
          if (w) indices.push(last+j,start+i,start+j);
        }
      }
      last = start;
    }
  }
  const skin = [];
  for (let i = -7; i <= 7; i++) {
    const y = 10*Math.sin(Math.PI*i/16);
    const t = y*.1;
    const f = Math.sqrt(1-.14*t*t-.52*t**6);
    skin.push([y,9.94*f,4.6*f]);
  }
  band(0,skin,32);
  for (const side of [-1,1]) {
    const rim = (part, ...rings) => band(part,rings.map(([h,r]) => [h*side,r,r*.52]),rings[0][1]<2 ? 10 : 20);
    rim(1,[9.56,5.9],[9.73,6.95],[10.02,6.95],[10.13,6.47],[10.64,6.24],[10.79,6.56],[10.93,6.51],[10.96,0]);
    rim(2,[10.15,6.49],[10.27,6.46],[10.33,6.41]);
    rim(2,[10.72,6.45],[10.79,6.64],[10.88,6.6]);
    if (side<0) rim(2,[10.94,1.56],[11.41,1.48],[11.58,.76],[12,.55],[12,0]);
  }
  const handle = parts.length;
  for (let i=0;i<=12;i++) {
    const a = i*Math.PI/12;
    const x = Math.cos(a), y = Math.sin(a);
    const gauge = i<2 || i>10 ? .32 : .15;
    for (let j=0;j<6;j++) {
      const b = j*Math.PI/3;
      const r = gauge*Math.cos(b)/Math.hypot(1.12*x,3.45*y);
      positions.push((3.45+1.12*r)*x,10.88+(1.12+3.45*r)*y,gauge*Math.sin(b));
      parts.push(2);
      if (!i) continue;
      const k = handle+6*i+j, next = handle+6*i+(j+1)%6;
      indices.push(k-6,k,next,k-6,next,next-6);
    }
  }
  band(1,[[11.78,.28,.27],[11.92,.39,.38],[12.21,.36,.35],[12.32,.14,.13]],12);
  band(3,[[-15,.82,.56],[-14.92,.84,.57],[-13,.37,.31],[-12.68,.14,.14],[-12,.22,.22]],12);
  band(2,[[-13,.4,.35],[-12.82,.44,.39],[-12.65,.37,.32]],12);
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('part',new THREE.Float32BufferAttribute(parts,1));
  geometry.setIndex(indices);
  return geometry;
}

function silk(kit,geometry,index) {
  const [paper,lacquer,metal,ribs] = finishes[kit.style];
  const material = new THREE.ShaderMaterial({
    side: THREE.DoubleSide,
    uniforms: {
      paper: { value: new THREE.Color(paper) }, lacquer: { value: new THREE.Color(lacquer) },
      metal: { value: new THREE.Color(metal) }, ribs: { value:ribs },
      heat: { value:1 }, clock:kit.phase.time, seed:{ value:index*2.74 },
    },
    vertexShader: `
      attribute float part;
      uniform float clock,seed;
      varying float kind;
      varying vec3 p,eye;
      void main(){
        p=position;
        float fringe=max(0.,-12.-p.y);
        if(fringe>0.){
          float sway=1.31*clock+.157*seed-.43*fringe;
          p.xz+=fringe*vec2(-.056+.117*sin(sway)+.049*sin(clock*3.51+seed-fringe),.047*cos(sway));
        }
        kind=part;
        vec4 view=modelViewMatrix*vec4(p,1.);
        eye=view.xyz;
        gl_Position=projectionMatrix*view;
      }
    `,
    fragmentShader: `
      varying vec3 p,eye;
      varying float kind;
      uniform float heat,clock,seed,ribs;
      uniform vec3 paper,lacquer,metal;
      float hash(vec2 p){
        vec3 q=fract(p.xyx*vec3(.1031,.103,.0973));
        q+=dot(q,q.yzx+33.33);
        return fract((q.x+q.y)*q.z);
      }
      void main(){
        vec3 n=normalize(cross(dFdx(eye),dFdy(eye)));
        vec3 v=normalize(-eye);
        if(dot(n,v)<0.) n=-n;
        vec3 r=reflect(-v,n);
        float rim=1.-abs(dot(n,v));
        float gloss=pow(max(0.,dot(r,normalize(vec3(.32,.8,.51)))),16.);
        vec3 c;
        if(kind<.5){
          float hem=abs(p.y);
          float depth=abs(p.z)/4.6;
          float bow=(1.-depth)*(.52+.052*p.y);
          vec2 cloth=vec2(p.x+sign(p.x)*.67*(1.-depth),p.y-bow);
          vec2 threads=cloth*vec2(4.4,3.3);
          vec2 resolved=1.-smoothstep(vec2(.2),vec2(.63),fwidth(threads));
          vec2 weave=cos(6.2831853*threads)*resolved;
          float slub=hash(floor(cloth*vec2(1.41,6.3)))+hash(floor(cloth*vec2(8.2,1.37)))-1.;
          float ribPhase=cloth.y*ribs*.05+.021*sin(1.41*p.x+seed);
          float fade=1.-smoothstep(.25,.76,fwidth(ribPhase));
          float ridge=cos(6.2831853*ribPhase);
          float rib=pow(.5+.5*ridge,4.)*fade;
          float edge=smoothstep(.44,.99,length(p.xy*vec2(.096,.09)));
          float collar=smoothstep(7.78,9.85,hem);
          float seam=1.-smoothstep(.028,.08+fwidth(cloth.x),abs(abs(cloth.x)-8.74));
          float wick=sin(clock*2.8+seed);
          float flame=heat*(1.06-.13*edge+.042*wick*(p.y*.1)+.016*sin(clock*5.9+seed+.67*p.y));
          vec3 dye=mix(paper+vec3(0.,.18,.14),paper*vec3(.77,.53,.42),edge);
          c=dye*flame*(.99+.068*slub+.028*(weave.x+weave.y));
          c*=1.-(.125+.24*edge)*rib-.032*ridge*fade-.21*seam;
          float band=abs(cloth.y);
          float arc=length(vec2((fract(cloth.x*.39)-.5)*2.56,band-7.38));
          float rings=abs(fract(arc*2.44)-.5);
          float scale=1.-smoothstep(.1,.1+min(.38,fwidth(arc)*2.44),rings);
          float trim=1.-smoothstep(.038,.07+fwidth(band),abs(band-7.19));
          c=mix(c,lacquer,.59*scale*smoothstep(7.34,7.46,band)*(1.-smoothstep(1.22,1.32,arc)));
          c=mix(c,metal*.7,trim);
          c*=mix(vec3(1.),vec3(.44,.25,.19),collar)*(1.-.45*rim);
          c+=vec3(.085,.14,.27)*rim*rim*(.83+.17*ridge*fade);
        } else if(kind<2.5){
          vec3 ink=kind<1.5?lacquer:metal;
          float sky=max(0.,n.y);
          float glint=pow(max(0.,1.-abs(r.x+.42)),12.);
          c=ink*(.13+.32*sky+.34*abs(r.x)+.78*glint)+vec3(1.5,.84,.4)*gloss;
          c+=vec3(.18,.25,.45)*pow(max(0.,rim),3.);
          c+=paper*.44*heat*max(0.,-sign(p.y)*n.y);
          vec2 cap=p.xz*vec2(1.,1.923);
          float radius=length(cap);
          float lip=1.-smoothstep(.05,.12+fwidth(radius),abs(radius-5.82));
          float bevel=1.-smoothstep(.09,.41,abs(radius-6.19));
          float streak=pow(max(0.,1.-abs(r.x+.21+.051*cap.x-.08*cap.y)),6.);
          float mount=length(vec2(abs(cap.x)-3.45,cap.y*.54));
          float reflection=.5+.47*sin(cap.x*.39+cap.y*.61+r.z*2.);
          vec3 varnish=lacquer*(.27+.61*reflection)+vec3(.053,.08,.14)*(.42+streak)*sky;
          varnish+=metal*(lip*(.56+.38*reflection)+.48*streak*bevel);
          varnish*=.46+.54*smoothstep(.21,.92,mount);
          c=mix(c,varnish,smoothstep(10.92,10.96,p.y)*(1.-step(1.5,kind)));
          c+=metal*streak*.44*step(1.5,kind);
        } else {
          float cord=p.x*(1.+.29*(p.y+15.));
          c=vec3(.49,.05,.018)*(.72+.21*cos(18.*cord)+.17*n.x)*(1.-.59*rim);
        }
        gl_FragColor=vec4(c,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const body = new THREE.Mesh(geometry,material);
  body.name = 'Ribbed silk';
  body.userData.unlit = body.userData.crosses = true;
  return body;
}

function rows(text,limit) {
  const letters = Array.from(text);
  const lines = [];
  while (letters.length > limit) {
    let end = letters.slice(0,limit+1).findLastIndex(ch => /\s/u.test(ch));
    if (end < 1) {
      const boundary = letters.findIndex(ch => /\s/u.test(ch));
      end = boundary>limit && boundary<=limit*1.6 ? boundary : limit;
      if (boundary<0 && letters.length<=limit*1.6) end = letters.length;
    }
    lines.push(letters.splice(0,end).join(''));
    if (/\s/u.test(letters[0])) letters.shift();
  }
  return letters.length ? lines.concat(letters.join('')) : lines;
}

function inkShape(plane) {
  let pixels;
  plane.raycast = function(ray, hits) {
    const candidates=[];
    THREE.Mesh.prototype.raycast.call(this,ray,candidates);
    if (!candidates.length) return;
    const image=this.material.map?.image;
    const context=image?.getContext?.('2d');
    for (const candidate of candidates) {
      const { x, y }=candidate.uv;
      if (context?.getImageData) {
        const { width, height }=image;
        if (!pixels) {
          const data=context.getImageData(0,0,width,height).data;
          pixels=new Uint8Array(width*height);
          for (let i=0;i<pixels.length;i++) pixels[i]=data[i*4+3];
        }
        const u=Math.min(width-1,Math.floor(x*width));
        const v=Math.min(height-1,Math.floor((1-y)*height));
        if (pixels[v*width+u]<16) continue;
      } else if (image?.data instanceof Uint8Array && image.data.length===4*image.width*image.height) {
        const u=Math.min(image.width-1,Math.floor(x*image.width));
        const v=Math.min(image.height-1,Math.floor(y*image.height));
        if (image.data[(v*image.width+u)*4+3]<16) continue;
      } else if (Math.abs(y-.5)>.39 || Math.abs(x-.5)>.477) continue;
      hits.push(candidate);
    }
  };
}

function inscription(kit,group,text,caption) {
  const width = 16.5;
  const lines = rows(text,Math.max(caption ? 13 : 11,Math.ceil(Math.sqrt(Array.from(text).length*3.5))));
  const height = Math.min(caption ? 3.9 : 6.2,6.25/lines.length);
  const y = caption ? 3.35 : -3.1;
  const measure = typeof document === 'undefined' ? null : document.createElement('canvas').getContext('2d');
  const weight = caption ? 740 : 850;
  if (measure) measure.font = weight+' 100px "Instrument Sans", -apple-system, system-ui, sans-serif';
  const planes = lines.map((line,i) => {
    const units = measure ? measure.measureText(line).width/100 : 1;
    const size = Math.min(.84,.95*width/height/Math.max(units,1));
    const plane = kit.label(line,width,height,{ color:'#170e14',weight,size,fit:true });
    plane.position.set(0,y+((lines.length-1)/2-i)*height,4.65);
    return plane;
  });
  if (planes.length < 2 || typeof document === 'undefined' || !planes.every(p => p.material.map?.image)) {
    planes.forEach(inkShape);
    group.add(...planes);
    return;
  }
  const canvas = document.createElement('canvas');
  canvas.width = planes[0].material.map.image.width;
  const h = planes[0].material.map.image.height;
  canvas.height = h*lines.length;
  const context = canvas.getContext('2d');
  planes.forEach((plane,i) => {
    context.drawImage(plane.material.map.image,0,h*i);
    if (i) {
      plane.material.map.dispose();
      plane.material.dispose();
      plane.geometry.dispose();
    }
  });
  const first = planes[0];
  first.material.map.image = canvas;
  first.material.map.needsUpdate = true;
  first.position.y = y;
  first.scale.y = lines.length;
  first.userData.text = text;
  inkShape(first);
  group.add(first);
}

export function signFactory(kit) {
  const geometry = shell(kit.style);
  return (item,index) => {
    const group = new THREE.Group();
    group.name = 'Silk lantern';
    const body = silk(kit,geometry,index);
    body.layers.enable(reflections);
    group.add(body);
    inscription(kit,group,String(item.label),true);
    inscription(kit,group,readingText(item.text,item),false);
    kit.pick(group,item);
    return group;
  };
}
