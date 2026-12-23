import { passage } from './passage.js';
import { artwork } from './artwork.js';
import { scenerySet } from './scenery.js';
import { sculptureHeader, headerSize, finishSize, vertexSize, indexSize } from './sculpture-format.js';
import * as THREE from 'three';

const decoded = new WeakMap();

function unpack(source) {
  const text = atob(source);
  const bytes = new Uint8Array(text.length);
  for (let i=0;i<text.length;i++) bytes[i]=text.charCodeAt(i);
  const data = new DataView(bytes.buffer);
  const {vertices,reduced,records,indices}=sculptureHeader(data);
  const positions=new Float32Array(vertices*3);
  const normals=new Int8Array(vertices*3);
  const paints=new Uint8Array(vertices*3);
  const finish=new Uint8Array(vertices*3);
  const v = new THREE.Vector3();
  let offset=records;
  for (let i=0; i<vertices; i++, offset+=vertexSize) {
    const k=i*3;
    const pigment=headerSize+data.getUint16(offset+8,true)*finishSize;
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
  const index=new Uint16Array((bytes.length-indices)/indexSize);
  for (let i=0;i<index.length;i++) index[i]=data.getUint16(indices+i*indexSize,true);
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
    side:edition==='COAST'||edition==='SNOW'?THREE.FrontSide:THREE.DoubleSide,
    forceSinglePass:true,
    defines:{[edition]:1},
    vertexShader:edition==='COAST'?artwork.coast.beacon.vertexShader:`
      attribute vec3 paint, finish;
      varying vec3 loc, n, base, v, finishData;
      #ifdef STREET
        varying float mirror;
      #endif
      varying float opacity;
      uniform float clock;
      #ifdef STREET
        attribute vec3 enamel;
        attribute vec2 drive;
        uniform vec3 traffic[13];
        ${passage}
      #endif
      #ifdef SNOW
        uniform float buildup;
        attribute vec2 layerData;
      #endif
      #ifdef PORT
        uniform vec2 radar;
      #endif
      void main() {
        vec3 p=position;
        vec3 axis=normal;
        opacity=1.;
        base=paint;
        loc=p;
        finishData=finish;
        #ifdef STREET
          mirror=step(cameraPosition.y,modelMatrix[3].y);
          vec3 shift=traffic[int(drive.x)];
          if (shift.z<=0.) {gl_Position=vec4(2.,2.,2.,1.);return;}
          if (finish.x>9.5) base=enamel;
          if (finish.y>.5) {
            vec2 pivot=vec2(finish.y<1.5 ? 1.435 : -1.415,.346);
            float a=-drive.y*clock/(.346*.803);
            mat2 spin=mat2(cos(a),sin(a),-sin(a),cos(a));
            p.xy=pivot+spin*(p.xy-pivot);
            axis.xy=spin*axis.xy;
          }
          p=(instanceMatrix*vec4(p,1.)).xyz+vec3(shift.x,0.,shift.y);
          opacity=1.-smoothstep(.51,4.21,coverDistance(p.xz).x);
          axis=mat3(instanceMatrix)*axis;
        #endif
        #ifdef SNOW
          p.y+=buildup*layerData.x;
        #endif
        #ifdef PORT
          if(p.y>2.18&&p.x>.18&&paint.r>.97) {
            mat2 turn=mat2(radar,-radar.y,radar.x);
            p.xz=turn*(p.xz-vec2(.295,0.))+vec2(.295,0.);
            axis.xz=turn*axis.xz;
            loc=p;
          }
        #endif
        vec4 world=modelMatrix*vec4(p,1.);
        vec3 normLength=vec3(dot(modelMatrix[0].xyz,modelMatrix[0].xyz),dot(modelMatrix[1].xyz,modelMatrix[1].xyz),dot(modelMatrix[2].xyz,modelMatrix[2].xyz));
        v=cameraPosition-world.xyz;
        #ifdef SNOW
          n=normalize(axis);
          v=(v*mat3(modelMatrix))/normLength;
        #elif defined(PORT)
          n=normalize(axis);
          v=v*mat3(modelMatrix);
        #else
          n=normalize(mat3(modelMatrix)*(axis/normLength));
        #endif
        gl_Position=projectionMatrix*viewMatrix*world;
      }
    `,
    fragmentShader:edition==='COAST'?artwork.coast.beacon.fragmentShader:`
      uniform sampler2D grain, sky;
      #ifdef SNOW
        uniform float sunrise;
      #endif
      uniform float clock;
      varying vec3 loc, n, base, v, finishData;
      varying float opacity;
      #ifdef STREET
        varying float mirror;
      #endif
      #ifdef PORT
        uniform mat4 hullPose;
        uniform vec2 radar;
        float cabin(vec2 p,float x,vec2 size) {
          vec2 d=abs(p-vec2(x,0.))-size;
          return max(d.x,d.y);
        }
      #endif
      float hash(vec2 p) {
        vec3 a=fract(p.xyx*vec3(.11369,.11921,.13787));
        a+=dot(a,a.yzx+19.19);
        return fract((a.x+a.y)*a.z);
      }
      #ifdef PORT
      vec3 reflectSky(vec3 r) {
        float u=atan(r.x,-r.z)/6.283185+.5;
        float h=clamp(asin(clamp(r.y,-1.,1.))*.76,0.,1.);
        vec3 rx=dFdx(r),ry=dFdy(r);
        vec2 g=vec2(-r.z,r.x)*(.159155/(dot(r.xz,r.xz)+1e-5));
        vec3 reflected=(exp2(textureGrad(sky,vec2(u+.105,h),
          vec2(dot(g,rx.xz),dFdx(h)),vec2(dot(g,ry.xz),dFdy(h))).rgb*8.)-1.)/16.;
        return mix(vec3(.05,.195,.21),reflected,smoothstep(-.07,.09,r.y));
      }
      #endif
      void main(){
        int material=int(finishData.x+.5);
        #ifdef STREET
          float aperture=length(vec2(dFdx(loc.y),dFdy(loc.y)));
        #endif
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
        #ifdef PORT
          float unit=1./length(hullPose[0].xyz);
          mat3 harbor=transpose(mat3(hullPose))*unit;
          float level=dot(harbor[1],loc)+hullPose[3].y*unit;
          float wet=1.-smoothstep(0.,.24,level-max(0.,loc.x-.5)*.1-patina*.08);
          vec2 paintUV=loc.xy*vec2(1.8,3.6), blur=fwidth(paintUV);
          grainSample=grainSample.rgr*.24;
          bool brass=(material==1&&base.g>.65&&base.b<.35) ||
            (material==2&&abs(loc.y-.9)<.12&&abs(loc.x-.28)<.58);
          if(brass) {
            color=vec3(.82,.54,.18);
            polish=.82;
          } else if(material==1) {
            vec2 cell=fract(paintUV+.5)-.5;
            vec2 seam=1.-smoothstep(blur,blur*2.+.02,abs(cell));
            wear=(1.-abs(N.y))*(1.-smoothstep(.1,.35,blur.x+blur.y));
            grainSample.xy+=wear*(sin(paintUV*6.283185)*.03+cell*seam*1.8);
            color*=1.+.2*patina-(seam.x+seam.y)*wear*.35;
            polish=.54-.2*N.y;
          } else if(material==3) {
            color=color*1.5+.02;
            polish=.24;
          }
          color*=1.-wet*.4;
          polish=mix(polish,.9,wet);
          if(material!=4) N=normalize(N+grainSample);
          vec3 variation=fwidth(N);
          float variance=min(1.,dot(variation,variation));
        #else
        N=normalize(N+grainSample*wear*.37);
        color*=clamp(1.+wear*(grainSample.r*1.35+patina*.86),.49,1.35);
        #endif
        float ao=finishData.z/255.;
        float nv=clamp(dot(N,V),0.,1.);
        float fresnel=pow(1.-nv,4.);
        vec3 R=reflect(-V,N);
        #ifdef STREET
          vec3 sun=normalize(vec3(.64,.92,-.4));
          vec3 direct=vec3(1.64,.86,.34);
          vec3 indirect=vec3(.114,.17,.28);
          float ground=clamp(loc.y*2.4,.07,1.);
        #elif defined(SNOW)
          vec3 sun=${artwork.alps.sunriseDirection};
          vec3 direct=vec3(1.72,1.1,.65);
          vec3 indirect=vec3(.38,.53,.85);
          float ground=1.;
        #elif defined(PORT)
          vec3 sun=harbor*normalize(vec3(-.76,1.,-.68)), amber=vec3(1.,.54,.16);
          float up=dot(N,harbor[1]),ground=smoothstep(-.16,.72,level)*.54+.46;
          float glint=1./(1.+variance*2.);
          vec3 indirect=mix(vec3(.093,.26,.31),vec3(.27,.335,.44),up*.5+.5)+amber*.245*(1.-abs(up));
          vec2 slope=sun.xz/max(sun.y,.35);
          float pilot=cabin(loc.xz,.28,vec2(.54)),house=cabin(loc.xz,.1,vec2(.9,.54));
          float edge=1.;
          if(loc.y>1.76) {
            if(loc.y<1.9 && N.y>.5) {
              vec2 toArm=loc.xz+slope*(2.225-loc.y)-vec2(.295,0.);
              edge=cabin(toArm*mat2(radar,-radar.y,radar.x),0.,vec2(.05,.31));
            }
          } else if(loc.y>1.14) edge=cabin(loc.xz+slope*(1.76-loc.y),.28,vec2(.54))-.18;
          else if(loc.y>.48) edge=cabin(loc.xz+slope*(1.14-loc.y),.1,vec2(.9,.54))-.12;
          float shadow=.215+.785*smoothstep(-.05,.05,edge);
          ao*=1.-.5*exp(-14.*min(abs(loc.y-1.18)+abs(pilot)*.7,abs(loc.y-.48)+abs(house)*.7));
          vec3 direct=vec3(1.72,1.1,.65)*shadow,reflection=reflectSky(R*harbor);
          fresnel*=glint;
          float light=pow(max(0.,dot(N,normalize(sun+V))),mix(14.,118.,polish)/(1.+variance*14.))*glint;
          float metal=float(material==2||brass);
          vec3 diff=color*mix(1.,.24,metal)*(direct*max(0.,dot(sun,N))+indirect*(.5+.5*ao));
          vec3 spec=(direct*light*(.11+polish*.72)+reflection*(.1+fresnel*.8)*polish)*mix(vec3(1.),color,metal*.72);
          if(material==4) {
            vec3 ray=normalize(-V-N*.35),p=loc-vec3(.28,1.48,0.),room=vec3(.04);
            if(loc.y>1.2) {
              vec3 side=mix(vec3(-1.),vec3(1.),step(0.,ray));
              vec3 box=(vec3(.65,.28,.65)-p*side)/max(abs(ray),vec3(.00001));
              float reach=max(.05,min(box.x,min(box.y,box.z)));
              vec3 wall=p+ray*reach,crew=p+ray*clamp(dot(-p,ray),.05,reach);
              crew.z-=.02*sin(clock);
              room=mix(room,indirect*1.5,step(abs(wall.y-.08),.16)*step(abs(wall.x*wall.z),.24));
              room+=amber*exp(-length(wall-vec3(.1,-.28,0.))*4.);
              float head=length(crew-vec3(0.,.16,0.))-.06,body=length(crew*vec3(1.,.7,1.))-.1;
              room=mix(room,vec3(.04)+amber*max(0.,crew.x*2.),smoothstep(-.02,.02,-min(body,head)));
            } else room+=amber*exp(-length(ray.xy)*2.)*.48+vec3(.01,.064,.081);
            fresnel=.05+.9*fresnel;
            diff=room*(1.-fresnel)*(.5+.5*shadow);
            spec=reflection*fresnel+direct*light;
          }
          float rim=fresnel*(.6+.4*shadow);
          vec3 rgb=(diff+spec)*(.23+.77*ao)*ground;
          rgb+=vec3(.08,.16,.18)*rim*(1.-abs(up));
          rgb+=vec3(.075,.18,.24)*wet*(.13+rim);
          rgb/=1.+.295*max(rgb.r,max(rgb.g,rgb.b));
          vec3 nav=loc.z>0.?vec3(0.,1.,.4):vec3(1.,.1,0.);
          rgb+=nav*exp(-length(vec3(loc.x-.65,loc.y-1.95,abs(loc.z)-.54))*6.)*.35;
          if(material==5) rgb=color*(1.+2.*nv*nv)+amber*pow(nv,4.);
        #endif
        #ifndef PORT
        float lambert=max(0.,dot(sun,N));
        float light=pow(max(0.,dot(N,normalize(sun+V))),mix(14.,118.,polish));
        vec3 ambient=indirect*(.64+.4*N.y)*ao;
        vec3 diff=color*(direct*lambert+ambient);
        vec3 spec=direct*light*(.11+polish*.72);
        float u=atan(R.x,-R.z)/6.283185+.5;
        vec2 du=vec2(dFdx(u),dFdy(u));
        du-=round(du);
        #ifdef STREET
          float h=clamp(R.y*.53+.295,.02,1.);
          vec2 uv=vec2(u*2.,h);
          du*=2.;
        #else
          float h=clamp(asin(clamp(R.y,-1.,1.))*.76,0.,1.);
          vec2 uv=vec2(u+.16,h);
        #endif
        vec2 dx=vec2(du.x,dFdx(h)),dy=vec2(du.y,dFdy(h));
        if(polish>.1) {
          vec3 plate=textureGrad(sky,uv,dx,dy).rgb;
          #ifdef STREET
            vec3 windows=vec3(1.65,.78,.23)*pow(max(0.,cos(11.24*R.x+6.43*R.z)),8.);
            vec3 reflection=plate*2.8+windows*smoothstep(-.12,.085,R.y)*(1.-smoothstep(.26,.62,R.y));
          #else
            vec3 reflected=(exp2(plate*8.)-1.)/16.;
            vec3 reflection=mix(vec3(.05,.195,.21),reflected,smoothstep(-.07,.09,R.y));
          #endif
          vec3 coat=mix(vec3(1.),color,.41);
          spec+=reflection*coat*polish*(.29+fresnel*.95);
          if(material==4) {
            spec+=vec3(.44,.58,.71)*(.18+.41*fresnel)*pow(max(0.,N.y),1.4);
            diff*=.44;
          }
          if(material==2) spec+=vec3(.78,.83,.9)*.35*pow(max(0.,N.y),.5);
        }
        vec3 rgb=(diff+spec)*(.18+.82*ao)*ground;
        if(material==5) {
          rgb=color*vec3(3.15,2.75,2.62);
          #ifdef STREET
            if (loc.x>1.8 && color.b>.5) rgb*=.48;
            if (mirror>.5) rgb=vec3(.024,.025,.031)+color*.052;
            else {
              float width = loc.x>1.8 && color.b>.5 ? 135. : 68.;
              rgb*=mix(.14,1.,1./(1.+width*aperture*aperture));
            }
          #endif
        }
        #endif
        ${edition==='SNOW' ? artwork.alps.snowRoof : 'if(material==9) rgb+=vec3(.09,.131,.19)*ao;'}
        #ifdef STREET
          rgb=mix(vec3(.002,.004,.008),rgb,opacity);
        #endif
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
