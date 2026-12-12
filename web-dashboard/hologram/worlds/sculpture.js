import { scenerySet } from './scenery.js';
import * as THREE from 'three';

const decoded = new WeakMap();

function unpack(source) {
  const text = atob(source);
  const bytes = new Uint8Array(text.length);
  for (let i=0;i<text.length;i++) bytes[i]=text.charCodeAt(i);
  const data = new DataView(bytes.buffer);
  const vertices=data.getUint16(0,true);
  const finishes=data.getUint16(2,true);
  const reduced=data.getUint32(4,true);
  const positions=new Float32Array(vertices*3);
  const normals=new Int8Array(vertices*3);
  const paints=new Uint8Array(vertices*3);
  const finish=new Uint8Array(vertices*3);
  const v = new THREE.Vector3();
  let offset=8+finishes*5;
  for (let i=0; i<vertices; i++, offset+=11) {
    const k=i*3;
    const pigment=8+data.getUint16(offset+8,true)*5;
    for(let axis=0;axis<3;axis++){
      positions[k+axis]=data.getInt16(offset+axis*2,true)/4096;
      paints[k+axis]=bytes[pigment+axis];
    }
    finish[k]=bytes[pigment+3];
    finish[k+1]=bytes[pigment+4];
    finish[k+2]=bytes[offset+10];
    const x=data.getInt8(offset+6)/127, y=data.getInt8(offset+7)/127;
    const z=1-Math.abs(x)-Math.abs(y);
    v.set(z<0 ? (x<0?-1:1)*(1-Math.abs(y)) : x,z<0 ? (y<0?-1:1)*(1-Math.abs(x)) : y,z);
    v.normalize().multiplyScalar(127);
    normals[k]=Math.round(v.x);
    normals[k+1]=Math.round(v.y);
    normals[k+2]=Math.round(v.z);
  }
  const index=new Uint16Array((bytes.length-offset)/2);
  for (let i=0;i<index.length;i++) index[i]=data.getUint16(offset+i*2,true);
  return {positions,normals,paints,finish,index,reduced};
}

export function carvedGeometry(kit,name,source) {
  let models;
  if (kit.textures) {
    models=decoded.get(kit.textures);
    if (!models) decoded.set(kit.textures,models=new Map());
  }
  let arrays=models?.get(name);
  if (!arrays) {
    const get=scenerySet('carved-'+name,()=>{
      const mesh=unpack(source);
      return {...mesh,range:Uint32Array.of(mesh.reduced)};
    });
    arrays={positions:get('positions'),normals:get('normals'),paints:get('paints'),
      finish:get('finish'),index:get('index'),reduced:get('range')[0]};
    models?.set(name,arrays);
  }
  const shape=new THREE.BufferGeometry();
  shape.name=name;
  shape.setAttribute('position',new THREE.BufferAttribute(arrays.positions,3));
  shape.setAttribute('normal',new THREE.BufferAttribute(arrays.normals,3,true));
  shape.setAttribute('paint',new THREE.BufferAttribute(arrays.paints,3,true));
  shape.setAttribute('finish',new THREE.BufferAttribute(arrays.finish,3));
  shape.setIndex(new THREE.BufferAttribute(arrays.index,1));
  shape.userData.farCount=arrays.reduced;
  shape.setDrawRange(0,arrays.reduced);
  return shape;
}

export function surfaceDetail(kit,geometry) {
  kit.detail?.((quality,pixels)=>{
    const high=kit.phase?.closeup>.1 || (geometry.name==='Lighthouse'
      ? pixels>=500 : quality>.89 && pixels>=800);
    geometry.setDrawRange(0,high ? geometry.index.count : geometry.userData.farCount);
  });
}

