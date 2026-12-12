import * as THREE from 'three';

function rasterize({ positions:p, indices, surfaces },data,w) {
  for (let i=0; i<indices.length; i+=3) {
    const a=3*indices[i], b=3*indices[i+1], c=3*indices[i+2];
    if (surfaces[a]===2 || surfaces[a]===5 || surfaces[a]===6) continue;
    const x=(p[a]+32)*8-.5, z=(p[a+2]+23)*8-.5;
    const bx=(p[b]-p[a])*8, bz=(p[b+2]-p[a+2])*8;
    const cx=(p[c]-p[a])*8, cz=(p[c+2]-p[a+2])*8;
    const det=bx*cz-bz*cx;
    if (Math.abs(det)<.00001) continue;
    const x0=Math.ceil(x+Math.min(0,bx,cx)), x1=Math.floor(x+Math.max(0,bx,cx));
    const z0=Math.ceil(z+Math.min(0,bz,cz)), z1=Math.floor(z+Math.max(0,bz,cz));
    for (let row=z0; row<=z1; row++) for (let col=x0; col<=x1; col++) {
      const u=((col-x)*cz-(row-z)*cx)/det, v=((row-z)*bx-(col-x)*bz)/det;
      if (u<0 || v<0 || u+v>1) continue;
      const y=(1-u-v)*p[a+1]+u*p[b+1]+v*p[c+1];
      const k=row*w+col;
      data[k]=Math.max(data[k],Math.round(y*8));
    }
  }
}

const w=384, h=224;

function relief(data) {
  const map=new THREE.DataTexture(data,w,h,THREE.RedFormat);
  map.minFilter=map.magFilter=THREE.LinearFilter;
  map.needsUpdate=true;
  return map;
}

export function shade(meshes) {
  const data=new Uint8Array(w*h);
  for (const mesh of meshes) rasterize(mesh,data,w);
  const c=Math.cos(1.13), s=Math.sin(1.13);
  for (let i=0; i<data.length; i++) {
    const x=(i%w+.5)/8-32, z=(Math.floor(i/w)+.5)/8-23;
    if ((x+5)**2+(z+9)**2<3.65**2) data[i]=216;
    const dx=x+15.875, dz=z+7.782;
    const gable=Math.abs(c*dx-s*dz);
    if (gable<2.57 && Math.abs(s*dx+c*dz)<4.41) data[i]=Math.round(102-6.7*gable);
  }
  return data;
}

const vertexShader = `
  uniform float breeze;
  attribute vec3 finish;
  varying vec3 p, surface, eye, slope;
  void main(){
    surface=finish;
    p=position;
    slope=normal;
    if(finish.x==2.) {
      float bend=finish.y*finish.y*(.036+.022*sin(2.8*breeze+position.x*.68+position.z*.94));
      p.x+=bend;
    }
    vec4 view=modelViewMatrix*vec4(p,1.);
    mat3 frame=mat3(modelViewMatrix);
    vec3 scale2=vec3(dot(frame[0],frame[0]),dot(frame[1],frame[1]),dot(frame[2],frame[2]));
    eye=(-view.xyz*frame)/scale2;
    gl_Position=projectionMatrix*view;
  }
`;