export function finishMaterial(kit,edition,extra={}) {
  return new THREE.ShaderMaterial({
    uniforms: {
      grain: { value:kit.textures?.acquire?.('grain') ?? null },
      sky: { value:kit.textures?.acquire?.(edition==='STREET'?'metropolitan':'sunrise') ?? null },
      clock: kit.phase?.time ?? {value:0},
      ...extra,
    },
    side:THREE.DoubleSide,
    forceSinglePass:true,
    defines:{[edition]:1},
    vertexShader:`
      attribute vec3 paint, finish;
      varying vec3 loc, n, base, v, finishData;
      varying float opacity;
      uniform float clock;
      #ifdef STREET
        attribute vec3 enamel;
        attribute vec2 drive;
        uniform vec3 traffic[13];
      #endif
      #ifdef SNOW
        uniform float buildup;
        attribute vec2 layerData;
      #endif
      void main() {
        vec3 p=position;
        vec3 axis=normal;
        opacity=1.;
        base=paint;
        loc=p;
        finishData=finish;
        #ifdef STREET
          vec3 shift=traffic[int(drive.x)];
          opacity=shift.z;
          if (finish.x>9.5) base=enamel;
          if (finish.y>.5) {
            vec2 pivot=vec2(finish.y<1.5 ? 1.435 : -1.415,.346);
            float a=-drive.y*clock/(.346*.803);
            mat2 spin=mat2(cos(a),sin(a),-sin(a),cos(a));
            p.xy=pivot+spin*(p.xy-pivot);
            axis.xy=spin*axis.xy;
          }
          p=(instanceMatrix*vec4(p,1.)).xyz+vec3(shift.x,0.,shift.y);
          axis=mat3(instanceMatrix)*axis;
        #endif
        #ifdef SNOW
          p.y+=buildup*layerData.x;
        #endif
        vec4 world=modelMatrix*vec4(p,1.);
        vec3 normLength=vec3(dot(modelMatrix[0].xyz,modelMatrix[0].xyz),dot(modelMatrix[1].xyz,modelMatrix[1].xyz),dot(modelMatrix[2].xyz,modelMatrix[2].xyz));
        n=normalize(mat3(modelMatrix)*(axis/normLength));
        v=cameraPosition-world.xyz;
        gl_Position=projectionMatrix*viewMatrix*world;
      }
    `,
    fragmentShader:`
      uniform sampler2D grain, sky;
      #ifdef COAST
        uniform float daylight, twilight, sweepAngle;
        uniform vec3 coastSun;
        uniform sampler2D polar, stoneColor, stoneRelief;
      #endif
      uniform float clock;
      varying vec3 loc, n, base, v, finishData;
      varying float opacity;
      float hash(vec2 p) {
        vec3 a=fract(p.xyx*vec3(.11369,.11921,.13787));
        a+=dot(a,a.yzx+19.19);
        return fract((a.x+a.y)*a.z);
      }
      vec3 reflectSky(vec3 r) {
        float u=atan(r.x,-r.z)/6.283185+.5;
        #ifdef STREET
          vec3 city=texture2D(sky,vec2(u*2.,clamp(r.y*.53+.295,.02,1.))).rgb;
          vec3 windows=vec3(1.65,.78,.23)*pow(max(0.,cos(11.24*r.x+6.43*r.z)),8.);
          return city*2.8+windows*smoothstep(-.12,.085,r.y)*(1.-smoothstep(.26,.62,r.y));
        #elif defined(COAST)
          vec2 uv=vec2(u,clamp(r.y+.26,0.,1.));
          return mix(texture2D(polar,uv).rgb*1.83,texture2D(sky,uv).rgb,daylight);
        #else
          float h=clamp(asin(clamp(r.y,-1.,1.))*.76,0.,1.);
          vec3 reflected=(exp2(texture2D(sky,vec2(u+.16,h)).rgb*8.)-1.)/16.;
          return mix(vec3(.05,.195,.21),reflected,smoothstep(-.07,.09,r.y));
        #endif
      }
      void main(){
        if (opacity<1. && opacity<hash(floor(gl_FragCoord.xy))) discard;
        int material=int(finishData.x+.5);
        vec3 V=normalize(v);
        vec3 N=normalize(n);
        if (dot(N,V)<0.) N=-N;
        vec3 color=pow(base,vec3(2.2));
        vec2 tex=vec2(loc.x+.527*loc.z,loc.y-.44*loc.z);
        if (material==6) tex*=vec2(.39,4.7);
        vec3 grainSample=texture2D(grain,tex*1.82).rgb-.5;
        float patina=texture2D(grain,tex*.39).g-.5;
        float polish=material==4?.95:material==2?.9:material==10?.57:material==1?.32:.046;
        float wear=material==6?.75:material==7?.67:material==1?.28:.11;
        N=normalize(N+grainSample*wear*.37);
        color*=clamp(1.+wear*(grainSample.r*1.35+patina*.86),.49,1.35);
        float ao=finishData.z/255.;
        #ifdef COAST
          if(material==7 && finishData.y>2.5){
            float phi=atan(loc.x,loc.z);
            vec2 masonry=vec2(.5+phi*.15915494,loc.y*.23+.15);
            vec3 whitewash=texture2D(stoneColor,masonry).rgb;
            vec3 relief=texture2D(stoneRelief,masonry).rgb*2.-1.;
            vec3 tangent=normalize(vec3(n.z,0.,-n.x)+vec3(.00001));
            vec3 bitangent=cross(N,tangent);
            N=normalize(N+.67*(tangent*relief.x+bitangent*relief.y));
            float stone=dot(whitewash,vec3(.25,.67,.08));
            float rust=pow(max(0.,.748-stone),2.)*1.4;
            float soot=smoothstep(4.14,4.77,loc.y);
            float salts=1.-smoothstep(.17,.92,loc.y);
            color=vec3(.948,.898,.836)*mix(.28,1.19,clamp((stone-.31)*1.96,.0,1.));
            color*=vec3(1.-rust*.41,1.-rust,1.-rust*1.34)*(.98-.39*soot-.28*salts);
            ao=max(.35,ao);
            polish=.082;
          }
        #endif
        float nv=max(0.,dot(N,V));
        float fresnel=pow(1.-nv,4.);
        vec3 R=reflect(-V,N);
        #ifdef STREET
          vec3 sun=normalize(vec3(.64,.92,-.4));
          vec3 direct=vec3(1.64,.86,.34);
          vec3 indirect=vec3(.114,.17,.28);
          float ground=clamp(loc.y*2.4,.07,1.);
        #elif defined(SNOW)
          vec3 sun=normalize(vec3(-.76,.56,.38));
          vec3 direct=vec3(1.72,1.1,.65);
          vec3 indirect=vec3(.38,.53,.85);
          float ground=1.;
        #elif defined(COAST)
          vec3 sun=normalize(mix(vec3(-.62,.7,.33),coastSun,daylight));
          vec3 direct=mix(vec3(.32,.51,.83),vec3(1.61,1.49,1.35),daylight)+twilight*vec3(1.41,.42,.04);
          vec3 indirect=mix(vec3(.044,.076,.118),vec3(.557,.687,.822),daylight);
          float ground=.66+.34*smoothstep(.0,.39,loc.y);
        #else
          vec3 sun=normalize(vec3(-.9,.48,.26));
          vec3 direct=vec3(2.24,1.41,.83);
          vec3 indirect=vec3(.24,.41,.58);
          float ground=smoothstep(-.16,.72,loc.y)*.54+.46;
        #endif
        float lambert=max(0.,dot(sun,N));
        float light=pow(max(0.,dot(N,normalize(sun+V))),mix(14.,118.,polish));
        vec3 ambient=indirect*(.64+.4*N.y)*ao;
        vec3 diff=color*(direct*lambert+ambient);
        vec3 spec=direct*light*(.11+polish*.72);
        if(polish>.1) {
          vec3 reflection=reflectSky(R);
          vec3 coat=mix(vec3(1.),color,.41);
          spec+=reflection*coat*polish*(.29+fresnel*.95);
          if(material==4) {
            spec+=vec3(.44,.58,.71)*(.18+.41*fresnel)*pow(max(0.,N.y),1.4);
            diff*=.44;
          }
          if(material==2) spec+=vec3(.78,.83,.9)*.35*pow(max(0.,N.y),.5);
        }
        vec3 rgb=(diff+spec)*(.18+.82*ao)*ground;
        if(material==5) rgb=color*vec3(3.15,2.75,2.62);
        #ifdef COAST
          float warm=1.-.9*daylight;
          vec3 amber=vec3(1.,.472,.137);
          float balcony=exp(-3.8*abs(loc.y-5.37));
          float doorstep=exp(-2.1*length(loc-vec3(-.64,.33,.81)));
          float porch=exp(-1.45*length(loc-vec3(-2.55,.41,.96)));
          float highWindow=dot(loc-vec3(.36,3.962,.548),loc-vec3(.36,3.962,.548));
          float lowWindow=dot(loc-vec3(.424,1.94,.646),loc-vec3(.424,1.94,.646));
          float spill=(.115/(highWindow+.032)+.098/(lowWindow+.026))*max(.0,1.-.91*abs(loc.x-.44));
          vec3 porchLight=color*amber*warm*(1.19*balcony+2.1*doorstep+1.05*porch);
          float right=clamp(.32+N.x*.8+N.z*.18,0.,1.);
          float sheen=pow(max(0.,dot(R,normalize(vec3(.81,.51,-.31)))),32.);
          rgb+=porchLight+amber*warm*(.8*color*spill+.14*right*balcony+polish*(.055*right+.94*sheen));
          rgb+=vec3(.084,.17,.24)*fresnel*(.17+polish)*(.44+.56*ao);
          if(material==1 || material==10) rgb+=vec3(.62,.275,.061)*warm*polish*(.046+pow(dot(N,normalize(vec3(.58,.82,.16)))*.5+.5,7.)*.64);
          if(material==5) rgb=color*(5.4+1.17*warm)*(.016+.984*warm*warm);
          if(finishData.y>.5 && material==5) {
            float passing=dot(normalize(V.xz),vec2(cos(sweepAngle),sin(sweepAngle)));
            rgb+=vec3(1.,.557,.179)*warm*(5.+22.*pow(max(.0,passing),21.));
          }
        #endif
        if(material==9) rgb+=vec3(.09,.131,.19)*ao;
        gl_FragColor=vec4(rgb,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}

export function sculpture(kit,shape,material,name) {
  const mesh=new THREE.Mesh(shape,material);
  mesh.name=name;
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  kit.root.add(mesh);
  surfaceDetail(kit,shape);
  return mesh;
}