const fragmentShader = `
  uniform highp sampler3D strata;
  uniform sampler2D heights, grain, granite, graniteRelief;
  uniform float daylight, twilight, sweepAngle;
  uniform vec3 sun, lanterns[2], lookout;
  varying vec3 p, surface, eye, slope;
  float elevation(vec2 q) {
    return texture2D(heights,(q+vec2(32.,23.))/vec2(48.,28.)).r*31.875;
  }
  float shadow(vec3 q,vec3 ray,float distanceToSample) {
    vec3 s=q+ray*distanceToSample;
    return smoothstep(.06,.26+.13*distanceToSample,elevation(s.xz)-s.y);
  }
  float joint(float distanceToCut,float width) {
    float aa=max(.0001,fwidth(distanceToCut));
    return (1.-smoothstep(width*.34,width+aa*.58,abs(distanceToCut)))*width/(width+.44*aa);
  }
  float pool(vec3 source,vec3 q,vec3 n,vec3 reflection,float polish) {
    vec3 l=source-q;
    float d=dot(l,l);
    vec3 dir=l*inversesqrt(.001+d);
    float face=max(0.,dot(n,dir));
    float spec=pow(max(0.,dot(reflection,dir)),24.);
    vec3 mid=q+l*.44;
    float mask=smoothstep(.12,.68,elevation(mid.xz)-mid.y);
    return (.16+face+polish*spec*3.4)*(1.-.81*mask)/(1.+d+.037*d*d);
  }
  void main(){
    vec3 view=normalize(eye);
    vec3 dx=dFdx(p), dy=dFdy(p);
    vec3 face=normalize(cross(dx,dy));
    float up=max(0.,face.y);
    float kind=surface.x;
    float tint=surface.z;
    vec3 bed=vec3(p.x-.32*p.y,p.y+.22*p.x+.17*p.z,p.z+.13*p.y);
    vec3 field=texture(strata,bed*vec3(.026,.013,.023)).rgb;
    vec3 cracks=texture(strata,bed*vec3(.074,.038,.061)+field*.014).rgb;
    vec3 sand=texture(strata,bed*vec3(.23,.12,.22)+cracks*.025).rgb;
    vec2 uv=vec2(bed.x+.57*p.z,bed.y-.51*p.z);
    vec3 grit=texture2D(grain,uv*.31+cracks.rg*.021,-.6).rgb;
    vec3 chips=texture2D(grain,uv*vec2(.061,.036)+field.gb*.019,-.45).rgb;
    float shear=bed.x+.36*bed.z+.57*field.r+.21*cracks.r+.095*sand.g+.067*chips.r;
    float split=fract(shear*.82+.73*tint)-.5;
    float stratum=fract(.57*bed.y+.28*field.b+.12*cracks.g+.056*sand.r)-.5;
    float vertical=joint(split,.053)*smoothstep(.18,.58,field.g);
    float crosscut=joint(stratum,.032)*smoothstep(.17,.62,cracks.b);
    float fissure=max(vertical,crosscut);
    float patina=smoothstep(.21,.79,field.g+.38*cracks.b+.26*sand.g+.16*grit.r-.41);
    float rough=clamp(.94+.73*(cracks.g-.5)+.69*(sand.b-.5)+.67*(chips.g-.5)+.39*(grit.b-.5),.33,1.76);
    float moss=smoothstep(.66,.99,patina+.5*up-.39+.17*tint)*smoothstep(2.7,6.2,p.y);
    vec3 heath=mix(vec3(.028,.042,.012),vec3(.174,.155,.032),patina);
    vec3 rock=mix(vec3(.058,.076,.096),vec3(.216,.188,.164),field.b*.49+.31*tint+.2*chips.r);
    float spray=2.*field.g+.78*cracks.g+.51*sand.g;
    float wash=1.-smoothstep(.1,5.2,p.y-spray+.74);
    float seep=smoothstep(.55,.86,field.r*.39+.44*cracks.g+.29*chips.b);
    float wet=max(wash,.69*seep);
    float ridge=joint(split-.087,.037)*smoothstep(.22,.62,field.g);
    vec3 albedo=mix(rock*(1.-.51*wet)*(1.+.56*ridge),heath,moss)*rough;
    float gloss=(.15+.55*wet+.19*ridge)*(1.-moss*.9);
    if(kind>.5 && kind<1.5) {
      albedo=mix(heath,vec3(.19,.133,.078),smoothstep(.57,.85,cracks.g))*rough;
      gloss=.014;
    } else if(kind>=1.5 && kind<2.5) {
      albedo=mix(vec3(.066,.112,.017),vec3(.58,.435,.119),tint*.46+.37*surface.y);
      gloss=.022;
    } else if(kind>=2.5 && kind<3.5) {
      albedo=mix(vec3(.191,.164,.132),vec3(.41,.33,.242),tint)*rough;
      gloss=.19;
    } else if(kind>=3.5 && kind<4.5) {
      vec2 block=vec2((p.x+p.z)*.96,p.y*2.1);
      block.x+=.5*mod(floor(block.y),2.);
      vec2 edge=abs(fract(block+.052*cracks.xy)-.5);
      float mortar=smoothstep(.413,.49,max(edge.x,edge.y));
      albedo=rock*rough*(1.45-mortar);
    } else if(kind>6.5) {
      albedo=mix(vec3(.012,.024,.007),vec3(.172,.197,.039),tint*tint)*rough;
      gloss=.046;
    } else if(kind>=4.5) {
      albedo=mix(vec3(.037,.039,.042),vec3(.26,.102,.019),patina*.69);
      gloss=.54;
    }
    float groove=1.-smoothstep(.01,.091,min(abs(split),abs(stratum)*1.53));
    float relief=.126*cracks.r+.053*sand.g+.031*chips.r+.012*grit.g-.108*groove;
    vec3 across=cross(dy,face), along=cross(face,dx);
    vec3 gradient=(across*dFdx(relief)+along*dFdy(relief))/max(.000001,dot(dx,across));
    vec3 bevel=slope*sign(dot(slope,face));
    vec3 n=normalize(face+.43*bevel-clamp(gradient,vec3(-.73),vec3(.73))*(kind<.5 ? .8 : .19)
      +.33*(chips-.5)+.24*(grit-.5));
    if (kind<.5) {
      vec2 fissures=vec2(p.x-.43*p.z,.89*p.y+.44*p.z+.16*p.x)*.083+.012*cracks.rg;
      vec3 rockColor=texture2D(granite,fissures,-.42).rgb;
      vec3 vein=bed*.089+.009*cracks+.003*sand;
      vec3 weight=bevel*bevel;
      weight*=weight;
      weight/=max(.001,dot(weight,vec3(1.)));
      vec2 side=texture2D(graniteRelief,vein.zy,-.36).rg*2.-1.;
      vec2 cap=texture2D(graniteRelief,vein.xz,-.36).rg*2.-1.;
      vec2 front=texture2D(graniteRelief,vein.xy,-.36).rg*2.-1.;
      vec3 fracture=weight.x*vec3(0.,side.yx)+weight.y*vec3(cap.x,0.,cap.y)+weight.z*vec3(front,0.);
      n=normalize(n+fracture*1.16);
      float line=dot(rockColor,vec3(.21,.74,.05));
      float tarnish=clamp(.83+(line-.606)*4.31,.11,1.58);
      float quartz=smoothstep(.67,.78,line)*smoothstep(.31,.67,cracks.b);
      albedo*=tarnish*mix(vec3(.73,.81,.97),vec3(.97,.89,.62),moss);
      albedo+=vec3(.14,.15,.16)*quartz*(1.-moss);
      gloss*=.49+(.34+.58*wet)*smoothstep(.16,.88,tarnish);
    }
    vec3 q=p+face*.21;
    float occlusion=0.;
    for(int i=0;i<4;i++) {
      vec2 dir=vec2(i<2 ? 1. : -1.,i==0||i==2 ? 1. : -1.);
      occlusion+=smoothstep(.02,1.11,elevation(q.xz+.46*dir)-q.y);
    }
    float ao=surface.y*(1.-occlusion*.164)*(.63+.37*smoothstep(-.1,1.2,p.y));
    if(kind<.5) ao*=(1.-.93*fissure)*(1.-.073*occlusion)*(.76+.24*smoothstep(.16,.82,surface.y));
    vec3 moon=normalize(vec3(-.77,.72,.33));
    vec3 ray=mix(moon,sun,daylight);
    ray=normalize(vec3(ray.x,max(ray.y,.12),ray.z));
    float cover=max(shadow(q,ray,.48),shadow(q,ray,1.26));
    cover=max(cover,max(shadow(q,ray,2.82),shadow(q,ray,5.5)));
    cover=max(cover,shadow(q,ray,10.));
    float direct=max(0.,dot(n,ray))*(1.-.92*cover);
    vec3 ambient=mix(vec3(.041,.097,.18),vec3(.46,.61,.79),daylight)*(.68+.53*up);
    vec3 key=mix(vec3(.314,.517,.84),vec3(2.04,1.79,1.48),daylight)+twilight*vec3(1.12,.32,.035);
    vec3 reflection=reflect(-view,n);
    float spec=pow(max(0.,dot(reflection,ray)),mix(16.,76.,wet));
    float rim=pow(1.-clamp(dot(view,n),0.,1.),3.);
    float skyline=smoothstep(-.24,.68,reflection.y);
    vec3 color=albedo*(ambient+key*direct);
    color+=gloss*(spec*key*direct*1.93+ambient*skyline*(.16+rim*1.47));
    vec3 amber=vec3(1.,.406,.071)*(1.-daylight*.93);
    float lamps=pool(lanterns[0],q,n,reflection,gloss)+pool(lanterns[1],q,n,reflection,gloss);
    float porch=pool(lookout,q,n,reflection,gloss)*1.24
      +pool(vec3(-20.207,9.49,-3.317),q,n,reflection,gloss)
      +pool(vec3(-.518,9.49,-5.432),q,n,reflection,gloss)
      +pool(vec3(-10.891,9.66,-7.081),q,n,reflection,gloss)
      +pool(vec3(-16.6,9.,-4.5),q,n,reflection,gloss)*.65;
    vec2 axis=p.xz+vec2(5.,9.);
    float sweep=dot(axis,vec2(cos(sweepAngle),sin(sweepAngle)))/max(.01,length(axis));
    float flash=smoothstep(.91,1.,sweep)*smoothstep(2.,8.,p.y);
    float glint=pow(max(0.,dot(reflection,normalize(vec3(-.34,.76,-.52)))),19.);
    color+=amber*gloss*glint*(.31+1.9*flash);
    color+=amber*(albedo+gloss*.043)*(lamps*16.+porch*15.+flash*.44);
    if (kind<.5) {
      float sheet=wet*gloss*smoothstep(.16,.77,sand.b+.17*chips.r);
      float horizon=1.-smoothstep(.03,.39,abs(reflection.y-.12));
      color+=sheet*vec3(.14,.29,.39)*(.1+.92*rim)*(.71*horizon+.5*skyline);
      vec3 beacon=normalize(vec3(-5.,26.,-9.)-p);
      float edgeLight=max(0.,dot(beacon,n))*(.34+rim);
      float exposed=smoothstep(.88,1.12,surface.y)*smoothstep(1.8,6.3,p.y);
      float gilding=exposed*(.12+edgeLight)*(.014+1.94*up*up*up+.74*ridge);
      float spark=pow(max(0.,dot(reflection,beacon)),32.);
      color+=amber*(gilding*(.32+flash*.64)+spark*gloss*(.46+2.4*flash));
    } else if(kind>4.5 && kind<5.5) {
      color+=amber*(.005+.14*up+.062*rim)*smoothstep(4.,8.,p.y);
    }
    color*=ao;
    if(kind>5.5 && kind<6.5) color=mix(vec3(17.,7.5,1.78),vec3(.71,.49,.22),daylight);
    gl_FragColor=vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function headlandMaterial(kit,light,{lamps,lookout},shadeMap,noise) {
  const heights=relief(shadeMap);
  const strata=new THREE.Data3DTexture(noise,32,32,32);
  strata.wrapS=strata.wrapT=strata.wrapR=THREE.RepeatWrapping;
  strata.magFilter=THREE.LinearFilter;
  strata.minFilter=THREE.LinearMipmapLinearFilter;
  strata.generateMipmaps=true;
  strata.needsUpdate=true;
  kit.release(()=>{
    heights.dispose();
    strata.dispose();
  });
  return new THREE.ShaderMaterial({
    uniforms:{
      ...light, breeze:kit.phase.time,
      granite:{value:kit.textures?.acquire?.('strata') ?? null},
      graniteRelief:{value:kit.textures?.acquire?.('strata-relief') ?? null},
      heights:{value:heights}, strata:{value:strata},
      lanterns:{value:lamps}, lookout:{value:lookout},
    },
    side:THREE.DoubleSide, vertexShader, fragmentShader,
  });
}


export function lanternGlow(light) {
  return new THREE.ShaderMaterial({
    uniforms:{daylight:light.daylight},
    transparent:true,depthWrite:false,blending:THREE.AdditiveBlending,
    vertexShader:`
      attribute vec3 finish;
      varying vec2 offset;
      void main() {
        offset=finish.yz;
        vec4 center=modelViewMatrix*vec4(position-vec3(offset,0.),1.);
        float radius=length(modelViewMatrix[0].xyz);
        center.xyz+=vec3(offset,.23)*radius;
        gl_Position=projectionMatrix*center;
      }
    `,
    fragmentShader:`
      uniform float daylight;
      varying vec2 offset;
      void main() {
        float r=length(offset);
        float glow=(exp(-4.5*r)+1.7*exp(-13.*r))*(1.-smoothstep(.67,1.,r));
        gl_FragColor=vec4(vec3(1.72,.54,.071),glow*(1.-daylight));
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}
